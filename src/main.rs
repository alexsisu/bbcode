mod app;
mod command;
mod ui;
#[cfg(test)]
mod tests;

use anyhow::{bail, Result};
use app::App;
use ratatui::{
    backend::CrosstermBackend,
    crossterm::{
        cursor,
        event::{self, DisableMouseCapture, EnableMouseCapture, Event},
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    },
    layout::Rect,
    Terminal,
};
use signal_hook::{consts::{SIGHUP, SIGINT, SIGTERM}, iterator::Signals};
use std::{
    io::{stdout, IsTerminal},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Sender},
    },
    thread,
};
use ui::Theme;

/// Everything that can wake the UI. Program output and debugger messages will join here.
enum Msg {
    Input(Event),
    InputClosed,
    Terminate,
}

/// Runs once: leaving the alternate screen again would move the cursor back over a panic message.
fn restore() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = execute!(stdout(), DisableMouseCapture, LeaveAlternateScreen, cursor::Show);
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
        execute!(stdout(), EnterAlternateScreen, EnableMouseCapture)?;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore();
    }
}

fn spawn_sources(tx: Sender<Msg>) -> Result<()> {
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
    let mut app = App::new(Rect::default(), file.as_deref())?;
    let truecolor = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit");
    let theme = Theme { truecolor };

    let _guard = TerminalGuard::enter()?;
    let mut term = Terminal::new(CrosstermBackend::new(stdout()))?;
    let size = term.size()?;
    app.size = Rect::new(0, 0, size.width, size.height);
    let (tx, rx) = channel();
    spawn_sources(tx)?;

    while !app.quit {
        term.draw(|f| {
            app.size = f.area();
            ui::draw(f, &app, theme)
        })?;
        #[cfg(debug_assertions)]
        if std::env::var_os("BIBI_TEST_PANIC").is_some() {
            panic!("test panic");
        }
        // Handle a burst (held key, mouse drag) as one redraw.
        let mut next = Some(rx.recv()?);
        while let Some(msg) = next {
            match msg {
                Msg::Input(ev) => app.event(ev),
                Msg::InputClosed | Msg::Terminate => app.quit = true,
            }
            next = rx.try_recv().ok();
        }
    }
    Ok(())
}
