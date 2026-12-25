mod app;
mod buffer;
mod clipboard;
mod command;
mod debugger;
mod document;
mod form;
mod highlight;
mod runner;
mod ui;
#[cfg(test)]
mod tests;

use anyhow::{bail, Result};
use app::App;
use clipboard::Clipboard;
use portable_pty::ExitStatus;
use ratatui::{
    backend::CrosstermBackend,
    crossterm::{
        cursor,
        event::{self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event},
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    },
    layout::Rect,
    Terminal,
};
use signal_hook::{consts::{SIGHUP, SIGINT, SIGTERM}, iterator::Signals};
use std::{
    io::{stderr, stdout, IsTerminal, Write},
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use ui::Theme;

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
    /// The debugger was downloaded to this folder, or why not.
    Debugpy(Result<std::path::PathBuf, String>),
}

/// Runs once: leaving the alternate screen again would move the cursor back over a panic message.
fn restore() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = execute!(stdout(), DisableBracketedPaste, DisableMouseCapture, LeaveAlternateScreen, cursor::Show);
    let _ = disable_raw_mode();
}

/// Puts the terminal back however we leave: return, error or panic.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<Self> {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore(); // first, so the panic message lands on the normal screen
            default_hook(info);
        }));
        enable_raw_mode()?;
        let guard = TerminalGuard;
        execute!(stdout(), EnterAlternateScreen, EnableMouseCapture, EnableBracketedPaste)?;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore();
    }
}

fn spawn_sources(tx: SyncSender<Msg>) -> Result<()> {
    let mut signals = Signals::new([SIGTERM, SIGHUP, SIGINT])?;
    let sig = tx.clone();
    thread::spawn(move || {
        if signals.forever().next().is_some() {
            let _ = sig.send(Msg::Terminate);
        }
    });
    thread::spawn(move || {
        while let Ok(ev) = event::read() {
            if tx.send(Msg::Input(ev)).is_err() {
                return;
            }
        }
        let _ = tx.send(Msg::InputClosed);
    });
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() > 1 || args.first().is_some_and(|a| a.to_string_lossy().starts_with('-')) {
        bail!("usage: bibi [file.py]");
    }
    if !stdout().is_terminal() {
        bail!("bibi needs to run in a terminal");
    }
    let file = args.first().map(PathBuf::from);
    let (tx, rx) = sync_channel(64);
    let mut app = App::new(Rect::default(), file.as_deref(), Clipboard::system(), tx.clone())?;
    let truecolor = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit");
    let theme = Theme { truecolor };

    let guard = TerminalGuard::enter()?;
    let result = catch_unwind(AssertUnwindSafe(|| run(&mut app, theme, tx, rx)));
    drop(guard);
    // `quit` means the user decided about unsaved work; anything else must not lose it.
    if !app.quit && app.doc.buffer.modified() {
        let _ = match app.doc.write_recovery() {
            Ok(p) => writeln!(stderr(), "bibi: unsaved changes were written to {}", p.display()),
            Err(e) => writeln!(stderr(), "bibi: could not rescue unsaved changes: {e:#}"),
        };
    }
    result.unwrap_or_else(|panic| resume_unwind(panic))
}

/// Returns when the user quits, or when the terminal goes away or a signal says stop.
fn run(app: &mut App, theme: Theme, tx: SyncSender<Msg>, rx: Receiver<Msg>) -> Result<()> {
    let mut term = Terminal::new(CrosstermBackend::new(stdout()))?;
    spawn_sources(tx)?;
    while !app.quit {
        term.autoresize()?;
        let size = term.size()?;
        app.size = Rect::new(0, 0, size.width, size.height);
        app.prepare();
        term.draw(|f| ui::draw(f, app, theme))?;
        #[cfg(debug_assertions)]
        if std::env::var_os("BIBI_TEST_PANIC").is_some() && app.doc.buffer.modified() {
            panic!("test panic");
        }
        // Handle a burst as one redraw, but keep drawing if a program never stops printing.
        let start = Instant::now();
        let first = match app.deadline() {
            Some(t) => rx.recv_timeout(t.saturating_duration_since(start)),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut next = match first {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => {
                app.tick();
                None
            }
            Err(e) => return Err(e.into()),
        };
        while let Some(msg) = next {
            match msg {
                Msg::Input(ev) => app.event(ev),
                Msg::InputClosed | Msg::Terminate => return Ok(()),
                other => app.message(other),
            }
            next = if app.quit || start.elapsed() > Duration::from_millis(16) { None } else { rx.try_recv().ok() };
        }
    }
    Ok(())
}
