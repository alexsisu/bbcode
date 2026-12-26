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
        match ev {
            Event::Resize(w, h) => {
                self.size = Rect::new(0, 0, w, h);
                self.keep_focus_visible();
            }
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
            Event::Paste(text) => {
                self.completion = None;
                if let Some(p) = &mut self.picker {
                    p.paste(&text);
                } else if let Some(f) = &mut self.form {
                    f.paste(&text);
                } else if let Some(r) = self.program() {
                    r.paste(&text);
                } else if self.focus == Pane::Editor && self.menu.is_none() {
                    self.files.doc_mut().buffer.insert(&text);
                    self.follow = true;
                }
            }
            Event::Mouse(m) if !self.too_small() => self.mouse(m),
            _ => {}
        }
    }

    pub(super) fn key(&mut self, k: KeyEvent) {
        let cmd = Cmd::from_key(k);
        if cmd == Some(Cmd::Exit) {
            self.picked(Picked::Cancel);
            return self.run(Cmd::Exit);
        }
        if let Some(p) = &mut self.picker {
            let what = if cmd == Some(Cmd::Paste) {
                p.paste(&self.clipboard.paste());
                Picked::Moved
            } else {
                p.key(k)
            };
            return self.picked(what);
        }
        if let Some(f) = &mut self.form {
            if cmd == Some(Cmd::Paste) {
                f.paste(&self.clipboard.paste());
                return;
            }
            let o = f.key(k);
            return self.outcome(o);
        }
        // macOS terminals send Option+arrows as Alt+b / Alt+f; there, F10 reaches the File menu.
        let mac_word = cfg!(target_os = "macos") && self.focus == Pane::Editor && self.menu.is_none();
        if mac_word && k.modifiers == KeyModifiers::ALT && matches!(k.code, KeyCode::Char('b' | 'f')) {
            let m = if k.code == KeyCode::Char('b') { Move::WordLeft } else { Move::WordRight };
            self.follow = true;
            return self.files.doc_mut().buffer.go(m, false);
        }
        if let KeyCode::Char(c) = k.code {
            if k.modifiers.contains(KeyModifiers::ALT) {
                if let Some(i) = MENUS.iter().position(|m| m.title.starts_with(c.to_ascii_uppercase())) {
                    self.menu = Some((i, 0));
                    return;
                }
            }
        }
        if let Some((m, i)) = self.menu {
            return self.menu_key(k, m, i);
        }
        // A running program gets every key except the function keys (and Ctrl+Q, above).
        if !matches!(k.code, KeyCode::F(_)) {
            if let Some(r) = self.program() {
                match k.code {
                    KeyCode::PageUp if k.modifiers == KeyModifiers::SHIFT => r.scroll(5),
                    KeyCode::PageDown if k.modifiers == KeyModifiers::SHIFT => r.scroll(-5),
                    _ => r.key(k),
                }
                self.message = None;
                return;
            }
        }
        if self.focus == Pane::Editor && self.completion_key(k) {
            return;
        }
        if let Some(cmd) = cmd.filter(|c| self.focus == Pane::Editor || !c.edits()) {
            return self.run(cmd);
        }
        self.message = None;
        if self.focus == Pane::Editor {
            let popup = self.completing();
            self.edit_key(k);
            let plain = !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
            match k.code {
                KeyCode::Char(c) if plain && (c.is_alphanumeric() || c == '_' || c == '.') => self.complete(false),
                KeyCode::Backspace if plain && popup => self.complete(false),
                _ => self.completion = None,
            }
        } else if k.code == KeyCode::Esc {
            self.focus = Pane::Editor;
        } else if self.focus == Pane::Watches {
            self.side_key(k);
        } else if self.focus == Pane::Navigator {
            self.tree_key(k);
        } else if let (Pane::Output, Some(r)) = (self.focus, &mut self.runner) {
            match k.code {
                KeyCode::Up => r.scroll(1),
                KeyCode::Down => r.scroll(-1),
                KeyCode::PageUp => r.scroll(10),
                KeyCode::PageDown => r.scroll(-10),
                KeyCode::Home => r.scroll(isize::MAX),
                KeyCode::End => r.scroll(isize::MIN),
                _ => {}
            }
        }
    }

    /// Something is open over the panes. Events must not change the file under it.
    pub(super) fn overlay(&self) -> bool {
        self.menu.is_some() || self.form.is_some() || self.picker.is_some()
    }

    /// The running program, if it is what the keyboard is talking to.
    pub(super) fn program(&mut self) -> Option<&mut Runner> {
        let listening = self.focus == Pane::Output && !self.overlay();
        self.runner.as_mut().filter(|r| listening && r.running())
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
                if let Some(p) = &mut self.picker {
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

    pub(super) fn menu_key(&mut self, k: KeyEvent, m: usize, i: usize) {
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
        match k.code {
            KeyCode::Esc | KeyCode::F(10) => self.menu = None,
            KeyCode::Left => self.menu = Some(((m + MENUS.len() - 1) % MENUS.len(), 0)),
            KeyCode::Right => self.menu = Some(((m + 1) % MENUS.len(), 0)),
            KeyCode::Down => self.menu = Some((m, step(i, 1))),
            KeyCode::Up => self.menu = Some((m, step(i, items.len() - 1))),
            KeyCode::Enter => {
                if let Some(c) = items[i].cmd {
                    self.run(c)
                }
            }
            KeyCode::Char(c) => {
                let hit = items.iter().find(|it| hotkey(it.label) == Some(c.to_ascii_lowercase()));
                if let Some(cmd) = hit.and_then(|it| it.cmd) {
                    self.run(cmd);
                }
            }
            _ => {
                if let Some(cmd) = Cmd::from_key(k) {
                    self.run(cmd);
                }
            }
        }
    }

    pub(super) fn mouse(&mut self, m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        let click = m.kind == MouseEventKind::Down(MouseButton::Left);
        let drag = m.kind == MouseEventKind::Drag(MouseButton::Left);
        if m.kind == MouseEventKind::Up(MouseButton::Left) {
            self.selecting = false;
        }
        let desk = self.desk();
        if let Some(p) = &mut self.picker {
            let what = match m.kind {
                MouseEventKind::ScrollUp => p.step(-1),
                MouseEventKind::ScrollDown => p.step(1),
                _ if click => p.click(at, desk),
                _ => Picked::Stay,
            };
            return self.picked(what);
        }
        if let Some(f) = &mut self.form {
            match m.kind {
                MouseEventKind::ScrollUp => f.scroll(-1),
                MouseEventKind::ScrollDown => f.scroll(1),
                _ if click => {
                    let o = if matches!(f.kind, FormKind::Info) { Outcome::Cancel } else { f.click(at, desk) };
                    self.outcome(o);
                }
                _ => {}
            }
            return;
        }
        if drag && self.selecting {
            if let Some(p) = self.pos_at(m.column, m.row) {
                self.files.doc_mut().buffer.point(p, true);
                self.follow = true;
            }
            return;
        }
        if click || (drag && self.menu.is_some()) {
            if let Some(i) = (0..MENUS.len()).find(|&i| self.menu_title_rect(i).contains(at)) {
                let same = self.menu.is_some_and(|(open, _)| open == i);
                self.menu = if click && same { None } else { Some((i, 0)) };
                return;
            }
        }
        if let Some((open, _)) = self.menu {
            let r = self.menu_rect(open);
            let row = (m.row as usize).wrapping_sub(r.y as usize + 1);
            let hit = MENUS[open].items.get(row).filter(|_| r.contains(at)).and_then(|it| it.cmd);
            match (hit, m.kind) {
                // Acting on release supports both click-click and press-drag-release.
                (Some(cmd), MouseEventKind::Up(MouseButton::Left)) => self.run(cmd),
                (Some(_), _) if click || drag => self.menu = Some((open, row)),
                (None, _) if click && !r.contains(at) => self.menu = None,
                _ => {}
            }
            return;
        }
        if let Some(r) = self.popup_rect().filter(|r| click && r.contains(at)) {
            let first = self.completion.as_ref().map_or(0, |p| p.first(r.height as usize - 2));
            if at.y > r.y && at.y + 1 < r.bottom() {
                self.accept(Some(first + (at.y - r.y - 1) as usize));
            }
            return;
        }
        if click {
            self.completion = None;
        }
        let l = self.layout();
        let hit = [(Pane::Navigator, l.navigator), (Pane::Editor, l.editor), (Pane::Output, l.output), (Pane::Watches, l.watches)]
            .into_iter()
            .find_map(|(p, r)| r.filter(|r| r.contains(at)).map(|r| (p, r)));
        match m.kind {
            MouseEventKind::ScrollUp if matches!(hit, Some((Pane::Editor, _))) => self.wheel(-3),
            MouseEventKind::ScrollDown if matches!(hit, Some((Pane::Editor, _))) => self.wheel(3),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if matches!(hit, Some((Pane::Output, _))) => {
                if let Some(r) = &mut self.runner {
                    r.scroll(if m.kind == MouseEventKind::ScrollUp { 3 } else { -3 });
                }
            }
            MouseEventKind::ScrollUp if matches!(hit, Some((Pane::Navigator, _))) => self.tree.step(-3),
            MouseEventKind::ScrollDown if matches!(hit, Some((Pane::Navigator, _))) => self.tree.step(3),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if matches!(hit, Some((Pane::Watches, _))) => {
                let d = if m.kind == MouseEventKind::ScrollUp { -2 } else { 2 };
                self.side_scroll = self.side_scroll.saturating_add_signed(d);
                self.side_row = self.side_row.max(self.side_scroll);
            }
            _ if click => {
                if let Some((pane, r)) = hit {
                    self.focus = pane;
                    if Self::zoom_button(r).contains(at) {
                        self.run(Cmd::Zoom);
                    } else if pane == Pane::Editor && Self::close_button(r).contains(at) {
                        self.run(Cmd::Close);
                    } else if pane == Pane::Editor && at.y > r.y && at.y + 1 < r.bottom() {
                        let line = self.files.doc().scroll.0 + (at.y - r.y - 1) as usize;
                        if at.x > r.x && at.x <= r.x + self.gutter() {
                            if line < self.files.doc().buffer.lines().len() {
                                self.toggle_breakpoint(line);
                            }
                            return;
                        }
                        self.text_click(at.x, at.y);
                    } else if pane == Pane::Navigator && at.y > r.y && at.y + 1 < r.bottom() {
                        let row = self.tree.scroll + (at.y - r.y - 1) as usize;
                        if row < self.tree.rows.len() {
                            self.tree.selected = row;
                            self.tree_open();
                        }
                    } else if pane == Pane::Watches && at.y > r.y && at.y + 1 < r.bottom() {
                        let row = self.side_scroll + (at.y - r.y - 1) as usize;
                        if row < self.side_rows().len() {
                            self.side_row = row;
                            self.side_action();
                        }
                    } else if pane == Pane::Output && at.y > r.y && at.y + 1 < r.bottom() {
                        // Clicking a traceback line opens that place.
                        let to = self.runner.as_ref().and_then(|run| run.reference(&run.line_at(at.y - r.y - 1)));
                        if let Some((path, line)) = to {
                            self.visit(path, line);
                        }
                    }
                } else if self.message.is_some() {
                    self.message = None; // the hints are covered; first click reveals them
                } else {
                    let cmd = self.hint_rects().find(|(r, _)| r.contains(at)).map(|(_, i)| HINTS[i].2);
                    if let Some(cmd) = cmd {
                        self.run(cmd);
                    }
                }
            }
            _ => {}
        }
    }
}
