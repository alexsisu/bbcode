//! Where everything is on screen. Drawing and mouse handling both ask here.
use super::*;

pub struct Layout {
    pub navigator: Option<Rect>,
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
        let mut l = Layout { navigator: None, editor: None, output: None, watches: None };
        if self.zoomed {
            *match self.focus {
                Pane::Navigator => &mut l.navigator,
                Pane::Editor => &mut l.editor,
                Pane::Output => &mut l.output,
                Pane::Watches => &mut l.watches,
            } = Some(desk);
            return l;
        }
        let left = self.navigator_width();
        if left > 0 {
            l.navigator = Some(Rect { width: left, ..desk });
        }
        let desk = Rect { x: left, width: desk.width - left, ..desk };
        let top = desk.height * 7 / 10;
        let side = match (self.watches_visible(), self.session.debugging()) {
            (false, _) => 0,
            (true, false) => (desk.width / 4).clamp(18, 40),
            (true, true) => (desk.width / 3).clamp(22, 60),
        };
        l.editor = Some(Rect::new(left, 1, desk.width - side, top));
        if side > 0 {
            l.watches = Some(Rect::new(s.width - side, 1, side, top));
        }
        l.output = Some(Rect::new(left, 1 + top, desk.width, desk.height - top));
        l
    }

    /// 0 when hidden, or when the window is too narrow to share.
    pub(super) fn navigator_width(&self) -> u16 {
        if self.show_navigator && self.size.width >= 60 { (self.size.width / 5).clamp(16, 36) } else { 0 }
    }

    /// Hidden on narrow terminals so the code keeps its width; more insistent while debugging.
    pub(super) fn watches_visible(&self) -> bool {
        let need = if self.session.debugging() { 54 } else { 72 };
        self.show_watches && self.size.width - self.navigator_width() >= need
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
        self.files.doc().buffer.lines().len().to_string().len().max(3) as u16 + 2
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
