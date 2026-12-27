//! Completion from Python's own words and the names already in the file.
use super::*;
use std::{collections::{HashMap, HashSet}, thread};

/// Keywords that can stand inside a line, and those that only begin a statement.
const KEYWORDS: &str = "False None True and as async await else for from if import in is lambda not or yield";
const STATEMENTS: &str = "assert break case class continue def del elif except finally global match nonlocal pass raise \
    return try while with";
const BUILTINS: &str = "abs all any ascii bin bool breakpoint bytearray bytes callable chr classmethod compile complex \
    delattr dict dir divmod enumerate eval exec filter float format frozenset getattr globals hasattr hash help hex id \
    input int isinstance issubclass iter len list locals map max memoryview min next object oct open ord pow print \
    property range repr reversed round set setattr slice sorted staticmethod str sum super tuple type vars zip \
    ArithmeticError AssertionError AttributeError Exception FileNotFoundError ImportError IndexError KeyError \
    KeyboardInterrupt NameError NotImplemented NotImplementedError OSError PermissionError RuntimeError StopIteration \
    SystemExit TimeoutError TypeError ValueError ZeroDivisionError __file__ __init__ __main__ __name__ exit quit self";

pub struct Words;

impl Service for Words {
    fn request(&self, what: Request, at: Arc<Snapshot>, reply: Reply) {
        thread::spawn(move || reply.send(match what {
            Request::Complete => Answer::Items(words(&at)),
            Request::Definition => Answer::Unsupported,
        }));
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Names in the text, most used first. After a dot, only names seen after a dot.
fn words(at: &Snapshot) -> Vec<Item> {
    let line_start: usize = at.text.split_inclusive('\n').take(at.cursor.line).map(str::len).sum();
    let cursor = line_start + at.cursor.col;
    let typed = at.text[..cursor].trim_end_matches(is_word).len();
    let member = at.text[..typed].ends_with('.');
    let mut count: HashMap<&str, usize> = HashMap::new();
    let mut from = 0;
    while let Some(i) = at.text[from..].find(is_word) {
        let start = from + i;
        let end = at.text[start..].find(|c| !is_word(c)).map_or(at.text.len(), |n| start + n);
        let word = &at.text[start..end];
        // The word being typed is not a suggestion for itself.
        let own = start <= cursor && cursor <= end;
        if !own && word.chars().count() > 2 && !word.starts_with(|c: char| c.is_ascii_digit())
            && (!member || at.text[..start].ends_with('.')) {
            *count.entry(word).or_default() += 1;
        }
        from = end;
    }
    let known = |kind: &'static str, list: &'static str| {
        list.split_whitespace().map(move |w| Item { label: w.into(), kind: kind.into() })
    };
    let mut seen: Vec<(&str, usize)> = count.into_iter().collect();
    seen.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut items: Vec<Item> = seen.into_iter().map(|(w, _)| Item { label: w.into(), kind: "word".into() }).collect();
    let before = at.text[line_start..typed].trim_start();
    if !member && !before.starts_with("import ") && !before.starts_with("from ") {
        let begins = before.is_empty() || before.trim_end().ends_with([':', ';']) || before == "async ";
        let own: HashSet<&str> = [KEYWORDS, STATEMENTS, BUILTINS].iter().flat_map(|l| l.split_whitespace()).collect();
        items.retain(|i| !own.contains(i.label.as_str()));
        items.extend(known("keyword", if begins { STATEMENTS } else { "" }).chain(known("keyword", KEYWORDS)).chain(known("builtin", BUILTINS)));
    }
    items
}

#[test]
fn words_know_members_from_names() {
    let at = |text: &str| {
        let line = text.matches('\n').count();
        let col = text.len() - text.rfind('\n').map_or(0, |i| i + 1);
        Snapshot { path: None, root: "/".into(), venv: None, text: text.into(), cursor: Pos { line, col } }
    };
    let has = |v: &[Item], w: &str| v.iter().any(|i| i.label == w);
    let v = words(&at("total = cart.price\ntot"));
    assert!(has(&v, "total") && has(&v, "price") && has(&v, "while") && !has(&v, "tot"));
    assert!(!has(&words(&at("x = 1\nreturn no")), "nonlocal") && !has(&words(&at("import o")), "open"));
    let v = words(&at("total = cart.price\ncart."));
    assert!(has(&v, "price") && !has(&v, "total") && !has(&v, "while"));
}
