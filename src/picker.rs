//! A search box over a list: type to narrow, Enter to choose. Used for files and themes.
use crate::form::Input;
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Position, Rect},
};

const SHOWN_MAX: usize = 200;

/// `K` says what is being picked.
pub struct Picker<K> {
    pub kind: K,
    pub title: &'static str,
    pub input: Input,
    items: Vec<String>,
    /// Indices into `items`, best match first.
    shown: Vec<usize>,
    pub selected: usize,
    pub total: usize,
    pub loading: bool,
}

#[derive(Debug, PartialEq)]
pub enum Picked { Stay, Moved, Cancel, Item(usize) }

impl<K> Picker<K> {
    pub fn new(kind: K, title: &'static str, items: Vec<String>) -> Self {
        let mut p = Picker {
            kind, title, input: Input::default(), items, shown: vec![], selected: 0, total: 0, loading: false,
        };
        p.filter();
        p
    }

    pub fn item(&self, i: usize) -> &str { &self.items[i] }
    pub fn current(&self) -> Option<usize> { self.shown.get(self.selected).copied() }
    pub fn rows(&self) -> impl Iterator<Item = &str> { self.shown.iter().map(|&i| self.items[i].as_str()) }

    pub fn select_item(&mut self, i: usize) {
        self.selected = self.shown.iter().position(|&s| s == i).unwrap_or(0);
    }

    /// More items arrived; keep the same one selected if the user has moved to it.
    pub fn add(&mut self, more: Vec<String>) {
        let keep = self.current().filter(|_| self.selected > 0);
        self.items.extend(more);
        self.filter();
        if let Some(i) = keep {
            self.select_item(i);
        }
    }

    fn filter(&mut self) {
        let query: Vec<char> = self.input.text.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
        let mut hits: Vec<(i32, usize)> =
            self.items.iter().enumerate().filter_map(|(i, s)| Some((score(s, &query)?, i))).collect();
        self.total = hits.len();
        if !query.is_empty() {
            hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| self.items[a.1].cmp(&self.items[b.1])));
        }
        self.shown = hits.into_iter().take(SHOWN_MAX).map(|h| h.1).collect();
        self.selected = 0;
    }

    pub fn paste(&mut self, s: &str) {
        self.input.insert(s);
        self.filter();
    }

    pub fn step(&mut self, d: isize) -> Picked {
        self.selected = self.selected.saturating_add_signed(d).min(self.shown.len().saturating_sub(1));
        Picked::Moved
    }

    pub fn key(&mut self, k: KeyEvent) -> Picked {
        match k.code {
            KeyCode::Esc => Picked::Cancel,
            KeyCode::Enter => self.current().map_or(Picked::Stay, Picked::Item),
            KeyCode::Up => self.step(-1),
            KeyCode::Down => self.step(1),
            KeyCode::PageUp => self.step(-10),
            KeyCode::PageDown => self.step(10),
            _ => {
                let before = self.input.text.clone();
                self.input.key(k);
                if self.input.text == before {
                    return Picked::Stay;
                }
                self.filter();
                Picked::Moved
            }
        }
    }

    pub fn click(&mut self, at: Position, area: Rect) -> Picked {
        let (outer, _, list) = self.layout(area);
        if list.contains(at) {
            let i = self.first(list.height as usize) + (at.y - list.y) as usize;
            if let Some(&item) = self.shown.get(i) {
                return Picked::Item(item);
            }
        }
        if outer.contains(at) { Picked::Stay } else { Picked::Cancel }
    }

    /// First visible row, keeping the selection in view.
    pub fn first(&self, height: usize) -> usize {
        (self.selected + 1).saturating_sub(height)
    }

    /// The box, its search field and its list.
    pub fn layout(&self, area: Rect) -> (Rect, Rect, Rect) {
        let w = 72.min(area.width);
        let h = 18.min(area.height);
        let outer = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 4, w, h);
        let inner = Rect::new(outer.x + 2, outer.y + 1, w.saturating_sub(4), h.saturating_sub(2));
        (outer, Rect { height: 1, ..inner }, Rect { y: inner.y + 1, height: inner.height.saturating_sub(1), ..inner })
    }
}

/// How well `query` (lower case) matches a name or path, if its letters appear in order.
/// Matches in the file name, at word starts and in a row count most.
fn score(item: &str, query: &[char]) -> Option<i32> {
    let chars: Vec<char> = item.chars().collect();
    let name = chars.iter().rposition(|&c| c == '/').map_or(0, |i| i + 1);
    // Prefer to match inside the file name; fall back to the whole path.
    let (s, base) = match run(&chars, name, query) {
        Some(s) => (s, 1000),
        None => (run(&chars, 0, query)?, 0),
    };
    Some(base + s - chars.len() as i32 / 4)
}

fn run(chars: &[char], from: usize, query: &[char]) -> Option<i32> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    // A straight substring beats scattered letters.
    if !query.is_empty() {
        let hit = (from..chars.len()).find(|&i| {
            chars.len() - i >= query.len() && query.iter().zip(&chars[i..]).all(|(q, c)| *q == lower(*c))
        });
        if let Some(i) = hit {
            return Some(500 + if i == from { 100 } else { 0 });
        }
    }
    let (mut total, mut at, mut last) = (0, from, None);
    for &q in query {
        let i = (at..chars.len()).find(|&i| lower(chars[i]) == q)?;
        let start = i == from || !chars[i - 1].is_alphanumeric() || (chars[i].is_uppercase() && chars[i - 1].is_lowercase());
        total += if last == Some(i.wrapping_sub(1)) { 8 } else { 0 } + if start { 10 } else { 0 } - ((i - at) as i32).min(5);
        last = Some(i);
        at = i + 1;
    }
    Some(total)
}

#[test]
fn best_matches_come_first() {
    let files = ["src/app/mod.rs", "docs/remodel.md", "models/user.py", "user_model_test.py", "x/um/other.py"];
    let mut p = Picker::new((), "", files.map(String::from).to_vec());
    assert_eq!(p.rows().count(), 5);
    p.paste("user");
    assert_eq!(p.rows().collect::<Vec<_>>(), ["models/user.py", "user_model_test.py"]);
    p.input = Input::default();
    p.paste("umt");
    assert_eq!(p.rows().next(), Some("user_model_test.py"));
    p.input = Input::default();
    p.paste("models/us");
    assert_eq!(p.rows().next(), Some("models/user.py"));
    p.paste("zzz");
    assert_eq!((p.current(), p.total), (None, 0));
}
