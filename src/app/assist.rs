//! Completion popup and go-to-definition, on top of the services.
use super::*;
use std::collections::HashSet;

/// Suggestions for the word that starts at `start`.
pub struct Completion {
    id: u64,
    doc: u64,
    start: Pos,
    prefix: String,
    /// Best service first.
    items: Vec<(usize, Item)>,
    pub shown: Vec<usize>,
    pub selected: usize,
    /// The user has moved in the list.
    moved: bool,
}

/// A definition being looked for, and where the user was when asking.
pub struct Lookup {
    pub id: u64,
    from: (u64, u64, Pos, Pane),
    /// Services that have not answered yet.
    waiting: usize,
    /// Best service that could not work, and why.
    failed: Option<(usize, String)>,
}

const POPUP_ROWS: u16 = 8;

impl Completion {
    pub fn rows(&self) -> impl Iterator<Item = &Item> { self.shown.iter().map(|&i| &self.items[i].1) }

    fn filter(&mut self) {
        let p = self.prefix.to_lowercase();
        let mut shown: Vec<usize> = vec![];
        let mut seen = HashSet::new();
        for (i, (_, item)) in self.items.iter().enumerate() {
            let fits = item.label.to_lowercase().starts_with(&p) && item.label != self.prefix;
            if fits && seen.insert(item.label.as_str()) {
                shown.push(i);
            }
        }
        // Same capitals as typed come first; private names only lead if asked for.
        shown.sort_by_key(|&i| {
            let l = &self.items[i].1.label;
            (!l.starts_with(&self.prefix), l.starts_with('_') && !p.starts_with('_'))
        });
        self.shown = shown;
        self.selected = 0;
        self.moved = false;
    }

    /// First visible row.
    pub fn first(&self, height: usize) -> usize { (self.selected + 1).saturating_sub(height) }
}

impl App {
    /// Smart service first, then the user's own, then plain words.
    pub fn start_services(&mut self) {
        self.services.clear();
        self.lookup = None; // its answers will not come
        if let Some(python) = pythons_on_path().into_iter().next() {
            self.services.push(Box::new(Process::jedi(python, JEDI.installed())));
        }
        for line in &self.settings.services {
            self.services.push(Box::new(Process::shell(line)));
        }
        self.services.push(Box::new(Words));
    }

    fn ask(&mut self, what: Request) -> u64 {
        self.requests += 1;
        let at = Arc::new(Snapshot {
            path: self.files.doc().path.clone(),
            root: self.tree.root.clone(),
            venv: find_python(&self.folder()).ok().and_then(|p| p.venv),
            text: self.files.doc().buffer.text(),
            cursor: self.files.doc().buffer.cursor,
        });
        for (rank, s) in self.services.iter().enumerate() {
            s.request(what, at.clone(), Reply { id: self.requests, rank, tx: self.tx.clone() });
        }
        self.requests
    }

    /// Offer completions. When not `asked` for, only where it is likely to help.
    pub(super) fn complete(&mut self, asked: bool) {
        let c = self.files.doc().buffer.cursor;
        let head = &self.files.doc().buffer.lines()[c.line][..c.col];
        let start = head.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_').len();
        let prefix = head[start..].to_string();
        let before = head[..start].strip_suffix('.');
        let number = before.is_some_and(|b| {
            let w = b.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
            !w.is_empty() && w.chars().all(|c| c.is_ascii_digit())
        });
        let start = pos(c.line, start);
        if let Some(p) = self.completion.as_mut().filter(|p| p.doc == self.files.doc().id && p.start == start && prefix.starts_with(&p.prefix)) {
            p.prefix = prefix;
            return p.filter();
        }
        let likely = (before.is_some() || prefix.chars().count() >= 2)
            && !number
            && !prefix.starts_with(|c: char| c.is_ascii_digit());
        if !asked {
            self.completion = None;
            if !likely {
                return;
            }
            self.prepare(); // colours of what was just typed
            let line = &self.files.doc().buffer.lines()[c.line][..c.col];
            let prose = matches!(self.files.doc().colors.kind(c.line, c.col.saturating_sub(1)), Kind::Comment | Kind::String);
            if prose || in_quotes(line) || self.in_prose() {
                return;
            }
        }
        let id = self.ask(Request::Complete);
        self.completion =
            Some(Completion { id, doc: self.files.doc().id, start, prefix, items: vec![], shown: vec![], selected: 0, moved: false });
    }

    /// In a file that is not Python, or in a docstring, closed or not.
    fn in_prose(&self) -> bool {
        let doc = self.files.doc();
        let c = doc.buffer.cursor;
        let python = |e: &std::ffi::OsStr| ["py", "pyi", "pyw"].iter().any(|x| e.eq_ignore_ascii_case(x));
        let inside = |quotes: &str| {
            let above: usize = doc.buffer.lines()[..c.line].iter().map(|l| l.matches(quotes).count()).sum();
            (above + doc.buffer.lines()[c.line][..c.col].matches(quotes).count()) % 2 == 1
        };
        doc.path.as_ref().and_then(|p| p.extension()).is_some_and(|e| !python(e)) || inside("\"\"\"") || inside("'''")
    }

    pub(super) fn definition(&mut self) {
        self.message = Some("Looking for the definition...".into());
        let id = self.ask(Request::Definition);
        self.lookup = Some(Lookup { id, from: self.whereabouts(), waiting: self.services.len(), failed: None });
    }

    /// Changes when the user edits, moves the cursor or goes to another file or pane.
    fn whereabouts(&self) -> (u64, u64, Pos, Pane) {
        (self.files.doc().id, self.files.doc().buffer.revision(), self.files.doc().buffer.cursor, self.focus)
    }

    pub(super) fn answer(&mut self, id: u64, rank: usize, answer: Answer) {
        match answer {
            Answer::Items(new) => {
                if let Some(p) = self.completion.as_mut().filter(|p| p.id == id) {
                    let keep = p.shown.get(p.selected).filter(|_| p.moved).map(|&i| p.items[i].1.label.clone());
                    p.items.extend(new.into_iter().map(|i| (rank, i)));
                    p.items.sort_by_key(|(r, _)| *r); // stable: keeps each service's order
                    p.filter();
                    if let Some(i) = keep.and_then(|k| p.rows().position(|r| r.label == k)) {
                        (p.selected, p.moved) = (i, true);
                    }
                }
            }
            other => self.located(id, rank, other),
        }
    }

    fn located(&mut self, id: u64, rank: usize, answer: Answer) {
        let here = self.whereabouts();
        let Some(l) = self.lookup.as_mut().filter(|l| l.id == id) else { return };
        // The user has gone on to something else: say it, but do not move the text.
        let moved = l.from != here;
        if let Answer::Place(Some((path, line))) = answer {
            self.lookup = None; // the first place wins
            if moved || self.covered() {
                self.message = Some(format!("Defined in {}, line {line}", file_name(&path)));
            } else if self.open_path(&path) {
                self.message = None;
                self.files.doc_mut().buffer.goto_line(line);
                self.files.doc_mut().buffer.go(Move::Home, false); // to the code
                self.follow = true;
            }
            return;
        }
        if let Answer::Unavailable(why) = answer {
            if l.failed.as_ref().is_none_or(|(r, _)| rank < *r) {
                l.failed = Some((rank, why));
            }
        }
        l.waiting = l.waiting.saturating_sub(1);
        if l.waiting == 0 {
            let failed = l.failed.take();
            self.lookup = None;
            if !moved {
                self.message = Some(match failed {
                    Some((_, why)) => format!("No definition found: {why}"),
                    None => "No definition found".into(),
                });
            }
        }
    }

    /// The popup, if it still belongs to the word at the cursor. Debugger stops and
    /// other events can move the cursor or change the file under it.
    fn live(&self) -> Option<&Completion> {
        let p = self.completion.as_ref().filter(|p| p.doc == self.files.doc().id && !p.shown.is_empty())?;
        let c = self.files.doc().buffer.cursor;
        let typed = self.files.doc().buffer.lines()[c.line].get(p.start.col..c.col);
        (c.line == p.start.line && typed == Some(p.prefix.as_str())).then_some(p)
    }

    /// Whether there is a popup on screen.
    pub(super) fn completing(&self) -> bool {
        self.popup_rect().is_some()
    }

    /// Whether Enter means the suggestion and not the end of the line. It must never change
    /// something that may be finished; Tab, or choosing with the arrows, always accepts.
    fn enter_finishes(&self) -> bool {
        let Some(p) = &self.completion else { return false };
        if p.moved {
            return true;
        }
        let Some(&first) = p.shown.get(p.selected) else { return false };
        let buf = &self.files.doc().buffer;
        // Nobody here knows every module there is.
        let line = buf.lines()[p.start.line].trim_start();
        if line.starts_with("import ") || line.starts_with("from ") {
            return false;
        }
        let words = |l: &str| l.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| *w == p.prefix).count();
        let known = p.items.iter().any(|(_, i)| i.label == p.prefix)
            || buf.lines().iter().map(|l| words(l)).sum::<usize>() > 1; // one is the word itself
        // A name being invented here is nobody else's.
        let before = buf.lines()[p.start.line][..p.start.col].split_whitespace().next_back();
        let new = matches!(before, Some("def" | "class" | "as" | "for"));
        !known && !new && p.items[first].1.label.starts_with(&p.prefix)
    }

    /// Keys the popup takes for itself; all others go on to the editor.
    pub(super) fn completion_key(&mut self, k: KeyEvent) -> bool {
        if !self.completing() {
            return false;
        }
        let finishes = k.code == KeyCode::Enter && self.enter_finishes();
        let Some(p) = &mut self.completion else { return false };
        let last = p.shown.len() - 1;
        let step = match k.code {
            KeyCode::Up => -1,
            KeyCode::Down => 1,
            KeyCode::PageUp => -(POPUP_ROWS as isize),
            KeyCode::PageDown => POPUP_ROWS as isize,
            KeyCode::Tab => {
                self.accept(None);
                return true;
            }
            KeyCode::Enter if k.modifiers.is_empty() && finishes => {
                self.accept(None);
                return true;
            }
            KeyCode::Esc => {
                self.completion = None;
                return true;
            }
            _ => return false,
        };
        if !k.modifiers.is_empty() {
            return false;
        }
        p.selected = p.selected.saturating_add_signed(step).min(last);
        p.moved = true;
        true
    }

    pub(super) fn accept(&mut self, row: Option<usize>) {
        if !self.completing() {
            return;
        }
        let Some(p) = self.completion.take() else { return };
        let Some(&i) = p.shown.get(row.unwrap_or(p.selected)) else { return };
        let end = self.files.doc().buffer.cursor;
        self.files.doc_mut().buffer.replace(p.start, end, &p.items[i].1.label);
        self.follow = true;
    }

    /// Where the popup goes: under the word, or above it near the bottom.
    pub fn popup_rect(&self) -> Option<Rect> {
        let p = self.live()?;
        let text = self.text_rect()?;
        let (top, left) = self.files.doc().scroll;
        let y = text.y + u16::try_from(p.start.line.checked_sub(top)?).ok()?;
        let col = col_of(&self.files.doc().buffer.lines()[p.start.line], p.start.col);
        let w = p.rows().take(60).map(|i| i.label.chars().count() + i.kind.len()).max().unwrap_or(0).min(46) as u16 + 5;
        let h = (p.shown.len() as u16).min(POPUP_ROWS) + 2;
        let x = (text.x + col.saturating_sub(left) as u16).saturating_sub(2).min(self.size.width.saturating_sub(w));
        let below = self.size.height.saturating_sub(y + 2);
        let r = if below >= h { Rect::new(x, y + 1, w, h) } else { Rect::new(x, y.saturating_sub(h).max(1), w, h.min(y - 1)) };
        Some(r.intersection(self.size)).filter(|r| r.height > 2)
    }
}

/// Whether a line ends inside a string or comment. The syntax tree cannot tell while the
/// closing quote is still missing. Code inside an f-string's braces does not count.
fn in_quotes(line: &str) -> bool {
    let mut quote = None;
    let mut format = false;
    let mut depth = 0;
    let mut before = ' ';
    let mut it = line.chars();
    while let Some(c) = it.next() {
        match quote {
            None if c == '#' => return true,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                format = matches!(before, 'f' | 'F');
                depth = 0;
            }
            Some(_) if c == '\\' => {
                it.next();
            }
            Some(q) if c == q && depth == 0 => quote = None,
            Some(_) if format && c == '{' => depth += 1,
            Some(_) if format && c == '}' && depth > 0 => depth -= 1,
            _ => {}
        }
        before = c;
    }
    quote.is_some() && depth == 0
}

#[test]
fn quotes_are_recognised() {
    for (line, inside) in [("x = 'ab", true), ("x = 'ab' + c", false), ("x = 'it\\'s", true), ("# x", true),
        ("f'{na", false), ("f'{na}: b", true), ("'''doc", true), ("d['a'].b", false)] {
        assert_eq!(in_quotes(line), inside, "{line}");
    }
}
