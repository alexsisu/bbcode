//! Debugging: stepping, breakpoints and the side pane.
use super::*;

/// What a row of the side pane stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side { Nothing, Watch(usize), Var(usize), Frame(usize) }

/// A change of file that waits until nothing is open over the panes.
pub struct Later {
    /// The file on screen at the time. If the user goes elsewhere, that choice stands.
    doc: u64,
    /// Go back to this file, or, if `None`, to where the program is paused.
    to: Option<PathBuf>,
}

impl App {
    pub fn paused(&self) -> bool {
        self.debugger.as_ref().is_some_and(|d| d.stopped)
    }

    pub(super) fn folder_python(&self) -> Option<PathBuf> {
        find_python(&self.folder()).ok().map(|p| p.exe)
    }

    pub(super) fn launch_debug(&mut self, begin: Begin) {
        let Some(path) = self.doc.path.clone() else { return };
        if self.debugpy.is_none() && self.installing.is_some_and(|p| std::ptr::eq(p, &DEBUGPY)) {
            self.message = Some("Still downloading the debugger...".into());
            return;
        }
        let Some(debugpy) = self.debugpy.clone() else {
            let mut f = Form::new(FormKind::GetDebugpy(self.doc.id, begin), "Debugger", &["Download", "Cancel"]);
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
                for d in self.others.iter_mut().chain([&mut self.doc]) {
                    d.started_from = d.buffer.revision();
                }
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

    pub(super) fn breakpoints(&self) -> Breakpoints {
        let mut all = self.closed_breakpoints.clone();
        for d in self.documents() {
            if let Some(p) = &d.path {
                all.insert(p.clone(), d.buffer.breakpoints().clone());
            }
        }
        all
    }

    /// Resume a paused program, or begin debugging if nothing is running.
    pub(super) fn step(&mut self, how: Resume, begin: Begin) {
        match self.debugger.as_mut().filter(|d| d.stopped) {
            Some(d) => {
                d.resume(how);
                self.settle = Some(Instant::now() + Duration::from_millis(300));
            }
            None => self.begin(Then::Debug(begin)),
        }
    }

    pub(super) fn run_to_cursor(&mut self) {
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

    pub(super) fn toggle_breakpoint(&mut self, line: usize) {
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
            if self.focus == Pane::Editor && !self.overlay() {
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
        self.debugger.is_some() && self.doc.buffer.revision() != self.doc.started_from
    }

    pub(super) fn effect(&mut self, e: Effect) {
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
    pub(super) fn show_frame(&mut self) {
        let Some(d) = &mut self.debugger else { return };
        for (expr, _) in &self.watches {
            d.watch(expr);
        }
        let Some((path, at)) = d.place().map(|(p, at)| (p.to_path_buf(), at)) else {
            self.message = Some("Stopped where there is no source to show".into());
            return;
        };
        if self.overlay() {
            self.message = Some(format!("Stopped in {}, line {}", file_name(&path), at.line + 1));
            self.later = Some(Later { doc: self.doc.id, to: None });
            return;
        }
        if !self.open_path(&path) {
            return;
        }
        self.doc.buffer.goto_line(at.line + 1);
        self.focus = Pane::Editor;
        self.follow = true;
    }

    pub(super) fn end_debugging(&mut self) {
        self.settle = None;
        self.later = None;
        let Some(d) = self.debugger.take() else { return };
        // Stepping may have led to another file; come back to the one being worked on.
        if self.doc.path.as_ref() != Some(&d.script) {
            if self.overlay() {
                self.later = Some(Later { doc: self.doc.id, to: Some(d.script.clone()) });
            } else {
                self.return_to(&d.script);
            }
        }
    }

    fn return_to(&mut self, script: &Path) {
        let focus = self.focus;
        self.open_path(script);
        self.focus = focus;
    }

    /// Once dialogs are closed, do what had to wait for that.
    pub(super) fn catch_up(&mut self) {
        if self.overlay() {
            return;
        }
        match self.later.take().filter(|l| l.doc == self.doc.id) {
            Some(Later { to: Some(script), .. }) => self.return_to(&script),
            Some(Later { to: None, .. }) if self.paused() => self.show_frame(),
            _ => {}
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
    pub(super) fn side_action(&mut self) {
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

    pub(super) fn side_key(&mut self, k: KeyEvent) {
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
}
