mod app;
mod clipboard;
mod command;
mod editor;
mod form;
mod packages;
mod picker;
mod project;
mod run;
mod services;
mod settings;
mod ui;
mod workspace;

use anyhow::{bail, Result};
use app::App;
use clipboard::Clipboard;
use command::Cmd;
use portable_pty::ExitStatus;
use ratatui::{
    backend::CrosstermBackend,
    crossterm::{
        cursor,
        event::{self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyboardEnhancementFlags,
            PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags},
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement, EnterAlternateScreen, LeaveAlternateScreen},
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
use settings::Settings;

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
    Answer { id: u64, rank: usize, answer: services::Answer },
    /// Files found by the search with this number, and whether that was all.
    Files(u64, Vec<String>, bool),
}

static ENHANCED_KEYS: AtomicBool = AtomicBool::new(false);

/// Runs once: leaving the alternate screen again would move the cursor back over a panic message.
fn restore() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    if ENHANCED_KEYS.load(Ordering::SeqCst) {
        let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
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
        // Lets Ctrl+Shift+R and friends through, where the terminal supports it.
        if matches!(supports_keyboard_enhancement(), Ok(true)) {
            ENHANCED_KEYS.store(true, Ordering::SeqCst);
            execute!(stdout(), PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
        }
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
        bail!("usage: bbcode [file.py | folder]");
    }
    if !stdout().is_terminal() {
        bail!("bbcode needs to run in a terminal");
    }
    // A folder is browsed; a file is edited, within the current folder if it is in there.
    let here = std::env::current_dir()?;
    let arg = args.first().map(std::path::absolute).transpose()?;
    let (root, file): (PathBuf, Option<PathBuf>) = match arg {
        None => (here, None),
        Some(p) if p.is_dir() => (p, None),
        Some(p) if p.starts_with(&here) => (here, Some(p)),
        Some(p) => (p.parent().unwrap_or(&here).into(), Some(p)),
    };
    let truecolor = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit");
    let (tx, rx) = sync_channel(64);
    let mut app = App::new(Rect::default(), root, file.as_deref(), Clipboard::system(), Settings::load(), truecolor, tx.clone())?;

    app.start_services();
    if file.is_none() {
        app.run(Cmd::Navigator);
    }
    let guard = TerminalGuard::enter()?;
    let result = catch_unwind(AssertUnwindSafe(|| run(&mut app, tx, rx)));
    drop(guard);
    // `quit` means the user decided about unsaved work; anything else must not lose it.
    if !app.quit {
        for doc in app.files.iter().filter(|d| d.buffer.modified()) {
            let _ = match doc.write_recovery() {
                Ok(p) => writeln!(stderr(), "bbcode: unsaved changes were written to {}", p.display()),
                Err(e) => writeln!(stderr(), "bbcode: could not rescue {}: {e:#}", doc.name()),
            };
        }
    }
    result.unwrap_or_else(|panic| resume_unwind(panic))
}

/// Returns when the user quits, or when the terminal goes away or a signal says stop.
fn run(app: &mut App, tx: SyncSender<Msg>, rx: Receiver<Msg>) -> Result<()> {
    let mut term = Terminal::new(CrosstermBackend::new(stdout()))?;
    spawn_sources(tx)?;
    while !app.quit {
        term.autoresize()?;
        let size = term.size()?;
        app.event(Event::Resize(size.width, size.height));
        app.prepare();
        term.draw(|f| ui::draw(f, app))?;
        #[cfg(debug_assertions)]
        if std::env::var_os("BBCODE_TEST_PANIC").is_some() && app.files.doc().buffer.modified() {
            panic!("test panic");
        }
        if !step(app, &rx)? {
            return Ok(());
        }
    }
    Ok(())
}

/// Wait until something happens and handle it. False if the IDE has to end.
fn step(app: &mut App, rx: &Receiver<Msg>) -> Result<bool> {
    let start = Instant::now();
    let first = match app.deadline() {
        // Checked first, or a program that never stops printing would put it off for ever.
        Some(t) if t <= start => Err(RecvTimeoutError::Timeout),
        Some(t) => rx.recv_timeout(t - start),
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
    // Handle a burst as one redraw, but keep drawing if messages never stop.
    while let Some(msg) = next {
        match msg {
            Msg::InputClosed | Msg::Terminate => return Ok(false),
            m => app.message(m),
        }
        next = if app.quit || start.elapsed() > Duration::from_millis(16) { None } else { rx.try_recv().ok() };
    }
    Ok(true)
}
