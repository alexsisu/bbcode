//! User settings: `key = "value"` lines in ~/.config/bbcode/config.toml.
use crate::ui::theme::ThemeName;
use std::{env, fs, path::PathBuf};

#[derive(Debug)]
pub struct Settings {
    /// `None` keeps settings in memory only.
    file: Option<PathBuf>,
    pub theme: ThemeName,
    /// Command lines from `service.NAME = "..."`.
    pub services: Vec<String>,
}

/// Split `key = value  # comment`. Quoted values may contain `#`, and `\"` in double quotes.
fn parse(line: &str) -> Option<(&str, String)> {
    let (key, v) = line.split_once('=')?;
    let v = v.trim();
    let quote = v.chars().next().filter(|c| matches!(c, '"' | '\''));
    let Some(q) = quote else { return Some((key.trim(), v.split('#').next()?.trim().into())) };
    let mut out = String::new();
    let mut it = v[1..].chars();
    while let Some(c) = it.next() {
        match c {
            c if c == q => break,
            '\\' if q == '"' => match it.next() {
                Some(e @ ('"' | '\\')) => out.push(e),
                other => {
                    out.push('\\');
                    out.extend(other);
                }
            },
            c => out.push(c),
        }
    }
    Some((key.trim(), out))
}

fn value(line: &str, key: &str) -> Option<String> {
    parse(line).filter(|(k, _)| *k == key).map(|(_, v)| v)
}

impl Settings {
    pub fn load() -> Self {
        let base = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
        Self::from_file(base.map(|b| b.join("bbcode/config.toml")))
    }

    pub fn from_file(file: Option<PathBuf>) -> Self {
        let text = file.as_ref().and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
        let theme = text.lines().find_map(|l| value(l, "theme")).and_then(|v| ThemeName::from_id(&v));
        let services = text.lines()
            .filter_map(parse)
            .filter(|(k, v)| k.starts_with("service.") && !v.is_empty())
            .map(|(_, v)| v)
            .collect();
        Settings { file, services, theme: theme.unwrap_or(ThemeName::Terminal) }
    }

    /// Write the current values, leaving every other line of the file alone.
    pub fn save(&self) -> std::io::Result<()> {
        let Some(file) = &self.file else { return Ok(()) };
        let new = format!("theme = \"{}\"", self.theme.id());
        let old = match fs::read_to_string(file) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let mut lines: Vec<&str> = old.lines().collect();
        match lines.iter().position(|l| value(l, "theme").is_some()) {
            Some(i) => lines[i] = &new,
            None => lines.insert(0, &new), // before any [section]
        }
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, lines.join("\n") + "\n")
    }
}

#[test]
fn settings_keep_other_lines() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("bbcode/config.toml");
    let mut s = Settings::from_file(Some(f.clone()));
    assert_eq!(s.theme, ThemeName::Terminal);
    s.theme = ThemeName::Commander;
    s.save().unwrap();
    fs::write(&f, "# mine\ntheme = \"mc\" # nice\nfuture = 1\nservice.x = \"my tool\"\n").unwrap();
    s = Settings::from_file(Some(f.clone()));
    assert_eq!(s.theme, ThemeName::Commander);
    assert_eq!(s.services, ["my tool"]);
    s.theme = ThemeName::Borland;
    s.save().unwrap();
    assert_eq!(fs::read_to_string(&f).unwrap(), "# mine\ntheme = \"borland\"\nfuture = 1\nservice.x = \"my tool\"\n");
}

#[test]
fn quoted_values() {
    let v = |l| value(l, "k").unwrap();
    assert_eq!(v(r##"k = "tool --tag '#1' \"a b\"" # note"##), r##"tool --tag '#1' "a b""##);
    assert_eq!(v(r"k = 'grep \d # x'"), r"grep \d # x");
    assert_eq!(v("k = plain # note"), "plain");
}
