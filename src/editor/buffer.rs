//! Text being edited: lines, cursor, selection and undo. Knows nothing about files or drawing.
use std::collections::BTreeSet;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub const TAB: usize = 4;

/// Line index and byte offset within that line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos { pub line: usize, pub col: usize }

pub fn pos(line: usize, col: usize) -> Pos {
    Pos { line, col }
}

/// Replacing `removed` by `inserted` at `at`; swapping the two undoes it.
#[derive(Debug)]
struct Edit {
    at: Pos,
    removed: String,
    inserted: String,
    /// Breakpoints that went with the text this replaced; undo and redo bring them back.
    lost: Vec<usize>,
}

#[derive(Debug)]
struct Group {
    edits: Vec<Edit>,
    before: (Pos, Option<Pos>),
    after: (Pos, Option<Pos>),
    typing: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Move { Left, Right, Up, Down, WordLeft, WordRight, Home, End, Page(isize), Top, Bottom }

#[derive(Debug)]
pub struct Buffer {
    lines: Vec<String>,
    pub cursor: Pos,
    anchor: Option<Pos>,
    /// Screen column that vertical movement tries to return to.
    goal: Option<usize>,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// Undo depth that matches the file on disk; `None` once that state is unreachable.
    saved: Option<usize>,
    coalesce: bool,
    revision: u64,
    /// Lines with a breakpoint; they move as lines are added and removed above.
    breakpoints: BTreeSet<usize>,
    indent: String,
}

/// One drawn character: byte offset, text to draw, screen column and width.
pub struct Cell<'a> { pub byte: usize, pub text: &'a str, pub col: usize, pub width: usize }

/// Lay a line out in screen columns, expanding tabs and masking control characters.
pub fn cells(line: &str) -> impl Iterator<Item = Cell<'_>> {
    let mut col = 0;
    line.grapheme_indices(true).map(move |(byte, g)| {
        let (text, width) = if g == "\t" {
            (&"    "[..TAB - col % TAB], TAB - col % TAB)
        } else if g.chars().any(char::is_control) || g.width() == 0 {
            ("·", 1)
        } else {
            (g, g.width())
        };
        let c = Cell { byte, text, col, width };
        col += width;
        c
    })
}

pub fn col_of(line: &str, byte: usize) -> usize {
    cells(line).take_while(|c| c.byte < byte).last().map_or(0, |c| c.col + c.width)
}

pub fn byte_at(line: &str, col: usize) -> usize {
    cells(line).find(|c| c.col + c.width > col).map_or(line.len(), |c| c.byte)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A displayed character belongs to a word if its base does: accents may be separate.
fn in_word(grapheme: &str) -> bool {
    grapheme.starts_with(is_word)
}

/// Bytes of `s` up to the first displayed character that is (not) part of a word.
fn run_len(s: &str, word: bool) -> usize {
    s.graphemes(true).take_while(|g| in_word(g) == word).map(str::len).sum()
}
fn run_len_back(s: &str, word: bool) -> usize {
    s.graphemes(true).rev().take_while(|g| in_word(g) == word).map(str::len).sum()
}

fn same(a: char, b: char, case: bool) -> bool {
    a == b || (!case && a.to_lowercase().eq(b.to_lowercase()))
}

/// First match of `needle` in `line` at or after byte `from`, as a byte range.
fn find_in(line: &str, from: usize, needle: &str, case: bool) -> Option<(usize, usize)> {
    line.char_indices().map(|(i, _)| i).skip_while(|&i| i < from).find_map(|start| {
        let mut hay = line[start..].char_indices();
        let mut end = start;
        for n in needle.chars() {
            let (i, h) = hay.next()?;
            if !same(h, n, case) {
                return None;
            }
            end = start + i + h.len_utf8();
        }
        (end > start).then_some((start, end))
    })
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        let lines: Vec<String> = text.split('\n').map(String::from).collect();
        let indent = match lines.iter().find(|l| l.starts_with(['\t', ' ']) && !l.trim().is_empty()) {
            Some(l) if l.starts_with('\t') => "\t".into(),
            _ => " ".repeat(TAB),
        };
        Buffer {
            lines, cursor: Pos::default(), anchor: None, goal: None, undo: vec![], redo: vec![],
            saved: Some(0), coalesce: false, revision: 0, breakpoints: BTreeSet::new(), indent,
        }
    }

    pub fn lines(&self) -> &[String] { &self.lines }
    pub fn text(&self) -> String { self.lines.join("\n") }
    /// Changes whenever the text does.
    pub fn revision(&self) -> u64 { self.revision }
    pub fn modified(&self) -> bool { self.saved != Some(self.undo.len()) }
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.undo.len());
        self.coalesce = false;
    }

    /// This is a newer text of the same file: keep the user's place and breakpoints.
    pub fn take_over(&mut self, old: &Buffer) {
        self.revision = old.revision + 1; // so nothing takes it for the old text
        let line = old.cursor.line.min(self.lines.len() - 1);
        self.jump(pos(line, byte_at(&self.lines[line], col_of(old.line(), old.cursor.col))));
        self.set_breakpoints(old.breakpoints.clone());
    }

    pub fn breakpoints(&self) -> &BTreeSet<usize> { &self.breakpoints }
    pub fn set_breakpoints(&mut self, lines: BTreeSet<usize>) {
        if lines.is_empty() {
            // Cleared on purpose: undo must not bring any back.
            self.undo.iter_mut().chain(&mut self.redo).flat_map(|g| &mut g.edits).for_each(|e| e.lost.clear());
        }
        self.breakpoints = lines.into_iter().filter(|l| *l < self.lines.len()).collect();
    }

    /// False if the line has no code to stop at.
    pub fn toggle_breakpoint(&mut self, line: usize) -> bool {
        if self.breakpoints.remove(&line) {
            return true;
        }
        let code = self.lines[line].trim();
        let ok = !code.is_empty() && !code.starts_with('#');
        if ok {
            self.breakpoints.insert(line);
        }
        ok
    }

    /// Lines `a..=b` are about to become `a..=a + added`. Returns the breakpoints that go.
    fn move_breakpoints(&mut self, a: Pos, b: Pos, added: usize) -> Vec<usize> {
        let removed = b.line - a.line;
        if self.breakpoints.is_empty() || (removed == 0 && added == 0) {
            return vec![];
        }
        let head_blank = self.lines[a.line][..a.col].trim().is_empty();
        let tail_blank = self.lines[b.line][b.col..].trim().is_empty();
        let mut lost = vec![];
        self.breakpoints = self.breakpoints.iter().filter_map(|&l| {
            if l < a.line {
                Some(l)
            } else if l > b.line {
                Some(l - removed + added)
            } else if l == b.line && head_blank && !tail_blank {
                Some(a.line + added) // its code moved with the text after the change
            } else if l == a.line && !head_blank {
                Some(l)
            } else {
                lost.push(l); // the code it was on is gone
                None
            }
        }).collect();
        lost
    }

    fn line(&self) -> &str { &self.lines[self.cursor.line] }
    fn end(&self) -> Pos {
        pos(self.lines.len() - 1, self.lines.last().map_or(0, String::len))
    }

    // ---- selection ----

    pub fn selection(&self) -> Option<(Pos, Pos)> {
        let a = self.anchor.filter(|&a| a != self.cursor)?;
        Some((a.min(self.cursor), a.max(self.cursor)))
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection().map(|(a, b)| self.slice(a, b))
    }

    pub fn select(&mut self, from: Pos, to: Pos) {
        self.anchor = Some(from);
        self.cursor = to;
        self.goal = None;
        self.coalesce = false;
    }

    pub fn select_all(&mut self) {
        self.select(Pos::default(), self.end());
    }

    pub fn select_word(&mut self, p: Pos) {
        let l = &self.lines[p.line];
        let start = p.col - run_len_back(&l[..p.col], true);
        let end = p.col + run_len(&l[p.col..], true);
        self.select(pos(p.line, start), pos(p.line, end));
    }

    pub fn word_at_cursor(&self) -> Option<String> {
        let mut b = Buffer::new(self.line());
        b.select_word(pos(0, self.cursor.col));
        b.selected_text()
    }

    fn slice(&self, a: Pos, b: Pos) -> String {
        if a.line == b.line {
            return self.lines[a.line][a.col..b.col].into();
        }
        let mut s = self.lines[a.line][a.col..].to_string();
        for l in &self.lines[a.line + 1..b.line] {
            s.push('\n');
            s.push_str(l);
        }
        s.push('\n');
        s.push_str(&self.lines[b.line][..b.col]);
        s
    }

    // ---- editing ----

    /// Swap `a..b` for `text`; returns what was there, the breakpoints in it, and where the new text ends.
    /// The only function that changes `lines`.
    fn splice(&mut self, a: Pos, b: Pos, text: &str) -> (String, Vec<usize>, Pos) {
        let removed = self.slice(a, b);
        let head = &self.lines[a.line][..a.col];
        let tail = &self.lines[b.line][b.col..];
        let mut new: Vec<String> = format!("{head}{text}").split('\n').map(String::from).collect();
        let last = new.len() - 1;
        let end = pos(a.line + last, new[last].len());
        new[last].push_str(tail);
        let lost = self.move_breakpoints(a, b, last);
        self.lines.splice(a.line..=b.line, new);
        self.revision += 1;
        (removed, lost, end)
    }

    /// Apply replacements, given in text order, as one undo step.
    fn commit(&mut self, changes: Vec<(Pos, Pos, String)>, typing: bool) -> Pos {
        let before = (self.cursor, self.anchor);
        let mut edits = vec![];
        let mut first_end = None;
        // Back to front, so earlier positions stay valid.
        for (a, b, text) in changes.into_iter().rev() {
            let (removed, lost, end) = self.splice(a, b, &text);
            first_end = Some(end);
            edits.push(Edit { at: a, removed, inserted: text, lost });
        }
        let Some(end) = first_end else { return self.cursor };
        if self.saved.is_some_and(|s| s > self.undo.len()) {
            self.saved = None; // the saved state was in the redo history dropped here
        }
        self.redo.clear();
        self.anchor = None;
        self.cursor = end;
        self.goal = None;
        let after = (end, None);
        if typing && self.coalesce {
            if let Some(g) = self.undo.last_mut().filter(|g| g.typing) {
                g.edits.append(&mut edits);
                g.after = after;
                return end;
            }
        }
        self.undo.push(Group { edits, before, after, typing });
        self.coalesce = typing;
        end
    }

    fn set_after(&mut self, cursor: Pos, anchor: Option<Pos>) {
        (self.cursor, self.anchor) = (cursor, anchor);
        if let Some(g) = self.undo.last_mut() {
            g.after = (cursor, anchor);
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(mut g) = self.undo.pop() else { return false };
        for e in g.edits.iter_mut().rev() {
            let end = end_of(e.at, &e.inserted);
            let (_, lost, _) = self.splice(e.at, end, &e.removed);
            self.breakpoints.extend(std::mem::replace(&mut e.lost, lost));
        }
        self.finish_history(g.before);
        self.redo.push(g);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut g) = self.redo.pop() else { return false };
        for e in &mut g.edits {
            let end = end_of(e.at, &e.removed);
            let (_, lost, _) = self.splice(e.at, end, &e.inserted);
            self.breakpoints.extend(std::mem::replace(&mut e.lost, lost));
        }
        self.finish_history(g.after);
        self.undo.push(g);
        true
    }

    fn finish_history(&mut self, at: (Pos, Option<Pos>)) {
        (self.cursor, self.anchor) = at;
        self.goal = None;
        self.coalesce = false;
    }

    fn target(&self) -> (Pos, Pos) {
        self.selection().unwrap_or((self.cursor, self.cursor))
    }

    pub fn type_char(&mut self, c: char) {
        let (a, b) = self.target();
        if a != b {
            self.coalesce = false;
        }
        self.commit(vec![(a, b, c.to_string())], true);
    }

    /// Paste: always its own undo step.
    pub fn insert(&mut self, text: &str) {
        let (a, b) = self.target();
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if a != b || !text.is_empty() {
            self.commit(vec![(a, b, text)], false);
        }
    }

    /// Swap a range for new text as one undo step, leaving the cursor after it.
    pub fn replace(&mut self, a: Pos, b: Pos, text: &str) {
        self.commit(vec![(a, b, text.into())], false);
    }

    pub fn newline(&mut self) {
        let (a, b) = self.target();
        let head = &self.lines[a.line][..a.col];
        let ws = head.len() - head.trim_start_matches([' ', '\t']).len();
        let mut indent = head[..ws].to_string();
        let code = head.trim();
        let word = code.split(|c| !is_word(c)).next().unwrap_or("");
        if code.ends_with(':') && !code.starts_with('#') {
            indent.push_str(&self.indent);
        } else if matches!(word, "return" | "pass" | "break" | "continue" | "raise") && !code.ends_with(['(', '[', '{', ',', '\\']) {
            if let Some(s) = indent.strip_suffix(self.indent.as_str()) {
                indent = s.to_string();
            }
        }
        self.commit(vec![(a, b, format!("\n{indent}"))], false);
    }

    pub fn backspace(&mut self) {
        let (mut a, b) = self.target();
        if a == b {
            let head = &self.lines[a.line][..a.col];
            if !head.is_empty() && head.chars().all(|c| c == ' ') {
                a.col = (a.col - 1) / TAB * TAB; // back one indent level
            } else {
                a = self.left(a);
            }
        }
        if a != b {
            self.commit(vec![(a, b, String::new())], false);
        }
    }

    pub fn delete(&mut self) {
        let (a, mut b) = self.target();
        if a == b {
            b = self.right(b);
        }
        if a != b {
            self.commit(vec![(a, b, String::new())], false);
        }
    }

    pub fn tab(&mut self) {
        match self.selection() {
            Some((a, b)) if a.line != b.line => self.shift_lines(true),
            _ => {
                let (a, b) = self.target();
                let text = if self.indent == "\t" {
                    "\t".into()
                } else {
                    " ".repeat(TAB - col_of(&self.lines[a.line], a.col) % TAB)
                };
                self.commit(vec![(a, b, text)], false);
            }
        }
    }

    pub fn untab(&mut self) {
        self.shift_lines(false);
    }

    fn shift_lines(&mut self, right: bool) {
        let (cursor, anchor) = (self.cursor, self.anchor);
        let (a, b) = self.target();
        // A selection ending at column 0 does not include that line.
        let last = if b.line > a.line && b.col == 0 { b.line - 1 } else { b.line };
        let mut changes = vec![];
        for n in a.line..=last {
            let l = &self.lines[n];
            if right {
                if !l.trim().is_empty() {
                    changes.push((pos(n, 0), pos(n, 0), self.indent.clone()));
                }
            } else {
                let cut = if l.starts_with('\t') { 1 } else { l.bytes().take(TAB).take_while(|&c| c == b' ').count() };
                if cut > 0 {
                    changes.push((pos(n, 0), pos(n, cut), String::new()));
                }
            }
        }
        if changes.is_empty() {
            return;
        }
        let shifts: Vec<(usize, isize)> =
            changes.iter().map(|(p, q, t)| (p.line, t.len() as isize - q.col as isize)).collect();
        let moved = |p: Pos| {
            let d = shifts.iter().find(|(l, _)| *l == p.line).map_or(0, |(_, d)| *d);
            if p.col == 0 { p } else { pos(p.line, p.col.saturating_add_signed(d)) }
        };
        self.commit(changes, false);
        self.set_after(moved(cursor), anchor.map(moved));
    }

    // ---- movement ----

    fn left(&self, p: Pos) -> Pos {
        if p.col > 0 {
            let l = &self.lines[p.line];
            let i = l.grapheme_indices(true).map(|(i, _)| i).take_while(|&i| i < p.col).last();
            pos(p.line, i.unwrap_or(0))
        } else if p.line > 0 {
            pos(p.line - 1, self.lines[p.line - 1].len())
        } else {
            p
        }
    }

    fn right(&self, p: Pos) -> Pos {
        let l = &self.lines[p.line];
        if p.col < l.len() {
            let i = l.grapheme_indices(true).map(|(i, _)| i).find(|&i| i > p.col);
            pos(p.line, i.unwrap_or(l.len()))
        } else if p.line + 1 < self.lines.len() {
            pos(p.line + 1, 0)
        } else {
            p
        }
    }

    fn word(&self, p: Pos, forward: bool) -> Pos {
        let l = &self.lines[p.line];
        if forward {
            if p.col == l.len() {
                return self.right(p);
            }
            let rest = &l[p.col..];
            let skip = run_len(rest, false);
            pos(p.line, p.col + skip + run_len(&rest[skip..], true))
        } else {
            if p.col == 0 {
                return self.left(p);
            }
            let head = p.col - run_len_back(&l[..p.col], false);
            pos(p.line, head - run_len_back(&l[..head], true))
        }
    }

    pub fn go(&mut self, m: Move, select: bool) {
        self.coalesce = false;
        let sel = self.selection();
        if select {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
            // Left/Right collapse a selection to its edge instead of moving.
            match (m, sel) {
                (Move::Left, Some((a, _))) => return self.jump(a),
                (Move::Right, Some((_, b))) => return self.jump(b),
                _ => {}
            }
        }
        let c = self.cursor;
        let vertical = match m {
            Move::Up => Some(-1),
            Move::Down => Some(1),
            Move::Page(n) => Some(n),
            _ => None,
        };
        if let Some(d) = vertical {
            let goal = self.goal.unwrap_or_else(|| col_of(self.line(), c.col));
            let line = c.line.saturating_add_signed(d).min(self.lines.len() - 1);
            self.cursor = pos(line, byte_at(&self.lines[line], goal));
            self.goal = Some(goal);
            return;
        }
        self.goal = None;
        self.cursor = match m {
            Move::Left => self.left(c),
            Move::Right => self.right(c),
            Move::WordLeft => self.word(c, false),
            Move::WordRight => self.word(c, true),
            Move::Home => {
                // First to the code, then to column 0.
                let l = self.line();
                let code = l.len() - l.trim_start().len();
                pos(c.line, if c.col == code { 0 } else { code })
            }
            Move::End => pos(c.line, self.line().len()),
            Move::Top => Pos::default(),
            Move::Bottom => self.end(),
            Move::Up | Move::Down | Move::Page(_) => c,
        };
    }

    pub fn jump(&mut self, p: Pos) {
        self.cursor = p;
        self.anchor = None;
        self.goal = None;
        self.coalesce = false;
    }

    /// Mouse: put the cursor at `p`, extending the selection when dragging.
    pub fn point(&mut self, p: Pos, drag: bool) {
        let from = if drag { self.anchor.or(Some(self.cursor)) } else { None };
        self.jump(p);
        self.anchor = from;
    }

    pub fn goto_line(&mut self, n: usize) {
        self.jump(pos(n.clamp(1, self.lines.len()) - 1, 0));
    }

    // ---- search ----

    /// Select the next match after the cursor. `Some(true)` means it wrapped to the top.
    pub fn find(&mut self, needle: &str, case: bool) -> Option<bool> {
        let from = self.selection().map_or(self.cursor, |(_, b)| b);
        self.find_from(from, needle, case)
    }

    fn find_from(&mut self, from: Pos, needle: &str, case: bool) -> Option<bool> {
        let n = self.lines.len();
        // The starting line is visited twice: its tail first, its head last.
        let (wrapped, line, (a, b)) = (0..=n).find_map(|i| {
            let line = (from.line + i) % n;
            let hit = find_in(&self.lines[line], if i == 0 { from.col } else { 0 }, needle, case)?;
            Some((from.line + i >= n, line, hit))
        })?;
        self.select(pos(line, a), pos(line, b));
        Some(wrapped)
    }

    /// Replace the selection if it is a match, then select the next one.
    pub fn replace_next(&mut self, needle: &str, with: &str, case: bool) -> (bool, Option<bool>) {
        let hit = self.selection().filter(|_| {
            let s = self.selected_text().unwrap_or_default();
            find_in(&s, 0, needle, case) == Some((0, s.len()))
        });
        if let Some((a, b)) = hit {
            self.commit(vec![(a, b, with.into())], false);
        }
        (hit.is_some(), self.find(needle, case))
    }

    pub fn replace_all(&mut self, needle: &str, with: &str, case: bool) -> usize {
        let mut changes = vec![];
        for (n, l) in self.lines.iter().enumerate() {
            let mut from = 0;
            while let Some((a, b)) = find_in(l, from, needle, case) {
                changes.push((pos(n, a), pos(n, b), with.to_string()));
                from = b;
            }
        }
        let count = changes.len();
        self.commit(changes, false);
        count
    }
}

fn end_of(at: Pos, text: &str) -> Pos {
    match text.rfind('\n') {
        Some(i) => pos(at.line + text.matches('\n').count(), text.len() - i - 1),
        None => pos(at.line, at.col + text.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(b: &mut Buffer, s: &str) {
        for c in s.chars() {
            if c == '\n' { b.newline() } else { b.type_char(c) }
        }
    }

    #[test]
    fn typing_indents_like_python() {
        let mut b = Buffer::new("");
        typed(&mut b, "def f():\nif x:\nreturn 1\ny = 2\nreturn_value = 3\nz");
        assert_eq!(b.text(), "def f():\n    if x:\n        return 1\n    y = 2\n    return_value = 3\n    z");
    }

    #[test]
    fn undo_groups_typing_and_tracks_saved_state() {
        let mut b = Buffer::new("");
        typed(&mut b, "abc");
        b.mark_saved();
        typed(&mut b, "def");
        assert!(b.modified());
        b.undo();
        assert_eq!((b.text().as_str(), b.modified()), ("abc", false));
        b.undo();
        assert_eq!((b.text().as_str(), b.modified()), ("", true));
        typed(&mut b, "xyz"); // same depth as the save, different text
        assert!(b.modified());
        assert!(!b.redo());
    }

    #[test]
    fn breakpoints_follow_their_code() {
        let mut b = Buffer::new("a\nb\n    c\nd\n\n# x");
        for l in 1..4 { assert!(b.toggle_breakpoint(l)); }
        assert!(!b.toggle_breakpoint(4) && !b.toggle_breakpoint(5));
        let at = |b: &Buffer| b.breakpoints().iter().copied().collect::<Vec<_>>();
        b.jump(pos(1, 0));
        b.newline(); // pushes b down
        assert_eq!(at(&b), [2, 3, 4]);
        b.jump(pos(2, 1));
        b.newline(); // after b: b stays, the rest moves
        assert_eq!(at(&b), [2, 4, 5]);
        b.undo();
        b.undo();
        assert_eq!(at(&b), [1, 2, 3]);
        b.select(pos(1, 0), pos(2, 0));
        b.delete(); // line b is gone
        assert_eq!((b.text().as_str(), at(&b)), ("a\n    c\nd\n\n# x", vec![1, 2]));
    }

    #[test]
    fn unicode_is_never_split() {
        let mut b = Buffer::new("a👨‍👩‍👧é日\t|");
        for _ in 0..5 { b.go(Move::Right, false); }
        assert_eq!(&b.text()[b.cursor.col..], "|");
        assert_eq!(col_of(&b.lines[0], b.cursor.col), 8);
        for _ in 0..4 { b.backspace(); }
        assert_eq!(b.text(), "a|");
    }

    #[test]
    fn search_wraps_and_ignores_case() {
        let mut b = Buffer::new("İx Foo\nfoo");
        assert_eq!(b.find("foo", false), Some(false));
        assert_eq!(b.selected_text().unwrap(), "Foo");
        assert_eq!(b.find("foo", false), Some(false));
        assert_eq!(b.find("foo", false), Some(true));
        assert_eq!(b.find("nope", false), None);
        assert_eq!(b.replace_all("FOO", "foofoo", false), 2);
        assert_eq!(b.text(), "İx foofoo\nfoofoo");
        b.undo();
        assert_eq!(b.text(), "İx Foo\nfoo");
    }

    #[test]
    fn indent_block_keeps_selection() {
        let mut b = Buffer::new("a\n\nb\nc");
        b.select(pos(0, 0), pos(3, 0));
        b.tab();
        assert_eq!(b.text(), "    a\n\n    b\nc");
        assert_eq!(b.selection(), Some((pos(0, 0), pos(3, 0))));
        b.untab();
        assert_eq!(b.text(), "a\n\nb\nc");
    }

    /// Random edits against the simplest possible model, then all the way back and forth.
    #[test]
    fn random_edits_round_trip() {
        let mut seed = 42u64;
        let mut rnd = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let start = "def f(x):\n    return x\n\nπ = '日本'\n\tend";
        for _ in 0..200 {
            let mut b = Buffer::new(start);
            let mut states = vec![];
            for _ in 0..60 {
                match rnd(13) {
                    0 => b.newline(),
                    1 => b.backspace(),
                    2 => b.delete(),
                    3 => b.insert(["x\ny", "", "é\r\n", "foo"][rnd(4)]),
                    4 => b.tab(),
                    5 => b.untab(),
                    6 => { b.replace_all("x", "yy", true); }
                    7 => { b.replace_next("y", "x", false); }
                    8 => { b.undo(); }
                    9 => { b.redo(); }
                    10 => b.type_char(['a', '日', ':', ' '][rnd(4)]),
                    _ => {
                        let m = [Move::Left, Move::Right, Move::Up, Move::Down, Move::WordLeft, Move::WordRight,
                            Move::Home, Move::End, Move::Page(3), Move::Top, Move::Bottom][rnd(11)];
                        b.go(m, rnd(2) == 0);
                    }
                }
                assert!(b.lines[b.cursor.line].is_char_boundary(b.cursor.col));
                b.selected_text();
                states.push(b.text());
            }
            let last = b.text();
            while b.undo() {}
            assert_eq!(b.text(), start);
            assert!(!b.modified() || b.saved.is_none());
            while b.redo() {}
            // Redo may continue past `last` if the run ended on undos.
            assert!(b.text() == last || states.contains(&b.text()));
        }
    }

    #[test]
    fn words_keep_their_accents() {
        let mut b = Buffer::new("e\u{301}x, y");
        b.go(Move::WordRight, false);
        assert_eq!(b.cursor.col, 4);
        b.go(Move::WordRight, false);
        b.go(Move::WordLeft, false);
        assert_eq!(b.cursor.col, 6);
        b.go(Move::WordLeft, false);
        assert_eq!(b.cursor.col, 0);
        b.select_word(pos(0, 3));
        assert_eq!(b.selected_text().unwrap(), "e\u{301}x");
    }

    #[test]
    fn undo_brings_breakpoints_back() {
        let lines = |b: &Buffer| b.breakpoints().iter().copied().collect::<Vec<_>>();
        let mut b = Buffer::new("a\nb\nc\nd\ne");
        for l in [1, 2, 4] { b.toggle_breakpoint(l); }
        b.select(pos(1, 0), pos(3, 0));
        b.delete();
        assert_eq!(lines(&b), [2]);
        b.undo();
        assert_eq!(lines(&b), [1, 2, 4]);
        b.redo();
        assert_eq!(lines(&b), [2]);
        b.set_breakpoints(BTreeSet::new());
        b.undo();
        assert!(lines(&b).is_empty(), "cleared on purpose");
    }
}
