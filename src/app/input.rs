//! Keyboard and mouse.
use super::*;

impl App {
    pub(super) fn wheel(&mut self, delta: isize) {
        let page = self.text_rect().map_or(1, |r| r.height as usize);
        let max = self.files.doc().buffer.lines().len().saturating_sub(page);
        self.files.doc_mut().scroll.0 = self.files.doc().scroll.0.saturating_add_signed(delta).min(max);
        self.follow = false;
    }

    pub(super) fn keep_focus_visible(&mut self) {
        let hidden = match self.focus {
            Pane::Watches => !self.watches_visible(),
            Pane::Navigator => self.navigator_width() == 0,
            _ => false,
        };
        if hidden {
            self.focus = Pane::Editor;
        }
    }

    pub fn event(&mut self, ev: Event) {
        self.handle(ev);
        self.catch_up();
    }

    fn handle(&mut self, ev: Event) {
        if self.too_small() && !matches!(ev, Event::Resize(..)) {
            // Nobody can see what a key would do, except leave when nothing can be lost.
            let exit = matches!(ev, Event::Key(k) if k.kind != KeyEventKind::Release && Cmd::from_key(k) == Some(Cmd::Exit));
            self.quit |= exit && self.files.unsaved(&[]).is_none() && !self.session.busy();
            return;
        }
        if !matches!(&ev, Event::Mouse(m) if !matches!(m.kind, MouseEventKind::Down(_))) {
            self.touched = true;
        }
        match ev {
            Event::Resize(w, h) => {
                self.size = Rect::new(0, 0, w, h);
                self.keep_focus_visible();
            }
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
            Event::Paste(text) => {
                self.completion = None;
                let listens = self.program_listens();
                match &mut self.overlay {
                    Some(Overlay::Picker(p)) => p.paste(&text),
                    Some(Overlay::Form(f)) => f.paste(&text),
                    Some(Overlay::Menu(..)) => {}
                    None if listens => self.session.paste(&text),
                    None if self.focus == Pane::Editor => {
                        self.files.doc_mut().buffer.insert(&text);
                        self.follow = true;
                    }
                    None => {}
                }
            }
            Event::Mouse(m) => self.mouse(m),
            _ => {}
        }
    }

    pub(super) fn key(&mut self, k: KeyEvent) {
        let cmd = Cmd::from_key(k);
        if cmd == Some(Cmd::Exit) {
            self.picked(Picked::Cancel);
            return self.run(Cmd::Exit);
        }
        if self.overlay_key(k, cmd) || self.option_arrow(k) {
            return;
        }
        if let Some(m) = Self::menu_letter(k) {
            return self.show_menu(m, 0);
        }
        // A running program gets every key except the function keys (and Ctrl+Q, above).
        if self.program_listens() && !matches!(k.code, KeyCode::F(_)) {
            return self.program_key(k);
        }
        if self.focus == Pane::Editor && self.completion_key(k) {
            return;
        }
        if let Some(cmd) = cmd.filter(|c| self.focus == Pane::Editor || !c.edits()) {
            return self.run(cmd);
        }
        self.message = None;
        match self.focus {
            Pane::Editor => self.type_key(k),
            _ if k.code == KeyCode::Esc => self.focus = Pane::Editor,
            Pane::Watches => self.side_key(k),
            Pane::Navigator => self.tree_key(k),
            Pane::Output => self.output_key(k),
        }
    }

    /// macOS terminals send Option+arrows as Alt+b / Alt+f; there, F10 reaches the File menu.
    fn option_arrow(&mut self, k: KeyEvent) -> bool {
        let to = match k.code {
            KeyCode::Char('b') => Move::WordLeft,
            KeyCode::Char('f') => Move::WordRight,
            _ => return false,
        };
        let yes = cfg!(target_os = "macos") && self.focus == Pane::Editor && k.modifiers == KeyModifiers::ALT;
        if yes {
            self.follow = true;
            self.files.doc_mut().buffer.go(to, false);
        }
        yes
    }

    /// The keyboard is talking to a running program.
    pub(super) fn program_listens(&self) -> bool {
        self.focus == Pane::Output && !self.covered() && self.session.running()
    }

    fn program_key(&mut self, k: KeyEvent) {
        self.message = None;
        let shift = k.modifiers == KeyModifiers::SHIFT;
        match (k.code, self.session.runner_mut()) {
            (KeyCode::PageUp, Some(r)) if shift => r.scroll(5),
            (KeyCode::PageDown, Some(r)) if shift => r.scroll(-5),
            _ => self.session.key(k),
        }
    }

    /// Look through what a finished program printed.
    fn output_key(&mut self, k: KeyEvent) {
        let up = match k.code {
            KeyCode::Up => 1,
            KeyCode::Down => -1,
            KeyCode::PageUp => 10,
            KeyCode::PageDown => -10,
            KeyCode::Home => isize::MAX,
            KeyCode::End => isize::MIN,
            _ => return,
        };
        if let Some(r) = self.session.runner_mut() {
            r.scroll(up);
        }
    }

    /// A key for the text, which may open, narrow or close the suggestions.
    fn type_key(&mut self, k: KeyEvent) {
        let popup = self.completing();
        self.edit_key(k);
        let plain = !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match k.code {
            KeyCode::Char(c) if plain && (c.is_alphanumeric() || c == '_' || c == '.') => self.complete(false),
            KeyCode::Backspace if plain && popup => self.complete(false),
            _ => self.completion = None,
        }
    }

    fn tree_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Up => self.tree.step(-1),
            KeyCode::Down => self.tree.step(1),
            KeyCode::PageUp => self.tree.step(-10),
            KeyCode::PageDown => self.tree.step(10),
            KeyCode::Home => self.tree.step(isize::MIN),
            KeyCode::End => self.tree.step(isize::MAX),
            KeyCode::Right => self.tree.set_open(true),
            KeyCode::Left => self.tree.set_open(false),
            KeyCode::Enter | KeyCode::Char(' ') => self.tree_open(),
            // Start typing a name to search for it.
            KeyCode::Char(c) if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                self.pick_file();
                if let Some(p) = self.picker_mut() {
                    p.paste(c.encode_utf8(&mut [0; 4]));
                }
            }
            _ => {}
        }
    }

    fn tree_open(&mut self) {
        if let Some(p) = self.tree.activate() {
            self.open_path(&p);
        }
    }

    pub(super) fn edit_key(&mut self, k: KeyEvent) {
        let page = self.text_rect().map_or(1, |r| r.height.max(2) as isize - 1);
        let buf = &mut self.files.doc_mut().buffer;
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let jump = k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let mv = match k.code {
            KeyCode::Left if jump => Move::WordLeft,
            KeyCode::Right if jump => Move::WordRight,
            KeyCode::Home if jump => Move::Top,
            KeyCode::End if jump => Move::Bottom,
            KeyCode::Left => Move::Left,
            KeyCode::Right => Move::Right,
            KeyCode::Up => Move::Up,
            KeyCode::Down => Move::Down,
            KeyCode::Home => Move::Home,
            KeyCode::End => Move::End,
            KeyCode::PageUp => Move::Page(-page),
            KeyCode::PageDown => Move::Page(page),
            _ => {
                match k.code {
                    KeyCode::Char(c) if !jump => buf.type_char(c),
                    KeyCode::Enter => buf.newline(),
                    KeyCode::Tab => buf.tab(),
                    KeyCode::BackTab => buf.untab(),
                    KeyCode::Backspace => {
                        if jump && buf.selection().is_none() {
                            buf.go(Move::WordLeft, true);
                        }
                        buf.backspace();
                    }
                    KeyCode::Delete => buf.delete(),
                    KeyCode::Esc => buf.jump(buf.cursor),
                    _ => return,
                }
                self.follow = true;
                return;
            }
        };
        buf.go(mv, shift);
        self.follow = true;
    }

    /// Text position under a screen cell, clamped to the text area.
    pub(super) fn pos_at(&self, x: u16, y: u16) -> Option<Pos> {
        let r = self.text_rect()?;
        let lines = self.files.doc().buffer.lines();
        let (top, left) = self.files.doc().scroll;
        // One row beyond the edge, so dragging past it scrolls.
        let row = (y.clamp(r.y.saturating_sub(1), r.bottom()) as isize) - r.y as isize;
        let line = top.saturating_add_signed(row).min(lines.len() - 1);
        let col = left + x.clamp(r.x, r.right()).saturating_sub(r.x) as usize;
        Some(pos(line, byte_at(&lines[line], col)))
    }

    pub(super) fn text_click(&mut self, x: u16, y: u16) {
        let Some(p) = self.pos_at(x, y) else { return };
        let double = self.last_click.is_some_and(|(t, q)| q == p && t.elapsed() < Duration::from_millis(400));
        if double {
            self.files.doc_mut().buffer.select_word(p);
            self.last_click = None;
        } else {
            self.files.doc_mut().buffer.point(p, false);
            self.last_click = Some((Instant::now(), p));
            self.selecting = true;
        }
        self.message = None;
    }

    pub(super) fn mouse(&mut self, m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        match m.kind {
            MouseEventKind::Up(MouseButton::Left) => self.selecting = false,
            MouseEventKind::Drag(MouseButton::Left) if self.selecting && !self.covered() => {
                if let Some(p) = self.pos_at(m.column, m.row) {
                    self.files.doc_mut().buffer.point(p, true);
                    self.follow = true;
                }
                return;
            }
            _ => {}
        }
        if self.overlay_mouse(m) {
            return;
        }
        let l = self.layout();
        let hit = [(Pane::Navigator, l.navigator), (Pane::Editor, l.editor), (Pane::Output, l.output), (Pane::Watches, l.watches)]
            .into_iter()
            .find_map(|(p, r)| r.filter(|r| r.contains(at)).map(|r| (p, r)));
        match (m.kind, hit) {
            (MouseEventKind::ScrollUp, Some((pane, _))) => self.wheel_over(pane, -1),
            (MouseEventKind::ScrollDown, Some((pane, _))) => self.wheel_over(pane, 1),
            (MouseEventKind::Down(MouseButton::Left), _) => {
                if self.popup_click(at) {
                    return;
                }
                self.completion = None;
                match hit {
                    Some((pane, r)) => self.pane_click(pane, r, at),
                    None => self.hint_click(at),
                }
            }
            _ => {}
        }
    }

    fn wheel_over(&mut self, pane: Pane, down: isize) {
        match pane {
            Pane::Editor => self.wheel(3 * down),
            Pane::Navigator => self.tree.step(3 * down),
            Pane::Output => {
                if let Some(r) = self.session.runner_mut() {
                    r.scroll(-3 * down);
                }
            }
            Pane::Watches => {
                self.side_scroll = self.side_scroll.saturating_add_signed(2 * down);
                self.side_row = self.side_row.max(self.side_scroll);
            }
        }
    }

    fn popup_click(&mut self, at: Position) -> bool {
        let Some(r) = self.popup_rect().filter(|r| r.contains(at)) else { return false };
        let first = self.completion.as_ref().map_or(0, |p| p.first(r.height as usize - 2));
        if at.y > r.y && at.y + 1 < r.bottom() {
            self.accept(Some(first + (at.y - r.y - 1) as usize));
        }
        true
    }

    fn pane_click(&mut self, pane: Pane, r: Rect, at: Position) {
        self.focus = pane;
        if Self::zoom_button(r).contains(at) {
            return self.run(Cmd::Zoom);
        }
        if pane == Pane::Editor && Self::close_button(r).contains(at) {
            return self.run(Cmd::Close);
        }
        if at.y <= r.y || at.y + 1 >= r.bottom() {
            return; // the frame
        }
        let row = (at.y - r.y - 1) as usize;
        match pane {
            Pane::Editor if at.x > r.x && at.x <= r.x + self.gutter() => {
                let line = self.files.doc().scroll.0 + row;
                if line < self.files.doc().buffer.lines().len() {
                    self.toggle_breakpoint(line);
                }
            }
            Pane::Editor => self.text_click(at.x, at.y),
            Pane::Navigator => {
                let row = self.tree.scroll + row;
                if row < self.tree.rows.len() {
                    self.tree.selected = row;
                    self.tree_open();
                }
            }
            Pane::Watches => {
                let row = self.side_scroll + row;
                if row < self.side_rows().len() {
                    self.side_row = row;
                    self.side_action();
                }
            }
            Pane::Output => {
                // Clicking a traceback line opens that place.
                let to = self.session.runner().and_then(|run| run.reference(&run.line_at(row as u16)));
                if let Some((path, line)) = to {
                    self.visit(path, line);
                }
            }
        }
    }

    fn hint_click(&mut self, at: Position) {
        if self.message.take().is_some() {
            return; // the hints were covered; the first click reveals them
        }
        let cmd = self.hint_rects().find(|(r, _)| r.contains(at)).map(|(_, i)| HINTS[i].2);
        if let Some(cmd) = cmd {
            self.run(cmd);
        }
    }
}
