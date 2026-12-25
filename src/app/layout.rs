//! Where everything is on screen. Drawing and mouse handling both ask here.
use super::*;

pub struct Layout {
    pub editor: Option<Rect>,
    pub output: Option<Rect>,
    pub watches: Option<Rect>,
}

pub const MIN_SIZE: (u16, u16) = (40, 12);

impl App {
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
        let side = match (self.watches_visible(), self.debugger.is_some()) {
            (false, _) => 0,
            (true, false) => (s.width / 4).clamp(18, 40),
            (true, true) => (s.width / 3).clamp(24, 60),
        };
        l.editor = Some(Rect::new(0, 1, s.width - side, top));
        if side > 0 {
            l.watches = Some(Rect::new(s.width - side, 1, side, top));
        }
        l.output = Some(Rect::new(0, 1 + top, s.width, desk.height - top));
        l
    }

    /// Watches are hidden on narrow terminals so the code keeps its width.
    pub(super) fn watches_visible(&self) -> bool {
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

    /// Width of the line-number column.
    pub fn gutter(&self) -> u16 {
        self.doc.buffer.lines().len().to_string().len().max(3) as u16 + 2
    }

    /// Where the text itself is drawn.
    pub fn text_rect(&self) -> Option<Rect> {
        let r = self.layout().editor?;
        let g = self.gutter();
        Some(Rect::new(r.x + 1 + g, r.y + 1, r.width.saturating_sub(2 + g), r.height.saturating_sub(2)))
    }

    pub fn output_rect(&self) -> Option<Rect> {
        self.layout().output.map(|r| r.inner(Margin::new(1, 1)))
    }

    /// Area dialogs are laid out in: everything between the menu and status bars.
    pub fn desk(&self) -> Rect {
        Rect::new(0, 1, self.size.width, self.size.height.saturating_sub(2))
    }
}
