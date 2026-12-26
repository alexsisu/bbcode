//! What other threads tell the UI thread. All of it goes through one queue.
use crate::services::Answer;
use portable_pty::ExitStatus;
use ratatui::crossterm::event::Event;
use std::path::PathBuf;

/// Everything that can wake the UI.
pub enum Msg {
    Input(Event),
    InputClosed,
    Terminate,
    /// From the run with this number.
    Output(u64, Vec<u8>),
    Exited(u64, ExitStatus),
    /// From the debugger of the run with this number.
    Dap(u64, serde_json::Value),
    DapClosed(u64),
    /// A package was downloaded to this folder, or why not.
    Installed(&'static str, Result<PathBuf, String>),
    /// From the service with this rank, about the request with this number.
    Answer { id: u64, rank: usize, answer: Answer },
    /// Files found by the search with this number, and whether that was all.
    Files(u64, Vec<String>, bool),
}
