//! IDE state and input handling. Drawing lives in `ui`; both share `Layout` for geometry.
use crate::command::{hotkey, Cmd, HINTS, MENUS};
use anyhow::{Context, Result};
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane { Editor, Output, Watches }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog { Keys, About }

pub struct App {
    pub size: Rect,
    pub focus: Pane,
    pub zoomed: bool,
    pub show_watches: bool,
    /// Open menu and highlighted item.
    pub menu: Option<(usize, usize)>,
    pub dialog: Option<Dialog>,
    pub message: Option<String>,
    pub title: String,
    pub lines: Vec<String>,
    pub scroll: usize,
    pub quit: bool,
}

pub struct Layout {
    pub editor: Option<Rect>,
    pub output: Option<Rect>,
    pub watches: Option<Rect>,
}

pub const MIN_SIZE: (u16, u16) = (40, 12);

impl App {
    pub fn new(size: Rect, file: Option<&Path>) -> Result<Self> {
        let (title, text) = match file {
            Some(p) => (
                p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(),
                std::fs::read_to_string(p).with_context(|| format!("cannot open {}", p.display()))?,
            ),
            None => ("NONAME.PY".into(), String::new()),
        };
        let mut lines: Vec<String> = text.lines().map(display_line).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        Ok(App {
            size, focus: Pane::Editor, zoomed: false, show_watches: true, menu: None, dialog: None,
            message: None, title: display_line(&title), lines, scroll: 0, quit: false,
        })
    }

    pub fn too_small(&self) -> bool {
        self.size.width < MIN_SIZE.0 || self.size.height < MIN_SIZE.1
    }

    pub fn layout(&self) -> Layout {
        let s = self.size;
        let desk = Rect::new(0, 1, s.width, s.height.saturating_sub(2));
        let mut l = Layout { editor: None, output: None, watches: None };
        if self.zoomed {
            *match self.focus {
                Pane::Editor => &mut l.editor,
                Pane::Output => &mut l.output,
                Pane::Watches => &mut l.watches,
            } = Some(desk);
            return l;
        }
        let top = desk.height * 7 / 10;
        let side = if self.watches_visible() { (s.width / 4).clamp(18, 40) } else { 0 };
        l.editor = Some(Rect::new(0, 1, s.width - side, top));
        if side > 0 {
            l.watches = Some(Rect::new(s.width - side, 1, side, top));
        }
        l.output = Some(Rect::new(0, 1 + top, s.width, desk.height - top));
        l
    }

    /// Watches are hidden on narrow terminals so the code keeps its width.
    fn watches_visible(&self) -> bool {
        self.show_watches && self.size.width >= 72
    }

    pub fn menu_title_rect(&self, i: usize) -> Rect {
        let x: usize = 1 + MENUS[..i].iter().map(|m| m.title.len() + 2).sum::<usize>();
        Rect::new(x as u16, 0, MENUS[i].title.len() as u16 + 2, 1).intersection(self.size)
    }

    pub fn menu_rect(&self, i: usize) -> Rect {
        let items = MENUS[i].items;
        let w = items.iter().map(|it| it.label.len() + it.keys.len()).max().unwrap_or(0) as u16 + 7;
        let x = self.menu_title_rect(i).x.min(self.size.width.saturating_sub(w));
        Rect::new(x, 1, w, items.len() as u16 + 2).intersection(self.size)
    }

    pub fn zoom_button(r: Rect) -> Rect {
        Rect::new(r.right().saturating_sub(5), r.y, 3, 1)
    }

    pub fn close_button(r: Rect) -> Rect {
        Rect::new(r.x + 2, r.y, 3, 1)
    }

    pub fn hint_rects(&self) -> impl Iterator<Item = (Rect, usize)> + '_ {
        let mut x = 1;
        HINTS.iter().enumerate().filter_map(move |(i, (k, label, _))| {
            let w = (k.len() + 1 + label.len()) as u16;
            let r = Rect::new(x, self.size.height.saturating_sub(1), w, 1);
            x += w + 2;
            (r.right() <= self.size.width).then_some((r, i))
        })
    }

    fn page(&self) -> usize {
        self.layout().editor.map_or(1, |r| r.height.saturating_sub(2).max(1) as usize)
    }

    fn scroll_by(&mut self, delta: isize) {
        let max = self.lines.len().saturating_sub(self.page());
        self.scroll = self.scroll.saturating_add_signed(delta).min(max);
    }

    pub fn run(&mut self, cmd: Cmd) {
        self.menu = None;
        self.message = None;
        if let Some(when) = cmd.pending() {
            self.message = Some(format!("Not built yet: comes with {when}"));
            return;
        }
        match cmd {
            Cmd::Exit => self.quit = true,
            Cmd::Menu => self.menu = Some((0, 0)),
            Cmd::Keys => self.dialog = Some(Dialog::Keys),
            Cmd::About => self.dialog = Some(Dialog::About),
            Cmd::Zoom => self.zoomed = !self.zoomed,
            Cmd::UserScreen => {
                // Like Alt+F5 in Turbo Pascal: flip to the full output screen and back.
                let showing = self.zoomed && self.focus == Pane::Output;
                self.zoomed = !showing;
                self.focus = if showing { Pane::Editor } else { Pane::Output };
            }
            Cmd::NextPane => {
                self.focus = match self.focus {
                    Pane::Editor => Pane::Output,
                    Pane::Output if self.watches_visible() => Pane::Watches,
                    _ => Pane::Editor,
                }
            }
            Cmd::ToggleWatches => {
                self.show_watches = !self.show_watches;
                if self.show_watches && !self.watches_visible() {
                    self.message = Some("Watches need a window at least 72 columns wide".into());
                }
                self.keep_focus_visible();
            }
            _ => {}
        }
        self.scroll_by(0);
    }

    fn keep_focus_visible(&mut self) {
        if self.focus == Pane::Watches && !self.watches_visible() {
            self.focus = Pane::Editor;
        }
    }

    pub fn event(&mut self, ev: Event) {
        match ev {
            Event::Resize(w, h) => {
                self.size = Rect::new(0, 0, w, h);
                self.keep_focus_visible();
                self.scroll_by(0);
            }
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
            Event::Mouse(m) if !self.too_small() => self.mouse(m),
            _ => {}
        }
    }

    fn key(&mut self, k: KeyEvent) {
        let cmd = Cmd::from_key(k);
        if cmd == Some(Cmd::Exit) {
            return self.run(Cmd::Exit);
        }
        if self.dialog.is_some() {
            if matches!(k.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ')) {
                self.dialog = None;
            }
            return;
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
        if let Some(cmd) = cmd {
            return self.run(cmd);
        }
        self.message = None;
        if self.focus == Pane::Editor {
            let page = self.page() as isize;
            match k.code {
                KeyCode::Up => self.scroll_by(-1),
                KeyCode::Down => self.scroll_by(1),
                KeyCode::PageUp => self.scroll_by(-page),
                KeyCode::PageDown => self.scroll_by(page),
                KeyCode::Home => self.scroll_by(isize::MIN),
                KeyCode::End => self.scroll_by(isize::MAX),
                _ => {}
            }
        }
    }

    fn menu_key(&mut self, k: KeyEvent, m: usize, i: usize) {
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

    fn mouse(&mut self, m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        let click = m.kind == MouseEventKind::Down(MouseButton::Left);
        let drag = m.kind == MouseEventKind::Drag(MouseButton::Left);
        if self.dialog.is_some() {
            if click {
                self.dialog = None;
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
        let l = self.layout();
        let hit = [(Pane::Editor, l.editor), (Pane::Output, l.output), (Pane::Watches, l.watches)]
            .into_iter()
            .find_map(|(p, r)| r.filter(|r| r.contains(at)).map(|r| (p, r)));
        match m.kind {
            MouseEventKind::ScrollUp if matches!(hit, Some((Pane::Editor, _))) => self.scroll_by(-3),
            MouseEventKind::ScrollDown if matches!(hit, Some((Pane::Editor, _))) => self.scroll_by(3),
            _ if click => {
                if let Some((pane, r)) = hit {
                    self.focus = pane;
                    if Self::zoom_button(r).contains(at) {
                        self.run(Cmd::Zoom);
                    } else if pane == Pane::Editor && Self::close_button(r).contains(at) {
                        self.run(Cmd::Close);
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

/// Expand tabs and neutralise control characters so file text cannot disturb the screen.
fn display_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut col = 0;
    for c in s.chars() {
        if c == '\t' {
            let n = 4 - col % 4;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push(if c.is_control() { '·' } else { c });
            col += unicode_width::UnicodeWidthChar::width(c).unwrap_or(1);
        }
    }
    out
}
