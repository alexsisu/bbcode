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
        self.show_form(f);
    }

    pub(super) fn proceed(&mut self, then: Then) {
        match then {
            Then::Exit(_) => match self.session.runner().filter(|r| r.running()) {
                Some(r) => {
                    let mut f = Form::new(FormKind::StopAndExit, "Still running", &["Stop and exit", "Cancel"]);
                    f.body = vec![format!("{} is still running.", file_name(&r.script))];
                    self.show_form(f);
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
        self.led_to = None;
        self.follow = true;
        self.focus = Pane::Editor;
        self.reload_if_changed();
        if let Some(p) = self.files.doc().path.as_ref().filter(|_| self.show_navigator) {
            self.tree.reveal(p);
        }
    }

    /// False if the text on screen is not what is in the file.
    pub(super) fn reload_if_changed(&mut self) -> bool {
        match self.files.reload() {
            Ok(changed) => self.follow |= changed,
            Err(e) => {
                self.fail(e);
                return false;
            }
        }
        true
    }

    /// The user wants what is in the file now. Asks first if that loses unsaved changes.
    pub(super) fn ask_reload(&mut self) {
        let doc = self.files.doc();
        let name = doc.name();
        if !doc.path.as_deref().is_some_and(Path::exists) {
            self.message = Some(format!("{name} is not on disk; F2 saves it"));
        } else if doc.buffer.modified() {
            let mut f = Form::new(FormKind::Reload(doc.id), "Reload?", &["Reload", "Cancel"]);
            f.body = vec![format!("Your unsaved changes in {name} will be lost.")];
            f.focus = 1; // the safe choice
            self.show_form(f);
        } else if doc.disk() == Disk::Same {
            self.message = Some(format!("{name} has not changed on disk"));
        } else {
            self.reload();
        }
    }

    pub(super) fn reload(&mut self) {
        match self.files.reread() {
            Ok(()) => {
                self.follow = true;
                self.message = Some(format!("Reloaded {}", self.files.doc().name()));
            }
            Err(e) => self.fail(e),
        }
    }

    pub(super) fn refresh_tree(&mut self) {
        if self.show_navigator {
            self.tree.refresh();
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
        } else {
            let name = self.files.doc().name();
            match self.files.doc().disk() {
                Disk::Same => self.write(None, then),
                Disk::Changed => self.overwrite_form(format!("{name} was changed by another program."), None, then),
                Disk::Gone => {
                    self.overwrite_form(format!("{name} was deleted by another program. Save it again?"), None, then)
                }
            }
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
                self.refresh_tree(); // it may be new
                match then {
                    // There may be more files to ask about.
                    Some(t @ Then::Exit(_)) => self.guard(t),
                    // Nor is this file all that a program may read.
                    Some(t @ (Then::Run | Then::Debug(_))) => self.begin(t),
                    Some(t) => self.proceed(t),
                    None => {}
                }
            }
            Err(e) => self.fail(e),
        }
    }
}
