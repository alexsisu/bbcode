//! IDE state and input handling. Drawing lives in `ui`; both share `Layout` for geometry.
use crate::{
    buffer::{byte_at, col_of, pos, Move, Pos},
    clipboard::Clipboard,
    command::{hotkey, Cmd, HINTS, MENUS},
    document::Document,
    form::{resolve, Files, Form, FormKind, Input, Outcome, Then},
    highlight::Highlighter,
    runner::{ErrorAt, Runner},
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

pub struct Layout {
    pub editor: Option<Rect>,
    pub output: Option<Rect>,
    pub watches: Option<Rect>,
}

pub const MIN_SIZE: (u16, u16) = (40, 12);

impl App {
    pub fn new(size: Rect, file: Option<&Path>, clipboard: Clipboard, tx: SyncSender<Msg>) -> Result<Self> {
        let doc = match file {
            Some(p) => Document::open(p)?,
            None => Document::untitled(),
        };
        Ok(App {
            size, focus: Pane::Editor, zoomed: false, show_watches: true, menu: None, form: None,
            message: None, doc, highlight: Highlighter::new()?, clipboard,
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
        let side = if self.watches_visible() { (s.width / 4).clamp(18, 40) } else { 0 };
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
        if let Some(when) = cmd.pending() {
            self.message = Some(format!("Not built yet: comes with {when}"));
            return;
        }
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
            Cmd::Stop => match self.runner.as_ref().filter(|r| r.running()) {
                Some(r) => {
                    r.stop();
                    self.message = Some("Stopping...".into());
                }
                None => self.message = Some("Nothing is running".into()),
            },
            Cmd::GotoError => match self.error.clone() {
                Some(e) => self.visit(e.path, e.line),
                None => self.message = Some("The last run had no error".into()),
            },
            Cmd::Menu => self.menu = Some((0, 0)),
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
            _ => {}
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
        self.error_mark = None;
        self.doc = doc;
        self.highlight.reset();
        self.focus = Pane::Editor;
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

    fn start_run(&mut self) {
        if self.runner.as_ref().is_some_and(Runner::running) {
            self.message = Some("Already running; Ctrl+F2 stops it".into());
            return;
        }
        // Python reads the file, so the file has to be what is on screen.
        let on_disk = self.doc.path.as_deref().is_some_and(Path::is_file);
        if self.doc.buffer.modified() || !on_disk {
            return self.save(Some(Then::Run));
        }
        if self.doc.changed_on_disk() {
            let (path, line) = (self.doc.path.clone(), self.doc.buffer.cursor.line + 1);
            match path.map(|p| Document::open(&p)) {
                Some(Ok(mut d)) => {
                    d.buffer.goto_line(line);
                    self.doc = d;
                    self.highlight.reset();
                }
                Some(Err(e)) => return self.fail(e),
                None => return,
            }
        }
        self.launch();
    }

    fn launch(&mut self) {
        let Some(path) = self.doc.path.clone() else { return };
        self.runs += 1;
        self.error = None;
        self.error_mark = None;
        self.message = None;
        self.runner = None; // the old terminal closes before the new one opens
        if self.zoomed {
            self.focus = Pane::Output;
        }
        let size = self.output_rect().map_or((24, 80), |r| (r.height.max(1), r.width.max(1)));
        match Runner::start(&path, size, self.runs, self.tx.clone()) {
            Ok(r) => {
                self.runner = Some(r);
                self.focus = Pane::Output; // so input() just works
            }
            Err(e) => self.fail(e),
        }
    }

    pub fn output(&mut self, id: u64, bytes: &[u8]) {
        if let Some(r) = self.runner.as_mut().filter(|r| r.id() == id) {
            r.output(bytes);
        }
    }

    pub fn exited(&mut self, id: u64, status: ExitStatus) {
        let Some(r) = self.runner.as_mut().filter(|r| r.id() == id) else { return };
        let name = file_name(&r.script);
        let ok = status.success();
        let signal = status.signal().map(String::from);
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
            (None, Some(s)) => format!("{name} was stopped ({s}){back}"),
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
            _ if click => {
                if let Some((pane, r)) = hit {
                    self.focus = pane;
                    if Self::zoom_button(r).contains(at) {
                        self.run(Cmd::Zoom);
                    } else if pane == Pane::Editor && Self::close_button(r).contains(at) {
                        self.run(Cmd::Close);
                    } else if pane == Pane::Editor && at.y > r.y && at.y + 1 < r.bottom() {
                        self.text_click(at.x, at.y);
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
