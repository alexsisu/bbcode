//! Copy and paste, shared with the system where possible.
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[derive(Clone, Copy, PartialEq)]
enum System {
    /// Only inside the IDE (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    None,
    /// macOS pbcopy / pbpaste.
    Mac,
    /// Ask the terminal to copy. Reading back is not possible; terminal paste still works.
    Osc52,
}

pub struct Clipboard { text: String, system: System }

impl Clipboard {
    pub fn system() -> Self {
        let remote = std::env::var_os("SSH_TTY").is_some();
        let system = if cfg!(target_os = "macos") && !remote { System::Mac } else { System::Osc52 };
        Clipboard { text: String::new(), system }
    }

    #[cfg(test)]
    pub fn private() -> Self {
        Clipboard { text: String::new(), system: System::None }
    }

    pub fn copy(&mut self, text: String) {
        match self.system {
            System::None => {}
            System::Mac => {
                if pbcopy(&text).is_err() {
                    self.system = System::Osc52;
                }
            }
            System::Osc52 => {
                let mut out = std::io::stdout();
                let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
                let _ = out.flush();
            }
        }
        self.text = text;
    }

    pub fn paste(&self) -> String {
        if self.system == System::Mac {
            let out = Command::new("pbpaste").env("LC_CTYPE", "UTF-8").stderr(Stdio::null()).output();
            if let Ok(out) = out {
                return String::from_utf8_lossy(&out.stdout).into_owned();
            }
        }
        self.text.clone()
    }
}

fn pbcopy(text: &str) -> std::io::Result<()> {
    let mut p = Command::new("pbcopy")
        .env("LC_CTYPE", "UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut i) = p.stdin.take() {
        i.write_all(text.as_bytes())?;
    }
    p.wait().map(|_| ())
}

fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = u32::from_be_bytes([0, c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)]);
        for i in 0..4 {
            s.push(if i <= c.len() { ABC[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    s
}

#[test]
fn base64_pads() {
    assert_eq!([base64(b""), base64(b"a"), base64(b"ab"), base64(b"abc")], ["", "YQ==", "YWI=", "YWJj"]);
}
