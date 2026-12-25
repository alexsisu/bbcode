//! Running a program and reporting how it ended.
use super::*;

impl App {
    pub(super) fn busy(&self) -> bool {
        self.debugger.is_some() || self.runner.as_ref().is_some_and(Runner::running)
    }

    pub(super) fn start_run(&mut self) {
        if self.paused() {
            return self.step(Resume::Continue, Begin::Run);
        }
        // Like Turbo Pascal, a plain run stops at breakpoints if there are any.
        let any = !self.doc.buffer.breakpoints().is_empty() || self.other_breakpoints.values().any(|b| !b.is_empty());
        self.begin(if any { Then::Debug(Begin::Run) } else { Then::Run });
    }

    /// Run or debug the file on screen, saving it first.
    pub(super) fn begin(&mut self, then: Then) {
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

    pub(super) fn reset_run(&mut self) {
        self.runs += 1;
        self.error = None;
        self.error_mark = None;
        self.message = None;
        self.runner = None; // the old terminal closes before the new one opens
        self.debugger = None;
    }

    pub(super) fn output_size(&self) -> (u16, u16) {
        self.output_rect().map_or((24, 80), |r| (r.height.max(1), r.width.max(1)))
    }

    pub(super) fn launch(&mut self) {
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

    pub(super) fn output(&mut self, id: u64, bytes: &[u8]) {
        if let Some(r) = self.runner.as_mut().filter(|r| r.id() == id) {
            r.output(bytes);
        }
    }

    pub(super) fn exited(&mut self, id: u64, status: ExitStatus) {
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

    pub(super) fn mark_error(&mut self, line: usize) {
        self.doc.buffer.goto_line(line);
        self.error_mark = Some((self.doc.buffer.cursor.line, self.doc.buffer.revision()));
        self.follow = true;
    }

    /// Line to draw in red, if the text has not changed since it was marked.
    pub fn error_line(&self) -> Option<usize> {
        self.error_mark.filter(|(_, rev)| *rev == self.doc.buffer.revision()).map(|(l, _)| l)
    }

    /// Show a line of a file, opening it if needed.
    pub(super) fn visit(&mut self, path: PathBuf, line: usize) {
        if self.doc.path.as_ref() == Some(&path) {
            self.focus = Pane::Editor;
            self.mark_error(line);
        } else {
            self.guard(Then::OpenAt(path, line));
        }
    }
}
