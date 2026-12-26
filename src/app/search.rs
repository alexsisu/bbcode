//! Find and replace.
use super::*;

impl App {
    pub(super) fn search_form(&mut self, cmd: Cmd) {
        let selected = self.files.doc().buffer.selected_text().filter(|s| !s.contains('\n'));
        let needle = Input::new(selected.unwrap_or(self.search.0.clone()));
        let mut f = if cmd == Cmd::Find {
            Form::new(FormKind::Find, "Find", &["Find", "Cancel"])
        } else {
            Form::new(FormKind::Replace, "Replace", &["Replace", "All", "Cancel"])
        };
        f.low = true; // the match stays visible above
        f.fields.push(("Find", needle));
        if cmd == Cmd::Replace {
            f.fields.push(("Replace with", Input::new(self.search.1.clone())));
        }
        f.case = Some(self.search.2);
        self.form = Some(f);
    }

    pub(super) fn found(&mut self, hit: Option<bool>) -> bool {
        self.follow = true;
        self.message = match hit {
            None => Some(format!("Not found: {}", self.search.0)),
            Some(true) => Some("Continued from the top".into()),
            Some(false) => None,
        };
        hit.is_some()
    }

    pub(super) fn find_next(&mut self) -> bool {
        let hit = self.files.doc_mut().buffer.find(&self.search.0, self.search.2);
        self.found(hit)
    }
}
