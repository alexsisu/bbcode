//! What is open over the panes: at most one thing, which gets the keys and the mouse.
use super::*;
use crate::form::plain;

pub enum Overlay {
    /// Open menu and highlighted item.
    Menu(usize, usize),
    Form(Form),
    Picker(Picker<Pick>),
}

impl App {
    /// Something is open over the panes. Events must not change the file under it.
    pub(super) fn covered(&self) -> bool { self.overlay.is_some() }

    pub fn menu(&self) -> Option<(usize, usize)> {
        if let Some(Overlay::Menu(m, i)) = self.overlay { Some((m, i)) } else { None }
    }

    pub fn form(&self) -> Option<&Form> {
        if let Some(Overlay::Form(f)) = &self.overlay { Some(f) } else { None }
    }

    pub fn picker(&self) -> Option<&Picker<Pick>> {
        if let Some(Overlay::Picker(p)) = &self.overlay { Some(p) } else { None }
    }

    pub(super) fn picker_mut(&mut self) -> Option<&mut Picker<Pick>> {
        if let Some(Overlay::Picker(p)) = &mut self.overlay { Some(p) } else { None }
    }

    pub(super) fn show_menu(&mut self, menu: usize, item: usize) { self.overlay = Some(Overlay::Menu(menu, item)) }
    pub(super) fn show_form(&mut self, f: Form) { self.overlay = Some(Overlay::Form(f)) }
    pub(super) fn show_picker(&mut self, p: Picker<Pick>) { self.overlay = Some(Overlay::Picker(p)) }

    // ---- keys ----

    /// False if nothing is open that could take the key.
    pub(super) fn overlay_key(&mut self, k: KeyEvent, cmd: Option<Cmd>) -> bool {
        let pasted = if cmd == Some(Cmd::Paste) { Some(self.clipboard.paste()) } else { None };
        match &mut self.overlay {
            None => return false,
            Some(Overlay::Picker(p)) => {
                let what = match pasted {
                    Some(text) => {
                        p.paste(&text);
                        Picked::Moved
                    }
                    None => p.key(k),
                };
                self.picked(what);
            }
            Some(Overlay::Form(f)) => match pasted {
                Some(text) => f.paste(&text),
                None => {
                    let o = f.key(k);
                    self.outcome(o);
                }
            },
            Some(Overlay::Menu(m, i)) => {
                let (m, i) = (*m, *i);
                self.menu_key(k, m, i);
            }
        }
        true
    }

    /// Alt and a menu's first letter.
    pub(super) fn menu_letter(k: KeyEvent) -> Option<usize> {
        let KeyCode::Char(c) = k.code else { return None };
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        MENUS.iter().position(|m| alt && m.title.starts_with(c.to_ascii_uppercase()))
    }

    fn menu_key(&mut self, k: KeyEvent, m: usize, i: usize) {
        if let Some(other) = Self::menu_letter(k) {
            return self.show_menu(other, 0);
        }
        let items = MENUS[m].items;
        let step = |from: usize, by: usize| {
            let mut n = from;
            loop {
                n = (n + by) % items.len();
                if items[n].cmd.is_some() {
                    return n;
                }
            }
        };
        let cmd = match k.code {
            KeyCode::Esc | KeyCode::F(10) => return self.overlay = None,
            KeyCode::Left => return self.show_menu((m + MENUS.len() - 1) % MENUS.len(), 0),
            KeyCode::Right => return self.show_menu((m + 1) % MENUS.len(), 0),
            KeyCode::Down => return self.show_menu(m, step(i, 1)),
            KeyCode::Up => return self.show_menu(m, step(i, items.len() - 1)),
            KeyCode::Enter => items[i].cmd,
            KeyCode::Char(c) if plain(k) => {
                items.iter().find(|it| hotkey(it.label) == Some(c.to_ascii_lowercase())).and_then(|it| it.cmd)
            }
            _ => Cmd::from_key(k),
        };
        if let Some(cmd) = cmd {
            self.run(cmd);
        }
    }

    // ---- mouse ----

    /// False if the panes should have it.
    pub(super) fn overlay_mouse(&mut self, m: MouseEvent) -> bool {
        let at = Position::new(m.column, m.row);
        let click = m.kind == MouseEventKind::Down(MouseButton::Left);
        let wheel = match m.kind {
            MouseEventKind::ScrollUp => -1,
            MouseEventKind::ScrollDown => 1,
            _ => 0,
        };
        let desk = self.desk();
        match &mut self.overlay {
            Some(Overlay::Picker(p)) => {
                let what = if click { p.click(at, desk) } else if wheel != 0 { p.step(wheel) } else { Picked::Stay };
                self.picked(what);
            }
            Some(Overlay::Form(f)) if click => {
                let o = if matches!(f.kind, FormKind::Info) { Outcome::Cancel } else { f.click(at, desk) };
                self.outcome(o);
            }
            Some(Overlay::Form(f)) => f.scroll(wheel),
            _ => return self.menu_mouse(m),
        }
        true
    }

    fn menu_mouse(&mut self, m: MouseEvent) -> bool {
        let at = Position::new(m.column, m.row);
        let click = m.kind == MouseEventKind::Down(MouseButton::Left);
        let drag = m.kind == MouseEventKind::Drag(MouseButton::Left);
        let open = self.menu().map(|(i, _)| i);
        if click || (drag && open.is_some()) {
            if let Some(i) = (0..MENUS.len()).find(|&i| self.menu_title_rect(i).contains(at)) {
                // A second click on the title closes the menu.
                if click && open == Some(i) { self.overlay = None } else { self.show_menu(i, 0) }
                return true;
            }
        }
        let Some(open) = open else { return false };
        let r = self.menu_rect(open);
        let row = (m.row as usize).wrapping_sub(r.y as usize + 1);
        let hit = MENUS[open].items.get(row).filter(|_| r.contains(at)).and_then(|it| it.cmd);
        match (hit, m.kind) {
            // Acting on release supports both click-click and press-drag-release.
            (Some(cmd), MouseEventKind::Up(MouseButton::Left)) => self.run(cmd),
            (Some(_), _) if click || drag => self.show_menu(open, row),
            (None, _) if click && !r.contains(at) => self.overlay = None,
            _ => {}
        }
        true
    }
}
