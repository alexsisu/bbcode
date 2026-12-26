//! The IDE's state and commands. `ui` draws it; the submodules hold its behaviour by topic.
mod assist;
mod debug;
mod dialogs;
mod files;
mod input;
mod layout;
mod search;
mod session;
#[cfg(test)]
mod tests;
use crate::{
    clipboard::Clipboard,
    command::{hotkey, Cmd, HINTS, MENUS},
    editor::{
        buffer::{byte_at, col_of, pos, Move, Pos},
        document::Document,
        highlight::{Highlighter, Kind},
    },
    packages::{Package, DEBUGPY, JEDI},
    picker::{Picked, Picker},
    project::{Search, Tree},
    form::{resolve, Files, Input, Outcome},
    run::{
        debugger::{Begin, Breakpoints, Debugger, Effect, Resume},
        runner::{find_python, pythons_on_path, ErrorAt, Runner},
    },
    services::{process::Process, words::Words, Answer, Item, Reply, Request, Service, Snapshot},
    settings::Settings,
    ui::theme::{Theme, ThemeName},
    Msg,
};
use anyhow::Result;
use portable_pty::ExitStatus;
use ratatui::{
    crossterm::event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    layout::{Margin, Position, Rect},
};
use std::{
    path::{Path, PathBuf},
    sync::{mpsc::SyncSender, Arc},
    time::{Duration, Instant},
};

use assist::{Completion, Lookup};
use debug::Later;
pub use dialogs::{Form, FormKind, Pick, Then};
pub use layout::MIN_SIZE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane { Navigator, Editor, Output, Watches }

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
    /// The file in the editor.
    pub doc: Document,
    /// Other open files, most recently used first.
    others: Vec<Document>,
    pub picker: Option<Picker<Pick>>,
    pub tree: Tree,
    pub show_navigator: bool,
    /// The file search feeding the picker, and its number.
    search_files: Option<Search>,
    searches: u64,
    pub highlight: Highlighter,
    pub runner: Option<Runner>,
    pub debugger: Option<Debugger>,
    /// Folder holding the debugpy package.
    pub debugpy: Option<PathBuf>,
    /// The package being downloaded.
    installing: Option<&'static Package>,
    /// The file to debug after that, and how.
    after_install: Option<(u64, Begin)>,
    services: Vec<Box<dyn Service>>,
    requests: u64,
    lookup: Option<Lookup>,
    pub completion: Option<Completion>,
    /// When to decide that a resumed program is not about to stop again.
    settle: Option<Instant>,
    later: Option<Later>,
    /// Breakpoints of files that have been closed.
    closed_breakpoints: Breakpoints,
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

impl App {
    pub fn new(size: Rect, root: PathBuf, file: Option<&Path>, clipboard: Clipboard, settings: Settings, truecolor: bool, tx: SyncSender<Msg>) -> Result<Self> {
        let doc = match file {
            Some(p) => Document::open(p)?,
            None => Document::untitled(),
        };
        Ok(App {
            size, theme: Theme::new(settings.theme, truecolor), settings, focus: Pane::Editor, zoomed: false, show_watches: true, menu: None, form: None,
            message: None, doc, others: vec![], picker: None,
            tree: Tree::new(root), show_navigator: false, search_files: None, searches: 0, highlight: Highlighter::new()?, clipboard,
            debugger: None, debugpy: DEBUGPY.installed(), installing: None, services: vec![], requests: 0, lookup: None,
            completion: None, after_install: None,
            settle: None, later: None, closed_breakpoints: Breakpoints::new(), watches: vec![], side_row: 0, side_scroll: 0,
            runner: None, error: None, error_mark: None, runs: 0, tx,
            search: Default::default(), follow: true, last_click: None, selecting: false, quit: false,
        })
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
        if let Some(r) = self.layout().navigator {
            let h = r.height.saturating_sub(2).max(1) as usize;
            let t = &mut self.tree;
            t.scroll = t.scroll.clamp((t.selected + 1).saturating_sub(h), t.selected);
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
        self.highlight.update(&mut self.doc.colors, buf, *top..(*top + h).min(last));
    }

    pub fn run(&mut self, cmd: Cmd) {
        self.menu = None;
        self.message = None;
        self.completion = None;
        if cmd.edits() || matches!(cmd, Cmd::Find | Cmd::FindNext | Cmd::Replace | Cmd::GotoLine) {
            self.focus = Pane::Editor;
            self.follow = true;
        }
        let buf = &mut self.doc.buffer;
        match cmd {
            Cmd::Exit => self.guard(Then::Exit(vec![])),
            Cmd::New => self.proceed(Then::New),
            Cmd::Close => self.guard(Then::Close),
            Cmd::OpenFiles => self.pick_open_file(),
            Cmd::Complete => self.complete(true),
            Cmd::Definition => self.definition(),
            Cmd::SmartPython if JEDI.installed().is_some() => {
                self.message = Some("Smart Python completion is installed".into());
            }
            Cmd::SmartPython => {
                let mut f = Form::new(FormKind::Get(&JEDI), "Smart Python", &["Download", "Cancel"]);
                f.body = vec![
                    "Completes members of modules and objects, and finds".into(),
                    "definitions, using jedi. Download it once from PyPI?".into(),
                    "Your projects are not touched.".into(),
                ];
                self.form = Some(f);
            }
            Cmd::FindFile => self.pick_file(),
            Cmd::Navigator => {
                if self.show_navigator && self.focus == Pane::Navigator {
                    self.show_navigator = false;
                    self.focus = Pane::Editor;
                } else {
                    self.show_navigator = true;
                    self.focus = Pane::Navigator;
                    self.tree.refresh();
                    if let Some(p) = &self.doc.path {
                        self.tree.reveal(p);
                    }
                }
            }
            Cmd::PickTheme => self.pick_theme(),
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
                let had = self.breakpoints();
                self.closed_breakpoints.clear();
                self.doc.buffer.set_breakpoints(Default::default());
                self.others.iter_mut().for_each(|d| d.buffer.set_breakpoints(Default::default()));
                if let Some(d) = &mut self.debugger {
                    had.keys().for_each(|p| d.set_breakpoints(p, Default::default()));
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
            Cmd::Keys => self.info("Keys", KEYS),
            Cmd::About => self.info("About", &[
                concat!("BBCode ", env!("CARGO_PKG_VERSION")),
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
                    Pane::Output | Pane::Watches if self.navigator_width() > 0 => Pane::Navigator,
                    _ => Pane::Editor,
                }
            }
            Cmd::ToggleWatches => {
                self.show_watches = !self.show_watches;
                if self.show_watches && !self.watches_visible() {
                    self.message = Some("Watches need a wider window".into());
                }
                self.keep_focus_visible();
            }
        }
    }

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
            Msg::Installed(what, r) => {
                self.installing = None;
                let after = self.after_install.take();
                match r {
                    Err(e) => self.message = Some(format!("Download failed: {e}")),
                    Ok(_) if JEDI.is(what) => {
                        self.start_services();
                        self.message = Some("Smart Python completion is ready".into());
                    }
                    Ok(dir) => {
                        self.debugpy = Some(dir);
                        // Carry on only if the user is still where they asked for it.
                        match after.filter(|(id, _)| *id == self.doc.id && !self.overlay() && !self.busy()) {
                            Some((_, b)) => self.begin(Then::Debug(b)),
                            None => self.message = Some("The debugger is ready".into()),
                        }
                    }
                }
            }
            Msg::Answer { id, rank, answer } => self.answer(id, rank, answer),
            Msg::Files(id, files, done) => {
                if let Some(p) = self.picker.as_mut().filter(|p| p.kind == Pick::File(id)) {
                    p.loading = !done;
                    p.add(files);
                }
            }
            Msg::Input(ev) => self.event(ev),
            Msg::InputClosed | Msg::Terminate => {}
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
    "^F ^L  Find, next   ^K  Replace",
    "^R  Find file       ^B  Open files",
    "^T  Navigator       ^D  Go to definition",
    "Tab accepts a suggestion, ^Space asks for some",
    "^G  Go to line      Shift+arrows  Select",
    "^F2 Stop program    ^E  Go to error",
    "",
    "On a Mac you may need fn+F-key.",
];
