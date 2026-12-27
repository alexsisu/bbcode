//! Debugging: stepping, breakpoints and the side pane.
use super::*;

/// What a row of the side pane stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side { Nothing, Watch(usize), Var(usize), Frame(usize) }

impl App {
    pub(super) fn launch_debug(&mut self, begin: Begin) {
        let Some(path) = self.files.doc().path.clone() else { return };
        if self.debugpy.is_none() && self.installing.is_some_and(|p| std::ptr::eq(p, &DEBUGPY)) {
            self.message = Some("Still downloading the debugger...".into());
            return;
        }
        let Some(debugpy) = self.debugpy.clone() else {
            let mut f = Form::new(FormKind::GetDebugpy(begin), "Debugger", &["Download", "Cancel"]);
            f.body = vec![
                "Debugging needs debugpy, which is not installed yet.".into(),
                "Download it once from PyPI? Your projects are not touched.".into(),
            ];
            self.show_form(f);
            return;
        };
        self.before_run();
        match self.session.debug(&debugpy, &path, begin, self.files.breakpoints(), self.tx.clone()) {
            Ok(()) => {
                self.files.mark_started();
                self.message = Some("Starting the debugger...".into());
                self.watches.iter_mut().for_each(|w| w.1.clear());
                (self.side_row, self.side_scroll) = (0, 0);
                self.follow_program();
                self.watches_lent |= !self.show_watches;
                self.show_watches = true; // it has the variables
                if begin != Begin::Step {
                    self.focus = Pane::Output; // it may want input on the way
                }
            }
            Err(e) => self.fail(e),
        }
    }

    /// Resume a paused program, or begin debugging if nothing is running.
    pub(super) fn step(&mut self, how: Resume, begin: Begin) {
        if self.session.resume(how) {
            self.follow_program();
        } else {
            self.begin(Then::Debug(begin));
        }
    }

    /// From now on the user is waiting for the program, until they do something else.
    pub(super) fn follow_program(&mut self) {
        self.touched = false;
        self.resumed_at = self.here();
    }

    /// The file on screen and its revision.
    fn here(&self) -> (u64, u64) {
        (self.files.doc().id, self.files.doc().buffer.revision())
    }

    pub(super) fn run_to_cursor(&mut self) {
        let line = self.files.doc().buffer.cursor.line;
        let code = self.files.doc().buffer.lines()[line].trim();
        if code.is_empty() || code.starts_with('#') {
            self.message = Some("No code on this line".into());
        } else if self.session.paused() {
            if let Some(p) = &self.files.doc().path {
                self.session.run_to(p, line);
                self.follow_program();
            }
        } else {
            self.begin(Then::Debug(Begin::To(line)));
        }
    }

    pub(super) fn toggle_breakpoint(&mut self, line: usize) {
        if !self.files.doc_mut().buffer.toggle_breakpoint(line) {
            self.message = Some("No code on this line".into());
        } else if let (Some(d), Some(p)) = (self.session.debugger_mut(), &self.files.doc().path) {
            d.set_breakpoints(p, self.files.doc().buffer.breakpoints().clone());
        }
    }

    /// When `tick` wants to be called.
    pub fn deadline(&self) -> Option<Instant> {
        self.session.deadline()
    }

    /// The time `deadline` gave has come.
    pub fn tick(&mut self) {
        if self.session.tick() {
            // It may want input. But whoever has started on something else is left alone.
            if self.focus == Pane::Editor && !self.covered() && !self.touched {
                self.focus = Pane::Output;
            }
            self.message = Some("Running...".into());
        }
    }

    /// The line execution is at, if this file is where it stopped.
    pub fn exec_line(&self) -> Option<usize> {
        let (path, at) = self.session.debugger()?.place()?;
        (self.files.doc().path.as_deref() == Some(path)).then_some(at.line)
    }

    /// The program being debugged is not the text on screen any more.
    pub fn stale(&self) -> bool {
        self.session.debugging() && self.files.doc().buffer.revision() != self.files.doc().started_from
    }

    pub(super) fn effect(&mut self, e: Effect) {
        match e {
            Effect::Spawn { seq, args } => {
                match self.session.spawn(seq, &args, self.output_size(), self.tx.clone()) {
                    Ok(()) => self.message = None,
                    Err(e) => self.fail(e),
                }
            }
            Effect::Process(_) => {} // the session's own business
            Effect::Stopped => {
                self.message = None;
                self.evaluate_watches();
                self.stopped();
            }
            Effect::Watched(expr, value) => {
                if let Some(w) = self.watches.iter_mut().find(|w| w.0 == expr) {
                    w.1 = value;
                }
            }
            Effect::Message(m) => self.message = Some(m),
            Effect::Failed(why) => {
                self.return_watches();
                self.message = Some(format!("The debugger could not start: {why}"));
            }
        }
    }

    /// Once per stop and frame: a watch is Python code, and may change something.
    fn evaluate_watches(&mut self) {
        let Some(d) = self.session.debugger_mut() else { return };
        for (expr, _) in &self.watches {
            d.watch(expr);
        }
    }

    /// Go to where the program has stopped, unless that would take the next key somewhere else.
    fn stopped(&mut self) {
        let Some((path, at)) = self.session.debugger().and_then(|d| d.place()) else { return self.show_place() };
        let place = format!("Stopped in {}, line {}", file_name(path), at.line + 1);
        if self.covered() {
            self.message = Some(place);
            self.later = true;
        } else if self.focus == Pane::Editor && self.resumed_at != self.here() {
            self.message = Some(format!("{place}. Ctrl+E goes there")); // the user is at work here
        } else {
            self.show_place();
        }
    }

    /// Bring the selected stack frame into the editor.
    pub(super) fn show_place(&mut self) {
        let Some(d) = self.session.debugger() else { return };
        let Some((path, at)) = d.place().map(|(p, at)| (p.to_path_buf(), at)) else {
            self.message = Some("Stopped where there is no source to show".into());
            return;
        };
        // Half a line typed for the program must not end up in the source.
        let typing = self.program_listens() && self.session.typing();
        let (before, led) = (self.files.doc().id, self.led_to);
        if !self.open_path(&path) {
            return;
        }
        let now = self.here();
        self.led_to = if now.0 == before { led } else { Some(now) };
        self.files.doc_mut().buffer.goto_line(at.line + 1);
        self.follow = true;
        if typing {
            self.focus = Pane::Output;
            self.message = Some(format!("Stopped at line {}. You are still typing for the program; F6 leaves it", at.line + 1));
        }
    }

    pub(super) fn end_debugging(&mut self) {
        self.later = false;
        let Some(d) = self.session.end_debugging() else { return };
        self.return_watches();
        // If stepping has led to this file, come back. If the user went here or typed here, stay.
        // A dialog is about this file, so it counts as typing.
        let led = self.led_to.take() == Some(self.here()) && !self.covered();
        if led && self.files.doc().path.as_ref() != Some(&d.script) {
            let focus = self.focus;
            self.open_path(&d.script);
            self.focus = focus;
        }
    }

    fn return_watches(&mut self) {
        if std::mem::take(&mut self.watches_lent) {
            self.show_watches = false;
            self.keep_focus_visible();
        }
    }

    /// Once dialogs are closed, do what had to wait for that.
    pub(super) fn catch_up(&mut self) {
        if !self.covered() && std::mem::take(&mut self.later) && self.session.paused() {
            self.stopped();
        }
    }

    /// Rows of the side pane: what each is, whether it is a heading, and its text.
    pub fn side_rows(&self) -> Vec<(Side, bool, String)> {
        let mut rows = vec![];
        let head = |s: &str| (Side::Nothing, true, s.to_string());
        if self.session.debugging() {
            rows.push(head("Watches"));
        }
        if self.watches.is_empty() {
            rows.push((Side::Nothing, false, " Ctrl+U adds one".into()));
        }
        for (i, (e, v)) in self.watches.iter().enumerate() {
            rows.push((Side::Watch(i), false, if v.is_empty() { format!(" {e}") } else { format!(" {e} = {v}") }));
        }
        let Some(d) = self.session.debugger().filter(|d| !d.frames.is_empty()) else { return rows };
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
        match (*what, self.session.debugger_mut()) {
            // Only while paused: until the next stop is known, this is about the last one.
            (Side::Frame(i), Some(d)) if d.stopped => {
                if i != d.frame {
                    d.select_frame(i);
                    self.evaluate_watches();
                }
                self.show_place();
                self.focus = Pane::Watches;
            }
            (Side::Var(i), Some(d)) if d.stopped && d.vars[i].expandable() => d.toggle_var(i),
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
