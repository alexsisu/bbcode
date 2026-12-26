//! Opening, saving and switching files without losing work.
use super::*;

impl App {
    pub(super) fn fail(&mut self, e: anyhow::Error) {
        self.message = Some(format!("Error: {e:#}"));
    }

    /// Do `then`, asking first about each file whose unsaved work it would lose.
    pub(super) fn guard(&mut self, then: Then) {
        let unsaved = match &then {
            Then::Exit(given_up) => self.files.unsaved(given_up),
            _ => Some(self.files.doc().id).filter(|_| self.files.doc().buffer.modified()),
        };
        let Some(id) = unsaved else { return self.proceed(then) };
        self.bring(id);
        let mut f = Form::new(FormKind::Unsaved(id, then), "Unsaved changes", &["Save", "Discard", "Cancel"]);
        f.body = vec![format!("{} has been modified.", self.files.doc().name())];
        self.form = Some(f);
    }

    pub(super) fn proceed(&mut self, then: Then) {
        match then {
            Then::Exit(_) => match self.runner.as_ref().filter(|r| r.running()) {
                Some(r) => {
                    let mut f = Form::new(FormKind::StopAndExit, "Still running", &["Stop and exit", "Cancel"]);
                    f.body = vec![format!("{} is still running.", file_name(&r.script))];
                    self.form = Some(f);
                }
                None => self.quit = true,
            },
            Then::Run => self.launch(),
            Then::Debug(begin) => self.launch_debug(begin),
            Then::New => {
                self.files.new_file();
                self.switched();
            }
            Then::Close => {
                self.files.close();
                self.switched();
            }
        }
    }

    /// Show a file, opening it unless it is open already. False if that failed.
    pub(super) fn open_path(&mut self, path: &Path) -> bool {
        let before = self.files.doc().id;
        if let Err(e) = self.files.open(path) {
            self.fail(e);
            return false;
        }
        self.focus = Pane::Editor;
        if self.files.doc().id != before {
            self.switched();
        }
        true
    }

    /// Make the file with this id the active one. False if it is not open any more.
    pub(super) fn bring(&mut self, id: u64) -> bool {
        let before = self.files.doc().id;
        let open = self.files.bring(id);
        if self.files.doc().id != before {
            self.switched();
        }
        open
    }

    /// Another file is on screen now.
    fn switched(&mut self) {
        self.error_mark = None;
        self.follow = true;
        self.focus = Pane::Editor;
        self.reload_if_changed();
        if let Some(p) = self.files.doc().path.as_ref().filter(|_| self.show_navigator) {
            self.tree.reveal(p);
        }
    }

    pub(super) fn reload_if_changed(&mut self) {
        match self.files.reload() {
            Ok(true) => self.follow = true,
            Ok(false) => {}
            Err(e) => self.fail(e),
        }
    }

    /// Folder that dialogs start in.
    pub(super) fn folder(&self) -> PathBuf {
        let of_file = self.files.doc().path.as_deref().and_then(Path::parent).filter(|p| p.is_dir());
        of_file.unwrap_or(&self.tree.root).to_path_buf()
    }

    pub(super) fn save(&mut self, then: Option<Then>) {
        if self.files.doc().path.is_none() {
            self.save_as_form(then);
        } else if self.files.doc().changed_on_disk() {
            let what = format!("{} was changed by another program.", self.files.doc().name());
            self.overwrite_form(what, None, then);
        } else {
            self.write(None, then);
        }
    }

    pub(super) fn write(&mut self, path: Option<&Path>, then: Option<Then>) {
        let done = match path {
            Some(p) => self.files.save_as(p),
            None => self.files.doc_mut().save(),
        };
        match done {
            Ok(()) => {
                self.message = Some(format!("Saved {}", self.files.doc().name()));
                self.tree.refresh(); // it may be new
                match then {
                    // There may be more files to ask about.
                    Some(t @ Then::Exit(_)) => self.guard(t),
                    Some(t) => self.proceed(t),
                    None => {}
                }
            }
            Err(e) => self.fail(e),
        }
    }
}
