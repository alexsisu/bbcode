//! Running a program and reporting how it ended.
use super::*;

impl App {
    pub(super) fn start_run(&mut self) {
        if self.session.paused() {
            return self.step(Resume::Continue, Begin::Run);
        }
        self.begin(Then::Run);
    }

    fn any_breakpoints(&self) -> bool {
        self.files.breakpoints().values().any(|b| !b.is_empty())
    }

    /// Stop at the breakpoints or, without any, on the first line.
    pub(super) fn start_debug(&mut self) {
        let begin = if self.any_breakpoints() { Begin::Run } else { Begin::Step };
        self.step(Resume::Continue, begin);
    }

    /// Run or debug the file on screen. The only way to start a program: whatever was saved or
    /// answered on the way, everything is checked again here.
    pub(super) fn begin(&mut self, then: Then) {
        if self.session.busy() {
            self.message = Some("Already running; Ctrl+F2 stops it".into());
            return;
        }
        // Python reads the file, so the file has to be what is on screen.
        let on_disk = self.files.doc().path.as_deref().is_some_and(Path::is_file);
        if self.files.doc().buffer.modified() || !on_disk {
            return self.save(Some(then));
        }
        if let Err(e) = self.files.save_others() {
            return self.fail(e);
        }
        // After the others: one of them may be this very file under another name.
        if !self.reload_if_changed() {
            return; // running it would run something else than what is on screen
        }
        self.proceed(then);
    }

    /// Forget what the last run left in the view.
    pub(super) fn before_run(&mut self) {
        self.error_mark = None;
        self.message = None;
        self.later = false;
        self.lookup = None; // the user has moved on
        self.led_to = None;
    }

    pub(super) fn output_size(&self) -> (u16, u16) {
        self.output_rect().map_or((24, 80), |r| (r.height.max(1), r.width.max(1)))
    }

    pub(super) fn launch(&mut self) {
        let Some(path) = self.files.doc().path.clone() else { return };
        self.before_run();
        if self.zoomed {
            self.focus = Pane::Output;
        }
        match self.session.run(&path, self.output_size(), self.tx.clone()) {
            Ok(()) => {
                self.focus = Pane::Output; // so input() just works
                if self.any_breakpoints() {
                    self.message = Some("Running without breakpoints; Shift+F5 stops at them".into());
                }
            }
            Err(e) => self.fail(e),
        }
    }

    pub(super) fn exited(&mut self, id: u64, status: ExitStatus) {
        let Some(Ended { script, signal, code }) = self.session.exited(id, status) else { return };
        self.end_debugging();
        self.refresh_tree(); // the program may have written files
        let name = file_name(&script);
        // Keys typed for the program must not land in the source, so the focus stays put.
        let back = if self.focus == Pane::Output { ". Esc returns to the editor" } else { "" };
        self.message = Some(match (self.session.error().cloned(), signal) {
            (Some(e), _) if self.files.doc().path.as_ref() == Some(&e.path) => {
                if self.focus == Pane::Output && !self.files.doc().buffer.modified() {
                    self.mark_error(e.line);
                    format!("Line {}: {}{back}", e.line, e.text)
                } else {
                    format!("Line {}: {}. Ctrl+E goes there", e.line, e.text)
                }
            }
            (Some(e), _) => format!("{} line {}: {}. Ctrl+E goes there", file_name(&e.path), e.line, e.text),
            (None, Some(s)) => format!("{name} was stopped: {s}{back}"),
            (None, None) => format!("{name} finished, exit code {code}{back}"),
        });
    }

    pub(super) fn mark_error(&mut self, line: usize) {
        self.files.doc_mut().buffer.goto_line(line);
        self.error_mark = Some((self.files.doc().buffer.cursor.line, self.files.doc().buffer.revision()));
        self.follow = true;
    }

    /// Line to draw in red, if the text has not changed since it was marked.
    pub fn error_line(&self) -> Option<usize> {
        self.error_mark.filter(|(_, rev)| *rev == self.files.doc().buffer.revision()).map(|(l, _)| l)
    }

    /// Show a line of a file, opening it if needed.
    pub(super) fn visit(&mut self, path: PathBuf, line: usize) {
        if self.open_path(&path) {
            self.mark_error(line);
        }
    }
}
