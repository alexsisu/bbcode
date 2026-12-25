//! Opening, saving and switching files without losing work.
use super::*;

impl App {
    pub(super) fn fail(&mut self, e: anyhow::Error) {
        self.message = Some(format!("Error: {e:#}"));
    }

    pub fn documents(&self) -> impl Iterator<Item = &Document> {
        std::iter::once(&self.doc).chain(&self.others)
    }

    /// Do `then`, asking first about each file whose unsaved work it would lose.
    pub(super) fn guard(&mut self, then: Then) {
        let (leaving, given_up) = match &then {
            Then::Exit(ids) => (true, ids.as_slice()),
            _ => (false, &[][..]),
        };
        let lost = |d: &Document| d.buffer.modified() && !given_up.contains(&d.id);
        if !lost(&self.doc) {
            match self.others.iter().position(lost).filter(|_| leaving) {
                Some(i) => self.activate(i),
                None => return self.proceed(then),
            }
        }
        let mut f = Form::new(FormKind::Unsaved(self.doc.id, then), "Unsaved changes", &["Save", "Discard", "Cancel"]);
        f.body = vec![format!("{} has been modified.", self.doc.name())];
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
            Then::New => self.show_document(Document::untitled()),
            Then::Close => {
                let next = if self.others.is_empty() { Document::untitled() } else { self.others.remove(0) };
                let closed = std::mem::replace(&mut self.doc, next);
                if let Some(p) = closed.path {
                    self.closed_breakpoints.insert(p, closed.buffer.breakpoints().clone());
                }
                self.shown();
            }
        }
    }

    /// Show a file, opening it unless it is open already. False if that failed.
    pub(super) fn open_path(&mut self, path: &Path) -> bool {
        if self.doc.path.as_deref() == Some(path) {
            self.focus = Pane::Editor;
            return true;
        }
        if let Some(i) = self.others.iter().position(|d| d.path.as_deref() == Some(path)) {
            self.activate(i);
            return true;
        }
        match Document::open(path) {
            Ok(mut doc) => {
                if let Some(b) = self.closed_breakpoints.remove(path) {
                    doc.buffer.set_breakpoints(b);
                }
                self.show_document(doc);
                true
            }
            Err(e) => {
                self.fail(e);
                false
            }
        }
    }

    pub(super) fn show_document(&mut self, doc: Document) {
        let old = std::mem::replace(&mut self.doc, doc);
        if !old.pristine() {
            self.others.insert(0, old);
        }
        self.shown();
    }

    /// Make the file with this id the active one. False if it is not open any more.
    pub(super) fn bring(&mut self, id: u64) -> bool {
        if self.doc.id == id {
            return true;
        }
        let i = self.others.iter().position(|d| d.id == id);
        if let Some(i) = i {
            self.activate(i);
        }
        i.is_some()
    }

    /// Switch to one of the other open files.
    pub(super) fn activate(&mut self, i: usize) {
        let doc = self.others.remove(i);
        self.show_document(doc);
        self.reload_if_changed();
    }

    fn shown(&mut self) {
        self.error_mark = None;
        self.follow = true;
        self.focus = Pane::Editor;
        if let Some(p) = self.doc.path.as_ref().filter(|_| self.show_navigator) {
            self.tree.reveal(p);
        }
    }

    /// Pick up another program's changes, if there is nothing of the user's to lose.
    pub(super) fn reload_if_changed(&mut self) {
        if self.doc.buffer.modified() || !self.doc.changed_on_disk() {
            return;
        }
        let Some(path) = self.doc.path.clone() else { return };
        match Document::open(&path) {
            Ok(mut d) => {
                d.buffer.goto_line(self.doc.buffer.cursor.line + 1);
                d.buffer.set_breakpoints(self.doc.buffer.breakpoints().clone());
                d.id = self.doc.id; // still the same file to whoever refers to it
                d.started_from = u64::MAX; // but not the text the program was started from
                self.doc = d;
                self.follow = true;
            }
            Err(e) => self.fail(e),
        }
    }

    /// Before a run: the program may import any open file.
    pub(super) fn save_others(&mut self) -> bool {
        for d in self.others.iter_mut().filter(|d| d.path.is_some() && d.buffer.modified()) {
            let name = d.name();
            if d.changed_on_disk() {
                self.message = Some(format!("{name} was changed by another program; open it and save it first"));
                return false;
            }
            if let Err(e) = d.save() {
                self.fail(e);
                return false;
            }
        }
        true
    }

    /// Folder that dialogs start in.
    pub(super) fn folder(&self) -> PathBuf {
        let of_file = self.doc.path.as_deref().and_then(Path::parent).filter(|p| p.is_dir());
        of_file.unwrap_or(&self.tree.root).to_path_buf()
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
        if path.is_some() && self.others.iter().any(|d| d.path.as_deref() == path) {
            self.message = Some("That file is open; close it first".into());
            return;
        }
        let done = match path {
            Some(p) => self.doc.save_as(p),
            None => self.doc.save(),
        };
        match done {
            Ok(()) => {
                self.message = Some(format!("Saved {}", self.doc.name()));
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
