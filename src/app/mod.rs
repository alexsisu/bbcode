//! The IDE's state and commands. `ui` draws it; the submodules hold its behaviour by topic.
mod assist;
mod debug;
mod dialogs;
mod files;
mod input;
mod layout;
mod overlay;
mod search;
mod session;
#[cfg(test)]
mod tests;
use crate::{
    clipboard::Clipboard,
    command::{hotkey, Cmd, MENUS},
    editor::{
        buffer::{byte_at, col_of, pos, Move, Pos},
        document::{Disk, Document},
        highlight::{Highlighter, Kind},
    },
    packages::{Package, DEBUGPY, JEDI},
    picker::{Picked, Picker},
    project::{Search, Tree},
    form::{resolve, Files, Input, Outcome},
    run::{
        debugger::{Begin, Effect, Resume},
        runner::{find_python, pythons_on_path},
        session::{Ended, Session},
    },
    services::{process::Process, words::Words, Answer, Item, Reply, Request, Service, Snapshot},
    settings::Settings,
    theme::{Theme, ThemeName},
    workspace::Workspace,
    msg::Msg,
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

pub use overlay::Overlay;
use assist::{Completion, Lookup};
use dialogs::Asked;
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
    /// The pane was opened for debugging, and closes with it.
    watches_lent: bool,
    pub overlay: Option<Overlay>,
    pub message: Option<String>,
    pub files: Workspace,
    pub tree: Tree,
    pub show_navigator: bool,
    /// The file search feeding the picker, and its number.
    search_files: Option<Search>,
    searches: u64,
    pub highlight: Highlighter,
    pub session: Session,
    /// Folder holding the debugpy package.
    pub debugpy: Option<PathBuf>,
    /// The package being downloaded.
    installing: Option<&'static Package>,
    /// What to debug after that, and how.
    after_install: Option<(Asked, Begin)>,
    services: Vec<Box<dyn Service>>,
    requests: u64,
    lookup: Option<Lookup>,
    pub completion: Option<Completion>,
    /// Show where the program stopped once nothing is open over the panes.
    later: bool,
    /// The file on screen and its revision when the program was last resumed.
    resumed_at: (u64, u64),
    /// The file on screen and its revision, if the debugger and not the user went there.
    led_to: Option<(u64, u64)>,
    /// The user has done something since the program was resumed.
    touched: bool,
    /// Expression and last value.
    pub watches: Vec<(String, String)>,
    pub side_row: usize,
    pub side_scroll: usize,
    /// Line to show in red, while the text is still at this revision.
    error_mark: Option<(usize, u64)>,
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
            size, theme: Theme::new(settings.theme, truecolor), settings, focus: Pane::Editor, zoomed: false, show_watches: false, watches_lent: false, overlay: None,
            message: None, files: Workspace::new(doc),
            tree: Tree::new(root), show_navigator: false, search_files: None, searches: 0, highlight: Highlighter::new()?, clipboard,
            session: Session::default(), debugpy: DEBUGPY.installed(), installing: None, services: vec![], requests: 0, lookup: None,
            completion: None, after_install: None,
            later: false, resumed_at: (0, 0), led_to: None, touched: false, watches: vec![], side_row: 0, side_scroll: 0,
            error_mark: None, tx,
            search: Default::default(), follow: true, last_click: None, selecting: false, quit: false,
        })
    }

    /// Bring scrolling and colours up to date; call before drawing.
    pub fn prepare(&mut self) {
        if self.too_small() {
            return;
        }
        if let (Some(r), Some(run)) = (self.output_rect(), self.session.runner_mut()) {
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
        let doc = self.files.doc_mut();
        let buf = &doc.buffer;
        let (top, left) = &mut doc.scroll;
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
        self.highlight.update(&mut doc.colors, buf, *top..(*top + h).min(last));
    }

    pub fn run(&mut self, cmd: Cmd) {
        self.overlay = None;
        self.message = None;
        self.completion = None;
        if cmd.edits() || matches!(cmd, Cmd::Find | Cmd::FindNext | Cmd::Replace | Cmd::GotoLine) {
            self.focus = Pane::Editor;
            self.follow = true;
        }
        let buf = &mut self.files.doc_mut().buffer;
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
                self.show_form(f);
            }
            Cmd::FindFile => self.pick_file(),
            Cmd::Navigator => {
                self.show_navigator = !self.show_navigator;
                if self.show_navigator && self.navigator_width() == 0 {
                    self.show_navigator = false;
                    self.message = Some("The files need a wider window".into());
                }
                if !self.show_navigator {
                    self.keep_focus_visible();
                } else {
                    self.focus = Pane::Navigator;
                    self.tree.refresh();
                    if let Some(p) = &self.files.doc().path {
                        self.tree.reveal(p);
                    }
                }
            }
            Cmd::PickTheme => self.pick_theme(),
            Cmd::Open => self.open_form(),
            Cmd::Save => self.save(None),
            Cmd::SaveAs => self.save_as_form(None),
            Cmd::Reload => self.ask_reload(),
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
                self.show_form(f);
            }
            Cmd::Run => self.start_run(),
            Cmd::Debug => self.start_debug(),
            Cmd::Stop => {
                let say = if self.session.stop() {
                    "Stopping..."
                } else if self.session.debugging() {
                    self.end_debugging();
                    "Stopped"
                } else if self.after_install.take().is_some() {
                    "The program will not start after the download"
                } else {
                    "Nothing is running"
                };
                self.message = Some(say.into());
            }
            Cmd::StepInto => self.step(Resume::Into, Begin::Step),
            Cmd::StepOver => self.step(Resume::Over, Begin::Step),
            Cmd::StepOut => {
                if self.session.paused() {
                    self.step(Resume::Out, Begin::Step);
                } else {
                    self.message = Some("Step out works while the program is paused".into());
                }
            }
            Cmd::RunToCursor => self.run_to_cursor(),
            Cmd::Pause => match self.session.debugger_mut().filter(|d| !d.stopped) {
                Some(d) => {
                    d.pause();
                    self.follow_program();
                }
                None => self.message = Some("Nothing is running under the debugger (start it with F7 or F8)".into()),
            },
            Cmd::ToggleBreakpoint => {
                self.focus = Pane::Editor;
                self.toggle_breakpoint(self.files.doc().buffer.cursor.line);
            }
            Cmd::ClearBreakpoints => {
                let had = self.files.breakpoints();
                self.files.clear_breakpoints();
                if let Some(d) = self.session.debugger_mut() {
                    had.keys().for_each(|p| d.set_breakpoints(p, Default::default()));
                }
            }
            Cmd::AddWatch => {
                let word = buf.selected_text().filter(|s| !s.contains('\n')).or_else(|| buf.word_at_cursor());
                let mut f = Form::new(FormKind::Watch, "Add watch", &["Add", "Cancel"]);
                f.fields.push(("Expression", Input::new(word.unwrap_or_default())));
                self.show_form(f);
            }
            Cmd::GotoError if self.session.paused() => self.show_place(),
            Cmd::GotoError => match self.session.error().cloned() {
                Some(e) => self.visit(e.path, e.line),
                None => self.message = Some("The last run had no error".into()),
            },
            Cmd::Menu => self.show_menu(0, 0),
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
                self.watches_lent = false; // the user has decided
                if self.show_watches && !self.watches_visible() {
                    self.message = Some("Watches need a wider window".into());
                }
                self.keep_focus_visible();
            }
        }
    }

    pub fn message(&mut self, m: Msg) {
        match m {
            Msg::Output(id, bytes) => self.session.output(id, &bytes),
            Msg::Exited(id, status) => self.exited(id, status),
            Msg::Dap(id, v) => {
                for e in self.session.debugger_says(id, v) {
                    self.effect(e);
                }
            }
            Msg::DapClosed(id) => {
                // Normally the program's own exit is reported first or right after.
                if self.session.is_debugger(id) {
                    let stuck = self.session.debugger().is_some_and(|d| d.stuck);
                    self.end_debugging();
                    if stuck {
                        self.session.stop();
                        self.message = Some("The debugger stopped responding".into());
                        return;
                    }
                    if self.session.runner().is_none() {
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
                        match after.filter(|(asked, _)| *asked == self.asked() && !self.covered() && !self.session.busy()) {
                            Some((_, b)) => self.begin(Then::Debug(b)),
                            None => self.message = Some("The debugger is ready".into()),
                        }
                    }
                }
            }
            Msg::Answer { id, rank, answer } => self.answer(id, rank, answer),
            Msg::Files(id, files, done) => {
                if let Some(p) = self.picker_mut().filter(|p| p.kind == Pick::File(id)) {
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
    "F5  Run/continue    Shift+F5  Debug",
    "F7  Step into       F8  Step over",
    "Shift+F8  Step out  ^U  Add watch",
    "F4  To cursor       F9  Breakpoint",
    "F6  Next pane       F10 Menu",
    "^S  Save            ^N  New",
    "^Q  Exit            Alt+F3  Close",
    "^Z ^Y  Undo, redo   ^X ^C ^V  Clipboard",
    "^F ^L  Find, next   ^K  Replace",
    "^P  Find file       ^B  Open files",
    "^R  Reload the file from disk",
    "^T  Files pane      ^W  Watches pane",
    "^D  Definition      ^Space  Suggest",
    "Enter or Tab accepts a suggestion, Esc does not",
    "^G  Go to line      Shift+arrows  Select",
    "^F2 Stop program    ^E  Go to error or stop",
    "",
    "On a Mac you may need fn+F-key.",
];
