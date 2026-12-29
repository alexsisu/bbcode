//! Which dialogs exist and what their buttons do.
use super::*;

/// What to carry on with once unsaved work has been dealt with.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    /// Holds the files whose changes the user gave up on the way out.
    Exit(Vec<u64>),
    New, Close, Run, Debug(Begin),
}

/// What a picker chooses from.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// Holds the theme to go back to.
    Theme(ThemeName),
    /// Holds the ids of the files listed.
    OpenFile(Vec<u64>),
    /// Any file of the project; holds the number of its search.
    File(u64),
}

/// Dialogs about a file hold its id.
#[derive(Clone, Debug)]
pub enum FormKind {
    Info,
    Open,
    SaveAs(u64, Option<Then>),
    /// Save over a file that exists (`Some`) or that changed on disk (`None`).
    Overwrite(u64, Option<PathBuf>, Option<Then>),
    Unsaved(u64, Then),
    /// Read the file again, giving up the unsaved changes.
    Reload(u64),
    StopAndExit,
    Watch,
    /// Offer to download the debugger, then begin.
    GetDebugpy(Begin),
    /// Offer to download a package.
    Get(&'static Package),
    Find,
    Replace,
    Goto,
}

/// The situation in which something was asked for.
pub type Asked = (u64, Option<PathBuf>, u64, u64);

pub type Form = crate::form::Form<FormKind>;

impl App {
    pub(super) fn info(&mut self, title: &'static str, body: &[&str]) {
        let mut f = Form::new(FormKind::Info, title, &["OK"]);
        f.body = body.iter().map(|s| s.to_string()).collect();
        self.show_form(f);
    }

    pub(super) fn open_form(&mut self) {
        let mut f = Form::new(FormKind::Open, "Open a file", &["Open", "Cancel"]);
        f.fields.push(("Name", Input::new("")));
        match Files::new(self.folder()) {
            Ok(files) => f.files = Some(files),
            Err(e) => return self.fail(e.into()),
        }
        self.show_form(f);
    }

    pub(super) fn save_as_form(&mut self, then: Option<Then>) {
        let mut f = Form::new(FormKind::SaveAs(self.files.doc().id, then), "Save as", &["Save", "Cancel"]);
        let name = self.files.doc().path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        f.fields.push(("Name", Input::new(name)));
        self.show_form(f);
    }

    pub(super) fn overwrite_form(&mut self, what: String, path: Option<PathBuf>, then: Option<Then>) {
        let mut f = Form::new(FormKind::Overwrite(self.files.doc().id, path, then), "Overwrite?", &["Overwrite", "Cancel"]);
        f.body = vec![what];
        f.focus = 1; // the safe choice
        self.show_form(f);
    }

    /// A dialog button was pressed. The dialog is closed unless put back.
    pub(super) fn submit(&mut self, mut f: Form, button: usize) {
        self.message = None;
        if let FormKind::SaveAs(id, _) | FormKind::Overwrite(id, ..) | FormKind::Unsaved(id, _) | FormKind::Reload(id) = f.kind {
            if !self.bring(id) {
                self.message = Some("That file is not open any more".into());
                return;
            }
        }
        match f.kind.clone() {
            FormKind::Info => {}
            FormKind::StopAndExit => self.quit = true,
            FormKind::Open => {
                let Some(files) = &f.files else { return };
                let path = files.picked(f.text(0));
                if path.is_dir() {
                    match Files::new(std::fs::canonicalize(&path).unwrap_or(path)) {
                        Ok(files) => {
                            f.files = Some(files);
                            f.fields[0].1 = Input::new("");
                            f.focus = 0;
                        }
                        Err(e) => self.fail(e.into()),
                    }
                    self.show_form(f);
                } else {
                    self.open_path(&std::path::absolute(&path).unwrap_or(path));
                }
            }
            FormKind::SaveAs(_, then) => {
                let typed = f.text(0).trim();
                let path = resolve(&self.folder(), typed);
                if typed.is_empty() || path.is_dir() {
                    self.message = Some("Type a file name".into());
                    self.show_form(f);
                } else if path.exists() && self.files.doc().path.as_ref() != Some(&path) {
                    self.overwrite_form(format!("{typed} already exists."), Some(path), then);
                } else if self.files.doc().path.as_ref() == Some(&path) {
                    self.save(then);
                } else {
                    self.write(Some(&path), then);
                }
            }
            FormKind::Overwrite(_, path, then) => self.write(path.as_deref(), then),
            FormKind::Unsaved(_, then) if button == 0 => self.save(Some(then)),
            FormKind::Unsaved(id, Then::Exit(mut given_up)) => {
                given_up.push(id);
                self.guard(Then::Exit(given_up));
            }
            FormKind::Unsaved(_, then) => self.proceed(then),
            FormKind::Reload(_) => self.reload(),
            FormKind::Watch => {
                let expr = f.text(0).trim().to_string();
                if !expr.is_empty() {
                    if let Some(d) = self.session.debugger_mut() {
                        d.watch(&expr);
                    }
                    if !self.watches.iter().any(|(e, _)| *e == expr) {
                        self.watches.push((expr, String::new()));
                    }
                    self.show_watches = true;
                    self.watches_lent = false;
                }
            }
            FormKind::GetDebugpy(begin) => {
                if self.installing.is_none() {
                    self.after_install = Some((self.asked(), begin));
                }
                self.download(&DEBUGPY);
            }
            FormKind::Get(p) => self.download(p),
            FormKind::Goto => match f.text(0).trim().parse() {
                Ok(n) => {
                    self.files.doc_mut().buffer.goto_line(n);
                    self.follow = true;
                }
                Err(_) => {
                    self.message = Some("Type a line number".into());
                    self.show_form(f);
                }
            },
            FormKind::Find | FormKind::Replace => {
                self.search.0 = f.text(0).into();
                self.search.2 = f.case.unwrap_or(false);
                if self.search.0.is_empty() {
                    self.message = Some("Type something to find".into());
                    self.show_form(f);
                    return;
                }
                if matches!(f.kind, FormKind::Find) {
                    if !self.find_next() {
                        self.show_form(f);
                    }
                    return;
                }
                self.search.1 = f.text(1).into();
                let (needle, with, case) = self.search.clone();
                if button == 1 {
                    let n = self.files.doc_mut().buffer.replace_all(&needle, &with, case);
                    self.follow = true;
                    self.message = Some(format!("Replaced {n}"));
                } else {
                    // Stays open: each press replaces the selected match and shows the next.
                    let (_, hit) = self.files.doc_mut().buffer.replace_next(&needle, &with, case);
                    self.found(hit);
                    self.show_form(f);
                }
            }
        }
    }

    pub(super) fn outcome(&mut self, o: Outcome) {
        match o {
            Outcome::Stay => {}
            Outcome::Cancel => self.overlay = None,
            Outcome::Press(i) => {
                if let Some(Overlay::Form(f)) = self.overlay.take() {
                    self.submit(f, i);
                }
            }
        }
    }

    fn download(&mut self, p: &'static Package) {
        if self.installing.is_some() {
            self.message = Some("Another download is still going".into());
            return;
        }
        self.installing = Some(p);
        self.message = Some("Downloading...".into());
        p.install(pythons_on_path(), self.tx.clone());
    }

    /// Changes when the user edits, renames or leaves the file, or starts a program.
    pub(super) fn asked(&self) -> Asked {
        let doc = self.files.doc();
        (doc.id, doc.path.clone(), doc.buffer.revision(), self.session.id())
    }

    // ---- pickers ----

    pub(super) fn pick_theme(&mut self) {
        let names = ThemeName::ALL.iter().map(|t| t.label().to_string()).collect();
        let mut p = Picker::new(Pick::Theme(self.theme.name), "Theme", names);
        p.select_item(ThemeName::ALL.iter().position(|t| *t == self.theme.name).unwrap_or(0));
        self.show_picker(p);
    }

    pub(super) fn pick_open_file(&mut self) {
        if self.files.others().is_empty() {
            self.message = Some("No other files are open".into());
            return;
        }
        let names = self.files.others().iter().map(|d| {
            let dir = d.path.as_deref().and_then(Path::parent).map(|p| format!("  {}", p.display()));
            format!("{}{}{}", if d.buffer.modified() { "*" } else { "" }, d.name(), dir.unwrap_or_default())
        }).collect();
        self.show_picker(Picker::new(Pick::OpenFile(self.files.others().iter().map(|d| d.id).collect()), "Open files", names));
    }

    pub(super) fn pick_file(&mut self) {
        self.searches += 1;
        let mut p = Picker::new(Pick::File(self.searches), "Find file", vec![]);
        p.loading = true;
        self.show_picker(p);
        self.search_files = Some(Search::start(self.tree.root.clone(), self.searches, self.tx.clone()));
    }

    pub(super) fn picked(&mut self, what: Picked) {
        let Some(p) = self.picker() else { return };
        match (what, p.kind.clone()) {
            (Picked::Stay, _) => {}
            // Show each theme as the user moves over it.
            (Picked::Moved, Pick::Theme(_)) => {
                if let Some(i) = p.current() {
                    self.theme = self.theme.with(ThemeName::ALL[i]);
                }
            }
            (Picked::Moved, _) => {}
            (Picked::Cancel, Pick::Theme(old)) => {
                self.theme = self.theme.with(old);
                self.overlay = None;
            }
            (Picked::Cancel, _) => {
                self.overlay = None;
                self.search_files = None;
            }
            (Picked::Item(i), Pick::File(_)) => {
                let path = self.tree.root.join(p.item(i));
                self.overlay = None;
                self.search_files = None;
                self.open_path(&path);
            }
            (Picked::Item(i), Pick::Theme(_)) => {
                self.overlay = None;
                self.set_theme(ThemeName::ALL[i]);
            }
            (Picked::Item(i), Pick::OpenFile(ids)) => {
                self.overlay = None;
                self.bring(ids[i]);
            }
        }
    }

    pub(super) fn set_theme(&mut self, name: ThemeName) {
        self.theme = self.theme.with(name);
        self.settings.theme = name;
        if let Err(e) = self.settings.save() {
            self.message = Some(format!("The theme will not be remembered: {e}"));
        }
    }
}
