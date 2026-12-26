//! The folder being worked in: a tree to browse, and a search through all its files.
use crate::msg::Msg;
use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
        Arc,
    },
    thread,
};

const MAX_FILES: usize = 50_000;

/// Folders and files that are never what someone is looking for.
fn noise(name: &str) -> bool {
    name.starts_with('.') || ["__pycache__", "node_modules", "site-packages", "venv"].contains(&name) || name.ends_with(".pyc")
}

fn binary(name: &str) -> bool {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    ["so", "dylib", "o", "a", "whl", "zip", "gz", "tar", "xz", "png", "jpg", "jpeg", "gif", "ico", "webp", "pdf", "mp3",
        "mp4", "mov", "woff", "woff2", "ttf", "sqlite", "db", "pkl", "npy", "npz", "parquet"].contains(&ext.as_str())
}

/// (name, is a folder), folders first.
fn list(dir: &Path) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path().is_dir())))
        .filter(|(n, _)| !noise(n) && !n.chars().any(char::is_control))
        .collect();
    v.sort_by_key(|(n, dir)| (!dir, n.to_lowercase()));
    v
}

// ---- the navigator's tree ----

pub struct Row { pub path: PathBuf, pub name: String, pub depth: usize, pub dir: bool, pub open: bool }

pub struct Tree {
    pub root: PathBuf,
    open: BTreeSet<PathBuf>,
    pub rows: Vec<Row>,
    pub selected: usize,
    pub scroll: usize,
}

impl Tree {
    pub fn new(root: PathBuf) -> Self {
        Tree { root, open: BTreeSet::new(), rows: vec![], selected: 0, scroll: 0 }
    }

    /// Read the open folders again.
    pub fn refresh(&mut self) {
        let was = self.rows.get(self.selected).map(|r| r.path.clone());
        let mut rows = vec![];
        self.fill(&self.root, 0, &mut rows);
        self.rows = rows;
        if let Some(p) = was {
            self.select(&p);
        }
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
    }

    fn fill(&self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        for (name, is_dir) in list(dir) {
            let path = dir.join(&name);
            let open = is_dir && self.open.contains(&path);
            rows.push(Row { path: path.clone(), name, depth, dir: is_dir, open });
            if open {
                self.fill(&path, depth + 1, rows);
            }
        }
    }

    fn select(&mut self, path: &Path) -> bool {
        let i = self.rows.iter().position(|r| r.path == path);
        self.selected = i.unwrap_or(self.selected);
        i.is_some()
    }

    /// Open the folders above a file and select it.
    pub fn reveal(&mut self, path: &Path) {
        if !path.starts_with(&self.root) {
            return;
        }
        if !self.select(path) {
            let above = path.ancestors().skip(1).take_while(|p| *p != self.root).map(Path::to_path_buf);
            self.open.extend(above);
            self.refresh();
            self.select(path);
        }
    }

    pub fn step(&mut self, d: isize) {
        self.selected = self.selected.saturating_add_signed(d).min(self.rows.len().saturating_sub(1));
    }

    pub fn set_open(&mut self, open: bool) {
        let Some(r) = self.rows.get(self.selected) else { return };
        if r.dir && r.open != open {
            if open { self.open.insert(r.path.clone()) } else { self.open.remove(&r.path) };
            self.refresh();
        } else if !open {
            // Left on a file or closed folder goes to its parent.
            if let Some(p) = r.path.parent().map(Path::to_path_buf) {
                self.select(&p);
            }
        }
    }

    /// Enter: toggles a folder, or returns the file to open.
    pub fn activate(&mut self) -> Option<PathBuf> {
        let r = self.rows.get(self.selected)?;
        if !r.dir {
            return Some(r.path.clone());
        }
        self.set_open(!r.open);
        None
    }
}

// ---- finding files ----

/// Lists every file below a folder on its own thread, nearest first. Dropping it stops it.
pub struct Search { stop: Arc<AtomicBool> }

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Search {
    /// Sends `Msg::Files(id, relative paths, finished)`.
    pub fn start(root: PathBuf, id: u64, tx: SyncSender<Msg>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        thread::spawn(move || {
            let mut queue = VecDeque::from([(root, String::new())]);
            let (mut batch, mut sent) = (vec![], 0);
            while let Some((dir, prefix)) = queue.pop_front() {
                if stopped.load(Ordering::Relaxed) {
                    return;
                }
                for (name, is_dir) in list(&dir) {
                    let path = dir.join(&name);
                    if !is_dir {
                        if !binary(&name) {
                            batch.push(format!("{prefix}{name}"));
                        }
                    } else if !path.is_symlink() && !path.join("pyvenv.cfg").exists() {
                        queue.push_back((path, format!("{prefix}{name}/")));
                    }
                }
                if batch.len() >= 500 {
                    sent += batch.len();
                    if tx.send(Msg::Files(id, std::mem::take(&mut batch), false)).is_err() || sent >= MAX_FILES {
                        break;
                    }
                }
            }
            let _ = tx.send(Msg::Files(id, batch, true));
        });
        Search { stop }
    }
}

#[cfg(test)]
pub fn sample() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for f in ["main.py", "pkg/util.py", "pkg/deep/user_model.py", ".git/config", "env/pyvenv.cfg", "env/lib/x.py",
        "pkg/__pycache__/a.pyc", "logo.png"] {
        let p = d.path().join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("# {f}\n")).unwrap();
    }
    d
}

#[test]
fn tree_opens_closes_and_reveals() {
    let d = sample();
    let mut t = Tree::new(d.path().into());
    t.refresh();
    let names = |t: &Tree| t.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&t), ["env", "pkg", "logo.png", "main.py"]);
    t.step(1);
    assert_eq!(t.activate(), None);
    assert_eq!(names(&t), ["env", "pkg", "deep", "util.py", "logo.png", "main.py"]);
    t.step(2);
    assert_eq!(t.activate(), Some(d.path().join("pkg/util.py")));
    t.set_open(false); // to the parent
    t.set_open(false); // closes it
    assert_eq!((t.rows.len(), t.selected), (4, 1));
    t.reveal(&d.path().join("pkg/deep/user_model.py"));
    assert_eq!(t.rows[t.selected].name, "user_model.py");
}

#[test]
fn search_skips_noise() {
    let d = sample();
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    let _s = Search::start(d.path().into(), 1, tx);
    let mut all = vec![];
    while let Ok(Msg::Files(1, f, done)) = rx.recv() {
        all.extend(f);
        if done { break }
    }
    assert_eq!(all, ["main.py", "pkg/util.py", "pkg/deep/user_model.py"]);
}
