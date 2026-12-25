//! Opening, saving and switching files without losing work.
use super::*;

impl App {
    pub(super) fn fail(&mut self, e: anyhow::Error) {
        self.message = Some(format!("Error: {e:#}"));
    }

    /// Do `then`, asking first if it would lose unsaved work.
    pub(super) fn guard(&mut self, then: Then) {
        if !self.doc.buffer.modified() {
            return self.proceed(then);
        }
        let mut f = Form::new(FormKind::Unsaved(then), "Unsaved changes", &["Save", "Discard", "Cancel"]);
        f.body = vec![format!("{} has been modified.", self.doc.name())];
        self.form = Some(f);
    }

    pub(super) fn proceed(&mut self, then: Then) {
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
    pub(super) fn show_document(&mut self, mut doc: Document) {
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
    pub(super) fn folder(&self) -> PathBuf {
        let of_file = self.doc.path.as_deref().and_then(Path::parent).filter(|p| p.is_dir());
        of_file.map(Path::to_path_buf).or_else(|| std::env::current_dir().ok()).unwrap_or("/".into())
    }

    pub(super) fn save(&mut self, then: Option<Then>) {
        if self.doc.path.is_none() {
            self.save_as_form(then);
        } else if self.doc.changed_on_disk() {
            let what = format!("{} was changed by another program.", self.doc.name());
            self.overwrite_form(what, None, then);
        } else {
            self.write(None, then);
        }
    }

    pub(super) fn write(&mut self, path: Option<&Path>, then: Option<Then>) {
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
}
