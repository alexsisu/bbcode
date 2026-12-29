//! The open files: which one is active, what would be lost, and the breakpoints in them.
//! Nothing else can switch files, so nothing can switch them unnoticed.
use crate::editor::document::{Disk, Document};
use anyhow::{bail, Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

/// Breakpoint lines (from 0) by file.
pub type Breakpoints = BTreeMap<PathBuf, BTreeSet<usize>>;

pub struct Workspace {
    active: Document,
    /// Most recently used first.
    others: Vec<Document>,
    /// Breakpoints of files that have been closed.
    closed: Breakpoints,
}

/// Two names can lead to one file.
fn same_file(a: &Path, b: &Path) -> bool {
    let file = |p: &Path| p.metadata().ok().map(|m| (m.dev(), m.ino()));
    a == b || file(a).zip(file(b)).is_some_and(|(a, b)| a == b)
}

impl Workspace {
    pub fn new(active: Document) -> Self {
        Workspace { active, others: vec![], closed: Breakpoints::new() }
    }

    /// The active file.
    pub fn doc(&self) -> &Document { &self.active }
    pub fn doc_mut(&mut self) -> &mut Document { &mut self.active }
    /// The files that are open but not active, most recently used first.
    pub fn others(&self) -> &[Document] { &self.others }
    /// Every open file, the active one first.
    pub fn iter(&self) -> impl Iterator<Item = &Document> {
        std::iter::once(&self.active).chain(&self.others)
    }
    fn iter_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        std::iter::once(&mut self.active).chain(&mut self.others)
    }

    fn find(&self, path: &Path) -> Option<u64> {
        let named = |same: fn(&Path, &Path) -> bool| {
            self.iter().find(|d| d.path.as_deref().is_some_and(|p| same(p, path))).map(|d| d.id)
        };
        named(|a, b| a == b).or_else(|| named(same_file))
    }

    // ---- switching ----

    /// Make a file the active one, opening it unless it is open already.
    pub fn open(&mut self, path: &Path) -> Result<()> {
        if let Some(id) = self.find(path) {
            self.bring(id);
            return Ok(());
        }
        let mut doc = Document::open(path)?;
        if let Some(b) = self.closed.remove(path) {
            doc.buffer.set_breakpoints(b);
        }
        self.show(doc);
        Ok(())
    }

    pub fn new_file(&mut self) {
        self.show(Document::untitled());
    }

    fn show(&mut self, doc: Document) {
        let old = std::mem::replace(&mut self.active, doc);
        if !old.pristine() {
            self.others.insert(0, old);
        }
    }

    /// Make the open file with this id the active one. False if it has been closed.
    pub fn bring(&mut self, id: u64) -> bool {
        if let Some(i) = self.others.iter().position(|d| d.id == id) {
            let doc = self.others.remove(i);
            self.show(doc);
        }
        self.active.id == id
    }

    /// Close the active file, whatever is in it, and go to the last one used before.
    pub fn close(&mut self) {
        let next = if self.others.is_empty() { Document::untitled() } else { self.others.remove(0) };
        let old = std::mem::replace(&mut self.active, next);
        if let Some(p) = old.path {
            self.closed.insert(p, old.buffer.breakpoints().clone());
        }
    }

    // ---- work that could be lost ----

    /// The first file with unsaved changes, other than those the user has given up.
    pub fn unsaved(&self, given_up: &[u64]) -> Option<u64> {
        self.iter().find(|d| d.buffer.modified() && !given_up.contains(&d.id)).map(|d| d.id)
    }

    /// Pick up another program's changes to the active file, unless there is something to lose.
    /// Says whether it did.
    pub fn reload(&mut self) -> Result<bool> {
        let doc = &self.active;
        if doc.buffer.modified() || doc.disk() != Disk::Changed {
            return Ok(false);
        }
        self.reread().map(|_| true)
    }

    /// Read the active file again, whatever that loses. The user's place in it stays.
    pub fn reread(&mut self) -> Result<()> {
        let doc = &self.active;
        let path = doc.path.as_deref().context("the file has no name yet")?;
        let mut new = Document::open(path)?;
        if !path.exists() {
            bail!("{} was deleted by another program", doc.name());
        }
        new.buffer.take_over(&doc.buffer);
        new.scroll = doc.scroll;
        new.id = doc.id; // still the same file to whoever refers to it
        new.started_from = u64::MAX; // but not the text the program was started from
        self.active = new;
        Ok(())
    }

    /// Save the active file under a new name.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        if self.find(path).is_some_and(|id| id != self.active.id) {
            bail!("that file is open; close it first");
        }
        self.active.save_as(path)
    }

    /// Before a run: the program may import any open file.
    pub fn save_others(&mut self) -> Result<()> {
        for d in self.others.iter_mut().filter(|d| d.path.is_some() && d.buffer.modified()) {
            if d.disk() != Disk::Same {
                bail!("{} was changed or deleted by another program; open it and save it first", d.name());
            }
            d.save()?;
        }
        Ok(())
    }

    /// Remember what a program is being started from.
    pub fn mark_started(&mut self) {
        self.iter_mut().for_each(|d| d.started_from = d.buffer.revision());
    }

    // ---- breakpoints ----

    pub fn breakpoints(&self) -> Breakpoints {
        let mut all = self.closed.clone();
        all.extend(self.iter().filter_map(|d| Some((d.path.clone()?, d.buffer.breakpoints().clone()))));
        all
    }

    pub fn clear_breakpoints(&mut self) {
        self.closed.clear();
        self.iter_mut().for_each(|d| d.buffer.set_breakpoints(BTreeSet::new()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder() -> (tempfile::TempDir, impl Fn(&str) -> PathBuf) {
        let d = tempfile::tempdir().unwrap();
        for n in ["a.py", "b.py", "c.py"] {
            fs::write(d.path().join(n), format!("{n}\n")).unwrap();
        }
        let root = d.path().to_path_buf();
        (d, move |n: &str| root.join(n))
    }
    fn names(w: &Workspace) -> Vec<String> { w.iter().map(Document::name).collect() }

    #[test]
    fn switching_keeps_every_file_and_its_place() {
        let (_d, p) = folder();
        let mut w = Workspace::new(Document::untitled());
        for n in ["a.py", "b.py", "c.py"] { w.open(&p(n)).unwrap() }
        assert_eq!(names(&w), ["c.py", "b.py", "a.py"], "the empty first page is gone");
        let a = w.others()[1].id;
        assert!(w.bring(a));
        w.doc_mut().buffer.type_char('x');
        w.open(&p("b.py")).unwrap();
        assert_eq!(names(&w), ["b.py", "a.py", "c.py"]);
        assert_eq!((w.unsaved(&[]), w.unsaved(&[a])), (Some(a), None));
        w.close();
        assert_eq!(names(&w), ["a.py", "c.py"]);
        assert!(!w.bring(12345) && w.doc().buffer.text() == "xa.py\n");
        assert!(w.save_as(&p("c.py")).is_err(), "it is open");
    }

    #[test]
    fn one_file_with_two_names_opens_once() {
        let (_d, p) = folder();
        std::os::unix::fs::symlink(p("a.py"), p("link.py")).unwrap();
        let mut w = Workspace::new(Document::open(&p("a.py")).unwrap());
        w.doc_mut().buffer.type_char('x');
        w.open(&p("link.py")).unwrap();
        assert_eq!(names(&w), ["a.py"]);
    }

    #[test]
    fn breakpoints_outlive_closing_but_not_clearing() {
        let (_d, p) = folder();
        let mut w = Workspace::new(Document::open(&p("a.py")).unwrap());
        w.doc_mut().buffer.toggle_breakpoint(0);
        w.close();
        assert_eq!(w.breakpoints()[&p("a.py")], BTreeSet::from([0]));
        w.open(&p("a.py")).unwrap();
        assert!(w.doc().buffer.breakpoints().contains(&0));
        w.close();
        w.clear_breakpoints();
        w.open(&p("a.py")).unwrap();
        assert!(w.doc().buffer.breakpoints().is_empty());
    }

    #[test]
    fn outside_changes_are_picked_up_or_refused() {
        let (_d, p) = folder();
        let mut w = Workspace::new(Document::open(&p("a.py")).unwrap());
        let id = w.doc().id;
        fs::write(p("a.py"), "rewritten\n").unwrap();
        assert!(w.reload().unwrap() && !w.reload().unwrap());
        assert_eq!((w.doc().buffer.text().as_str(), w.doc().id), ("rewritten\n", id));
        w.doc_mut().buffer.type_char('x');
        fs::write(p("a.py"), "again, longer\n").unwrap();
        assert!(!w.reload().unwrap(), "there is something to lose");
        w.open(&p("b.py")).unwrap();
        assert!(w.save_others().unwrap_err().to_string().contains("a.py was changed"));
    }
}
