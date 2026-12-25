//! Dialog boxes: optional text, input fields, a file list, a checkbox and buttons.
use crate::debugger::Begin;
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Position, Rect},
};
use std::path::{Path, PathBuf};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// What to carry on with once unsaved work has been dealt with.
#[derive(Clone, Debug, PartialEq)]
pub enum Then { Exit, New, Open(PathBuf), OpenAt(PathBuf, usize), Run, Debug(Begin) }

#[derive(Clone, Debug, PartialEq)]
pub enum FormKind {
    Info,
    Open,
    SaveAs(Option<Then>),
    /// Save over a file that exists (`Some`) or that changed on disk (`None`).
    Overwrite(Option<PathBuf>, Option<Then>),
    Unsaved(Then),
    StopAndExit,
    Watch,
    /// Offer to download the debugger, then begin.
    GetDebugpy(Begin),
    Find,
    Replace,
    Goto,
}

#[derive(Debug, Default)]
pub struct Input {
    pub text: String,
    cursor: usize,
    /// Prefilled: the first typed character replaces everything.
    pub fresh: bool,
}

impl Input {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Input { cursor: text.len(), fresh: !text.is_empty(), text }
    }

    pub fn insert(&mut self, s: &str) {
        if self.fresh {
            *self = Input::default();
        }
        let s: String = s.lines().next().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
    }

    fn prev(&self) -> usize {
        self.text[..self.cursor].grapheme_indices(true).last().map_or(0, |(i, _)| i)
    }
    fn next(&self) -> usize {
        self.cursor + self.text[self.cursor..].graphemes(true).next().map_or(0, str::len)
    }

    /// Returns whether the key was used.
    fn key(&mut self, k: KeyEvent) -> bool {
        match k.code {
            KeyCode::Char(c) if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                self.insert(c.encode_utf8(&mut [0; 4]))
            }
            KeyCode::Backspace | KeyCode::Delete if self.fresh => *self = Input::default(),
            KeyCode::Backspace => {
                let p = self.prev();
                self.text.replace_range(p..self.cursor, "");
                self.cursor = p;
            }
            KeyCode::Delete => {
                let n = self.next();
                self.text.replace_range(self.cursor..n, "");
            }
            KeyCode::Left => self.cursor = self.prev(),
            KeyCode::Right => self.cursor = self.next(),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            _ => return false,
        }
        self.fresh = false;
        true
    }

    /// The part that fits in `width` columns, and the cursor's column within it.
    pub fn view(&self, width: usize) -> (&str, usize) {
        let mut start = 0;
        while self.text[start..self.cursor].width() >= width.max(1) {
            start += self.text[start..].graphemes(true).next().map_or(1, str::len);
        }
        (&self.text[start..], self.text[start..self.cursor].width())
    }
}

/// Folder listing for the Open dialog, narrowed by what has been typed.
#[derive(Debug)]
pub struct Files {
    pub dir: PathBuf,
    all: Vec<String>,
    pub shown: Vec<String>,
    /// What Enter will open; `None` means the typed name itself.
    pub selected: Option<usize>,
}

impl Files {
    pub fn new(dir: PathBuf) -> std::io::Result<Self> {
        let (mut dirs, mut files) = (vec![], vec![]);
        for e in std::fs::read_dir(&dir)?.flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            if name.starts_with('.') || name.chars().any(char::is_control) {
                continue;
            }
            if e.path().is_dir() {
                dirs.push(name + "/");
            } else if [".py", ".pyw", ".pyi"].iter().any(|x| name.ends_with(x)) {
                files.push(name);
            }
        }
        dirs.sort_by_key(|n| n.to_lowercase());
        files.sort_by_key(|n| n.to_lowercase());
        // Python files first: they are what you came for.
        let mut all = files;
        all.extend(dirs);
        if dir.parent().is_some() {
            all.push("../".into());
        }
        let mut f = Files { dir, all, shown: vec![], selected: None };
        f.filter("");
        Ok(f)
    }

    fn filter(&mut self, typed: &str) {
        let t = typed.to_lowercase();
        self.shown = self.all.iter().filter(|n| n.to_lowercase().contains(&t)).cloned().collect();
        let names_a_file = !typed.is_empty() && (typed.ends_with(".py") || resolve(&self.dir, typed).exists());
        self.selected = (!names_a_file && !self.shown.is_empty()).then_some(0);
    }

    fn step(&mut self, d: isize) {
        if !self.shown.is_empty() {
            let last = self.shown.len() - 1;
            self.selected = Some(self.selected.map_or(0, |s| s.saturating_add_signed(d).min(last)));
        }
    }

    pub fn picked(&self, typed: &str) -> PathBuf {
        match self.selected.and_then(|i| self.shown.get(i)) {
            Some(n) if n == "../" => self.dir.parent().unwrap_or(&self.dir).to_path_buf(),
            Some(n) => self.dir.join(n.trim_end_matches('/')),
            None => resolve(&self.dir, typed),
        }
    }
}

/// A typed path: relative to `dir`, with a leading `~/` expanded.
pub fn resolve(dir: &Path, typed: &str) -> PathBuf {
    match (typed.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => dir.join(typed),
    }
}

#[derive(Debug)]
pub struct Form {
    pub kind: FormKind,
    pub title: &'static str,
    pub body: Vec<String>,
    pub fields: Vec<(&'static str, Input)>,
    pub files: Option<Files>,
    /// "Match case", where it applies.
    pub case: Option<bool>,
    pub buttons: &'static [&'static str],
    /// Index over fields, then the checkbox, then buttons.
    pub focus: usize,
}

#[derive(Debug, PartialEq)]
pub enum Outcome { Stay, Cancel, Press(usize) }

pub struct FormLayout {
    pub outer: Rect,
    pub body: Rect,
    pub fields: Vec<Rect>,
    pub files: Rect,
    pub case: Rect,
    pub buttons: Vec<Rect>,
}

impl Form {
    pub fn new(kind: FormKind, title: &'static str, buttons: &'static [&'static str]) -> Self {
        Form { kind, title, body: vec![], fields: vec![], files: None, case: None, buttons, focus: 0 }
    }

    pub fn text(&self, i: usize) -> &str {
        &self.fields[i].1.text
    }

    fn stops(&self) -> usize {
        self.fields.len() + self.case.is_some() as usize + self.buttons.len()
    }
    pub fn case_focused(&self) -> bool {
        self.case.is_some() && self.focus == self.fields.len()
    }
    pub fn focused_button(&self) -> Option<usize> {
        self.focus.checked_sub(self.fields.len() + self.case.is_some() as usize)
    }

    fn press(&self, i: usize) -> Outcome {
        if self.buttons[i] == "Cancel" { Outcome::Cancel } else { Outcome::Press(i) }
    }

    fn typed(&mut self) {
        if let Some(f) = &mut self.files {
            f.filter(&self.fields[0].1.text);
        }
    }

    pub fn paste(&mut self, s: &str) {
        if let Some((_, input)) = self.fields.get_mut(self.focus) {
            input.insert(s);
            self.typed();
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> Outcome {
        let n = self.stops();
        let button = self.focused_button();
        match k.code {
            KeyCode::Esc => return Outcome::Cancel,
            KeyCode::Enter => return self.press(button.unwrap_or(0)),
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown if self.files.is_some() => {
                let d = match k.code { KeyCode::Up => -1, KeyCode::Down => 1, KeyCode::PageUp => -8, _ => 8 };
                self.scroll(d);
            }
            KeyCode::Tab | KeyCode::Down => self.focus = (self.focus + 1) % n,
            KeyCode::BackTab | KeyCode::Up => self.focus = (self.focus + n - 1) % n,
            _ if self.focus < self.fields.len() => {
                let input = &mut self.fields[self.focus].1;
                let before = input.text.clone();
                input.key(k);
                if input.text != before {
                    self.typed();
                }
            }
            KeyCode::Char(' ') if self.case_focused() => self.case = self.case.map(|c| !c),
            KeyCode::Char(' ') => return self.press(button.unwrap_or(0)),
            KeyCode::Right => self.focus = (self.focus + 1) % n,
            KeyCode::Left => self.focus = (self.focus + n - 1) % n,
            KeyCode::Char(c) => {
                if let Some(i) = self.buttons.iter().position(|b| b.starts_with(c.to_ascii_uppercase())) {
                    return self.press(i);
                }
            }
            _ => {}
        }
        Outcome::Stay
    }

    pub fn scroll(&mut self, d: isize) {
        if let Some(f) = &mut self.files {
            f.step(d);
        }
    }

    pub fn click(&mut self, at: Position, area: Rect) -> Outcome {
        let l = self.layout(area);
        if let Some(i) = l.buttons.iter().position(|r| r.contains(at)) {
            return self.press(i);
        }
        if let Some(i) = l.fields.iter().position(|r| r.contains(at)) {
            self.focus = i;
        } else if l.case.contains(at) {
            self.case = self.case.map(|c| !c);
        } else if l.files.contains(at) {
            let first = self.first_file(l.files.height as usize);
            if let Some(f) = &mut self.files {
                let i = first + (at.y - l.files.y) as usize;
                if i < f.shown.len() {
                    if f.selected == Some(i) {
                        return Outcome::Press(0); // second click opens
                    }
                    f.selected = Some(i);
                }
            }
        }
        Outcome::Stay
    }

    /// First listed file, keeping the selected one in view.
    pub fn first_file(&self, height: usize) -> usize {
        let selected = self.files.as_ref().and_then(|f| f.selected).unwrap_or(0);
        (selected + 1).saturating_sub(height)
    }

    pub fn layout(&self, area: Rect) -> FormLayout {
        let label = self.fields.iter().map(|(l, _)| l.len() as u16 + 1).max().unwrap_or(0);
        let buttons_w: u16 = self.buttons.iter().map(|b| b.len() as u16 + 6).sum();
        let body_w = self.body.iter().map(|b| b.width() as u16).max().unwrap_or(0);
        let min = if self.fields.is_empty() { 0 } else { 56 };
        let w = (body_w.max(buttons_w).max(min) + 4).min(area.width);
        let gap = !self.body.is_empty() as u16;
        let fixed = self.body.len() as u16 + gap + self.fields.len() as u16 + self.case.is_some() as u16
            + !self.fields.is_empty() as u16 + 3;
        let files_h = if self.files.is_some() { 10.min(area.height.saturating_sub(fixed)) } else { 0 };
        let h = (fixed + files_h).min(area.height);
        let x = area.x + (area.width - w) / 2;
        // Search dialogs sit low so the match stays visible above them.
        let y = if matches!(self.kind, FormKind::Find | FormKind::Replace) {
            area.bottom() - h
        } else {
            area.y + (area.height - h) / 2
        };
        let outer = Rect::new(x, y, w, h);
        let mut row = y + 1;
        let mut take = |n: u16| {
            let r = Rect::new(x + 2, row, w - 4, n).intersection(outer);
            row += n;
            r
        };
        let body = take(self.body.len() as u16);
        let fields = self.fields.iter().map(|_| {
            let r = take(1);
            Rect { x: r.x + label, width: r.width - label, ..r }
        }).collect();
        let files = take(files_h);
        let case = take(self.case.is_some() as u16);
        let mut bx = x + (w.saturating_sub(buttons_w)) / 2 + 1;
        let buttons = self.buttons.iter().map(|b| {
            let r = Rect::new(bx, outer.bottom() - 2, b.len() as u16 + 4, 1).intersection(outer);
            bx += b.len() as u16 + 6;
            r
        }).collect();
        FormLayout { outer, body, fields, files, case, buttons }
    }
}
