use crate::{msg::Msg, app::*, editor::buffer::pos, clipboard::Clipboard, command::*, settings::Settings, theme::ThemeName, ui};
use ratatui::{
    backend::TestBackend,
    crossterm::event::*,
    layout::Rect,
    Terminal,
};
use std::{
    sync::mpsc::{sync_channel, Receiver},
    time::{Duration, Instant},
};

fn app(w: u16, h: u16) -> App {
    App::new(Rect::new(0, 0, w, h), "/".into(), None, Clipboard::private(), Settings::from_file(None), true, sync_channel(1).0).unwrap()
}
fn key(a: &mut App, code: KeyCode) {
    a.event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}
fn mouse(a: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    a.event(Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }));
}
const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

fn screen(a: &mut App) -> String {
    a.prepare();
    let mut t = Terminal::new(TestBackend::new(a.size.width, a.size.height)).unwrap();
    t.draw(|f| ui::draw(f, a)).unwrap();
    t.backend().to_string()
}

const CMDS: &[Option<Cmd>] = &[None, Some(Cmd::Keys), Some(Cmd::Open), Some(Cmd::SaveAs), Some(Cmd::Replace), Some(Cmd::Exit), Some(Cmd::PickTheme)];

fn draws_every_state(w: u16, h: u16) {
    let mut a = app(w, h);
    a.files.doc_mut().buffer.insert("日本\tx = 'é'\n\n# hi");
    for menu in std::iter::once(None).chain((0..MENUS.len()).map(|m| Some((m, 0)))) {
        for cmd in CMDS {
            for focus in [Pane::Editor, Pane::Output, Pane::Watches, Pane::Navigator] {
                for zoomed in [false, true] {
                    a.overlay = None;
                    if let Some(c) = cmd { a.run(*c) }
                    (a.show_navigator, a.show_watches) = (focus == Pane::Navigator, focus != Pane::Editor);
                    if let Some((m, i)) = menu { a.show_menu(m, i) }
                    (a.focus, a.zoomed) = (focus, zoomed);
                    screen(&mut a);
                    mouse(&mut a, MouseEventKind::ScrollDown, w / 2, h / 2);
                }
            }
        }
    }
}
#[test]
fn draws_tiny() { for (w, h) in [(1, 1), (39, 12), (40, 12), (72, 13)] { draws_every_state(w, h) } }
#[test]
fn draws_normal() { draws_every_state(80, 24) }
#[test]
fn draws_large() { draws_every_state(200, 50) }

#[test]
fn shows_all_panes() {
    let mut a = app(80, 24);
    a.run(Cmd::ToggleWatches);
    let s = screen(&mut a);
    for want in ["File", "Help", "NONAME.PY", "Watches", "Output", "[■]"] {
        assert!(s.contains(want), "{want} missing:\n{s}");
    }
}

#[test]
fn menu_keyboard_navigation_skips_separators() {
    let mut a = app(80, 24);
    key(&mut a, KeyCode::F(10));
    key(&mut a, KeyCode::Up); // wraps to Exit
    let last = MENUS[0].items.len() - 1;
    assert_eq!(a.menu(), Some((0, last)));
    key(&mut a, KeyCode::Up); // over the separator
    assert_eq!(a.menu(), Some((0, last - 2)));
    key(&mut a, KeyCode::Left);
    assert_eq!(a.menu(), Some((MENUS.len() - 1, 0)));
    key(&mut a, KeyCode::Char('a'));
    assert!(a.menu().is_none() && a.form().unwrap().title == "About");
    key(&mut a, KeyCode::Esc);
    assert!(a.form().is_none());
}

#[test]
fn menu_hotkeys_are_unique() {
    for m in MENUS {
        let mut keys: Vec<_> = m.items.iter().filter_map(|i| hotkey(i.label)).collect();
        let n = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), n, "{}", m.title);
    }
}

#[test]
fn mouse_menu_click_and_exit() {
    let mut a = app(80, 24);
    mouse(&mut a, DOWN, 2, 0);
    mouse(&mut a, UP, 2, 0);
    assert_eq!(a.menu(), Some((0, 0)), "stays open after the title click");
    let r = a.menu_rect(0);
    mouse(&mut a, DOWN, r.x + 3, r.y + MENUS[0].items.len() as u16);
    assert!(!a.quit);
    mouse(&mut a, UP, r.x + 3, r.y + MENUS[0].items.len() as u16);
    assert!(a.quit);
}

#[test]
fn panes_focus_zoom_and_user_screen() {
    let mut a = app(80, 24);
    key(&mut a, KeyCode::F(6));
    assert_eq!(a.focus, Pane::Output);
    a.run(Cmd::UserScreen);
    assert!(a.zoomed && a.layout().editor.is_none());
    a.run(Cmd::UserScreen);
    assert!(!a.zoomed && a.focus == Pane::Editor);
    a.focus = Pane::Watches;
    a.event(Event::Resize(60, 24)); // too narrow for watches
    assert_eq!(a.focus, Pane::Editor);
}

fn ctrl(a: &mut App, c: char) {
    a.event(Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)));
}
fn typed(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) });
    }
}
fn title(a: &App) -> &str {
    a.form().map_or("", |f| f.title)
}

#[test]
fn write_save_reopen() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("new.py");
    let mut a = app(80, 24);
    typed(&mut a, "if x:\ny = 1");
    assert!(screen(&mut a).contains(" *2:10 "));
    key(&mut a, KeyCode::F(2));
    assert_eq!(title(&a), "Save as");
    typed(&mut a, p.to_str().unwrap());
    key(&mut a, KeyCode::Enter);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "if x:\n    y = 1");
    assert!(!a.files.doc().buffer.modified() && a.message.as_deref() == Some("Saved new.py"));
    ctrl(&mut a, 'n');
    assert_eq!(a.files.doc().buffer.text(), "");
    a.run(Cmd::SaveAs); // onto an existing file: asks, and Enter means Cancel
    typed(&mut a, p.to_str().unwrap());
    key(&mut a, KeyCode::Enter);
    assert_eq!(title(&a), "Overwrite?");
    key(&mut a, KeyCode::Enter);
    assert!(a.form().is_none() && std::fs::read_to_string(&p).unwrap().len() > 5);
}

#[test]
fn open_dialog_browses_and_filters() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("sub")).unwrap();
    for f in ["main.py", "other.py", "sub/deep.py", "note.txt"] {
        std::fs::write(d.path().join(f), f).unwrap();
    }
    let mut a = app(80, 24);
    a.run(Cmd::Open);
    typed(&mut a, d.path().to_str().unwrap());
    key(&mut a, KeyCode::Enter);
    let s = screen(&mut a);
    assert!(s.contains("main.py") && s.contains("sub/") && !s.contains("note.txt"), "{s}");
    typed(&mut a, "su");
    key(&mut a, KeyCode::Enter);
    key(&mut a, KeyCode::Enter); // first file in sub/
    assert_eq!(a.files.doc().buffer.text(), "sub/deep.py");
    a.run(Cmd::Open);
    typed(&mut a, "ep.py"); // a full .py name is meant literally, not as a filter
    key(&mut a, KeyCode::Enter);
    assert_eq!((a.files.doc().name().as_str(), a.files.doc().buffer.text().as_str()), ("ep.py", ""));
}

#[test]
fn unsaved_work_is_guarded() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.py");
    std::fs::write(&p, "x").unwrap();
    let mut a = App::new(Rect::new(0, 0, 80, 24), p.parent().unwrap().into(), Some(&p), Clipboard::private(), Settings::from_file(None), true, sync_channel(1).0).unwrap();
    typed(&mut a, "1");
    ctrl(&mut a, 'q');
    assert!(!a.quit && title(&a) == "Unsaved changes");
    key(&mut a, KeyCode::Esc);
    assert!(!a.quit && a.form().is_none());
    std::fs::write(&p, "someone else").unwrap();
    ctrl(&mut a, 'q');
    key(&mut a, KeyCode::Enter); // Save: notices the other program
    assert_eq!((title(&a), a.quit), ("Overwrite?", false));
    key(&mut a, KeyCode::Char('o'));
    assert!(a.quit);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "1x");
}

#[test]
fn failed_save_does_not_exit() {
    let mut a = app(80, 24);
    typed(&mut a, "x");
    ctrl(&mut a, 'q');
    key(&mut a, KeyCode::Enter);
    typed(&mut a, "/no/such/folder/a.py");
    key(&mut a, KeyCode::Enter);
    assert!(!a.quit && a.files.doc().buffer.modified() && a.files.doc().path.is_none());
    assert!(a.message.unwrap().starts_with("Error"));
}

#[test]
fn clipboard_find_and_replace() {
    let mut a = app(80, 24);
    a.event(Event::Paste("one two\rone".into()));
    assert_eq!(a.files.doc().buffer.text(), "one two\none");
    ctrl(&mut a, 'a');
    ctrl(&mut a, 'c');
    key(&mut a, KeyCode::End);
    ctrl(&mut a, 'v');
    assert_eq!(a.files.doc().buffer.text(), "one two\noneone two\none");
    ctrl(&mut a, 'k');
    typed(&mut a, "ONE");
    key(&mut a, KeyCode::Tab);
    typed(&mut a, "1");
    for _ in 0..2 { key(&mut a, KeyCode::Enter); } // select the first, replace it
    assert_eq!(a.files.doc().buffer.text(), "1 two\noneone two\none");
    for _ in 0..3 { key(&mut a, KeyCode::Tab); }
    key(&mut a, KeyCode::Enter); // All
    assert_eq!(a.files.doc().buffer.text(), "1 two\n11 two\n1");
    assert_eq!(a.message.as_deref(), Some("Replaced 3"));
}

#[test]
fn edit_keys_need_editor_focus() {
    let mut a = app(80, 24);
    typed(&mut a, "abc");
    key(&mut a, KeyCode::F(6));
    ctrl(&mut a, 'z');
    typed(&mut a, "zzz");
    assert_eq!(a.files.doc().buffer.text(), "abc");
}

#[test]
fn mouse_places_cursor_and_selects() {
    let mut a = app(80, 24);
    a.files.doc_mut().buffer.insert("hello world\nsecond");
    screen(&mut a);
    let r = a.text_rect().unwrap();
    mouse(&mut a, DOWN, r.x + 6, r.y);
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), r.x + 3, r.y + 1);
    mouse(&mut a, UP, r.x + 3, r.y + 1);
    assert_eq!(a.files.doc().buffer.selected_text().unwrap(), "world\nsec");
    for _ in 0..2 {
        mouse(&mut a, DOWN, r.x + 7, r.y);
        mouse(&mut a, UP, r.x + 7, r.y);
    }
    assert_eq!(a.files.doc().buffer.selected_text().unwrap(), "world");
}

#[test]
fn view_follows_cursor_but_not_wheel() {
    let mut a = app(80, 24);
    a.files.doc_mut().buffer.insert(&(1..=100).map(|i| format!("line{i}")).collect::<Vec<_>>().join("\n"));
    assert!(screen(&mut a).contains("line100"));
    a.files.doc_mut().buffer.jump(pos(0, 0));
    assert!(screen(&mut a).contains("line1 "));
    for _ in 0..50 { mouse(&mut a, MouseEventKind::ScrollDown, 10, 5); }
    let s = screen(&mut a);
    assert!(s.contains("line100") && !s.contains("line1 "), "{s}");
    typed(&mut a, "x".repeat(200).as_str());
    let s = screen(&mut a);
    assert!(s.contains("xxx") && !s.contains("line2 "), "{s}");
}

// ---- running real Python ----

struct Run { a: App, rx: Receiver<Msg>, dir: tempfile::TempDir }

impl Run {
    fn new(src: &str) -> Run {
        let mut r = Run::idle(src);
        key(&mut r.a, KeyCode::F(5));
        r
    }
    fn idle(src: &str) -> Run {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("prog.py");
        std::fs::write(&p, src).unwrap();
        let (tx, rx) = sync_channel(64);
        let a = App::new(Rect::new(0, 0, 80, 24), p.parent().unwrap().into(), Some(&p), Clipboard::private(), Settings::from_file(None), true, tx).unwrap();
        Run { a, rx, dir }
    }
    /// Feed messages until the screen satisfies `ok`.
    /// Returns the program's own output, not the source code that is also on screen.
    fn until(&mut self, what: &str, ok: impl Fn(&App, &str) -> bool) -> String {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            screen(&mut self.a);
            let s = self.a.session.runner().map(|r| r.screen().contents()).unwrap_or_default();
            if ok(&self.a, &s) {
                return s;
            }
            assert!(Instant::now() < end, "never saw {what}:\n{s}\n{:?}", self.a.message);
            match self.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(m) => self.a.message(m),
                Err(_) => {}
            }
            if self.a.deadline().is_some_and(|t| t <= Instant::now()) {
                self.a.tick();
            }
        }
    }
    fn shows(&mut self, text: &str) -> String {
        self.until(text, |_, s| s.contains(text))
    }
    fn ends(&mut self) -> String {
        self.until("exit", |a, _| !a.session.runner().unwrap().running())
    }
}

#[test]
fn runs_with_input_and_keeps_output_when_resized() {
    let mut r = Run::new("n = input('name? ')\nfor i in range(30): print('row', i, n)\n");
    r.shows("name?");
    typed(&mut r.a, "Zoé\n");
    assert!(r.ends().contains("row 29 Zoé"));
    assert!(r.a.message.as_ref().unwrap().contains("exit code 0"));
    assert_eq!(r.a.files.doc().buffer.lines()[0], "n = input('name? ')", "typing went to the program");
    r.a.run(Cmd::UserScreen);
    assert!(screen(&mut r.a).contains("row 12 Zoé"), "zooming shows more");
    r.a.run(Cmd::UserScreen);
    assert!(screen(&mut r.a).contains("row 29 Zoé"));
    r.a.focus = Pane::Output;
    key(&mut r.a, KeyCode::Home);
    let s = screen(&mut r.a);
    assert!(s.contains("name? Zoé"), "{s}");
    key(&mut r.a, KeyCode::Esc);
    assert_eq!(r.a.focus, Pane::Editor);
}

#[test]
fn saves_before_running() {
    let mut r = Run::new("print('one')\n");
    r.ends();
    key(&mut r.a, KeyCode::Esc);
    typed(&mut r.a, "print('zero')\n");
    key(&mut r.a, KeyCode::F(5));
    r.shows("zero");
    assert!(!r.a.files.doc().buffer.modified());
    r.ends();
}

#[test]
fn crash_marks_the_line() {
    let mut r = Run::new("import helper\n\ndef f(d):\n    return d['missing']\n\nf({})\n");
    r.ends(); // helper.py does not exist
    assert_eq!(r.a.error_line(), Some(0));
    std::fs::write(r.dir.path().join("helper.py"), "x = 1\n").unwrap();
    key(&mut r.a, KeyCode::F(5));
    r.ends();
    assert_eq!((r.a.error_line(), r.a.files.doc().buffer.cursor.line), (Some(3), 3));
    assert!(r.a.message.as_ref().unwrap().starts_with("Line 4: KeyError: 'missing'"));
    key(&mut r.a, KeyCode::Esc);
    typed(&mut r.a, " ");
    assert_eq!(r.a.error_line(), None, "mark goes away with the first edit");
}

#[test]
fn error_in_another_file_opens_it() {
    let mut r = Run::new("import sys\nsys.exit(3)\n");
    r.ends();
    assert!(r.a.message.as_ref().unwrap().contains("exit code 3"));
    std::fs::write(r.dir.path().join("prog.py"), "import bad\n").unwrap(); // changed outside
    std::fs::write(r.dir.path().join("bad.py"), "x = 1\ny = = 2\n").unwrap();
    key(&mut r.a, KeyCode::F(5));
    r.ends();
    assert!(r.a.message.as_ref().unwrap().starts_with("bad.py line 2: SyntaxError"), "{:?}", r.a.message);
    ctrl(&mut r.a, 'e');
    assert_eq!((r.a.files.doc().name().as_str(), r.a.files.doc().buffer.cursor.line), ("bad.py", 1));
}

#[test]
fn interrupt_and_stop() {
    let mut r = Run::new("import time\ntry:\n    print('up', flush=True)\n    time.sleep(60)\nexcept KeyboardInterrupt:\n    print('interrupted')\n");
    r.shows("up");
    ctrl(&mut r.a, 'c');
    assert!(r.ends().contains("interrupted"));

    // Ignores polite requests, and has a child in its process group.
    let mut r = Run::new("import signal, subprocess, time\nsignal.signal(signal.SIGTERM, signal.SIG_IGN)\np = subprocess.Popen(['sleep', '61'])\nprint('child', p.pid, flush=True)\ntime.sleep(60)\n");
    let s = r.shows("child ");
    let pid: i32 = s.split("child ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    ctrl(&mut r.a, 'q');
    assert!(!r.a.quit && title(&r.a) == "Still running");
    key(&mut r.a, KeyCode::Esc);
    r.a.run(Cmd::Stop);
    r.ends();
    assert!(r.a.message.as_ref().unwrap().contains("was stopped"));
    std::thread::sleep(Duration::from_millis(100));
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "child survived");
}

#[test]
fn endless_printing_can_be_stopped() {
    let mut r = Run::new("i = 0\nwhile True:\n    print('spam', i); i += 1\n");
    r.until("lots of spam", |_, s| {
        s.lines().filter_map(|l| l.strip_prefix("spam ")?.trim().parse::<u32>().ok()).any(|n| n > 2000)
    });
    r.a.run(Cmd::Stop);
    r.ends();
}

#[test]
fn clicking_a_traceback_line_goes_there() {
    let mut r = Run::new("\n\nraise ValueError('x')\n");
    r.ends();
    let s = screen(&mut r.a);
    r.a.files.doc_mut().buffer.goto_line(1);
    let y = s.lines().position(|l| l.contains("File \"")).unwrap() as u16;
    mouse(&mut r.a, DOWN, 5, y);
    assert_eq!((r.a.focus, r.a.files.doc().buffer.cursor.line), (Pane::Editor, 2));
}

// ---- debugging with the real debugpy ----

/// Uses the copy in the spike's environment; without it these tests only say so.
/// A test that cannot run must not look like one that passed.
fn skip(why: &str) {
    assert!(std::env::var_os("BBCODE_ALLOW_SKIP").is_some(), "{why}. Set BBCODE_ALLOW_SKIP=1 to go without");
}

fn debug(src: &str) -> Option<Run> {
    let lib = concat!(env!("CARGO_MANIFEST_DIR"), "/spike/debugpy/.venv/lib");
    let found = std::fs::read_dir(lib).ok().into_iter().flatten().flatten()
        .map(|e| e.path().join("site-packages")).find(|p| p.join("debugpy/adapter").is_dir());
    if found.is_none() {
        skip(&format!("no debugpy in {lib}, see spike/debugpy/README.md"));
    }
    let mut r = Run::idle(src);
    r.a.debugpy = Some(found?);
    Some(r)
}

impl Run {
    fn side(&self) -> String {
        self.a.side_rows().into_iter().map(|r| r.2 + "\n").collect()
    }
    /// Wait until paused at this line (from 1) with variables loaded.
    fn paused_at(&mut self, line: usize) {
        self.until(&format!("pause at {line}"), |a, _| {
            a.session.paused() && a.exec_line() == Some(line - 1) && !a.session.debugger().unwrap().frames.is_empty()
        });
        assert_eq!((self.a.focus, self.a.files.doc().buffer.cursor.line), (Pane::Editor, line - 1));
    }
    fn side_shows(&mut self, text: &str) {
        let end = Instant::now() + Duration::from_secs(10);
        while !self.side().contains(text) {
            assert!(Instant::now() < end, "side pane never showed {text:?}:\n{}", self.side());
            if let Ok(m) = self.rx.recv_timeout(Duration::from_millis(100)) { self.a.message(m) }
        }
    }
    fn select_side(&mut self, text: &str) {
        self.a.focus = Pane::Watches;
        self.a.side_row = self.a.side_rows().iter().position(|r| r.2.contains(text)).unwrap();
    }
}

const PROG: &str = "def add(a, b):\n    t = a + b\n    return t\n\nname = input('who? ')\nbox = {'k': [1, 2]}\nx = add(2, 3)\nprint(name, x)\n";

#[test]
fn debug_step_watch_and_input() {
    let Some(mut r) = debug(PROG) else { return };
    key(&mut r.a, KeyCode::F(8));
    r.paused_at(1);
    key(&mut r.a, KeyCode::F(8));
    r.paused_at(5);
    key(&mut r.a, KeyCode::F(8)); // over input(): the keyboard moves to the program
    r.until("focus on output", |a, s| a.focus == Pane::Output && s.contains("who?"));
    typed(&mut r.a, "Ana\n");
    r.paused_at(6);
    key(&mut r.a, KeyCode::F(8));
    r.paused_at(7);
    r.side_shows("box = {'k': [1, 2]}");
    r.select_side("box =");
    key(&mut r.a, KeyCode::Enter);
    r.side_shows("'k' = [1, 2]");
    key(&mut r.a, KeyCode::F(7));
    r.paused_at(2);
    r.side_shows("b = 3");
    r.side_shows("►add :2");
    ctrl(&mut r.a, 'u');
    typed(&mut r.a, "a * 100 + b\n");
    r.side_shows("a * 100 + b = 203");
    assert!(screen(&mut r.a).contains("Call stack"));
    r.select_side("<module> :7"); // look at the caller
    key(&mut r.a, KeyCode::Enter);
    r.side_shows("name = 'Ana'");
    r.side_shows("a * 100 + b = (");
    assert_eq!(r.a.exec_line(), Some(6));
    r.a.run(Cmd::StepOut);
    r.paused_at(7);
    key(&mut r.a, KeyCode::F(5));
    assert!(r.ends().contains("Ana 5"));
    assert!(r.a.session.debugger().is_none() && r.a.exec_line().is_none());
}

#[test]
fn debug_breakpoints_and_run_to_cursor() {
    let Some(mut r) = debug("for i in range(3):\n    y = i * 2\n    print(y)\nprint('end')\n") else { return };
    r.a.files.doc_mut().buffer.goto_line(2);
    key(&mut r.a, KeyCode::F(9));
    r.a.run(Cmd::Debug);
    r.paused_at(2);
    r.side_shows("i = 0");
    key(&mut r.a, KeyCode::F(5));
    r.side_shows("i = 1");
    r.paused_at(2);
    key(&mut r.a, KeyCode::F(9)); // off again, while debugging
    assert!(r.a.files.doc().buffer.breakpoints().is_empty());
    r.a.files.doc_mut().buffer.goto_line(4);
    key(&mut r.a, KeyCode::F(4));
    r.paused_at(4);
    typed(&mut r.a, "#");
    assert!(screen(&mut r.a).contains("changed since start"));
    r.a.run(Cmd::Stop);
    r.ends();
    assert!(r.a.message.as_ref().unwrap().contains("stopped: by you"), "{:?}", r.a.message);
}

#[test]
fn debug_other_file_and_exception() {
    let Some(mut r) = debug("import helper\nhelper.go(0)\n") else { return };
    std::fs::write(r.dir.path().join("helper.py"), "def go(n):\n    return 1 / n\n").unwrap();
    r.a.files.doc_mut().buffer.goto_line(2);
    key(&mut r.a, KeyCode::F(4));
    r.paused_at(2);
    key(&mut r.a, KeyCode::F(7));
    r.until("helper.py", |a, _| a.files.doc().name() == "helper.py" && a.session.paused());
    r.paused_at(2);
    key(&mut r.a, KeyCode::F(5));
    r.until("exception", |a, _| a.message.as_ref().is_some_and(|m| m.contains("ZeroDivisionError: division by zero. F5")));
    key(&mut r.a, KeyCode::F(5));
    r.ends();
    assert_eq!(r.a.files.doc().name(), "prog.py", "back to the script");
    assert!(r.a.message.as_ref().unwrap().starts_with("helper.py line 2: ZeroDivisionError"), "{:?}", r.a.message);
}

#[test]
fn debug_pause_exit_code_and_stop_kills() {
    let Some(mut r) = debug("import sys\nsys.exit(4)\n") else { return };
    r.a.run(Cmd::StepInto);
    r.paused_at(1);
    r.a.run(Cmd::Debug);
    r.ends();
    assert!(r.a.message.as_ref().unwrap().contains("exit code 4"), "{:?}", r.a.message);

    let Some(mut r) = debug("import os, time\nprint('pid', os.getpid(), flush=True)\nn = 0\nwhile True:\n    n += 1\n    time.sleep(0.01)\n") else { return };
    r.a.files.doc_mut().buffer.toggle_breakpoint(2);
    r.a.run(Cmd::Debug);
    r.paused_at(3);
    let out = r.shows("pid ");
    let pid: i32 = out.split("pid ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    key(&mut r.a, KeyCode::F(5));
    r.until("running", |a, _| a.focus == Pane::Output);
    r.a.run(Cmd::Pause);
    r.until("pause", |a, _| a.session.paused() && a.exec_line().is_some_and(|l| l >= 3));
    drop(r); // closing the IDE must not leave the program behind
    std::thread::sleep(Duration::from_millis(200));
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "program survived");
}

#[test]
fn debugger_is_offered_not_fetched() {
    let mut r = Run::idle("x = 1\n");
    r.a.debugpy = None;
    key(&mut r.a, KeyCode::F(8));
    assert_eq!(title(&r.a), "Debugger");
    key(&mut r.a, KeyCode::Esc);
    assert!(r.a.form().is_none() && r.a.session.debugger().is_none() && r.a.session.runner().is_none());
}

#[test]
fn gutter_click_sets_breakpoint() {
    let mut r = Run::idle("x = 1\ny = 2\n");
    screen(&mut r.a);
    let t = r.a.text_rect().unwrap();
    mouse(&mut r.a, DOWN, t.x - 3, t.y + 1);
    assert!(r.a.files.doc().buffer.breakpoints().contains(&1));
    assert!(screen(&mut r.a).contains("2● y = 2"));
}

#[test]
fn themes_switch_and_every_role_is_opaque() {
    for name in ThemeName::ALL {
        let mut a = app(80, 24);
        a.set_theme(name);
        assert_eq!(a.theme.name, name);
        // A style without a background would let old text's colours show through.
        let t = &a.theme;
        for s in [t.text, t.keyword, t.selection, t.side, t.output, t.bar, t.dialog, t.picked, t.field, t.exec, t.alert] {
            assert!(s.fg.is_some() && s.bg.is_some(), "{name:?}");
        }
    }
}

#[test]
fn theme_picker_previews_and_cancels() {
    let mut a = app(80, 24);
    a.run(Cmd::PickTheme);
    typed(&mut a, "solarized l");
    assert_eq!(a.theme.name, ThemeName::SolarizedLight);
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.theme.name, ThemeName::Jellybeans);
    a.run(Cmd::PickTheme);
    typed(&mut a, "borland\n");
    assert!(a.theme.name == ThemeName::Borland && a.picker().is_none());
}

#[test]
fn several_files_keep_their_own_state() {
    let mut r = Run::idle("one = 1\n");
    let b = r.dir.path().join("b.py");
    std::fs::write(&b, "two = 2\n").unwrap();
    typed(&mut r.a, "x");
    r.a.files.doc_mut().buffer.toggle_breakpoint(0);
    assert!(r.a.open_path(&b));
    typed(&mut r.a, "y");
    ctrl(&mut r.a, 'b');
    assert!(screen(&mut r.a).contains("*prog.py"));
    key(&mut r.a, KeyCode::Enter);
    assert_eq!((r.a.files.doc().buffer.text().as_str(), r.a.files.doc().buffer.breakpoints().len()), ("xone = 1\n", 1));
    ctrl(&mut r.a, 'z');
    assert!(!r.a.files.doc().buffer.modified(), "undo survives switching");
    typed(&mut r.a, "z");

    ctrl(&mut r.a, 'q'); // asks about both; cancelling the second keeps the first
    key(&mut r.a, KeyCode::Char('d'));
    key(&mut r.a, KeyCode::Tab);
    assert!(!r.a.quit && r.a.files.doc().name() == "b.py" && title(&r.a) == "Unsaved changes");
    key(&mut r.a, KeyCode::Esc);
    assert_eq!(r.a.files.iter().filter(|d| d.buffer.modified()).count(), 2);
    r.a.run(Cmd::Close);
    key(&mut r.a, KeyCode::Enter); // save b.py, then close it
    assert_eq!((r.a.files.doc().name().as_str(), std::fs::read_to_string(&b).unwrap().as_str()), ("prog.py", "ytwo = 2\n"));
}

#[test]
fn run_saves_every_open_file() {
    let mut r = Run::idle("import helper\n");
    let h = r.dir.path().join("helper.py");
    std::fs::write(&h, "print('old')\n").unwrap();
    r.a.open_path(&h);
    ctrl(&mut r.a, 'a');
    typed(&mut r.a, "print('new')");
    ctrl(&mut r.a, 'b');
    key(&mut r.a, KeyCode::Enter);
    key(&mut r.a, KeyCode::F(5));
    assert!(r.ends().contains("new"));
}

fn in_project() -> Run {
    let dir = crate::project::sample();
    let (tx, rx) = sync_channel(64);
    let a = App::new(Rect::new(0, 0, 100, 24), dir.path().into(), None, Clipboard::private(), Settings::from_file(None), true, tx).unwrap();
    Run { a, rx, dir }
}

#[test]
fn navigator_browses_and_opens() {
    let mut r = in_project();
    r.a.run(Cmd::Navigator);
    let s = screen(&mut r.a);
    assert!(s.contains("▸ pkg") && s.contains("main.py") && !s.contains(".git"), "{s}");
    key(&mut r.a, KeyCode::Down);
    key(&mut r.a, KeyCode::Right);
    key(&mut r.a, KeyCode::Down);
    key(&mut r.a, KeyCode::Down);
    key(&mut r.a, KeyCode::Enter);
    assert_eq!((r.a.files.doc().name().as_str(), r.a.focus), ("util.py", Pane::Editor));
    let s = screen(&mut r.a);
    let y = s.lines().position(|l| l.contains("main.py")).unwrap() as u16;
    mouse(&mut r.a, DOWN, 5, y);
    assert_eq!(r.a.files.doc().name(), "main.py");
    ctrl(&mut r.a, 't');
    assert!(!r.a.show_navigator && r.a.focus == Pane::Editor);
}

#[test]
fn find_file_from_anywhere() {
    let mut r = in_project();
    let shifted = KeyEvent::new(KeyCode::Char('R'), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
    r.a.event(Event::Key(shifted));
    typed(&mut r.a, "usmo");
    let end = Instant::now() + Duration::from_secs(5);
    while r.a.picker().unwrap().loading {
        assert!(Instant::now() < end);
        if let Ok(m) = r.rx.recv_timeout(Duration::from_millis(50)) { r.a.message(m) }
    }
    assert!(screen(&mut r.a).contains("pkg/deep/user_model.py"));
    key(&mut r.a, KeyCode::Enter);
    assert_eq!(r.a.files.doc().buffer.text(), "# pkg/deep/user_model.py\n");
}

// ---- completion ----

impl Run {
    fn pump(&mut self, what: &str, ok: impl Fn(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok(&self.a) {
            assert!(Instant::now() < end, "never: {what}\n{}", screen(&mut self.a));
            if let Ok(m) = self.rx.recv_timeout(Duration::from_millis(50)) { self.a.message(m) }
        }
    }
    fn offers(&mut self, label: &str) {
        self.pump(label, |a| a.completion.as_ref().is_some_and(|c| c.rows().any(|i| i.label == label)));
    }
}

#[test]
fn completes_words_without_getting_in_the_way() {
    let mut r = Run::idle("customer_name = 1\n");
    r.a.services = vec![Box::new(crate::services::words::Words)];
    r.a.files.doc_mut().buffer.goto_line(2);
    typed(&mut r.a, "cu");
    r.offers("customer_name");
    assert!(screen(&mut r.a).contains("│ customer_name word │"), "{}", screen(&mut r.a));
    key(&mut r.a, KeyCode::Tab);
    assert_eq!(r.a.files.doc().buffer.lines()[1], "customer_name");
    ctrl(&mut r.a, 'z');
    assert_eq!(r.a.files.doc().buffer.lines()[1], "cu");
    key(&mut r.a, KeyCode::End);
    typed(&mut r.a, "s");
    r.offers("customer_name");
    key(&mut r.a, KeyCode::Esc); // not wanted, so Enter is just Enter
    key(&mut r.a, KeyCode::Enter);
    assert_eq!(r.a.files.doc().buffer.lines()[1..], ["cus", ""]);
    typed(&mut r.a, "# cus");
    assert!(r.a.completion.is_none(), "not in comments");
    key(&mut r.a, KeyCode::Enter);
    typed(&mut r.a, "x = 'cus");
    assert!(r.a.completion.is_none(), "not in strings");
    key(&mut r.a, KeyCode::Enter);
    typed(&mut r.a, "wh");
    r.offers("while");
    key(&mut r.a, KeyCode::Down);
    key(&mut r.a, KeyCode::Enter); // chosen
    assert!(r.a.files.doc().buffer.lines().last().unwrap().len() > 2);
}

/// Whether there is a jedi: the private copy, or one in the Python on PATH.
fn smart() -> bool {
    let python = &pythons_on_path()[0];
    let own = std::process::Command::new(python).args(["-I", "-c", "import jedi"]).output().is_ok_and(|o| o.status.success());
    let found = own || JEDI.installed().is_some();
    if !found { skip("no Python with jedi on PATH (pip install jedi)") }
    found
}

#[test]
fn smart_python_members_and_definitions() {
    if !smart() { return }
    let mut r = in_project();
    r.a.open_path(&r.dir.path().join("main.py"));
    std::fs::write(r.dir.path().join("shapes.py"), "\nclass Square:\n    def area(self):\n        return 1\n").unwrap();
    r.a.start_services();
    key(&mut r.a, KeyCode::End);
    typed(&mut r.a, "\n");
    r.a.files.doc_mut().buffer.insert("import shapes\ns = shapes.Square()\ns.area()\n");
    typed(&mut r.a, "s.");
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let found = r.a.completion.as_ref().is_some_and(|c| c.rows().any(|i| i.label == "area" && i.kind == "function"));
        if found { break }
        assert!(Instant::now() < end, "jedi works, but nothing was suggested");
        if let Ok(m) = r.rx.recv_timeout(Duration::from_millis(50)) { r.a.message(m) }
    }
    key(&mut r.a, KeyCode::Tab);
    assert_eq!(r.a.files.doc().buffer.lines()[r.a.files.doc().buffer.cursor.line], "s.area");
    ctrl(&mut r.a, 'd');
    r.pump("definition", |a| a.files.doc().name() == "shapes.py");
    assert_eq!(r.a.files.doc().buffer.cursor, pos(2, 4));
}

// ---- late events ----
// Each of these once lost work, crashed or misled; see docs/architecture-review.md.

use crate::services::{Answer, Item, Reply, Request, Service, Snapshot};

/// Takes requests; the test sends the answers.
struct Silent;
impl Service for Silent { fn request(&self, _: Request, _: std::sync::Arc<Snapshot>, _: Reply) {} }

/// prog.py is on screen; other.py is open with unsaved work.
fn two_files(src: &str) -> (Run, std::path::PathBuf) {
    let mut r = Run::idle(src);
    r.a.services = vec![Box::new(Silent)];
    let (prog, other) = (r.a.files.doc().path.clone().unwrap(), r.dir.path().join("other.py"));
    std::fs::write(&other, "two = 2\n").unwrap();
    r.a.open_path(&other);
    typed(&mut r.a, "precious");
    r.a.open_path(&prog);
    (r, other)
}
/// Ctrl+D; returns the request's number.
fn look_up(r: &mut Run) -> u64 {
    ctrl(&mut r.a, 'd');
    r.a.lookup.as_ref().unwrap().id
}
fn place(r: &mut Run, id: u64, p: &std::path::Path, line: usize) {
    r.a.message(Msg::Answer { id, rank: 0, answer: Answer::Place(Some((p.into(), line))) });
}
fn suggest(r: &mut Run, label: &str) {
    let items = vec![Item { label: label.into(), kind: "w".into() }];
    r.a.message(Msg::Answer { id: r.a.requests, rank: 0, answer: Answer::Items(items) });
    assert!(r.a.completing());
}

#[test]
fn late_definition_stays_out_of_the_way() {
    let (mut r, other) = two_files("one = 1\n");
    let id = look_up(&mut r);
    typed(&mut r.a, "x");
    place(&mut r, id, &other, 1);
    assert_eq!((r.a.files.doc().name().as_str(), r.a.message.as_deref()), ("prog.py", Some("Defined in other.py, line 1")));

    let id = look_up(&mut r);
    r.a.run(Cmd::Close);
    assert!(r.a.form().unwrap().body[0].contains("prog.py"));
    place(&mut r, id, &other, 1);
    key(&mut r.a, KeyCode::Char('d'));
    let open: Vec<_> = r.a.files.iter().map(|d| (d.name(), d.buffer.text())).collect();
    assert_eq!(open, [("other.py".to_string(), "precioustwo = 2\n".to_string())], "Discard closes what it named");
}

#[test]
fn dialogs_act_on_the_file_they_are_about() {
    // Even if something did switch files under them.
    let (mut r, other) = two_files("one = 1\n");
    typed(&mut r.a, "x");
    r.a.run(Cmd::Close);
    r.a.open_path(&other);
    key(&mut r.a, KeyCode::Char('d'));
    assert!(r.a.files.iter().any(|d| d.buffer.text().contains("precious")));

    let (mut r, other) = two_files("one = 1\n");
    r.a.run(Cmd::SaveAs);
    r.a.open_path(&other);
    let Some(Overlay::Form(f)) = &mut r.a.overlay else { panic!() };
    f.fields[0].1 = crate::form::Input::new("copy.py");
    key(&mut r.a, KeyCode::Enter);
    assert_eq!(std::fs::read_to_string(r.dir.path().join("copy.py")).unwrap(), "one = 1\n");
}

#[test]
fn popup_belongs_to_one_word_in_one_file() {
    let (mut r, other) = two_files(&"x = 1\n".repeat(60));
    r.a.files.doc_mut().buffer.goto_line(61);
    typed(&mut r.a, "cus");
    suggest(&mut r, "customer");
    r.a.open_path(&other); // shorter
    screen(&mut r.a);
    key(&mut r.a, KeyCode::Tab);
    assert!(!r.a.files.doc().buffer.text().contains("customer"));

    let (mut r, _) = two_files("a = 1\nb = 2\nc = 3\n");
    typed(&mut r.a, "cus");
    suggest(&mut r, "customer");
    r.a.files.doc_mut().buffer.goto_line(3);
    key(&mut r.a, KeyCode::Tab);
    assert_eq!(r.a.files.doc().buffer.lines().len(), 4, "{:?}", r.a.files.doc().buffer.lines());
}

#[test]
fn open_files_list_picks_files_not_positions() {
    let (mut r, other) = two_files("one = 1\n");
    let prog = r.a.files.doc().path.clone().unwrap();
    r.a.run(Cmd::New);
    typed(&mut r.a, "scratch");
    r.a.run(Cmd::OpenFiles); // prog.py, other.py
    key(&mut r.a, KeyCode::Down);
    r.a.open_path(&prog);
    key(&mut r.a, KeyCode::Enter);
    assert_eq!(r.a.files.doc().path, Some(other));
}

#[test]
fn giving_up_changes_lasts_for_one_exit_only() {
    use std::os::unix::fs::PermissionsExt;
    let (mut r, other) = two_files("one = 1\n");
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o444)).unwrap();
    typed(&mut r.a, "x");
    ctrl(&mut r.a, 'q');
    key(&mut r.a, KeyCode::Char('d')); // give up prog.py
    key(&mut r.a, KeyCode::Char('s')); // other.py is read-only, so we stay
    assert!(!r.a.quit && r.a.form().is_none(), "{:?}", r.a.message);
    ctrl(&mut r.a, 'q');
    let mut asked = vec![];
    while let Some(f) = r.a.form() {
        asked.push(f.body[0].clone());
        key(&mut r.a, KeyCode::Char('d'));
    }
    assert!(r.a.quit && asked.len() == 2 && asked.iter().any(|s| s.contains("prog.py")), "{asked:?}");
}

#[test]
fn download_carries_on_only_where_it_was_asked_for() {
    let done = || Msg::Installed("debugpy-1.8.21", Ok("/nowhere".into()));
    for case in ["same", "other file", "menu", "edited", "other name", "ran something"] {
        let (mut r, other) = two_files("one = 1\n");
        r.a.after_install = Some((r.a.asked(), crate::run::debugger::Begin::Run));
        match case {
            "other file" => { r.a.open_path(&other); }
            "menu" => key(&mut r.a, KeyCode::F(10)),
            "edited" => typed(&mut r.a, "#"),
            "other name" => {
                r.a.run(Cmd::SaveAs);
                typed(&mut r.a, "copy.py\n");
            }
            "ran something" => {
                key(&mut r.a, KeyCode::F(5));
                r.ends();
            }
            _ => {}
        }
        r.a.message(done());
        assert_eq!(r.a.session.debugger().is_some(), case == "same", "{case}");
        assert!(r.a.form().is_none(), "{case}");
    }
}

#[test]
fn definition_message_does_not_depend_on_order() {
    for flip in [false, true] {
        let (mut r, _) = two_files("one = 1\n");
        r.a.services.push(Box::new(Silent));
        let id = look_up(&mut r);
        let mut answers = vec![(0, Answer::Unavailable("why".into())), (1, Answer::Place(None))];
        if flip { answers.reverse() }
        for (i, (rank, answer)) in answers.into_iter().enumerate() {
            assert_eq!(r.a.message.as_deref(), Some("Looking for the definition..."), "{i} answered");
            r.a.message(Msg::Answer { id, rank, answer });
        }
        assert_eq!(r.a.message.as_deref(), Some("No definition found: why"));
    }
}

#[test]
fn debugger_waits_for_open_dialogs() {
    let Some(mut r) = debug("import helper, time\ntime.sleep(0.7)\nhelper.go()\n") else { return };
    let (prog, helper) = (r.a.files.doc().path.clone().unwrap(), r.dir.path().join("helper.py"));
    std::fs::write(&helper, "def go():\n    x = 1\n    return x\n").unwrap();
    r.a.open_path(&helper);
    r.a.toggle_breakpoint(1);
    r.a.open_path(&prog);
    r.a.run(Cmd::Debug);
    r.a.run(Cmd::GotoLine);
    r.until("stop", |a, _| a.session.paused());
    assert_eq!((r.a.files.doc().name().as_str(), title(&r.a)), ("prog.py", "Go to line"));
    assert_eq!(r.a.message.as_deref(), Some("Stopped in helper.py, line 2"));
    key(&mut r.a, KeyCode::Esc);
    assert_eq!((r.a.files.doc().name().as_str(), r.a.exec_line()), ("helper.py", Some(1)));
    // When the program ends under a dialog, the user stays with what it is about.
    r.a.run(Cmd::GotoLine);
    r.a.run(Cmd::Run);
    r.a.run(Cmd::GotoLine);
    r.until("exit", |a, _| a.session.debugger().is_none());
    assert_eq!(r.a.files.doc().name(), "helper.py");
    key(&mut r.a, KeyCode::Esc);
    assert_eq!(r.a.files.doc().name(), "helper.py");
}

#[test]
fn running_is_noticed_while_printing() {
    let Some(mut r) = debug("x = 1\ny = 2\nwhile True: print('spam')\n") else { return };
    r.a.toggle_breakpoint(1);
    r.a.run(Cmd::Debug);
    r.paused_at(2);
    key(&mut r.a, KeyCode::F(5));
    let end = Instant::now() + Duration::from_secs(5);
    while r.a.exec_line().is_some() {
        assert!(Instant::now() < end, "still shown as stopped");
        screen(&mut r.a);
        assert!(crate::step(&mut r.a, &r.rx).unwrap());
    }
}

#[test]
fn half_typed_input_stays_with_the_program() {
    for (keys, focus) in [("h", Pane::Output), ("h\n", Pane::Editor)] {
        let Some(mut r) = debug("import time\nprint('go', flush=True)\ntime.sleep(0.4)\nx = 1\n") else { return };
        r.a.toggle_breakpoint(3);
        r.a.run(Cmd::Debug);
        r.shows("go");
        for c in keys.chars() { key(&mut r.a, if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) }) }
        r.until("stop", |a, _| a.session.paused());
        assert_eq!((r.a.focus, r.a.exec_line()), (focus, Some(3)), "{keys:?}");
        assert!(!r.a.files.doc().buffer.modified());
    }
}

#[test]
fn typing_never_starts_the_projects_python() {
    use std::os::unix::fs::PermissionsExt;
    let mut r = Run::idle("import tinylib\n");
    let python = r.dir.path().join(".venv/bin/python");
    let lib = r.dir.path().join(".venv/lib/python3.9/site-packages");
    std::fs::create_dir_all(python.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(lib.join("tinylib.py"), "def tiny_function(): pass\n").unwrap();
    std::fs::write(&python, "#!/bin/sh\ntouch \"$(dirname \"$0\")/was_started\"\n").unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
    r.a.start_services();
    r.a.files.doc_mut().buffer.goto_line(2);
    typed(&mut r.a, "tinylib.");
    if smart() {
        r.offers("tiny_function"); // its libraries are known all the same
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(!python.with_file_name("was_started").exists());
}

/// Keys and late events in random order. Whatever happens: no panic, no file with unsaved work
/// goes away unless a dialog named it, and events change neither text nor, under a dialog,
/// the file on screen.
#[test]
fn nothing_is_lost_in_any_order() {
    let seeds = std::env::var("BBCODE_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(12);
    for seed in 1..=seeds {
        shuffle(seed);
    }
}

fn shuffle(seed: u64) {
    use crate::app::dialogs::{FormKind, Then};
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut roll = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 33) as usize % n
    };
    // This Python does nothing and never ends, so runs and debugger stops are the test's to invent.
    let mut r = Run::idle(&"value = 1\n".repeat(40));
    let python = r.dir.path().join(".venv/bin/python");
    std::fs::create_dir_all(python.parent().unwrap()).unwrap();
    std::fs::write(&python, "#!/bin/sh\nexec cat > /dev/null\n").unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
    let paths: Vec<_> = [("prog.py", 40), ("b.py", 3), ("c.py", 12)].map(|(n, lines)| {
        let p = r.dir.path().join(n);
        std::fs::write(&p, "value = 1\n".repeat(lines)).unwrap();
        p
    }).into();
    r.a.services = vec![Box::new(Silent)];
    r.a.debugpy = Some("/nowhere".into());
    for p in &paths { r.a.open_path(p); }

    let ctrl_keys = ['d', 's', 'n', 'z', 'y', 'b', 'r', 'f', 'k', 'g', 'a', 'x', 'v', 't', 'w', 'u', 'q', ' '];
    let mut given_up = vec![];
    for step in 0..150 {
        match r.a.form().map(|f| &f.kind) {
            Some(FormKind::Unsaved(id, Then::Exit(v))) => given_up = v.iter().chain([id]).copied().collect(),
            _ if !r.a.covered() => given_up.clear(),
            _ => {}
        }
        let named = if let Some(FormKind::Unsaved(id, _)) = r.a.form().map(|f| &f.kind) { Some(*id) } else { None };
        let before: Vec<_> = r.a.files.iter().map(|d| (d.id, d.buffer.modified(), d.buffer.text())).collect();
        let (active, covered) = (r.a.files.doc().id, r.a.covered());
        let event = roll(3) == 0;
        let what;
        if event {
            let place = (paths[roll(3)].clone(), 1 + roll(12));
            let m = match roll(8) {
                0 | 1 => Msg::Answer { id: r.a.lookup.as_ref().map_or(0, |l| l.id), rank: 0, answer: Answer::Place(Some(place)) },
                2 | 3 => {
                    let items = vec![Item { label: "value_of_it".into(), kind: "w".into() }];
                    Msg::Answer { id: r.a.requests, rank: 0, answer: Answer::Items(items) }
                }
                4 => Msg::Installed("debugpy-1.8.21", Ok("/nowhere".into())),
                5 => Msg::DapClosed(r.a.session.id()),
                _ => {
                    // A stop, then the stack that is asked for because of it.
                    let id = r.a.session.id();
                    r.a.message(Msg::Dap(id, json!({"type": "event", "event": "stopped", "body": {"threadId": 1}})));
                    let seq = r.a.session.debugger().map_or(0, |d| d.last_request());
                    let frame = json!({"id": 1, "name": "f", "line": place.1, "source": {"path": place.0}});
                    Msg::Dap(id, json!({"type": "response", "request_seq": seq, "success": true, "body": {"stackFrames": [frame]}}))
                }
            };
            what = "event".to_string();
            r.a.message(m);
        } else {
            // In a menu only move about: some commands reach outside the test.
            let menu = r.a.menu().is_some();
            let (code, mods) = match roll(if menu { 3 } else { 12 }) {
                0 => (KeyCode::Esc, KeyModifiers::NONE),
                1 => (KeyCode::Down, KeyModifiers::NONE),
                2 => (KeyCode::Up, KeyModifiers::NONE),
                3 => (KeyCode::Enter, KeyModifiers::NONE),
                4 => (KeyCode::Tab, KeyModifiers::NONE),
                5 => (KeyCode::F([2, 4, 5, 6, 7, 8, 9, 10, 12][roll(9)]), KeyModifiers::NONE),
                6 => (KeyCode::F(3), KeyModifiers::ALT),
                7 | 8 => (KeyCode::Char(ctrl_keys[roll(ctrl_keys.len())]), KeyModifiers::CONTROL),
                _ => (KeyCode::Char(['v', 'a', 'd', 's', '.', '1'][roll(6)]), KeyModifiers::NONE),
            };
            what = format!("{mods:?} {code:?}");
            r.a.event(Event::Key(KeyEvent::new(code, mods)));
        }
        while let Ok(m) = r.rx.try_recv() { r.a.message(m) }
        if r.a.deadline().is_some_and(|t| t <= Instant::now()) { r.a.tick() }
        screen(&mut r.a);

        let at = format!("seed {seed}, step {step}, {what}, dialog about {named:?}");
        for (id, modified, text) in before {
            match r.a.files.iter().find(|d| d.id == id) {
                Some(d) => assert!(!event || d.buffer.text() == text, "an event changed {}: {at}", d.name()),
                None if !modified || named == Some(id) => {}
                None => {
                    // "Save as" may have been the last step before closing it.
                    let mut files = std::fs::read_dir(r.dir.path()).unwrap().flatten();
                    let saved = files.any(|f| std::fs::read_to_string(f.path()).is_ok_and(|t| t == text));
                    assert!(saved, "unsaved work is gone: {at}");
                }
            }
        }
        assert!(!event || !covered || r.a.files.doc().id == active, "switched under a dialog: {at}");
        if r.a.quit {
            assert_eq!(r.a.files.unsaved(&given_up), None, "left without asking: {at}");
            return;
        }
    }
}

/// Which way dependencies point. If this fails, prefer moving code to changing the list.
#[test]
fn dependencies_point_inwards() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden: &[(&str, &[&str])] = &[
        ("editor", &["ratatui", "msg", "app", "ui", "run", "services", "workspace"]),
        ("workspace.rs", &["ratatui", "msg", "app", "ui", "run", "services"]),
        ("services", &["ratatui", "app", "ui", "run", "workspace"]),
        ("run", &["app", "ui", "services"]),
        ("theme.rs", &["app", "ui"]),
        ("settings.rs", &["app", "ui"]),
        ("form.rs", &["app", "ui"]),
        ("picker.rs", &["app", "ui"]),
    ];
    for (part, names) in forbidden {
        let p = src.join(part);
        let files = if p.is_dir() { std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()).collect() } else { vec![p] };
        for f in files.iter().filter(|f| f.extension().is_some_and(|e| e == "rs")) {
            // Joined, so that `use crate::{` lists on several lines are seen whole.
            let text: String = std::fs::read_to_string(f).unwrap().split_whitespace().collect();
            for item in text.split(';').filter(|s| s.contains("usecrate::") || s.contains("useratatui") || s.contains("crate::")) {
                for n in *names {
                    let hit = item.contains(&format!("crate::{n}::")) || item.contains(&format!("use{n}::"))
                        || (item.contains("usecrate::{") && [format!("{{{n}::"), format!(",{n}::")].iter().any(|s| item.contains(s)));
                    assert!(!hit, "{} uses {n}", f.display());
                }
            }
        }
    }
}

// ---- found by an independent review ----

#[test]
fn every_open_file_is_saved_whatever_came_first() {
    let mut r = Run::idle("import helper\n");
    let h = r.dir.path().join("helper.py");
    std::fs::write(&h, "print('OLD')\n").unwrap();
    let prog = r.a.files.doc().path.clone().unwrap();
    r.a.open_path(&h);
    ctrl(&mut r.a, 'a');
    typed(&mut r.a, "print('NEW')");
    r.a.open_path(&prog);
    typed(&mut r.a, "# edited too\n");
    key(&mut r.a, KeyCode::F(5));
    assert!(r.ends().contains("NEW"));
    assert_eq!(r.a.files.unsaved(&[]), None);
}

#[test]
fn does_not_run_what_is_not_on_screen() {
    let mut r = Run::idle("print('VISIBLE')\n");
    let p = r.dir.path().join("prog.py");
    std::fs::write(&p, b"# coding: latin-1\n# \xe9\nprint('INVISIBLE')\n").unwrap();
    key(&mut r.a, KeyCode::F(5));
    assert!(r.a.session.runner().is_none());
    assert!(r.a.message.as_ref().unwrap().contains("not UTF-8"), "{:?}", r.a.message);
    // Deleted: ask before making it again.
    std::fs::remove_file(&p).unwrap();
    key(&mut r.a, KeyCode::F(5));
    assert!(r.a.form().unwrap().body[0].contains("deleted") && !p.exists());
    key(&mut r.a, KeyCode::Left);
    key(&mut r.a, KeyCode::Enter);
    assert!(r.ends().contains("VISIBLE") && p.exists());
}

#[test]
fn unseen_or_modified_letters_press_no_buttons() {
    let mut r = Run::idle("x = 1\n");
    typed(&mut r.a, "#");
    ctrl(&mut r.a, 'q');
    ctrl(&mut r.a, 'd');
    assert!(!r.a.quit && r.a.form().is_some(), "Ctrl+D is not Discard");
    r.a.event(Event::Resize(39, 12));
    key(&mut r.a, KeyCode::Char('d'));
    ctrl(&mut r.a, 'q');
    r.a.event(Event::Paste("d".into()));
    assert!(!r.a.quit && r.a.form().is_some());
    r.a.event(Event::Resize(80, 24));
    key(&mut r.a, KeyCode::Char('d'));
    assert!(r.a.quit);
    let mut clean = app(39, 12);
    ctrl(&mut clean, 'q');
    assert!(clean.quit, "nothing to lose");
}

#[test]
fn late_definition_does_not_take_the_keyboard() {
    let (mut r, other) = two_files("print(input('answer? '))\n");
    let id = look_up(&mut r);
    key(&mut r.a, KeyCode::F(5));
    r.shows("answer?");
    typed(&mut r.a, "a");
    place(&mut r, id, &other, 1);
    typed(&mut r.a, "b\n");
    assert!(r.ends().contains("ab"));
    assert_eq!(r.a.files.others()[0].buffer.text(), "precioustwo = 2\n");
}

#[test]
fn slow_typists_keep_the_keyboard() {
    let Some(mut r) = debug("import time\nprint('go', flush=True)\ntime.sleep(2.1)\nx = 1\n") else { return };
    r.a.toggle_breakpoint(3);
    r.a.run(Cmd::Debug);
    r.shows("go");
    typed(&mut r.a, "a");
    r.until("stop", |a, _| a.session.paused());
    typed(&mut r.a, "b");
    assert_eq!(r.a.files.doc().buffer.lines()[3], "x = 1");
    assert_eq!(r.a.focus, Pane::Output);
}

#[test]
fn the_file_the_user_chose_stays() {
    let Some(mut r) = debug("import time\ntime.sleep(0.8)\n") else { return };
    key(&mut r.a, KeyCode::F(8));
    r.paused_at(1);
    key(&mut r.a, KeyCode::F(5));
    let b = r.dir.path().join("other.py");
    std::fs::write(&b, "two = 2\n").unwrap();
    r.a.open_path(&b);
    typed(&mut r.a, "#");
    r.until("running", |a, _| a.message.as_deref() == Some("Running...") || !a.session.running());
    typed(&mut r.a, "#");
    r.ends();
    assert_eq!((r.a.files.doc().name().as_str(), r.a.files.doc().buffer.text().as_str()), ("other.py", "##two = 2\n"));
}

#[test]
fn watches_run_once_per_stop() {
    let Some(mut r) = debug("xs = [1, 2, 3]\nprint(xs)\n") else { return };
    r.a.run(Cmd::AddWatch);
    typed(&mut r.a, "xs.pop()\n");
    r.a.toggle_breakpoint(1);
    r.a.run(Cmd::Debug);
    r.a.run(Cmd::GotoLine);
    r.side_shows("xs.pop() = 3");
    key(&mut r.a, KeyCode::Esc);
    assert_eq!(r.a.exec_line(), Some(1));
    key(&mut r.a, KeyCode::F(5));
    assert!(r.ends().contains("[1, 2]"));
}

/// A debugger whose adapter is this shell script; the test plays debugpy.
fn fake_debugger(script: &str) -> Run {
    use std::os::unix::fs::PermissionsExt;
    let mut r = Run::idle("x = 1\ny = 2\n");
    let python = r.dir.path().join(".venv/bin/python");
    std::fs::create_dir_all(python.parent().unwrap()).unwrap();
    std::fs::write(&python, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
    r.a.debugpy = Some("/nowhere".into());
    key(&mut r.a, KeyCode::F(8));
    r
}
impl Run {
    fn stop_event(&mut self) -> i64 {
        let id = self.a.session.id();
        self.a.message(Msg::Dap(id, serde_json::json!({"type": "event", "event": "stopped", "body": {"threadId": 1}})));
        self.a.session.debugger().unwrap().last_request()
    }
    fn stack(&mut self, request: i64, line: i64, ok: bool) {
        let frame = serde_json::json!({"id": 1, "name": "main", "line": line, "source": {"path": self.dir.path().join("prog.py")}});
        let m = serde_json::json!({"type": "response", "request_seq": request, "success": ok, "body": {"stackFrames": [frame]}});
        self.a.message(Msg::Dap(self.a.session.id(), m));
    }
}

#[test]
fn old_stack_rows_do_not_hide_the_next_stop() {
    let mut r = fake_debugger("exec cat > /dev/null");
    let ask = r.stop_event();
    r.stack(ask, 1, true);
    assert!(r.a.session.paused());
    key(&mut r.a, KeyCode::F(8));
    let ask = r.stop_event();
    r.select_side("main :1");
    key(&mut r.a, KeyCode::Enter);
    r.stack(ask, 2, true);
    assert_eq!((r.a.session.paused(), r.a.exec_line()), (true, Some(1)));
    key(&mut r.a, KeyCode::F(8));
    let ask = r.stop_event();
    r.stack(ask, 1, false);
    assert!(r.a.session.paused(), "stopped, even if nobody can say where");
}

#[test]
fn a_deaf_debugger_does_not_freeze_the_ide() {
    let mut r = fake_debugger("exec sleep 30");
    r.a.message(Msg::Dap(r.a.session.id(), serde_json::json!({"type": "event", "event": "initialized"})));
    let ask = r.stop_event();
    r.stack(ask, 1, true);
    let start = Instant::now();
    r.a.run(Cmd::AddWatch);
    r.a.event(Event::Paste("x".repeat(262_144)));
    key(&mut r.a, KeyCode::Enter);
    for _ in 0..300 { r.a.toggle_breakpoint(0); }
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    r.pump("the end", |a| !a.session.busy());
    assert_eq!(r.a.message.as_deref(), Some("The debugger stopped responding"));
}

#[test]
fn stop_reaches_children_that_outlive_the_program() {
    let mut r = Run::new(r#"import subprocess, sys, time
p = subprocess.Popen([sys.executable, '-c', """import signal, time
signal.signal(signal.SIGHUP, signal.SIG_IGN)
signal.signal(signal.SIGTERM, signal.SIG_IGN)
print('ready', flush=True)
time.sleep(1.8)
open('survived', 'w').close()
"""])
time.sleep(4)
"#);
    r.shows("ready");
    r.a.run(Cmd::Stop);
    r.ends();
    std::thread::sleep(Duration::from_millis(2000)); // longer than the child would need
    assert!(!r.dir.path().join("survived").exists());
}

// ---- keys and panes ----

#[test]
fn enter_accepts_a_suggestion_but_not_after_a_whole_word() {
    let line = |r: &Run| r.a.files.doc().buffer.lines()[0].clone();
    let mut r = Run::idle("");
    r.a.services = vec![Box::new(Silent)];
    let offer = |r: &mut Run, labels: &[&str]| {
        let items = labels.iter().map(|l| Item { label: l.to_string(), kind: "function".into() }).collect();
        r.a.message(Msg::Answer { id: r.a.requests, rank: 0, answer: Answer::Items(items) });
    };
    typed(&mut r.a, "math.sqr");
    offer(&mut r, &["sqrt"]);
    key(&mut r.a, KeyCode::Enter);
    assert_eq!((line(&r).as_str(), r.a.files.doc().buffer.lines().len()), ("math.sqrt", 1));
    key(&mut r.a, KeyCode::Enter);
    assert_eq!(r.a.files.doc().buffer.lines().len(), 2, "the next Enter ends the line");
    for (keys, last) in [(vec![KeyCode::Enter], ""), (vec![KeyCode::Down, KeyCode::Enter], "printer")] {
        ctrl(&mut r.a, 'a');
        typed(&mut r.a, "print");
        offer(&mut r, &["print", "printer"]);
        for k in keys { key(&mut r.a, k); }
        assert_eq!(r.a.files.doc().buffer.lines().last().unwrap(), last);
    }
}

#[test]
fn side_panes_are_hidden_until_asked_for() {
    let mut a = app(120, 30);
    assert!(a.layout().navigator.is_none() && a.layout().watches.is_none());
    ctrl(&mut a, 't');
    assert!(a.layout().navigator.is_some() && a.focus == Pane::Navigator);
    ctrl(&mut a, 'w');
    assert!(a.layout().watches.is_some());
    a.focus = Pane::Editor;
    ctrl(&mut a, 't'); // whatever has the focus
    ctrl(&mut a, 'w');
    assert!(a.layout().navigator.is_none() && a.layout().watches.is_none() && a.focus == Pane::Editor);
    let mut narrow = app(50, 20);
    ctrl(&mut narrow, 't');
    assert!(narrow.focus == Pane::Editor && narrow.message.unwrap().contains("wider"));
}

#[test]
fn f5_runs_and_shift_f5_debugs() {
    let shift_f5 = |r: &mut Run| r.a.event(Event::Key(KeyEvent::new(KeyCode::F(5), KeyModifiers::SHIFT)));
    let Some(mut r) = debug("x = 1\nprint('done', x)\n") else { return };
    r.a.toggle_breakpoint(1);
    key(&mut r.a, KeyCode::F(5));
    assert!(!r.a.session.debugging() && r.a.message.as_ref().unwrap().contains("Shift+F5"));
    assert!(r.ends().contains("done 1"));
    assert!(!r.a.show_watches);
    shift_f5(&mut r);
    r.paused_at(2);
    assert!(r.a.show_watches, "for the variables");
    key(&mut r.a, KeyCode::F(5)); // continues
    r.ends();
    assert!(!r.a.show_watches, "it was only lent");
    r.a.run(Cmd::ClearBreakpoints);
    r.a.focus = Pane::Editor;
    shift_f5(&mut r);
    r.paused_at(1);
    ctrl(&mut r.a, 'w');
    assert!(!r.a.show_watches);
    ctrl(&mut r.a, 'w');
    shift_f5(&mut r);
    r.ends();
    assert!(r.a.show_watches, "the user opened it");
}

/// With the real word list: Enter once turned `import os` into `import OSError`.
#[test]
fn enter_leaves_finished_words_alone() {
    let enter = |src: &str, text: &str| {
        let mut r = Run::idle(src);
        r.a.services = vec![Box::new(crate::services::words::Words)];
        let n = r.a.files.doc().buffer.lines().len();
        r.a.files.doc_mut().buffer.goto_line(n);
        typed(&mut r.a, text);
        r.answered();
        key(&mut r.a, KeyCode::Enter);
        r.a.files.doc().buffer.lines()[n - 1..].join("|").trim_end_matches([' ', '|']).to_string()
    };
    for (src, text) in [("", "import os"), ("", "import re"), ("", "import time"), ("", "import enum"), ("", "import glob"),
        ("", "from re"), ("df_clean = 1\ndf = 2\n", "x = df"), ("items = []\nit = 1\n", "it"), ("", "x = true"),
        ("result = 1\n", "import re"), ("import pathlib\n", "from os import path"), ("# systems\n", "import sys"),
        ("json_data = 1\n", "    import json"), ("", "return NotImplemented"), ("exit_code = 0\n", "exit"),
        ("", "def re"), ("printer = 1\n", "import sys as pri"), ("", "else"), ("", "x = print")] {
        assert_eq!(enter(src, text), text);
    }
    for (src, text, want) in [("", "retu", "return"), ("total = 1\n", "x = tot", "x = total"), ("", "x = enumer", "x = enumerate"),
        ("a.sqrt\n", "math.sqr", "math.sqrt")] {
        assert_eq!(enter(src, text), want);
    }
}

#[test]
fn stopping_early_closes_what_debugging_opened() {
    let mut r = fake_debugger("exec cat > /dev/null");
    assert!(r.a.show_watches);
    r.a.run(Cmd::Stop);
    assert!(!r.a.show_watches && !r.a.session.busy());
    assert_eq!(r.a.message.as_deref(), Some("Stopped"));
}

#[test]
fn typing_where_the_debugger_led_makes_it_the_users_place() {
    for keys in ["", "# note"] {
        let mut r = fake_debugger("exec cat > /dev/null");
        let other = r.dir.path().join("other.py");
        std::fs::write(&other, "def f():\n    pass\n").unwrap();
        let ask = r.stop_event();
        let frame = serde_json::json!({"id": 1, "name": "f", "line": 2, "source": {"path": other}});
        r.a.message(Msg::Dap(r.a.session.id(), serde_json::json!({"type": "response", "request_seq": ask, "success": true, "body": {"stackFrames": [frame]}})));
        assert_eq!(r.a.files.doc().name(), "other.py");
        key(&mut r.a, KeyCode::F(5));
        typed(&mut r.a, keys);
        r.a.message(Msg::DapClosed(r.a.session.id()));
        assert_eq!(r.a.files.doc().name(), if keys.is_empty() { "prog.py" } else { "other.py" });
    }
}

#[test]
fn messages_show_only_while_there_is_one() {
    let mut a = app(80, 24);
    let last = |a: &mut App| screen(a).lines().last().unwrap().to_string();
    assert!(last(&mut a).contains('└') && !last(&mut a).contains("F1"));
    a.message = Some("Saved it".into());
    assert!(last(&mut a).contains(" Saved it"));
    key(&mut a, KeyCode::Right);
    assert!(last(&mut a).contains('└'));
}

// ---- found by the second round of reviews ----

impl Run {
    /// Wait until the services have said what they know about the word at the cursor.
    fn answered(&mut self) {
        while self.a.completion.is_some() {
            let want = self.a.requests;
            let m = self.rx.recv_timeout(Duration::from_secs(5)).expect("an answer");
            let done = matches!(&m, Msg::Answer { id, .. } if *id == want);
            self.a.message(m);
            if done { return }
        }
    }
    /// The debugger stops at a line of a file.
    fn stops_in(&mut self, name: &str, line: i64) {
        let ask = self.stop_event();
        let frame = serde_json::json!({"id": 1, "name": "f", "line": line, "source": {"path": self.dir.path().join(name)}});
        self.a.message(Msg::Dap(self.a.session.id(), serde_json::json!({"type": "response", "request_seq": ask, "success": true, "body": {"stackFrames": [frame]}})));
    }
    fn text(&self) -> String { self.a.files.doc().buffer.text() }
}

#[test]
fn prose_is_not_completed() {
    for (name, text) in [("notes.md", "Ask the user"), ("notes.txt", "the user"), ("doc.py", "\"\"\"Ask the user"), ("doc.py", "'''\nthe user")] {
        let mut r = Run::idle("");
        let p = r.dir.path().join(name);
        std::fs::write(&p, "user_id\n").unwrap();
        r.a.open_path(&p);
        r.a.services = vec![Box::new(crate::services::words::Words)];
        r.a.files.doc_mut().buffer.goto_line(2);
        typed(&mut r.a, text);
        r.answered();
        key(&mut r.a, KeyCode::Enter);
        assert_eq!(r.text().trim_end(), format!("user_id\n{text}"), "{name}");
        typed(&mut r.a, "use");
        r.a.run(Cmd::Complete);
        r.offers("user_id"); // when asked
    }
}

#[test]
fn a_stop_does_not_take_the_keys_of_someone_typing() {
    // In another file.
    let mut r = fake_debugger("exec cat > /dev/null");
    std::fs::write(r.dir.path().join("other.py"), "two = 2\n").unwrap();
    r.stops_in("prog.py", 1);
    key(&mut r.a, KeyCode::F(5));
    let other = r.dir.path().join("other.py");
    r.a.open_path(&other);
    typed(&mut r.a, "#");
    r.stops_in("prog.py", 2);
    typed(&mut r.a, "b");
    assert_eq!((r.a.files.doc().name().as_str(), r.text().as_str()), ("other.py", "#btwo = 2\n"));
    r.a.run(Cmd::GotoError);
    assert_eq!((r.a.files.doc().name().as_str(), r.a.exec_line()), ("prog.py", Some(1)));
    // In the same file.
    key(&mut r.a, KeyCode::F(5));
    r.a.files.doc_mut().buffer.goto_line(1);
    typed(&mut r.a, "a");
    r.stops_in("prog.py", 2);
    assert!(r.a.message.as_ref().unwrap().contains("Ctrl+E"), "{:?}", r.a.message);
    typed(&mut r.a, "b");
    assert_eq!(r.text(), "abx = 1\ny = 2\n");
    // Stepping on is following again.
    key(&mut r.a, KeyCode::F(8));
    r.stops_in("other.py", 1);
    assert_eq!(r.a.files.doc().name(), "other.py");
}

#[test]
fn a_dialog_open_at_the_end_keeps_its_file() {
    for close_first in [true, false] {
        let mut r = fake_debugger("exec cat > /dev/null");
        let id = r.a.session.id();
        r.a.message(Msg::Dap(id, serde_json::json!({"type": "request", "command": "runInTerminal", "seq": 50, "arguments": {"args": ["/usr/bin/true"]}})));
        std::fs::write(r.dir.path().join("other.py"), "x = 123\n").unwrap();
        r.stops_in("other.py", 1);
        key(&mut r.a, KeyCode::F(5));
        r.a.run(Cmd::GotoLine);
        if close_first { r.a.message(Msg::DapClosed(id)); }
        r.ends();
        if !close_first { r.a.message(Msg::DapClosed(id)); }
        key(&mut r.a, KeyCode::Esc);
        assert_eq!(r.a.files.doc().name(), "other.py", "{close_first}");
    }
}

#[test]
fn two_names_of_one_file_are_one_document() {
    let mut r = Run::idle("print('OLD')\n");
    let (a, b) = (r.dir.path().join("prog.py"), r.dir.path().join("alias.py"));
    std::fs::hard_link(&a, &b).unwrap();
    r.a.open_path(&b);
    assert_eq!((r.a.files.doc().name().as_str(), r.a.files.others().len()), ("prog.py", 0));
    // Linked only after both were opened: the run shows what it runs.
    let c = r.dir.path().join("later.py");
    std::fs::write(&c, "").unwrap();
    r.a.open_path(&c);
    std::fs::remove_file(&c).unwrap();
    std::fs::hard_link(&a, &c).unwrap();
    r.a.reload_if_changed();
    ctrl(&mut r.a, 'a');
    r.a.event(Event::Paste("print('NEW')\n".into()));
    let first = r.a.files.others()[0].id;
    r.a.bring(first);
    key(&mut r.a, KeyCode::F(5));
    assert!(r.ends().contains("NEW") && r.text().contains("NEW"), "{}", r.text());
}

#[test]
fn stop_cancels_what_waits_for_the_download() {
    let mut r = Run::idle("x = 1\n");
    r.a.debugpy = None;
    r.a.installing = Some(&crate::packages::DEBUGPY);
    r.a.after_install = Some((r.a.asked(), crate::run::debugger::Begin::Step));
    r.a.run(Cmd::Stop);
    r.a.message(Msg::Installed("debugpy-1.8.21", Ok("/nowhere".into())));
    assert!(!r.a.session.debugging());
}

#[test]
fn looking_at_the_same_frame_evaluates_nothing() {
    let Some(mut r) = debug("xs = [1, 2, 3]\nprint(xs)\n") else { return };
    r.a.run(Cmd::AddWatch);
    typed(&mut r.a, "xs.pop()\n");
    r.a.toggle_breakpoint(1);
    r.a.run(Cmd::Debug);
    r.side_shows("xs.pop() = 3");
    r.select_side("<module> :2");
    key(&mut r.a, KeyCode::Enter);
    key(&mut r.a, KeyCode::F(5));
    assert!(r.ends().contains("[1, 2]"));
}

#[test]
fn find_does_not_hide_that_it_found_nothing() {
    for cmd in [Cmd::Find, Cmd::Replace] {
        let mut r = Run::idle("x = 1\n");
        r.a.run(cmd);
        typed(&mut r.a, "xyz");
        key(&mut r.a, KeyCode::Enter);
        for (w, h) in [(80, 24), (60, 24), (40, 12)] {
            r.a.event(Event::Resize(w, h));
            let s = screen(&mut r.a);
            assert!(s.contains("Not found: xyz") && s.contains("Cancel"), "{w}: {s}");
        }
    }
}

#[test]
fn a_suggestion_nobody_can_see_is_not_accepted() {
    let mut r = Run::idle("");
    r.a.services = vec![Box::new(Silent)];
    typed(&mut r.a, "cu");
    let items = vec![Item { label: "customer".into(), kind: "word".into() }];
    r.a.message(Msg::Answer { id: r.a.requests, rank: 0, answer: Answer::Items(items) });
    assert!(r.a.completing());
    r.a.zoomed = true;
    r.a.focus = Pane::Output; // the editor is not on screen
    assert!(r.a.popup_rect().is_none() && !r.a.completing());
}

#[test]
fn a_debugger_that_stops_reading_is_given_up() {
    let mut r = fake_debugger("exec sleep 30 <&-");
    let end = Instant::now() + Duration::from_secs(5);
    while r.a.session.debugging() {
        assert!(Instant::now() < end, "still waiting for it");
        r.a.message(Msg::Dap(r.a.session.id(), serde_json::json!({"type": "event", "event": "initialized"})));
        if let Ok(m) = r.rx.recv_timeout(Duration::from_millis(50)) { r.a.message(m) }
    }
}

#[test]
fn ctrl_r_loads_what_another_program_wrote() {
    let mut r = Run::idle("one\ntwo = 2\nthree\n");
    let p = r.dir.path().join("prog.py");
    let text = |r: &Run| r.a.files.doc().buffer.text();
    ctrl(&mut r.a, 'r');
    assert!(r.a.message.as_ref().unwrap().contains("has not changed"));

    // Nothing to lose: no question, and the place and breakpoint stay.
    r.a.toggle_breakpoint(1);
    r.a.files.doc_mut().buffer.jump(pos(1, 3));
    r.a.error_mark = Some((0, r.a.files.doc().buffer.revision()));
    std::fs::write(&p, "ONE\ntwo = 22\n").unwrap();
    ctrl(&mut r.a, 'r');
    let buf = &r.a.files.doc().buffer;
    assert_eq!((buf.text().as_str(), buf.cursor), ("ONE\ntwo = 22\n", pos(1, 3)));
    assert!(buf.breakpoints().contains(&1) && !buf.modified() && r.a.error_line().is_none());

    // Unsaved changes: Enter is the safe answer.
    typed(&mut r.a, "x");
    std::fs::write(&p, "é").unwrap();
    let mine = text(&r);
    ctrl(&mut r.a, 'r');
    assert!(screen(&mut r.a).contains("unsaved changes in prog.py will be lost"));
    key(&mut r.a, KeyCode::Enter);
    assert!(text(&r) == mine && !r.a.covered());
    ctrl(&mut r.a, 'r');
    key(&mut r.a, KeyCode::Char('r'));
    assert_eq!((text(&r).as_str(), r.a.files.doc().buffer.cursor), ("é", pos(0, 2)));

    // Deleted meanwhile, also while the question is open: the text stays.
    typed(&mut r.a, "y");
    ctrl(&mut r.a, 'r');
    std::fs::remove_file(&p).unwrap();
    key(&mut r.a, KeyCode::Char('r'));
    assert_eq!(text(&r), "éy");
    ctrl(&mut r.a, 'r');
    assert!(text(&r) == "éy" && r.a.message.as_ref().unwrap().contains("not on disk"));
}
