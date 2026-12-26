//! One run of a program, plain or under the debugger, from start to exit. The next run
//! replaces it, so what a finished program printed stays until then.
use super::{
    debugger::{Begin, Debugger, Effect, Resume},
    runner::{find_python, ErrorAt, Runner},
};
use crate::{workspace::Breakpoints, msg::Msg};
use anyhow::{Context, Result};
use portable_pty::ExitStatus;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};

/// A resumed program that has not stopped again by then is running freely.
const SETTLE: Duration = Duration::from_millis(300);
/// A key this recent means the user is in the middle of a line.
const TYPING: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct Session {
    /// Messages from earlier runs carry other numbers.
    id: u64,
    runner: Option<Runner>,
    debugger: Option<Debugger>,
    settle: Option<Instant>,
    /// Last key typed for the program, until Enter.
    typed: Option<Instant>,
    /// Why the program failed.
    error: Option<ErrorAt>,
}

/// How a program ended.
pub struct Ended { pub script: PathBuf, pub signal: Option<String>, pub code: u32 }

impl Session {
    pub fn runner(&self) -> Option<&Runner> { self.runner.as_ref() }
    pub fn runner_mut(&mut self) -> Option<&mut Runner> { self.runner.as_mut() }
    pub fn debugger(&self) -> Option<&Debugger> { self.debugger.as_ref() }
    pub fn debugger_mut(&mut self) -> Option<&mut Debugger> { self.debugger.as_mut() }
    pub fn error(&self) -> Option<&ErrorAt> { self.error.as_ref() }

    #[cfg(test)]
    pub fn id(&self) -> u64 { self.id }

    pub fn running(&self) -> bool { self.runner.as_ref().is_some_and(Runner::running) }
    pub fn debugging(&self) -> bool { self.debugger.is_some() }
    pub fn busy(&self) -> bool { self.debugging() || self.running() }
    pub fn paused(&self) -> bool { self.debugger.as_ref().is_some_and(|d| d.stopped) }

    // ---- starting ----

    fn reset(&mut self) {
        // Dropped first: the old terminal closes before a new one opens.
        *self = Session { id: self.id + 1, ..Session::default() };
    }

    pub fn run(&mut self, script: &Path, size: (u16, u16), tx: SyncSender<Msg>) -> Result<()> {
        self.reset();
        self.runner = Some(Runner::start(script, size, self.id, tx)?);
        Ok(())
    }

    pub fn debug(&mut self, debugpy: &Path, script: &Path, begin: Begin, stops: Breakpoints, tx: SyncSender<Msg>) -> Result<()> {
        self.reset();
        let python = find_python(script.parent().context("the script has no folder")?)?;
        self.debugger = Some(Debugger::start(self.id, debugpy, &python.exe, script, begin, stops, tx)?);
        Ok(())
    }

    /// The debugger asked for the program to be started in our terminal.
    pub fn spawn(&mut self, seq: i64, args: &Value, size: (u16, u16), tx: SyncSender<Msg>) -> Result<()> {
        let Some(d) = &mut self.debugger else { return Ok(()) };
        let started = Runner::start_debuggee(args, &d.script, size, self.id, tx);
        d.spawned(seq, started.as_ref().map(Runner::pid).map_err(|e| e.to_string()));
        self.runner = Some(started?);
        Ok(())
    }

    // ---- control ----

    /// False if there is no paused program.
    pub fn resume(&mut self, how: Resume) -> bool {
        let Some(d) = self.debugger.as_mut().filter(|d| d.stopped) else { return false };
        d.resume(how);
        self.settle = Some(Instant::now() + SETTLE);
        true
    }

    pub fn run_to(&mut self, path: &Path, line: usize) {
        if let Some(d) = self.debugger.as_mut().filter(|d| d.stopped) {
            d.run_to(path, line);
            self.settle = Some(Instant::now() + SETTLE);
        }
    }

    /// Returns what to tell the user.
    pub fn stop(&mut self) -> &'static str {
        if let Some(r) = self.runner.as_mut().filter(|r| r.running()) {
            r.stop();
            return "Stopping...";
        }
        if self.end_debugging().is_some() { "Stopped" } else { "Nothing is running" }
    }

    pub fn end_debugging(&mut self) -> Option<Debugger> {
        self.settle = None;
        self.debugger.take()
    }

    pub fn key(&mut self, k: KeyEvent) {
        self.typed = Some(Instant::now()).filter(|_| k.code != KeyCode::Enter);
        if let Some(r) = &mut self.runner {
            r.key(k);
        }
    }

    pub fn paste(&mut self, text: &str) {
        self.typed = Some(Instant::now()).filter(|_| !text.ends_with(['\n', '\r']));
        if let Some(r) = &mut self.runner {
            r.paste(text);
        }
    }

    /// The user is typing something for the program right now.
    pub fn typing(&self) -> bool {
        self.typed.is_some_and(|t| t.elapsed() < TYPING)
    }

    // ---- what happens to it ----

    /// When `tick` wants to be called.
    pub fn deadline(&self) -> Option<Instant> { self.settle }

    /// True if a resumed program turns out to be running, perhaps waiting for input.
    pub fn tick(&mut self) -> bool {
        self.settle = None;
        match self.debugger.as_mut().filter(|d| !d.stopped) {
            Some(d) => {
                d.forget_stop();
                true
            }
            None => false,
        }
    }

    pub fn output(&mut self, id: u64, bytes: &[u8]) {
        if let Some(r) = self.runner.as_mut().filter(|_| id == self.id) {
            r.output(bytes);
        }
    }

    /// A message from the debugger. Returns what is left for the IDE to do.
    pub fn debugger_says(&mut self, id: u64, message: Value) -> Vec<Effect> {
        let Some(d) = self.debugger.as_mut().filter(|_| id == self.id) else { return vec![] };
        let mut effects = d.handle(message);
        effects.retain(|e| match e {
            Effect::Process(pid) => {
                if let Some(r) = &mut self.runner {
                    r.debuggee = Some(*pid);
                }
                false
            }
            Effect::Stopped => {
                self.settle = None;
                true
            }
            Effect::Failed(_) => {
                self.settle = None;
                self.debugger = None;
                true
            }
            _ => true,
        });
        effects
    }

    /// Whether this is about the debugger in use.
    pub fn is_debugger(&self, id: u64) -> bool { self.debugging() && id == self.id }

    /// `None` if it was an earlier run.
    pub fn exited(&mut self, id: u64, status: ExitStatus) -> Option<Ended> {
        let r = self.runner.as_mut().filter(|_| id == self.id)?;
        let signal = if r.stopping { Some("by you".into()) } else { status.signal().map(String::from) };
        let ended = Ended { script: r.script.clone(), signal, code: status.exit_code() };
        self.error = if status.success() || ended.signal.is_some() { None } else { r.error() };
        r.ended = Some(status);
        Some(ended)
    }
}
