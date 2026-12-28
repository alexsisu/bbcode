//! Python syntax colours from tree-sitter, computed only for the lines on screen.
use crate::editor::buffer::Buffer;
use std::ops::Range;
use tree_sitter::{InputEdit, Parser, Point, Query, QueryCursor, StreamingIterator, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain, Keyword, Comment, String, Number,
    /// The keywords of an import; `None`, `True` and `False`.
    Import, Constant,
    /// A function where it is defined, or a built-in one; any other that is called.
    Function, Call,
}

pub struct Highlighter {
    parser: Parser,
    query: Query,
    kinds: Vec<Kind>,
}

/// One document's syntax tree and visible colours.
#[derive(Default)]
pub struct Colors {
    parsed: Option<(u64, String, Tree)>,
    /// Lines covered by `spans`, and for each its (byte range, kind) list.
    range: Range<usize>,
    spans: Vec<Vec<(Range<usize>, Kind)>>,
}

impl Highlighter {
    pub fn new() -> anyhow::Result<Self> {
        let lang = tree_sitter_python::LANGUAGE.into();
        let mut parser = Parser::new();
        parser.set_language(&lang)?;
        let query = Query::new(&lang, tree_sitter_python::HIGHLIGHTS_QUERY)?;
        let kinds = query.capture_names().iter().map(|n| match n.split('.').next().unwrap_or("") {
            "keyword" => Kind::Keyword,
            "comment" => Kind::Comment,
            "string" | "escape" => Kind::String,
            "number" => Kind::Number,
            "function" if n.ends_with("builtin") => Kind::Function,
            "function" => Kind::Call, // unless it turns out to be the definition
            "constant" if n.ends_with("builtin") => Kind::Constant,
            _ => Kind::Plain,
        }).collect();
        Ok(Highlighter { parser, query, kinds })
    }

    pub fn update(&mut self, colors: &mut Colors, buf: &Buffer, range: Range<usize>) {
        let fresh = colors.parsed.as_ref().is_some_and(|(r, ..)| *r == buf.revision());
        if fresh && colors.range == range {
            return;
        }
        if !fresh {
            let text = buf.text();
            let old = colors.parsed.take().map(|(_, before, mut tree)| {
                tree.edit(&difference(&before, &text));
                tree
            });
            colors.parsed = self.parser.parse(&text, old.as_ref()).map(|t| (buf.revision(), text, t));
        }
        colors.range = range.clone();
        colors.spans = vec![vec![]; range.len()];
        let Some((_, text, tree)) = &colors.parsed else { return };
        let mut cursor = QueryCursor::new();
        cursor.set_point_range(Point::new(range.start, 0)..Point::new(range.end, 0));
        let mut found = vec![];
        let mut caps = cursor.captures(&self.query, tree.root_node(), text.as_bytes());
        while let Some((m, i)) = caps.next() {
            let c = m.captures()[*i];
            let mut kind = self.kinds[c.index as usize];
            // `and`, `in`, `not`... are captured as operators.
            if kind == Kind::Plain && !c.node.is_named() && c.node.kind().starts_with(|c: char| c.is_ascii_alphabetic()) {
                kind = Kind::Keyword;
            }
            let parent = c.node.parent().map_or("", |p| p.kind());
            kind = match kind {
                Kind::Keyword if parent.contains("import") => Kind::Import,
                Kind::Call if !matches!(parent, "call" | "attribute") => Kind::Function,
                k => k,
            };
            found.push((c.node.range(), m.pattern_index, kind));
        }
        // Paint outer nodes first, and for one node the most specific (last) pattern last.
        found.sort_by_key(|(r, p, _)| (r.start_byte, std::cmp::Reverse(r.end_byte), *p));
        for (r, _, kind) in found {
            for line in r.start_point.row.max(range.start)..(r.end_point.row + 1).min(range.end) {
                let from = if line == r.start_point.row { r.start_point.column } else { 0 };
                let to = if line == r.end_point.row { r.end_point.column } else { usize::MAX };
                colors.spans[line - range.start].push((from..to, kind));
            }
        }
    }
}

impl Colors {
    pub fn kind(&self, line: usize, byte: usize) -> Kind {
        line.checked_sub(self.range.start)
            .and_then(|i| self.spans.get(i))
            .and_then(|s| s.iter().rev().find(|(r, _)| r.contains(&byte)))
            .map_or(Kind::Plain, |(_, k)| *k)
    }
}

/// The one region where two texts differ, so tree-sitter can reuse the rest of its tree.
fn difference(old: &str, new: &str) -> InputEdit {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let mut tail = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(a.len() - tail) || !new.is_char_boundary(b.len() - tail) {
        tail -= 1;
    }
    let point = |s: &[u8], end: usize| {
        let row = s[..end].iter().filter(|&&c| c == b'\n').count();
        let line = s[..end].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
        Point::new(row, end - line)
    };
    let (old_end, new_end) = (a.len() - tail, b.len() - tail);
    InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: point(a, start),
        old_end_position: point(a, old_end),
        new_end_position: point(b, new_end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_python() {
        let src = "def f(x):  # hi\n    return None if x not in 'aé' else 42\ns = \"\"\"one\ntwo\"\"\"\ng = f'{x}z'";
        let b = Buffer::new(src);
        let mut h = Highlighter::new().unwrap();
        let mut c = Colors::default();
        h.update(&mut c, &b, 0..5);
        let kind = |line: usize, s: &str| c.kind(line, b.lines()[line].find(s).unwrap());
        assert_eq!(kind(0, "def"), Kind::Keyword);
        assert_eq!(kind(0, "f("), Kind::Function);
        assert_eq!(kind(0, "# hi"), Kind::Comment);
        for w in ["return", "if", "not", "in", "else"] {
            assert_eq!(kind(1, w), Kind::Keyword, "{w}");
        }
        assert_eq!(kind(1, "None"), Kind::Constant);
        assert_eq!(kind(1, "é"), Kind::String);
        assert_eq!(kind(1, "42"), Kind::Number);
        assert_eq!(kind(3, "two"), Kind::String);
        assert_eq!((kind(4, "x"), kind(4, "z")), (Kind::Plain, Kind::String));
        h.update(&mut c, &b, 3..4); // starts inside the triple-quoted string
        assert_eq!(c.kind(3, 0), Kind::String);
    }

    #[test]
    fn tells_imports_and_calls_apart() {
        let b = Buffer::new("from a import b as c\nimport d\nprint(d.size(), f(1))\n@wraps\ndef g(): pass");
        let mut h = Highlighter::new().unwrap();
        let mut c = Colors::default();
        h.update(&mut c, &b, 0..5);
        let kind = |line: usize, s: &str| c.kind(line, b.lines()[line].find(s).unwrap());
        for (line, w) in [(0, "from"), (0, "import"), (0, "as"), (1, "import")] {
            assert_eq!(kind(line, w), Kind::Import, "{w}");
        }
        assert_eq!((kind(2, "print"), kind(2, "size"), kind(2, "f(1")), (Kind::Function, Kind::Plain, Kind::Call));
        assert_eq!((kind(3, "wraps"), kind(4, "g"), kind(4, "def")), (Kind::Function, Kind::Function, Kind::Keyword));
    }

    #[test]
    fn big_file_is_quick() {
        let b = Buffer::new(&"def f(x):\n    return [x + 1, 'abc']\n\n".repeat(7000));
        let mut h = Highlighter::new().unwrap();
        let mut colors = Colors::default();
        let t = std::time::Instant::now();
        h.update(&mut colors, &b, 15000..15060);
        println!("21k lines: {:?}", t.elapsed());
        assert_eq!(colors.kind(15000, 0), Kind::Keyword);
        let mut b = b;
        for (what, line, c) in [("valid", 15011, ' '), ("syntax error", 15010, 'x')] {
            b.goto_line(line);
            b.type_char(c);
            let t = std::time::Instant::now();
            h.update(&mut colors, &b, 15000..15060);
            println!("keystroke, {what}: {:?}", t.elapsed());
        }
    }

    #[test]
    fn incremental_equals_full_parse() {
        let mut b = Buffer::new("def f(x):\n    return 'é' + x  # c\n\nclass A:\n    n = 1\n");
        let mut h = Highlighter::new().unwrap();
        let mut inc = Colors::default();
        let bits = ["'", "\"\"\"", "日", "#", "\n", "def g():", "é", " and ", "1", "("];
        let mut seed = 7usize;
        for step in 0..400 {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fffffff;
            let n = seed >> 8;
            match n % 7 {
                0..=2 => b.insert(bits[n / 7 % bits.len()]),
                3 => b.backspace(),
                4 => { b.undo(); }
                5 => b.goto_line(n / 7 % 8 + 1),
                _ => { for _ in 0..n / 7 % 9 { b.go(crate::editor::buffer::Move::Right, false) } }
            }
            let all = 0..b.lines().len();
            h.update(&mut inc, &b, all.clone());
            let mut full = Colors::default();
            h.update(&mut full, &b, all.clone());
            for l in all {
                for c in 0..b.lines()[l].len() {
                    assert_eq!(inc.kind(l, c), full.kind(l, c), "step {step}, {l}:{c} in {:?}", b.text());
                }
            }
        }
    }
}
