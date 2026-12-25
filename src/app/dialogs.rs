//! Which dialogs exist and what their buttons do.
use super::*;

/// What to carry on with once unsaved work has been dealt with.
#[derive(Clone, Debug, PartialEq)]
pub enum Then { Exit, New, Open(PathBuf), OpenAt(PathBuf, usize), Run, Debug(Begin) }

#[derive(Clone, Debug, PartialEq)]
pub enum FormKind {
    Info,
    Open,
    SaveAs(Option<Then>),
    /// Save over a file that exists (`Some`) or that changed on disk (`None`).
    Overwrite(Option<PathBuf>, Option<Then>),
    Unsaved(Then),
    StopAndExit,
    Watch,
    /// Offer to download the debugger, then begin.
    GetDebugpy(Begin),
    Find,
    Replace,
    Goto,
}

pub type Form = crate::form::Form<FormKind>;

impl App {
    pub(super) fn info(&mut self, title: &'static str, body: &[&str]) {
        let mut f = Form::new(FormKind::Info, title, &["OK"]);
        f.body = body.iter().map(|s| s.to_string()).collect();
        self.form = Some(f);
    }

    pub(super) fn open_form(&mut self) {
        let mut f = Form::new(FormKind::Open, "Open a file", &["Open", "Cancel"]);
        f.fields.push(("Name", Input::new("")));
        match Files::new(self.folder()) {
            Ok(files) => f.files = Some(files),
            Err(e) => return self.fail(e.into()),
        }
        self.form = Some(f);
    }

    pub(super) fn save_as_form(&mut self, then: Option<Then>) {
        let mut f = Form::new(FormKind::SaveAs(then), "Save as", &["Save", "Cancel"]);
        let name = self.doc.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        f.fields.push(("Name", Input::new(name)));
        self.form = Some(f);
    }

    pub(super) fn overwrite_form(&mut self, what: String, path: Option<PathBuf>, then: Option<Then>) {
        let mut f = Form::new(FormKind::Overwrite(path, then), "Overwrite?", &["Overwrite", "Cancel"]);
        f.body = vec![what];
        f.focus = 1; // the safe choice
        self.form = Some(f);
    }

    /// A dialog button was pressed. The dialog is closed unless put back.
    pub(super) fn submit(&mut self, mut f: Form, button: usize) {
        self.message = None;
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
                    self.form = Some(f);
                } else {
                    self.guard(Then::Open(path));
                }
            }
            FormKind::SaveAs(then) => {
                let typed = f.text(0).trim();
                let path = resolve(&self.folder(), typed);
                if typed.is_empty() || path.is_dir() {
                    self.message = Some("Type a file name".into());
                    self.form = Some(f);
                } else if path.exists() && self.doc.path.as_ref() != Some(&path) {
                    self.overwrite_form(format!("{typed} already exists."), Some(path), then);
                } else if self.doc.path.as_ref() == Some(&path) {
                    self.save(then);
                } else {
                    self.write(Some(&path), then);
                }
            }
            FormKind::Overwrite(path, then) => self.write(path.as_deref(), then),
            FormKind::Unsaved(then) => {
                if button == 0 { self.save(Some(then)) } else { self.proceed(then) }
            }
            FormKind::Watch => {
                let expr = f.text(0).trim().to_string();
                if !expr.is_empty() {
                    if let Some(d) = &mut self.debugger {
                        d.watch(&expr);
                    }
                    if !self.watches.iter().any(|(e, _)| *e == expr) {
                        self.watches.push((expr, String::new()));
                    }
                    self.show_watches = true;
                }
            }
            FormKind::GetDebugpy(begin) => {
                self.installing = true;
                self.message = Some("Downloading the debugger...".into());
                self.after_install = Some(begin);
                let mut pythons = pythons_on_path();
                if let Some(p) = self.folder_python() {
                    pythons.insert(0, p);
                }
                debugger::install_debugpy(pythons, self.tx.clone());
            }
            FormKind::Goto => match f.text(0).trim().parse() {
                Ok(n) => {
                    self.doc.buffer.goto_line(n);
                    self.follow = true;
                }
                Err(_) => {
                    self.message = Some("Type a line number".into());
                    self.form = Some(f);
                }
            },
            FormKind::Find | FormKind::Replace => {
                self.search.0 = f.text(0).into();
                self.search.2 = f.case.unwrap_or(false);
                if self.search.0.is_empty() {
                    self.message = Some("Type something to find".into());
                    self.form = Some(f);
                    return;
                }
                if f.kind == FormKind::Find {
                    if !self.find_next() {
                        self.form = Some(f);
                    }
                    return;
                }
                self.search.1 = f.text(1).into();
                let (needle, with, case) = self.search.clone();
                if button == 1 {
                    let n = self.doc.buffer.replace_all(&needle, &with, case);
                    self.follow = true;
                    self.message = Some(format!("Replaced {n}"));
                } else {
                    // Stays open: each press replaces the selected match and shows the next.
                    let (_, hit) = self.doc.buffer.replace_next(&needle, &with, case);
                    self.found(hit);
                    self.form = Some(f);
                }
            }
        }
    }

    pub(super) fn outcome(&mut self, o: Outcome) {
        match o {
            Outcome::Stay => {}
            Outcome::Cancel => self.form = None,
            Outcome::Press(i) => {
                if let Some(f) = self.form.take() {
                    self.submit(f, i);
                }
            }
        }
    }
}
