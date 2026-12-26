//! The extension point: things that know something about code.
//!
//! A service gets a request with a snapshot of the text and answers whenever it is ready.
//! It never touches the editor; the app decides what to do with an answer, or drops it if
//! the user has moved on. To add a capability, extend `Request` and `Answer`; to add a
//! source of answers, implement `Service` or write a program (see docs/extending.md).
pub mod process;
pub mod words;

use crate::{editor::buffer::Pos, msg::Msg};
use std::{
    path::PathBuf,
    sync::{mpsc::SyncSender, Arc},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    /// What could be typed at the cursor?
    Complete,
    /// Where is the name at the cursor defined?
    Definition,
}

pub struct Snapshot {
    pub path: Option<PathBuf>,
    pub root: PathBuf,
    /// The environment the file would run in. Look, but do not run anything in it: the user
    /// may not trust the project.
    pub venv: Option<PathBuf>,
    pub text: String,
    pub cursor: Pos,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Replaces the partial word before the cursor.
    pub label: String,
    /// A word like "function" or "module", shown beside it.
    pub kind: String,
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    Items(Vec<Item>),
    /// File and line, counting from 1.
    Place(Option<(PathBuf, usize)>),
    /// This service does not answer that kind of request.
    Unsupported,
    /// The service cannot work, and why.
    Unavailable(String),
}

/// Where to send the answer to one request.
#[derive(Clone)]
pub struct Reply { pub id: u64, pub rank: usize, pub tx: SyncSender<Msg> }

impl Reply {
    pub fn send(&self, answer: Answer) {
        let _ = self.tx.send(Msg::Answer { id: self.id, rank: self.rank, answer });
    }
}

pub trait Service {
    /// Must return at once and reply from another thread: the caller is the thread that
    /// receives the replies. Every request gets exactly one reply, unless a newer request of
    /// the same kind has replaced it. Replies may be late; the app drops those it outgrew.
    fn request(&self, what: Request, at: Arc<Snapshot>, reply: Reply);
}
