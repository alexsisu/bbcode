//! IDE state and input handling. Drawing lives in `ui`; both share `Layout` for geometry.
use crate::{
    buffer::{byte_at, col_of, pos, Move, Pos},
    clipboard::Clipboard,
    command::{hotkey, Cmd, HINTS, MENUS},
    debugger::{self, Begin, Breakpoints, Debugger, Effect, Resume},
    document::Document,
    form::{resolve, Files, Form, FormKind, Input, Outcome, Then},
    highlight::Highlighter,
    settings::Settings,
    theme::Theme,
    runner::{find_python, pythons_on_path, ErrorAt, Runner},
    Msg,
};
use anyhow::Result;
use portable_pty::ExitStatus;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Margin, Position, Rect};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane { Editor, Output, Watches }

pub struct App {
    pub size: Rect,
    pub theme: Theme,
    settings: Settings,
    pub focus: Pane,
    pub zoomed: bool,
    pub show_watches: bool,
    /// Open menu and highlighted item.
    pub menu: Option<(usize, usize)>,
    pub form: Option<Form>,
    pub message: Option<String>,
    pub doc: Document,
    pub highlight: Highlighter,
    pub runner: Option<Runner>,
    pub debugger: Option<Debugger>,
    /// Folder holding the debugpy package.
    pub debugpy: Option<PathBuf>,
    installing: bool,
    after_install: Option<Begin>,
    /// Text revision the debugged program was started from.
    started_from: Option<(PathBuf, u64)>,
    /// When to decide that a resumed program is not about to stop again.
    settle: Option<Instant>,
    /// Breakpoints of files that are not open.
    other_breakpoints: Breakpoints,
    /// Expression and last value.
    pub watches: Vec<(String, String)>,
    pub side_row: usize,
    pub side_scroll: usize,
    /// Why the last run failed.
    error: Option<ErrorAt>,
    /// Line to show in red, while the text is still at this revision.
    error_mark: Option<(usize, u64)>,
    runs: u64,
    tx: SyncSender<Msg>,
    clipboard: Clipboard,
    /// Last search: needle, replacement, match case.
    search: (String, String, bool),
    /// Keep the cursor on screen; off while the mouse wheel looks elsewhere.
    follow: bool,
    last_click: Option<(Instant, Pos)>,
    selecting: bool,
    pub quit: bool,
}

/// What a row of the side pane stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side { Nothing, Watch(usize), Var(usize), Frame(usize) }

pub struct Layout {
    pub editor: Option<Rect>,
    pub output: Option<Rect>,
    pub watches: Option<Rect>,
}

pub const MIN_SIZE: (u16, u16) = (40, 12);

impl App {
    pub fn new(size: Rect, file: Option<&Path>, clipboard: Clipboard, settings: Settings, truecolor: bool, tx: SyncSender<Msg>) -> Result<Self> {
        let doc = match file {
            Some(p) => Document::open(p)?,
            None => Document::untitled(),
        };
        Ok(App {
            size, theme: Theme::new(settings.theme, truecolor), settings, focus: Pane::Editor, zoomed: false, show_watches: true, menu: None, form: None,
            message: None, doc, highlight: Highlighter::new()?, clipboard,
            debugger: None, debugpy: debugger::debugpy_installed(), installing: false, after_install: None, started_from: None,
            settle: None, other_breakpoints: Breakpoints::new(), watches: vec![], side_row: 0, side_scroll: 0,
            runner: None, error: None, error_mark: None, runs: 0, tx,
            search: Default::default(), follow: true, last_click: None, selecting: false, quit: false,
        })
    }

    pub fn too_small(&self) -> bool {
        self.size.width < MIN_SIZE.0 || self.size.height < MIN_SIZE.1
    }

    pub fn layout(&self) -> Layout {
        let s = self.size;
        let desk = Rect::new(0, 1, s.width, s.height.saturating_sub(2));
        let mut l = Layout { editor: None, output: None, watches: None };
        if self.zoomed {
            *match self.focus {
                Pane::Editor => &mut l.editor,
                Pane::Output => &mut l.output,
                Pane::Watches => &mut l.watches,
            } = Some(desk);
            return l;
        }
        let top = desk.height * 7 / 10;
        let side = match (self.watches_visible(), self.debugger.is_some()) {
            (false, _) => 0,
            (true, false) => (s.width / 4).clamp(18, 40),
            (true, true) => (s.width / 3).clamp(24, 60),
        };
        l.editor = Some(Rect::new(0, 1, s.width - side, top));
        if side > 0 {
            l.watches = Some(Rect::new(s.width - side, 1, side, top));
        }
        l.output = Some(Rect::new(0, 1 + top, s.width, desk.height - top));
        l
    }

    /// Watches are hidden on narrow terminals so the code keeps its width.
    fn watches_visible(&self) -> bool {
        self.show_watches && self.size.width >= 72
    }

    pub fn menu_title_rect(&self, i: usize) -> Rect {
        let x: usize = 1 + MENUS[..i].iter().map(|m| m.title.len() + 2).sum::<usize>();
        Rect::new(x as u16, 0, MENUS[i].title.len() as u16 + 2, 1).intersection(self.size)
    }

    pub fn menu_rect(&self, i: usize) -> Rect {
        let items = MENUS[i].items;
        let w = items.iter().map(|it| it.label.len() + it.keys.len()).max().unwrap_or(0) as u16 + 7;
        let x = self.menu_title_rect(i).x.min(self.size.width.saturating_sub(w));
        Rect::new(x, 1, w, items.len() as u16 + 2).intersection(self.size)
    }

    pub fn zoom_button(r: Rect) -> Rect {
        Rect::new(r.right().saturating_sub(5), r.y, 3, 1)
    }

    pub fn close_button(r: Rect) -> Rect {
        Rect::new(r.x + 2, r.y, 3, 1)
    }

    pub fn hint_rects(&self) -> impl Iterator<Item = (Rect, usize)> + '_ {
        let mut x = 1;
        HINTS.iter().enumerate().filter_map(move |(i, (k, label, _))| {
            let w = (k.len() + 1 + label.len()) as u16;
            let r = Rect::new(x, self.size.height.saturating_sub(1), w, 1);
            x += w + 2;
            (r.right() <= self.size.width).then_some((r, i))
        })
    }

    /// Width of the line-number column.
    pub fn gutter(&self) -> u16 {
        self.doc.buffer.lines().len().to_string().len().max(3) as u16 + 2
    }

    /// Where the text itself is drawn.
    pub fn text_rect(&self) -> Option<Rect> {
        let r = self.layout().editor?;
        let g = self.gutter();
        Some(Rect::new(r.x + 1 + g, r.y + 1, r.width.saturating_sub(2 + g), r.height.saturating_sub(2)))
    }

    pub fn output_rect(&self) -> Option<Rect> {
        self.layout().output.map(|r| r.inner(Margin::new(1, 1)))
    }

    /// Bring scrolling and colours up to date; call before drawing.
    pub fn prepare(&mut self) {
        if self.too_small() {
            return;
        }
        if let (Some(r), Some(run)) = (self.output_rect(), &mut self.runner) {
            run.resize((r.height, r.width));
        }
        if let Some(r) = self.layout().watches {
            let h = r.height.saturating_sub(2).max(1) as usize;
            let n = self.side_rows().len();
            self.side_row = self.side_row.min(n.saturating_sub(1));
            if self.focus == Pane::Watches {
                self.side_scroll = self.side_scroll.clamp((self.side_row + 1).saturating_sub(h), self.side_row);
            }
            self.side_scroll = self.side_scroll.min(n.saturating_sub(h));
        }
        let Some(r) = self.text_rect() else { return };
        let (h, w) = (r.height as usize, r.width as usize);
        let buf = &self.doc.buffer;
        let (top, left) = &mut self.doc.scroll;
        if self.follow {
            let c = buf.cursor;
            let col = col_of(&buf.lines()[c.line], c.col);
            *top = (*top).clamp((c.line + 1).saturating_sub(h), c.line);
            // Jump sideways in chunks so long lines do not crawl.
            if col < *left {
                *left = col.saturating_sub(w / 4);
            } else if col >= *left + w {
                *left = if col < w { 0 } else { col + 1 + w / 4 - w };
            }
        }
        let last = buf.lines().len();
        *top = (*top).min(last - 1);
        self.highlight.update(buf, *top..(*top + h).min(last));
    }

    fn wheel(&mut self, delta: isize) {
        let page = self.text_rect().map_or(1, |r| r.height as usize);
        let max = self.doc.buffer.lines().len().saturating_sub(page);
        self.doc.scroll.0 = self.doc.scroll.0.saturating_add_signed(delta).min(max);
        self.follow = false;
    }

    pub fn run(&mut self, cmd: Cmd) {
        self.menu = None;
        self.message = None;
        if cmd.edits() || matches!(cmd, Cmd::Find | Cmd::FindNext | Cmd::Replace | Cmd::GotoLine) {
            self.focus = Pane::Editor;
            self.follow = true;
        }
        let buf = &mut self.doc.buffer;
        match cmd {
            Cmd::Exit => self.guard(Then::Exit),
            Cmd::New | Cmd::Close => self.guard(Then::New),
            Cmd::Open => self.open_form(),
            Cmd::Save => self.save(None),
            Cmd::SaveAs => self.save_as_form(None),
            Cmd::Undo => {
                if !buf.undo() {
                    self.message = Some("Nothing to undo".into());
                }
            }
            Cmd::Redo => {
                if !buf.redo() {
                    self.message = Some("Nothing to redo".into());
                }
            }
            Cmd::Cut | Cmd::Copy => match buf.selected_text() {
                Some(text) => {
                    if cmd == Cmd::Cut {
                        buf.delete();
                    }
                    self.clipboard.copy(text);
                }
                None => self.message = Some("Select some text first (Shift+arrows or mouse)".into()),
            },
            Cmd::Paste => buf.insert(&self.clipboard.paste()),
            Cmd::SelectAll => buf.select_all(),
            Cmd::Find | Cmd::Replace => self.search_form(cmd),
            Cmd::FindNext if self.search.0.is_empty() => self.search_form(Cmd::Find),
            Cmd::FindNext => {
                self.find_next();
            }
            Cmd::GotoLine => {
                let mut f = Form::new(FormKind::Goto, "Go to line", &["OK", "Cancel"]);
                f.fields.push(("Line", Input::new("")));
                self.form = Some(f);
            }
            Cmd::Run => self.start_run(),
            Cmd::Stop => match self.runner.as_mut().filter(|r| r.running()) {
                Some(r) => {
                    r.stop();
                    self.message = Some("Stopping...".into());
                }
                None if self.debugger.take().is_some() => self.message = Some("Stopped".into()),
                None => self.message = Some("Nothing is running".into()),
            },
            Cmd::StepInto => self.step(Resume::Into, Begin::Step),
            Cmd::StepOver => self.step(Resume::Over, Begin::Step),
            Cmd::StepOut => {
                if self.paused() {
                    self.step(Resume::Out, Begin::Step);
                } else {
                    self.message = Some("Step out works while the program is paused".into());
                }
            }
            Cmd::RunToCursor => self.run_to_cursor(),
            Cmd::Pause => match self.debugger.as_mut().filter(|d| !d.stopped) {
                Some(d) => d.pause(),
                None => self.message = Some("Nothing is running under the debugger (start it with F7 or F8)".into()),
            },
            Cmd::ToggleBreakpoint => {
                self.focus = Pane::Editor;
                self.toggle_breakpoint(self.doc.buffer.cursor.line);
            }
            Cmd::ClearBreakpoints => {
                buf.set_breakpoints(Default::default());
                let others = std::mem::take(&mut self.other_breakpoints);
                if let Some(d) = &mut self.debugger {
                    others.keys().chain(&self.doc.path).for_each(|p| d.set_breakpoints(p, Default::default()));
                }
            }
            Cmd::AddWatch => {
                let word = buf.selected_text().filter(|s| !s.contains('\n')).or_else(|| buf.word_at_cursor());
                let mut f = Form::new(FormKind::Watch, "Add watch", &["Add", "Cancel"]);
                f.fields.push(("Expression", Input::new(word.unwrap_or_default())));
                self.form = Some(f);
            }
            Cmd::GotoError => match self.error.clone() {
                Some(e) => self.visit(e.path, e.line),
                None => self.message = Some("The last run had no error".into()),
            },
            Cmd::Menu => self.menu = Some((0, 0)),
            Cmd::Theme(name) => {
                self.theme = self.theme.with(name);
                self.settings.theme = name;
                if let Err(e) = self.settings.save() {
                    self.message = Some(format!("The theme will not be remembered: {e}"));
                }
            }
            Cmd::Keys => self.info("Keys", KEYS),
            Cmd::About => self.info("About", &[
                concat!("BIBI ", env!("CARGO_PKG_VERSION")),
                "A Borland-style IDE for Python",
            ]),
            Cmd::Zoom => self.zoomed = !self.zoomed,
            Cmd::UserScreen => {
                // Like Alt+F5 in Turbo Pascal: flip to the full output screen and back.
                let showing = self.zoomed && self.focus == Pane::Output;
                self.zoomed = !showing;
                self.focus = if showing { Pane::Editor } else { Pane::Output };
            }
            Cmd::NextPane => {
                self.focus = match self.focus {
                    Pane::Editor => Pane::Output,
                    Pane::Output if self.watches_visible() => Pane::Watches,
                    _ => Pane::Editor,
                }
            }
            Cmd::ToggleWatches => {
                self.show_watches = !self.show_watches;
                if self.show_watches && !self.watches_visible() {
                    self.message = Some("Watches need a window at least 72 columns wide".into());
                }
                self.keep_focus_visible();
            }
        }
    }

    // ---- files ----

    fn fail(&mut self, e: anyhow::Error) {
        self.message = Some(format!("Error: {e:#}"));
    }

    fn info(&mut self, title: &'static str, body: &[&str]) {
        let mut f = Form::new(FormKind::Info, title, &["OK"]);
        f.body = body.iter().map(|s| s.to_string()).collect();
        self.form = Some(f);
    }

    /// Do `then`, asking first if it would lose unsaved work.
    fn guard(&mut self, then: Then) {
        if !self.doc.buffer.modified() {
            return self.proceed(then);
        }
        let mut f = Form::new(FormKind::Unsaved(then), "Unsaved changes", &["Save", "Discard", "Cancel"]);
        f.body = vec![format!("{} has been modified.", self.doc.name())];
        self.form = Some(f);
    }

    fn proceed(&mut self, then: Then) {
        let doc = match then {
            Then::Exit => {
                match self.runner.as_ref().filter(|r| r.running()) {
                    Some(r) => {
                        let mut f = Form::new(FormKind::StopAndExit, "Still running", &["Stop and exit", "Cancel"]);
                        f.body = vec![format!("{} is still running.", file_name(&r.script))];
                        self.form = Some(f);
                    }
                    None => self.quit = true,
                }
                return;
            }
            Then::Run => return self.launch(),
            Then::Debug(begin) => return self.launch_debug(begin),
            Then::New => Document::untitled(),
            Then::Open(p) => match Document::open(&p) {
                Ok(d) => d,
                Err(e) => return self.fail(e),
            },
            Then::OpenAt(p, line) => match Document::open(&p) {
                Ok(mut d) => {
                    d.buffer.goto_line(line);
                    d
                }
                Err(e) => return self.fail(e),
            },
        };
        self.show_document(doc);
        self.focus = Pane::Editor;
    }

    /// Switch files; breakpoints stay with theirs.
    fn show_document(&mut self, mut doc: Document) {
        if let Some(p) = self.doc.path.clone() {
            self.other_breakpoints.insert(p, self.doc.buffer.breakpoints().clone());
        }
        if let Some(b) = doc.path.as_ref().and_then(|p| self.other_breakpoints.remove(p)) {
            doc.buffer.set_breakpoints(b);
        }
        self.error_mark = None;
        self.doc = doc;
        self.highlight.reset();
        self.follow = true;
    }

    /// Folder that dialogs start in.
    fn folder(&self) -> PathBuf {
        let of_file = self.doc.path.as_deref().and_then(Path::parent).filter(|p| p.is_dir());
        of_file.map(Path::to_path_buf).or_else(|| std::env::current_dir().ok()).unwrap_or("/".into())
    }

    fn open_form(&mut self) {
        let mut f = Form::new(FormKind::Open, "Open a file", &["Open", "Cancel"]);
        f.fields.push(("Name", Input::new("")));
        match Files::new(self.folder()) {
            Ok(files) => f.files = Some(files),
            Err(e) => return self.fail(e.into()),
        }
        self.form = Some(f);
    }

    fn save_as_form(&mut self, then: Option<Then>) {
        let mut f = Form::new(FormKind::SaveAs(then), "Save as", &["Save", "Cancel"]);
        let name = self.doc.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        f.fields.push(("Name", Input::new(name)));
        self.form = Some(f);
    }

    fn overwrite_form(&mut self, what: String, path: Option<PathBuf>, then: Option<Then>) {
        let mut f = Form::new(FormKind::Overwrite(path, then), "Overwrite?", &["Overwrite", "Cancel"]);
        f.body = vec![what];
        f.focus = 1; // the safe choice
        self.form = Some(f);
    }

    fn save(&mut self, then: Option<Then>) {
        if self.doc.path.is_none() {
            self.save_as_form(then);
        } else if self.doc.changed_on_disk() {
            let what = format!("{} was changed by another program.", self.doc.name());
            self.overwrite_form(what, None, then);
        } else {
            self.write(None, then);
        }
    }

    fn write(&mut self, path: Option<&Path>, then: Option<Then>) {
        let done = match path {
            Some(p) => self.doc.save_as(p),
            None => self.doc.save(),
        };
        match done {
            Ok(()) => {
                self.message = Some(format!("Saved {}", self.doc.name()));
                if let Some(t) = then {
                    self.proceed(t);
                }
            }
            Err(e) => self.fail(e),
        }
    }

    // ---- running ----

    fn busy(&self) -> bool {
        self.debugger.is_some() || self.runner.as_ref().is_some_and(Runner::running)
    }

    fn start_run(&mut self) {
        if self.paused() {
            return self.step(Resume::Continue, Begin::Run);
        }
        // Like Turbo Pascal, a plain run stops at breakpoints if there are any.
        let any = !self.doc.buffer.breakpoints().is_empty() || self.other_breakpoints.values().any(|b| !b.is_empty());
        self.begin(if any { Then::Debug(Begin::Run) } else { Then::Run });
    }

    /// Run or debug the file on screen, saving it first.
    fn begin(&mut self, then: Then) {
        if self.busy() {
            self.message = Some("Already running; Ctrl+F2 stops it".into());
            return;
        }
        // Python reads the file, so the file has to be what is on screen.
        let on_disk = self.doc.path.as_deref().is_some_and(Path::is_file);
        if self.doc.buffer.modified() || !on_disk {
            return self.save(Some(then));
        }
        if self.doc.changed_on_disk() {
            let (path, line) = (self.doc.path.clone(), self.doc.buffer.cursor.line + 1);
            match path.map(|p| Document::open(&p)) {
                Some(Ok(mut d)) => {
                    d.buffer.goto_line(line);
                    self.show_document(d);
                }
                Some(Err(e)) => return self.fail(e),
                None => return,
            }
        }
        self.proceed(then);
    }

    fn reset_run(&mut self) {
        self.runs += 1;
        self.error = None;
        self.error_mark = None;
        self.message = None;
        self.runner = None; // the old terminal closes before the new one opens
        self.debugger = None;
    }

    fn output_size(&self) -> (u16, u16) {
        self.output_rect().map_or((24, 80), |r| (r.height.max(1), r.width.max(1)))
    }

    // ---- debugging ----

    pub fn paused(&self) -> bool {
        self.debugger.as_ref().is_some_and(|d| d.stopped)
    }

    fn folder_python(&self) -> Option<PathBuf> {
        find_python(&self.folder()).ok().map(|p| p.exe)
    }

    fn launch_debug(&mut self, begin: Begin) {
        let Some(path) = self.doc.path.clone() else { return };
        if self.installing {
            self.message = Some("Still downloading the debugger...".into());
            return;
        }
        let Some(debugpy) = self.debugpy.clone() else {
            let mut f = Form::new(FormKind::GetDebugpy(begin), "Debugger", &["Download", "Cancel"]);
            f.body = vec![
                "Debugging needs debugpy, which is not installed yet.".into(),
                "Download it once from PyPI? Your projects are not touched.".into(),
            ];
            self.form = Some(f);
            return;
        };
        self.reset_run();
        let started = find_python(&self.folder()).and_then(|py| {
            Debugger::start(self.runs, &debugpy, &py.exe, &path, begin, self.breakpoints(), self.tx.clone())
        });
        match started {
            Ok(d) => {
                self.debugger = Some(d);
                self.started_from = Some((path, self.doc.buffer.revision()));
                self.message = Some("Starting the debugger...".into());
                self.watches.iter_mut().for_each(|w| w.1.clear());
                (self.side_row, self.side_scroll) = (0, 0);
                if begin == Begin::Run {
                    self.focus = Pane::Output;
                }
            }
            Err(e) => self.fail(e),
        }
    }

    fn breakpoints(&self) -> Breakpoints {
        let mut all = self.other_breakpoints.clone();
        if let Some(p) = &self.doc.path {
            all.insert(p.clone(), self.doc.buffer.breakpoints().clone());
        }
        all
    }

    /// Resume a paused program, or begin debugging if nothing is running.
    fn step(&mut self, how: Resume, begin: Begin) {
        match self.debugger.as_mut().filter(|d| d.stopped) {
            Some(d) => {
                d.resume(how);
                self.settle = Some(Instant::now() + Duration::from_millis(300));
            }
            None => self.begin(Then::Debug(begin)),
        }
    }

    fn run_to_cursor(&mut self) {
        let line = self.doc.buffer.cursor.line;
        let code = self.doc.buffer.lines()[line].trim();
        if code.is_empty() || code.starts_with('#') {
            self.message = Some("No code on this line".into());
        } else if self.paused() {
            if let (Some(d), Some(p)) = (&mut self.debugger, &self.doc.path) {
                d.run_to(p, line);
                self.settle = Some(Instant::now() + Duration::from_millis(300));
            }
        } else {
            self.begin(Then::Debug(Begin::To(line)));
        }
    }

    fn toggle_breakpoint(&mut self, line: usize) {
        if !self.doc.buffer.toggle_breakpoint(line) {
            self.message = Some("No code on this line".into());
        } else if let (Some(d), Some(p)) = (&mut self.debugger, &self.doc.path) {
            d.set_breakpoints(p, self.doc.buffer.breakpoints().clone());
        }
    }

    /// When `tick` wants to be called.
    pub fn deadline(&self) -> Option<Instant> {
        self.settle
    }

    /// A resumed program has not stopped again: it is running, perhaps waiting for input.
    pub fn tick(&mut self) {
        self.settle = None;
        if let Some(d) = self.debugger.as_mut().filter(|d| !d.stopped) {
            d.forget_stop();
            if self.focus == Pane::Editor && self.form.is_none() && self.menu.is_none() {
                self.focus = Pane::Output;
            }
            self.message = Some("Running...".into());
        }
    }

    /// The line execution is at, if this file is where it stopped.
    pub fn exec_line(&self) -> Option<usize> {
        let (path, at) = self.debugger.as_ref()?.place()?;
        (self.doc.path.as_deref() == Some(path)).then_some(at.line)
    }

    /// The program being debugged is not the text on screen any more.
    pub fn stale(&self) -> bool {
        self.debugger.is_some()
            && match &self.started_from {
                Some((p, rev)) if self.doc.path.as_ref() == Some(p) => self.doc.buffer.revision() != *rev,
                _ => self.doc.buffer.modified(),
            }
    }

    fn effect(&mut self, e: Effect) {
        match e {
            Effect::Spawn { seq, args } => {
                let size = self.output_size();
                let Some(d) = &mut self.debugger else { return };
                match Runner::start_debuggee(&args, &d.script, size, d.id(), self.tx.clone()) {
                    Ok(r) => {
                        d.spawned(seq, Ok(r.pid()));
                        self.runner = Some(r);
                        self.message = None;
                    }
                    Err(e) => {
                        d.spawned(seq, Err(e.to_string()));
                        self.fail(e);
                    }
                }
            }
            Effect::Process(pid) => {
                if let Some(r) = &mut self.runner {
                    r.debuggee = Some(pid);
                }
            }
            Effect::Stopped => {
                self.settle = None;
                self.message = None;
                self.show_frame();
            }
            Effect::Watched(expr, value) => {
                if let Some(w) = self.watches.iter_mut().find(|w| w.0 == expr) {
                    w.1 = value;
                }
            }
            Effect::Message(m) => self.message = Some(m),
            Effect::Failed(why) => {
                self.debugger = None;
                self.message = Some(format!("The debugger could not start: {why}"));
            }
        }
    }

    /// Bring the selected stack frame into the editor and refresh the watches.
    fn show_frame(&mut self) {
        let Some(d) = &mut self.debugger else { return };
        for (expr, _) in &self.watches {
            d.watch(expr);
        }
        let Some((path, at)) = d.place().map(|(p, at)| (p.to_path_buf(), at)) else {
            self.message = Some("Stopped where there is no source to show".into());
            return;
        };
        if self.doc.path.as_ref() != Some(&path) {
            if self.doc.buffer.modified() {
                let what = file_name(&path);
                self.message = Some(format!("Stopped in {what} line {}; save this file to see it", at.line + 1));
                return;
            }
            match Document::open(&path) {
                Ok(doc) => self.show_document(doc),
                Err(e) => return self.fail(e),
            }
        }
        self.doc.buffer.goto_line(at.line + 1);
        self.focus = Pane::Editor;
        self.follow = true;
    }

    fn end_debugging(&mut self) {
        self.settle = None;
        let Some(d) = self.debugger.take() else { return };
        // Stepping may have led to another file; come back to the one being worked on.
        if self.doc.path.as_ref() != Some(&d.script) && !self.doc.buffer.modified() {
            if let Ok(doc) = Document::open(&d.script) {
                self.show_document(doc);
            }
        }
    }

    /// Rows of the side pane: what each is, whether it is a heading, and its text.
    pub fn side_rows(&self) -> Vec<(Side, bool, String)> {
        let mut rows = vec![];
        let head = |s: &str| (Side::Nothing, true, s.to_string());
        if self.debugger.is_some() {
            rows.push(head("Watches"));
        }
        if self.watches.is_empty() {
            rows.push((Side::Nothing, false, " Ctrl+W adds one".into()));
        }
        for (i, (e, v)) in self.watches.iter().enumerate() {
            rows.push((Side::Watch(i), false, if v.is_empty() { format!(" {e}") } else { format!(" {e} = {v}") }));
        }
        let Some(d) = self.debugger.as_ref().filter(|d| !d.frames.is_empty()) else { return rows };
        rows.push(head("Variables"));
        for (i, v) in d.vars.iter().enumerate() {
            let arrow = if !v.expandable() { ' ' } else if v.open { '▾' } else { '▸' };
            rows.push((Side::Var(i), false, format!("{}{arrow}{} = {}", "  ".repeat(v.depth), v.name, v.value)));
        }
        rows.push(head("Call stack"));
        for (i, f) in d.frames.iter().enumerate() {
            let here = if i == d.frame { '►' } else { ' ' };
            rows.push((Side::Frame(i), false, format!("{here}{} :{}", f.name, f.line + 1)));
        }
        rows
    }

    /// Enter or a second click on a side pane row.
    fn side_action(&mut self) {
        let rows = self.side_rows();
        let Some((what, _, text)) = rows.get(self.side_row) else { return };
        match (*what, &mut self.debugger) {
            (Side::Frame(i), Some(d)) => {
                d.select_frame(i);
                self.show_frame();
                self.focus = Pane::Watches;
            }
            (Side::Var(i), Some(d)) if d.vars[i].expandable() => d.toggle_var(i),
            (Side::Var(_) | Side::Watch(_), _) => {
                // The whole value, for when the pane is too narrow.
                let chars: Vec<char> = text.trim().chars().take(600).collect();
                let body: Vec<String> = chars.chunks(60).map(|c| c.iter().collect()).collect();
                self.info("Value", &body.iter().map(String::as_str).collect::<Vec<_>>());
            }
            _ => {}
        }
    }

    fn side_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Up => self.side_row = self.side_row.saturating_sub(1),
            KeyCode::Down => self.side_row += 1, // clamped in `prepare`
            KeyCode::Enter | KeyCode::Char(' ') => self.side_action(),
            KeyCode::Delete | KeyCode::Backspace => {
                if let Some((Side::Watch(i), ..)) = self.side_rows().get(self.side_row) {
                    self.watches.remove(*i);
                }
            }
            _ => {}
        }
    }

    // ---- messages from other threads ----

    pub fn message(&mut self, m: Msg) {
        match m {
            Msg::Output(id, bytes) => self.output(id, &bytes),
            Msg::Exited(id, status) => self.exited(id, status),
            Msg::Dap(id, v) => {
                let effects = self.debugger.as_mut().filter(|d| d.id() == id).map(|d| d.handle(v));
                effects.into_iter().flatten().for_each(|e| self.effect(e));
            }
            Msg::DapClosed(id) => {
                // Normally the program's own exit is reported first or right after.
                if self.debugger.as_ref().is_some_and(|d| d.id() == id) {
                    self.end_debugging();
                    if self.runner.is_none() {
                        self.message = Some("The debugger could not start (it needs Python 3.8 or newer)".into());
                    }
                }
            }
            Msg::Debugpy(r) => {
                self.installing = false;
                let begin = self.after_install.take();
                match r {
                    Ok(dir) => {
                        self.debugpy = Some(dir);
                        self.message = Some("The debugger is ready".into());
                        if let Some(b) = begin.filter(|_| self.form.is_none() && !self.busy()) {
                            self.begin(Then::Debug(b));
                        }
                    }
                    Err(e) => self.message = Some(format!("Download failed: {e}")),
                }
            }
            Msg::Input(ev) => self.event(ev),
            Msg::InputClosed | Msg::Terminate => {}
        }
    }

    fn launch(&mut self) {
        let Some(path) = self.doc.path.clone() else { return };
        self.reset_run();
        if self.zoomed {
            self.focus = Pane::Output;
        }
        let size = self.output_size();
        match Runner::start(&path, size, self.runs, self.tx.clone()) {
            Ok(r) => {
                self.runner = Some(r);
                self.focus = Pane::Output; // so input() just works
            }
            Err(e) => self.fail(e),
        }
    }

    fn output(&mut self, id: u64, bytes: &[u8]) {
        if let Some(r) = self.runner.as_mut().filter(|r| r.id() == id) {
            r.output(bytes);
        }
    }

    fn exited(&mut self, id: u64, status: ExitStatus) {
        if self.runner.as_ref().is_none_or(|r| r.id() != id) {
            return;
        }
        self.end_debugging();
        let Some(r) = self.runner.as_mut() else { return };
        let name = file_name(&r.script);
        let ok = status.success();
        let signal = if r.stopping { Some("by you".into()) } else { status.signal().map(String::from) };
        let code = status.exit_code();
        r.ended = Some(status);
        self.error = if ok || signal.is_some() { None } else { r.error() };
        // Keys typed for the program must not land in the source, so the focus stays put.
        let back = if self.focus == Pane::Output { ". Esc returns to the editor" } else { "" };
        self.message = Some(match (&self.error, signal) {
            (Some(e), _) if self.doc.path.as_ref() == Some(&e.path) => {
                if self.focus == Pane::Output && !self.doc.buffer.modified() {
                    let (line, text) = (e.line, e.text.clone());
                    self.mark_error(line);
                    format!("Line {line}: {text}{back}")
                } else {
                    format!("Line {}: {}. Ctrl+E goes there", e.line, e.text)
                }
            }
            (Some(e), _) => format!("{} line {}: {}. Ctrl+E goes there", file_name(&e.path), e.line, e.text),
            (None, Some(s)) => format!("{name} was stopped: {s}{back}"),
            (None, None) => format!("{name} finished, exit code {code}{back}"),
        });
    }

    fn mark_error(&mut self, line: usize) {
        self.doc.buffer.goto_line(line);
        self.error_mark = Some((self.doc.buffer.cursor.line, self.doc.buffer.revision()));
        self.follow = true;
    }

    /// Line to draw in red, if the text has not changed since it was marked.
    pub fn error_line(&self) -> Option<usize> {
        self.error_mark.filter(|(_, rev)| *rev == self.doc.buffer.revision()).map(|(l, _)| l)
    }

    /// Show a line of a file, opening it if needed.
    fn visit(&mut self, path: PathBuf, line: usize) {
        if self.doc.path.as_ref() == Some(&path) {
            self.focus = Pane::Editor;
            self.mark_error(line);
        } else {
            self.guard(Then::OpenAt(path, line));
        }
    }

    // ---- searching ----

    fn search_form(&mut self, cmd: Cmd) {
        let selected = self.doc.buffer.selected_text().filter(|s| !s.contains('\n'));
        let needle = Input::new(selected.unwrap_or(self.search.0.clone()));
        let mut f = if cmd == Cmd::Find {
            Form::new(FormKind::Find, "Find", &["Find", "Cancel"])
        } else {
            Form::new(FormKind::Replace, "Replace", &["Replace", "All", "Cancel"])
        };
        f.fields.push(("Find", needle));
        if cmd == Cmd::Replace {
            f.fields.push(("Replace with", Input::new(self.search.1.clone())));
        }
        f.case = Some(self.search.2);
        self.form = Some(f);
    }

    fn found(&mut self, hit: Option<bool>) -> bool {
        self.follow = true;
        self.message = match hit {
            None => Some(format!("Not found: {}", self.search.0)),
            Some(true) => Some("Continued from the top".into()),
            Some(false) => None,
        };
        hit.is_some()
    }

    fn find_next(&mut self) -> bool {
        let hit = self.doc.buffer.find(&self.search.0, self.search.2);
        self.found(hit)
    }

    /// A dialog button was pressed. The dialog is closed unless put back.
    fn submit(&mut self, mut f: Form, button: usize) {
        self.message = None;
        match f.kind.clone() {
            FormKind::Info => {}
            FormKind::StopAndExit => self.quit = true,
            FormKind::Open => {
                let Some(files) = &f.files else { return };
                let path = files.picked(f.text(0));
                if path.is_dir() {
                    match Files::new(std::fs::canonicalize(&path).unwrap_or(path)) {
                        Ok(files) => {
                            f.files = Some(files);
                            f.fields[0].1 = Input::new("");
                            f.focus = 0;
                        }
                        Err(e) => self.fail(e.into()),
                    }
                    self.form = Some(f);
                } else {
                    self.guard(Then::Open(path));
                }
            }
            FormKind::SaveAs(then) => {
                let typed = f.text(0).trim();
                let path = resolve(&self.folder(), typed);
                if typed.is_empty() || path.is_dir() {
                    self.message = Some("Type a file name".into());
                    self.form = Some(f);
                } else if path.exists() && self.doc.path.as_ref() != Some(&path) {
                    self.overwrite_form(format!("{typed} already exists."), Some(path), then);
                } else if self.doc.path.as_ref() == Some(&path) {
                    self.save(then);
                } else {
                    self.write(Some(&path), then);
                }
            }
            FormKind::Overwrite(path, then) => self.write(path.as_deref(), then),
            FormKind::Unsaved(then) => {
                if button == 0 { self.save(Some(then)) } else { self.proceed(then) }
            }
            FormKind::Watch => {
                let expr = f.text(0).trim().to_string();
                if !expr.is_empty() {
                    if let Some(d) = &mut self.debugger {
                        d.watch(&expr);
                    }
                    if !self.watches.iter().any(|(e, _)| *e == expr) {
                        self.watches.push((expr, String::new()));
                    }
                    self.show_watches = true;
                }
            }
            FormKind::GetDebugpy(begin) => {
                self.installing = true;
                self.message = Some("Downloading the debugger...".into());
                self.after_install = Some(begin);
                let mut pythons = pythons_on_path();
                if let Some(p) = self.folder_python() {
                    pythons.insert(0, p);
                }
                debugger::install_debugpy(pythons, self.tx.clone());
            }
            FormKind::Goto => match f.text(0).trim().parse() {
                Ok(n) => {
                    self.doc.buffer.goto_line(n);
                    self.follow = true;
                }
                Err(_) => {
                    self.message = Some("Type a line number".into());
                    self.form = Some(f);
                }
            },
            FormKind::Find | FormKind::Replace => {
                self.search.0 = f.text(0).into();
                self.search.2 = f.case.unwrap_or(false);
                if self.search.0.is_empty() {
                    self.message = Some("Type something to find".into());
                    self.form = Some(f);
                    return;
                }
                if f.kind == FormKind::Find {
                    if !self.find_next() {
                        self.form = Some(f);
                    }
                    return;
                }
                self.search.1 = f.text(1).into();
                let (needle, with, case) = self.search.clone();
                if button == 1 {
                    let n = self.doc.buffer.replace_all(&needle, &with, case);
                    self.follow = true;
                    self.message = Some(format!("Replaced {n}"));
                } else {
                    // Stays open: each press replaces the selected match and shows the next.
                    let (_, hit) = self.doc.buffer.replace_next(&needle, &with, case);
                    self.found(hit);
                    self.form = Some(f);
                }
            }
        }
    }

    fn outcome(&mut self, o: Outcome) {
        match o {
            Outcome::Stay => {}
            Outcome::Cancel => self.form = None,
            Outcome::Press(i) => {
                if let Some(f) = self.form.take() {
                    self.submit(f, i);
                }
            }
        }
    }

    /// Area dialogs are laid out in: everything between the menu and status bars.
    pub fn desk(&self) -> Rect {
        Rect::new(0, 1, self.size.width, self.size.height.saturating_sub(2))
    }

    // ---- input ----

    fn keep_focus_visible(&mut self) {
        if self.focus == Pane::Watches && !self.watches_visible() {
            self.focus = Pane::Editor;
        }
    }

    pub fn event(&mut self, ev: Event) {
        match ev {
            Event::Resize(w, h) => {
                self.size = Rect::new(0, 0, w, h);
                self.keep_focus_visible();
            }
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
            Event::Paste(text) => {
                if let Some(f) = &mut self.form {
                    f.paste(&text);
                } else if let Some(r) = self.program() {
                    r.paste(&text);
                } else if self.focus == Pane::Editor && self.menu.is_none() {
                    self.doc.buffer.insert(&text);
                    self.follow = true;
                }
            }
            Event::Mouse(m) if !self.too_small() => self.mouse(m),
            _ => {}
        }
    }

    fn key(&mut self, k: KeyEvent) {
        let cmd = Cmd::from_key(k);
        if cmd == Some(Cmd::Exit) {
            return self.run(Cmd::Exit);
        }
        if let Some(f) = &mut self.form {
            if cmd == Some(Cmd::Paste) {
                f.paste(&self.clipboard.paste());
                return;
            }
            let o = f.key(k);
            return self.outcome(o);
        }
        // macOS terminals send Option+arrows as Alt+b / Alt+f; there, F10 reaches the File menu.
        let mac_word = cfg!(target_os = "macos") && self.focus == Pane::Editor && self.menu.is_none();
        if mac_word && k.modifiers == KeyModifiers::ALT && matches!(k.code, KeyCode::Char('b' | 'f')) {
            let m = if k.code == KeyCode::Char('b') { Move::WordLeft } else { Move::WordRight };
            self.follow = true;
            return self.doc.buffer.go(m, false);
        }
        if let KeyCode::Char(c) = k.code {
            if k.modifiers.contains(KeyModifiers::ALT) {
                if let Some(i) = MENUS.iter().position(|m| m.title.starts_with(c.to_ascii_uppercase())) {
                    self.menu = Some((i, 0));
                    return;
                }
            }
        }
        if let Some((m, i)) = self.menu {
            return self.menu_key(k, m, i);
        }
        // A running program gets every key except the function keys (and Ctrl+Q, above).
        if !matches!(k.code, KeyCode::F(_)) {
            if let Some(r) = self.program() {
                match k.code {
                    KeyCode::PageUp if k.modifiers == KeyModifiers::SHIFT => r.scroll(5),
                    KeyCode::PageDown if k.modifiers == KeyModifiers::SHIFT => r.scroll(-5),
                    _ => r.key(k),
                }
                self.message = None;
                return;
            }
        }
        if let Some(cmd) = cmd.filter(|c| self.focus == Pane::Editor || !c.edits()) {
            return self.run(cmd);
        }
        self.message = None;
        if self.focus == Pane::Editor {
            self.edit_key(k);
        } else if k.code == KeyCode::Esc {
            self.focus = Pane::Editor;
        } else if self.focus == Pane::Watches {
            self.side_key(k);
        } else if let (Pane::Output, Some(r)) = (self.focus, &mut self.runner) {
            match k.code {
                KeyCode::Up => r.scroll(1),
                KeyCode::Down => r.scroll(-1),
                KeyCode::PageUp => r.scroll(10),
                KeyCode::PageDown => r.scroll(-10),
                KeyCode::Home => r.scroll(isize::MAX),
                KeyCode::End => r.scroll(isize::MIN),
                _ => {}
            }
        }
    }

    /// The running program, if it is what the keyboard is talking to.
    fn program(&mut self) -> Option<&mut Runner> {
        let listening = self.focus == Pane::Output && self.menu.is_none() && self.form.is_none();
        self.runner.as_mut().filter(|r| listening && r.running())
    }

    fn edit_key(&mut self, k: KeyEvent) {
        let page = self.text_rect().map_or(1, |r| r.height.max(2) as isize - 1);
        let buf = &mut self.doc.buffer;
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let jump = k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let mv = match k.code {
            KeyCode::Left if jump => Move::WordLeft,
            KeyCode::Right if jump => Move::WordRight,
            KeyCode::Home if jump => Move::Top,
            KeyCode::End if jump => Move::Bottom,
            KeyCode::Left => Move::Left,
            KeyCode::Right => Move::Right,
            KeyCode::Up => Move::Up,
            KeyCode::Down => Move::Down,
            KeyCode::Home => Move::Home,
            KeyCode::End => Move::End,
            KeyCode::PageUp => Move::Page(-page),
            KeyCode::PageDown => Move::Page(page),
            _ => {
                match k.code {
                    KeyCode::Char(c) if !jump => buf.type_char(c),
                    KeyCode::Enter => buf.newline(),
                    KeyCode::Tab => buf.tab(),
                    KeyCode::BackTab => buf.untab(),
                    KeyCode::Backspace => {
                        if jump && buf.selection().is_none() {
                            buf.go(Move::WordLeft, true);
                        }
                        buf.backspace();
                    }
                    KeyCode::Delete => buf.delete(),
                    KeyCode::Esc => buf.jump(buf.cursor),
                    _ => return,
                }
                self.follow = true;
                return;
            }
        };
        buf.go(mv, shift);
        self.follow = true;
    }

    /// Text position under a screen cell, clamped to the text area.
    fn pos_at(&self, x: u16, y: u16) -> Option<Pos> {
        let r = self.text_rect()?;
        let lines = self.doc.buffer.lines();
        let (top, left) = self.doc.scroll;
        // One row beyond the edge, so dragging past it scrolls.
        let row = (y.clamp(r.y.saturating_sub(1), r.bottom()) as isize) - r.y as isize;
        let line = top.saturating_add_signed(row).min(lines.len() - 1);
        let col = left + x.clamp(r.x, r.right()).saturating_sub(r.x) as usize;
        Some(pos(line, byte_at(&lines[line], col)))
    }

    fn text_click(&mut self, x: u16, y: u16) {
        let Some(p) = self.pos_at(x, y) else { return };
        let double = self.last_click.is_some_and(|(t, q)| q == p && t.elapsed() < Duration::from_millis(400));
        if double {
            self.doc.buffer.select_word(p);
            self.last_click = None;
        } else {
            self.doc.buffer.point(p, false);
            self.last_click = Some((Instant::now(), p));
            self.selecting = true;
        }
        self.message = None;
    }

    fn menu_key(&mut self, k: KeyEvent, m: usize, i: usize) {
        let items = MENUS[m].items;
        let step = |from: usize, by: usize| {
            let mut n = from;
            loop {
                n = (n + by) % items.len();
                if items[n].cmd.is_some() {
                    return n;
                }
            }
        };
        match k.code {
            KeyCode::Esc | KeyCode::F(10) => self.menu = None,
            KeyCode::Left => self.menu = Some(((m + MENUS.len() - 1) % MENUS.len(), 0)),
            KeyCode::Right => self.menu = Some(((m + 1) % MENUS.len(), 0)),
            KeyCode::Down => self.menu = Some((m, step(i, 1))),
            KeyCode::Up => self.menu = Some((m, step(i, items.len() - 1))),
            KeyCode::Enter => {
                if let Some(c) = items[i].cmd {
                    self.run(c)
                }
            }
            KeyCode::Char(c) => {
                let hit = items.iter().find(|it| hotkey(it.label) == Some(c.to_ascii_lowercase()));
                if let Some(cmd) = hit.and_then(|it| it.cmd) {
                    self.run(cmd);
                }
            }
            _ => {
                if let Some(cmd) = Cmd::from_key(k) {
                    self.run(cmd);
                }
            }
        }
    }

    fn mouse(&mut self, m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        let click = m.kind == MouseEventKind::Down(MouseButton::Left);
        let drag = m.kind == MouseEventKind::Drag(MouseButton::Left);
        if m.kind == MouseEventKind::Up(MouseButton::Left) {
            self.selecting = false;
        }
        let desk = self.desk();
        if let Some(f) = &mut self.form {
            match m.kind {
                MouseEventKind::ScrollUp => f.scroll(-1),
                MouseEventKind::ScrollDown => f.scroll(1),
                _ if click => {
                    let o = if f.kind == FormKind::Info { Outcome::Cancel } else { f.click(at, desk) };
                    self.outcome(o);
                }
                _ => {}
            }
            return;
        }
        if drag && self.selecting {
            if let Some(p) = self.pos_at(m.column, m.row) {
                self.doc.buffer.point(p, true);
                self.follow = true;
            }
            return;
        }
        if click || (drag && self.menu.is_some()) {
            if let Some(i) = (0..MENUS.len()).find(|&i| self.menu_title_rect(i).contains(at)) {
                let same = self.menu.is_some_and(|(open, _)| open == i);
                self.menu = if click && same { None } else { Some((i, 0)) };
                return;
            }
        }
        if let Some((open, _)) = self.menu {
            let r = self.menu_rect(open);
            let row = (m.row as usize).wrapping_sub(r.y as usize + 1);
            let hit = MENUS[open].items.get(row).filter(|_| r.contains(at)).and_then(|it| it.cmd);
            match (hit, m.kind) {
                // Acting on release supports both click-click and press-drag-release.
                (Some(cmd), MouseEventKind::Up(MouseButton::Left)) => self.run(cmd),
                (Some(_), _) if click || drag => self.menu = Some((open, row)),
                (None, _) if click && !r.contains(at) => self.menu = None,
                _ => {}
            }
            return;
        }
        let l = self.layout();
        let hit = [(Pane::Editor, l.editor), (Pane::Output, l.output), (Pane::Watches, l.watches)]
            .into_iter()
            .find_map(|(p, r)| r.filter(|r| r.contains(at)).map(|r| (p, r)));
        match m.kind {
            MouseEventKind::ScrollUp if matches!(hit, Some((Pane::Editor, _))) => self.wheel(-3),
            MouseEventKind::ScrollDown if matches!(hit, Some((Pane::Editor, _))) => self.wheel(3),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if matches!(hit, Some((Pane::Output, _))) => {
                if let Some(r) = &mut self.runner {
                    r.scroll(if m.kind == MouseEventKind::ScrollUp { 3 } else { -3 });
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if matches!(hit, Some((Pane::Watches, _))) => {
                let d = if m.kind == MouseEventKind::ScrollUp { -2 } else { 2 };
                self.side_scroll = self.side_scroll.saturating_add_signed(d);
                self.side_row = self.side_row.max(self.side_scroll);
            }
            _ if click => {
                if let Some((pane, r)) = hit {
                    self.focus = pane;
                    if Self::zoom_button(r).contains(at) {
                        self.run(Cmd::Zoom);
                    } else if pane == Pane::Editor && Self::close_button(r).contains(at) {
                        self.run(Cmd::Close);
                    } else if pane == Pane::Editor && at.y > r.y && at.y + 1 < r.bottom() {
                        let line = self.doc.scroll.0 + (at.y - r.y - 1) as usize;
                        if at.x > r.x && at.x <= r.x + self.gutter() {
                            if line < self.doc.buffer.lines().len() {
                                self.toggle_breakpoint(line);
                            }
                            return;
                        }
                        self.text_click(at.x, at.y);
                    } else if pane == Pane::Watches && at.y > r.y && at.y + 1 < r.bottom() {
                        let row = self.side_scroll + (at.y - r.y - 1) as usize;
                        if row < self.side_rows().len() {
                            self.side_row = row;
                            self.side_action();
                        }
                    } else if pane == Pane::Output && at.y > r.y && at.y + 1 < r.bottom() {
                        // Clicking a traceback line opens that place.
                        let to = self.runner.as_ref().and_then(|run| run.reference(&run.line_at(at.y - r.y - 1)));
                        if let Some((path, line)) = to {
                            self.visit(path, line);
                        }
                    }
                } else if self.message.is_some() {
                    self.message = None; // the hints are covered; first click reveals them
                } else {
                    let cmd = self.hint_rects().find(|(r, _)| r.contains(at)).map(|(_, i)| HINTS[i].2);
                    if let Some(cmd) = cmd {
                        self.run(cmd);
                    }
                }
            }
            _ => {}
        }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}

const KEYS: &[&str] = &[
    "F2  Save            F3  Open",
    "F5  Run/continue    F6  Next pane",
    "F7  Step into       F8  Step over",
    "Shift+F8  Step out  ^W  Add watch",
    "F4  To cursor       F9  Breakpoint",
    "F10 Menu            ^Q  Exit",
    "",
    "^Z ^Y  Undo, redo   ^X ^C ^V  Clipboard",
    "^F ^L  Find, next   ^R  Replace",
    "^G  Go to line      Shift+arrows  Select",
    "^F2 Stop program    ^E  Go to error",
    "",
    "On a Mac you may need fn+F-key.",
];
