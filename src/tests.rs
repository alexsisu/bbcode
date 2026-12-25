use crate::{app::*, buffer::pos, clipboard::Clipboard, command::*, ui::{self, Theme}};
use ratatui::{
    backend::TestBackend,
    crossterm::event::*,
    layout::Rect,
    Terminal,
};

fn app(w: u16, h: u16) -> App {
    App::new(Rect::new(0, 0, w, h), None, Clipboard::private()).unwrap()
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
    t.draw(|f| ui::draw(f, a, Theme { truecolor: true })).unwrap();
    t.backend().to_string()
}

const CMDS: &[Option<Cmd>] = &[None, Some(Cmd::Keys), Some(Cmd::Open), Some(Cmd::SaveAs), Some(Cmd::Replace), Some(Cmd::Exit)];

fn draws_every_state(w: u16, h: u16) {
    let mut a = app(w, h);
    a.doc.buffer.insert("日本\tx = 'é'\n\n# hi");
    for menu in std::iter::once(None).chain((0..MENUS.len()).map(|m| Some((m, 0)))) {
        for cmd in CMDS {
            for focus in [Pane::Editor, Pane::Output, Pane::Watches] {
                for zoomed in [false, true] {
                    a.form = None;
                    if let Some(c) = cmd { a.run(*c) }
                    (a.menu, a.focus, a.zoomed) = (menu, focus, zoomed);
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
    let s = screen(&mut app(80, 24));
    for want in ["File", "Help", "NONAME.PY", "Watches", "Output", "F10 Menu", "[■]"] {
        assert!(s.contains(want), "{want} missing:\n{s}");
    }
}

#[test]
fn menu_keyboard_navigation_skips_separators() {
    let mut a = app(80, 24);
    key(&mut a, KeyCode::F(10));
    key(&mut a, KeyCode::Up); // wraps to Exit
    assert_eq!(a.menu, Some((0, 6)));
    key(&mut a, KeyCode::Up); // over the separator
    assert_eq!(a.menu, Some((0, 4)));
    key(&mut a, KeyCode::Left);
    assert_eq!(a.menu, Some((MENUS.len() - 1, 0)));
    key(&mut a, KeyCode::Char('a'));
    assert!(a.menu.is_none() && a.form.as_ref().unwrap().title == "About");
    key(&mut a, KeyCode::Esc);
    assert!(a.form.is_none());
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
    assert_eq!(a.menu, Some((0, 0)), "stays open after the title click");
    let r = a.menu_rect(0);
    mouse(&mut a, DOWN, r.x + 3, r.y + 7);
    assert!(!a.quit);
    mouse(&mut a, UP, r.x + 3, r.y + 7);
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

#[test]
fn unbuilt_commands_say_so() {
    let mut a = app(80, 24);
    key(&mut a, KeyCode::F(5));
    assert!(screen(&mut a).contains("Not built yet: comes with milestone 3"));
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
    a.form.as_ref().map_or("", |f| f.title)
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
    assert!(!a.doc.buffer.modified() && a.message.as_deref() == Some("Saved new.py"));
    ctrl(&mut a, 'n');
    assert_eq!(a.doc.buffer.text(), "");
    a.run(Cmd::SaveAs); // onto an existing file: asks, and Enter means Cancel
    typed(&mut a, p.to_str().unwrap());
    key(&mut a, KeyCode::Enter);
    assert_eq!(title(&a), "Overwrite?");
    key(&mut a, KeyCode::Enter);
    assert!(a.form.is_none() && std::fs::read_to_string(&p).unwrap().len() > 5);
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
    assert_eq!(a.doc.buffer.text(), "sub/deep.py");
    a.run(Cmd::Open);
    typed(&mut a, "ep.py"); // a full .py name is meant literally, not as a filter
    key(&mut a, KeyCode::Enter);
    assert_eq!((a.doc.name().as_str(), a.doc.buffer.text().as_str()), ("ep.py", ""));
}

#[test]
fn unsaved_work_is_guarded() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.py");
    std::fs::write(&p, "x").unwrap();
    let mut a = App::new(Rect::new(0, 0, 80, 24), Some(&p), Clipboard::private()).unwrap();
    typed(&mut a, "1");
    ctrl(&mut a, 'q');
    assert!(!a.quit && title(&a) == "Unsaved changes");
    key(&mut a, KeyCode::Esc);
    assert!(!a.quit && a.form.is_none());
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
    assert!(!a.quit && a.doc.buffer.modified() && a.doc.path.is_none());
    assert!(a.message.unwrap().starts_with("Error"));
}

#[test]
fn clipboard_find_and_replace() {
    let mut a = app(80, 24);
    a.event(Event::Paste("one two\rone".into()));
    assert_eq!(a.doc.buffer.text(), "one two\none");
    ctrl(&mut a, 'a');
    ctrl(&mut a, 'c');
    key(&mut a, KeyCode::End);
    ctrl(&mut a, 'v');
    assert_eq!(a.doc.buffer.text(), "one two\noneone two\none");
    ctrl(&mut a, 'r');
    typed(&mut a, "ONE");
    key(&mut a, KeyCode::Tab);
    typed(&mut a, "1");
    for _ in 0..2 { key(&mut a, KeyCode::Enter); } // select the first, replace it
    assert_eq!(a.doc.buffer.text(), "1 two\noneone two\none");
    for _ in 0..3 { key(&mut a, KeyCode::Tab); }
    key(&mut a, KeyCode::Enter); // All
    assert_eq!(a.doc.buffer.text(), "1 two\n11 two\n1");
    assert_eq!(a.message.as_deref(), Some("Replaced 3"));
}

#[test]
fn edit_keys_need_editor_focus() {
    let mut a = app(80, 24);
    typed(&mut a, "abc");
    key(&mut a, KeyCode::F(6));
    ctrl(&mut a, 'z');
    typed(&mut a, "zzz");
    assert_eq!(a.doc.buffer.text(), "abc");
}

#[test]
fn mouse_places_cursor_and_selects() {
    let mut a = app(80, 24);
    a.doc.buffer.insert("hello world\nsecond");
    screen(&mut a);
    let r = a.text_rect().unwrap();
    mouse(&mut a, DOWN, r.x + 6, r.y);
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), r.x + 3, r.y + 1);
    mouse(&mut a, UP, r.x + 3, r.y + 1);
    assert_eq!(a.doc.buffer.selected_text().unwrap(), "world\nsec");
    for _ in 0..2 {
        mouse(&mut a, DOWN, r.x + 7, r.y);
        mouse(&mut a, UP, r.x + 7, r.y);
    }
    assert_eq!(a.doc.buffer.selected_text().unwrap(), "world");
}

#[test]
fn view_follows_cursor_but_not_wheel() {
    let mut a = app(80, 24);
    a.doc.buffer.insert(&(1..=100).map(|i| format!("line{i}")).collect::<Vec<_>>().join("\n"));
    assert!(screen(&mut a).contains("line100"));
    a.doc.buffer.jump(pos(0, 0));
    assert!(screen(&mut a).contains("line1 "));
    for _ in 0..50 { mouse(&mut a, MouseEventKind::ScrollDown, 10, 5); }
    let s = screen(&mut a);
    assert!(s.contains("line100") && !s.contains("line1 "), "{s}");
    typed(&mut a, "x".repeat(200).as_str());
    let s = screen(&mut a);
    assert!(s.contains("xxx") && !s.contains("line2 "), "{s}");
}
