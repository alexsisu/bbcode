//! Runs a Python program in a pseudo-terminal and keeps what it printed.
use crate::Msg;
use anyhow::{bail, Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, ExitStatus, MasterPty, PtySize};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::{
    env,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{channel, RecvTimeoutError, Sender, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

const SCROLLBACK: usize = 10_000;
const LOG_MAX: usize = 1 << 20;

pub struct Runner {
    id: u64,
    pub script: PathBuf,
    /// Which Python was chosen, for the pane title.
    pub python: String,
    master: Box<dyn MasterPty + Send>,
    input: Sender<Vec<u8>>,
    pid: i32,
    /// Set once the process is reaped; its pid must not be signalled after that.
    done: Arc<AtomicBool>,
    /// Raw recent output, replayed when the pane changes size.
    log: Vec<u8>,
    term: vt100::Parser,
    pub ended: Option<ExitStatus>,
}

struct Python { exe: PathBuf, label: String, venv: Option<PathBuf> }

/// The nearest `.venv` above the script, else the active environment, else PATH.
fn find_python(dir: &Path) -> Result<Python> {
    let home = env::var_os("HOME").map(PathBuf::from);
    for d in dir.ancestors() {
        for name in [".venv", "venv"] {
            let exe = d.join(name).join("bin/python");
            if exe.is_file() {
                return Ok(Python { exe, label: name.into(), venv: Some(d.join(name)) });
            }
        }
        if home.as_deref() == Some(d) {
            break;
        }
    }
    if let Some(v) = env::var_os("VIRTUAL_ENV").map(PathBuf::from) {
        let exe = v.join("bin/python");
        if exe.is_file() {
            let label = v.file_name().unwrap_or_default().to_string_lossy().into_owned();
            return Ok(Python { exe, label, venv: Some(v) });
        }
    }
    let path = env::var_os("PATH").unwrap_or_default();
    for name in ["python3", "python"] {
        if let Some(exe) = env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file()) {
            return Ok(Python { exe, label: name.into(), venv: None });
        }
    }
    bail!("no Python found (looked for .venv, then python3 on PATH)")
}

fn pty_size((rows, cols): (u16, u16)) -> PtySize {
    PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }
}

impl Runner {
    pub fn start(script: &Path, size: (u16, u16), id: u64, tx: SyncSender<Msg>) -> Result<Self> {
        let dir = script.parent().context("the script has no folder")?;
        let python = find_python(dir)?;
        let mut cmd = CommandBuilder::new(&python.exe);
        cmd.arg(script);
        cmd.cwd(dir);
        cmd.env("TERM", "xterm-256color");
        if let Some(v) = &python.venv {
            // What `activate` does, so tools the program starts match its environment.
            cmd.env("VIRTUAL_ENV", v);
            let path = env::var_os("PATH").unwrap_or_default();
            let path = env::join_paths(std::iter::once(v.join("bin")).chain(env::split_paths(&path)))?;
            cmd.env("PATH", path);
        }
        let pair = native_pty_system().openpty(pty_size(size))?;
        let mut child = pair.slave.spawn_command(cmd)
            .with_context(|| format!("cannot start {}", python.exe.display()))?;
        drop(pair.slave); // or the reader would never see the end
        let pid = child.process_id().context("no process id")? as i32;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;

        // Writing can block when the program is not reading, so it gets a thread.
        let (input, keys) = channel::<Vec<u8>>();
        thread::spawn(move || {
            while let Ok(b) = keys.recv() {
                if writer.write_all(&b).and_then(|_| writer.flush()).is_err() {
                    break;
                }
            }
        });
        let chunks = Arc::new(AtomicUsize::new(0));
        let (eof_tx, eof) = channel::<()>();
        let (out, count) = (tx.clone(), chunks.clone());
        thread::spawn(move || {
            let _eof_tx = eof_tx; // dropping it reports the end
            let mut buf = [0; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                // The bounded channel slows the program down rather than filling memory.
                if n == 0 || out.send(Msg::Output(id, buf[..n].to_vec())).is_err() {
                    break;
                }
                count.fetch_add(1, SeqCst);
            }
        });
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        thread::spawn(move || {
            let status = child.wait().unwrap_or_else(|_| ExitStatus::with_exit_code(1));
            flag.store(true, SeqCst);
            // Let the last output through first. A background child may hold the
            // terminal open for ever, so give up once nothing more arrives.
            let mut seen = chunks.load(SeqCst);
            while eof.recv_timeout(Duration::from_millis(200)) == Err(RecvTimeoutError::Timeout) {
                let now = chunks.load(SeqCst);
                if now == seen {
                    break;
                }
                seen = now;
            }
            let _ = tx.send(Msg::Exited(id, status));
        });
        Ok(Runner {
            id, script: script.into(), python: python.label, master: pair.master, input, pid, done,
            log: vec![], term: vt100::Parser::new(size.0, size.1, SCROLLBACK), ended: None,
        })
    }

    pub fn id(&self) -> u64 { self.id }
    pub fn running(&self) -> bool { self.ended.is_none() }
    pub fn screen(&self) -> &vt100::Screen { self.term.screen() }

    pub fn output(&mut self, bytes: &[u8]) {
        self.term.process(bytes);
        self.log.extend_from_slice(bytes);
        if self.log.len() > 2 * LOG_MAX {
            let cut = self.log.len() - LOG_MAX;
            let line = self.log[cut..].iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
            self.log.drain(..cut + line);
        }
    }

    pub fn resize(&mut self, size: (u16, u16)) {
        if size.0 == 0 || size.1 == 0 || self.screen().size() == size {
            return;
        }
        let _ = self.master.resize(pty_size(size));
        // The emulator drops text when it shrinks; replaying re-wraps it instead.
        self.term = vt100::Parser::new(size.0, size.1, SCROLLBACK);
        self.term.process(&self.log);
    }

    pub fn scroll(&mut self, up: isize) {
        let s = self.term.screen_mut();
        s.set_scrollback(s.scrollback().saturating_add_signed(up));
    }

    fn signal(&self, sig: i32) {
        if !self.done.load(SeqCst) {
            // The program leads its own process group, so its children get this too.
            unsafe { libc::killpg(self.pid, sig) };
        }
    }

    /// Ask the program to end, and insist a second later.
    pub fn stop(&self) {
        self.signal(libc::SIGTERM);
        let (pid, done) = (self.pid, self.done.clone());
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            if !done.load(SeqCst) {
                unsafe { libc::killpg(pid, libc::SIGKILL) };
            }
        });
    }

    fn send(&mut self, bytes: Vec<u8>) {
        self.term.screen_mut().set_scrollback(0);
        let _ = self.input.send(bytes);
    }

    pub fn key(&mut self, k: KeyEvent) {
        if let Some(b) = encode(k, self.screen().application_cursor()) {
            self.send(b);
        }
    }

    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        // Drop escapes, so pasted text cannot end the bracketed paste early.
        let text = text.replace('\x1b', "");
        let text = if self.screen().bracketed_paste() { format!("\x1b[200~{text}\x1b[201~") } else { text };
        self.send(text.into_bytes());
    }

    /// The whole printed line at a visible row, even if it wraps.
    pub fn line_at(&self, row: u16) -> String {
        let s = self.screen();
        let (rows, cols) = s.size();
        let mut first = row;
        while first > 0 && s.row_wrapped(first - 1) {
            first -= 1;
        }
        let mut text = String::new();
        for (i, r) in s.rows(0, cols).enumerate().skip(first as usize) {
            text.push_str(&r);
            if i as u16 + 1 >= rows || !s.row_wrapped(i as u16) {
                break;
            }
        }
        text
    }

    pub fn error(&self) -> Option<ErrorAt> {
        find_error(&plain(&self.log), &self.script)
    }

    /// A `File "...", line N` reference in `text`, resolved like the program would.
    pub fn reference(&self, text: &str) -> Option<(PathBuf, usize)> {
        let (p, n) = file_line(text)?;
        let p = same_name(self.script.parent()?, Path::new(p));
        p.is_file().then_some((p, n))
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.signal(libc::SIGTERM);
        let t = Instant::now();
        while !self.done.load(SeqCst) {
            if t.elapsed() > Duration::from_millis(300) {
                self.signal(libc::SIGKILL);
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// What a terminal sends for a key.
fn encode(k: KeyEvent, application: bool) -> Option<Vec<u8>> {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let arrow = |c: char| format!("\x1b{}{c}", if application { 'O' } else { '[' });
    let mut s = match k.code {
        KeyCode::Char(c) if ctrl => match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '[' | '\\' | ']' | '^' | '_') => ((c as u8 & 0x1f) as char).to_string(),
            ' ' | '@' => "\0".into(),
            _ => return None,
        },
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Enter => "\r".into(),
        KeyCode::Tab => "\t".into(),
        KeyCode::BackTab => "\x1b[Z".into(),
        KeyCode::Backspace => "\x7f".into(),
        KeyCode::Esc => "\x1b".into(),
        KeyCode::Up => arrow('A'),
        KeyCode::Down => arrow('B'),
        KeyCode::Right => arrow('C'),
        KeyCode::Left => arrow('D'),
        KeyCode::Home => arrow('H'),
        KeyCode::End => arrow('F'),
        KeyCode::Delete => "\x1b[3~".into(),
        KeyCode::PageUp => "\x1b[5~".into(),
        KeyCode::PageDown => "\x1b[6~".into(),
        _ => return None,
    };
    if k.modifiers.contains(KeyModifiers::ALT) {
        s.insert(0, '\x1b');
    }
    Some(s.into_bytes())
}

/// Where a program failed. `line` counts from 1.
#[derive(Clone, Debug, PartialEq)]
pub struct ErrorAt { pub path: PathBuf, pub line: usize, pub text: String }

fn file_line(s: &str) -> Option<(&str, usize)> {
    let (_, rest) = s.split_once("File \"")?;
    let (path, rest) = rest.split_once("\", line ")?;
    let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    Some((path, rest[..digits].parse().ok()?))
}

/// Python may report a path with symlinks resolved. Name files below `dir` the way we do.
fn same_name(dir: &Path, p: &Path) -> PathBuf {
    let p = dir.join(p);
    if p.starts_with(dir) {
        return p;
    }
    let real = dir.canonicalize().ok().zip(p.canonicalize().ok());
    match real.as_ref().and_then(|(d, p)| p.strip_prefix(d).ok()) {
        Some(rest) => dir.join(rest),
        None => p,
    }
}

/// The deepest frame of the last traceback that is the user's own code.
fn find_error(out: &str, script: &Path) -> Option<ErrorAt> {
    let dir = script.parent()?;
    // A syntax error in the script itself has no "Traceback" header.
    let start = out.rfind("Traceback (most recent call last)").unwrap_or(0);
    let lines: Vec<&str> = out[start..].lines().collect();
    let frames: Vec<(usize, PathBuf, usize)> = lines.iter().enumerate()
        .filter_map(|(i, l)| file_line(l).map(|(p, n)| (i, same_name(dir, Path::new(p)), n)))
        .filter(|(_, p, _)| p.is_file())
        .collect();
    let own = |p: &Path| {
        let library = ["site-packages", ".venv", "venv"];
        p.starts_with(dir) && !p.components().any(|c| library.iter().any(|l| c.as_os_str() == *l))
    };
    let last = frames.last()?.0;
    let (_, path, line) = frames.iter().rev().find(|(_, p, _)| own(p)).or(frames.last())?.clone();
    let text = lines[last + 1..].iter()
        .find(|l| l.starts_with(|c: char| c.is_alphabetic() || c == '_'))?
        .trim_end().to_string();
    Some(ErrorAt { path, line, text })
}

/// Terminal output without escape sequences (Python colours its tracebacks).
fn plain(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars();
    while let Some(c) = it.next() {
        if c != '\x1b' {
            if c == '\n' || c == '\t' || !c.is_control() {
                out.push(c);
            }
            continue;
        }
        match it.next() {
            Some('[') => { it.find(|c| ('@'..='~').contains(c)); }
            Some(']') => {
                while let Some(c) = it.next() {
                    if c == '\x07' { break; }
                    if c == '\x1b' { it.next(); break; }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_is_the_users_own_deepest_frame() {
        let d = tempfile::tempdir().unwrap();
        let d = d.path();
        std::fs::create_dir_all(d.join(".venv/site-packages")).unwrap();
        for f in ["main.py", "help.py", ".venv/site-packages/lib.py"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let p = |f: &str| d.join(f).display().to_string();
        let out = format!(
            "Traceback (most recent call last):\n  File \"{0}\", line 1, in <module>\nKeyError: 1\n\nDuring handling:\n\n\
             \x1b[1mTraceback (most recent call last):\r\n  File \x1b[35m\"{0}\"\x1b[0m, line \x1b[35m9\x1b[0m, in <module>\r\n    go()\r\n  \
             File \"{1}\", line 4, in go\n    lib()\n    ~~~^^\n  File \"{2}\", line 7, in lib\n  File \"<string>\", line 1\n\
             \x1b[1;35mValueError\x1b[0m: bad\nmore\n", p("main.py"), p("help.py"), p(".venv/site-packages/lib.py"));
        let e = find_error(&plain(out.as_bytes()), &d.join("main.py")).unwrap();
        assert_eq!(e, ErrorAt { path: d.join("help.py"), line: 4, text: "ValueError: bad".into() });
        let syntax = format!("  File \"{}\", line 3\n    x = = 1\n        ^\nSyntaxError: invalid syntax\n", p("main.py"));
        let e = find_error(&syntax, &d.join("main.py")).unwrap();
        assert_eq!((e.line, e.text.as_str()), (3, "SyntaxError: invalid syntax"));
        assert_eq!(find_error("all good", &d.join("main.py")), None);
    }

    #[test]
    fn nearest_venv_wins() {
        let d = tempfile::tempdir().unwrap();
        let deep = d.path().join("proj/src/pkg");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::create_dir_all(d.path().join("proj/.venv/bin")).unwrap();
        std::fs::write(d.path().join("proj/.venv/bin/python"), "").unwrap();
        let p = find_python(&deep).unwrap();
        assert_eq!((p.exe, p.label.as_str()), (d.path().join("proj/.venv/bin/python"), ".venv"));
    }

    #[test]
    fn keys_encode_like_a_terminal() {
        let e = |c, m| encode(KeyEvent::new(c, m), false).unwrap();
        assert_eq!(e(KeyCode::Char('c'), KeyModifiers::CONTROL), b"\x03");
        assert_eq!(e(KeyCode::Up, KeyModifiers::NONE), b"\x1b[A");
        assert_eq!(e(KeyCode::Char('é'), KeyModifiers::NONE), "é".as_bytes());
    }
}
