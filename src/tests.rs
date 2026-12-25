use crate::{app::*, command::*, ui::{self, Theme}};
use ratatui::{
    backend::TestBackend,
    crossterm::event::*,
    layout::Rect,
    Terminal,
};

fn app(w: u16, h: u16) -> App {
    App::new(Rect::new(0, 0, w, h), None).unwrap()
}
fn key(a: &mut App, code: KeyCode) {
    a.event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}
fn mouse(a: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    a.event(Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }));
}
const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

fn screen(a: &App) -> String {
    let mut t = Terminal::new(TestBackend::new(a.size.width, a.size.height)).unwrap();
    t.draw(|f| ui::draw(f, a, Theme { truecolor: true })).unwrap();
    t.backend().to_string()
}

#[test]
fn draws_at_any_size_in_every_state() {
    for (w, h) in [(1, 1), (39, 12), (40, 12), (72, 13), (80, 24), (250, 70)] {
        for menu in std::iter::once(None).chain((0..MENUS.len()).map(|m| Some((m, 0)))) {
            for dialog in [None, Some(Dialog::Keys), Some(Dialog::About)] {
                for focus in [Pane::Editor, Pane::Output, Pane::Watches] {
                    for zoomed in [false, true] {
                        let mut a = app(w, h);
                        (a.menu, a.dialog, a.focus, a.zoomed) = (menu, dialog, focus, zoomed);
                        screen(&a);
                    }
                }
            }
        }
    }
}

#[test]
fn shows_all_panes() {
    let s = screen(&app(80, 24));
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
    assert_eq!((a.menu, a.dialog), (None, Some(Dialog::About)));
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.dialog, None);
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
    assert!(screen(&a).contains("Not built yet: comes with milestone 3"));
}

#[test]
fn scroll_is_clamped() {
    let mut a = app(80, 24);
    a.lines = (0..100).map(|i| i.to_string()).collect();
    key(&mut a, KeyCode::End);
    assert!(screen(&a).contains("100  99"));
    key(&mut a, KeyCode::Home);
    assert_eq!(a.scroll, 0);
}
