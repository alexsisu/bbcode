//! Drawing: the classic blue desktop, double-line active window and drop shadows.
use crate::app::{App, Dialog, Pane, MIN_SIZE};
use crate::command::{HINTS, MENUS};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph, Widget},
    Frame,
};

/// The 16-colour DOS palette, exact in truecolor terminals and nearest-match in 256-colour ones.
#[derive(Clone, Copy)]
pub struct Theme { pub truecolor: bool }

impl Theme {
    fn c(self, rgb: u32, index: u8) -> Color {
        if self.truecolor { Color::from_u32(rgb) } else { Color::Indexed(index) }
    }
    fn black(self) -> Color { self.c(0x000000, 16) }
    fn blue(self) -> Color { self.c(0x0000AA, 19) }
    fn green(self) -> Color { self.c(0x00AA00, 34) }
    fn cyan(self) -> Color { self.c(0x00AAAA, 37) }
    fn red(self) -> Color { self.c(0xAA0000, 124) }
    fn gray(self) -> Color { self.c(0xAAAAAA, 248) }
    fn dark(self) -> Color { self.c(0x555555, 240) }
    fn yellow(self) -> Color { self.c(0xFFFF55, 227) }
    fn white(self) -> Color { self.c(0xFFFFFF, 231) }
    fn lime(self) -> Color { self.c(0x55FF55, 83) }
}

fn on(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg)
}

pub fn draw(f: &mut Frame, app: &App, t: Theme) {
    let area = f.area();
    let buf = f.buffer_mut();
    if app.too_small() {
        let msg = format!("Make the window at least {}x{}", MIN_SIZE.0, MIN_SIZE.1);
        Paragraph::new(msg).style(on(t.yellow(), t.blue())).render(area, buf);
        return;
    }
    let l = app.layout();
    if let Some(r) = l.editor {
        let inner = window(buf, r, &app.title, app, Pane::Editor, t);
        let digits = app.lines.len().to_string().len().max(3);
        let rows = app.lines.iter().enumerate().skip(app.scroll).take(inner.height as usize);
        for (y, (i, text)) in rows.enumerate() {
            let line = Line::from(vec![
                Span::styled(format!("{:>digits$}  ", i + 1), on(t.gray(), t.blue())),
                Span::styled(text.as_str(), on(t.yellow(), t.blue())),
            ]);
            buf.set_line(inner.x, inner.y + y as u16, &line, inner.width);
        }
    }
    if let Some(r) = l.watches {
        let inner = window(buf, r, "Watches", app, Pane::Watches, t);
        buf.set_stringn(inner.x + 1, inner.y, "No watches", inner.width as usize - 1, on(t.black(), t.cyan()));
    }
    if let Some(r) = l.output {
        let inner = window(buf, r, "Output", app, Pane::Output, t);
        buf.set_stringn(inner.x, inner.y, "Program output will appear here.", inner.width as usize, on(t.dark(), t.black()));
    }
    menu_bar(buf, app, t);
    status_bar(buf, app, t);
    if let Some((m, i)) = app.menu {
        drop_down(buf, app, m, i, t);
    }
    if let Some(d) = app.dialog {
        dialog(buf, area, d, t);
    }
}

fn window(buf: &mut Buffer, r: Rect, title: &str, app: &App, pane: Pane, t: Theme) -> Rect {
    let active = app.focus == pane;
    let bg = match pane {
        Pane::Editor => t.blue(),
        Pane::Watches => t.cyan(),
        Pane::Output => t.black(),
    };
    let frame = on(if active { t.white() } else if pane == Pane::Watches { t.black() } else { t.gray() }, bg);
    let block = Block::bordered()
        .border_type(if active { BorderType::Double } else { BorderType::Plain })
        .border_style(frame)
        .style(on(t.gray(), bg))
        .title_top(Line::styled(format!(" {title} "), frame).centered());
    let inner = block.inner(r);
    Clear.render(r, buf);
    block.render(r, buf);
    if active {
        let mark = on(t.lime(), bg);
        let mut button = |r: Rect, s: &str| {
            buf.set_string(r.x, r.y, format!("[{s}]"), frame);
            buf.set_string(r.x + 1, r.y, s, mark);
        };
        button(App::zoom_button(r), if app.zoomed { "↕" } else { "↑" });
        if pane == Pane::Editor {
            button(App::close_button(r), "■");
        }
    }
    inner
}

fn menu_bar(buf: &mut Buffer, app: &App, t: Theme) {
    buf.set_style(Rect::new(0, 0, app.size.width, 1), on(t.black(), t.gray()));
    for x in 0..app.size.width {
        buf[(x, 0)].set_symbol(" ");
    }
    for (i, m) in MENUS.iter().enumerate() {
        let r = app.menu_title_rect(i);
        let bg = if app.menu.is_some_and(|(open, _)| open == i) { t.green() } else { t.gray() };
        let line = Line::from(vec![
            Span::styled(" ", on(t.black(), bg)),
            Span::styled(&m.title[..1], on(t.red(), bg)),
            Span::styled(&m.title[1..], on(t.black(), bg)),
            Span::styled(" ", on(t.black(), bg)),
        ]);
        buf.set_line(r.x, 0, &line, r.width);
    }
}

fn status_bar(buf: &mut Buffer, app: &App, t: Theme) {
    let r = Rect::new(0, app.size.height - 1, app.size.width, 1);
    let base = on(t.black(), t.gray());
    let text = app.message.as_deref().map(|m| format!(" {m}")).unwrap_or_default();
    Clear.render(r, buf);
    Paragraph::new(text).style(base).render(r, buf);
    if app.message.is_none() {
        for (r, i) in app.hint_rects() {
            let (key, label, _) = HINTS[i];
            buf.set_string(r.x, r.y, key, on(t.red(), t.gray()));
            buf.set_string(r.x + key.len() as u16 + 1, r.y, label, base);
        }
    }
}

/// Darken what lies under a floating box, two columns right and one row down.
fn shadow(buf: &mut Buffer, r: Rect, t: Theme) {
    let moved = Rect::new(r.x + 2, r.y + 1, r.width, r.height).intersection(buf.area);
    for p in moved.positions().filter(|p| !r.contains(*p)) {
        buf[p].set_style(on(t.dark(), t.black()).remove_modifier(Modifier::all()));
    }
}

fn drop_down(buf: &mut Buffer, app: &App, m: usize, selected: usize, t: Theme) {
    let r = app.menu_rect(m);
    let base = on(t.black(), t.gray());
    shadow(buf, r, t);
    Clear.render(r, buf);
    Block::bordered().style(base).render(r, buf);
    for (i, it) in MENUS[m].items.iter().enumerate() {
        let y = r.y + 1 + i as u16;
        if y + 1 >= r.bottom() {
            break;
        }
        let Some(cmd) = it.cmd else {
            buf.set_string(r.x, y, format!("├{}┤", "─".repeat(r.width as usize - 2)), base);
            continue;
        };
        let bg = if i == selected { t.green() } else { t.gray() };
        let fg = if cmd.pending().is_some() { t.dark() } else { t.black() };
        let style = on(fg, bg);
        buf.set_string(r.x + 1, y, " ".repeat(r.width as usize - 2), style);
        let mut x = r.x + 2;
        let mut hot = false;
        for c in it.label.chars() {
            if c == '&' {
                hot = true;
                continue;
            }
            let s = if hot && cmd.pending().is_none() { on(t.red(), bg) } else { style };
            buf.set_string(x, y, c.to_string(), s);
            hot = false;
            x += 1;
        }
        buf.set_string(r.right() - 2 - it.keys.len() as u16, y, it.keys, style);
    }
}

fn dialog(buf: &mut Buffer, area: Rect, d: Dialog, t: Theme) {
    let (title, body): (&str, &[&str]) = match d {
        Dialog::About => ("About", &["BIBI", concat!("Version ", env!("CARGO_PKG_VERSION")), "", "A Borland-style IDE for Python"]),
        Dialog::Keys => ("Keys", &[
            "F2  Save          F3  Open",
            "F5  Run/continue  F6  Next pane",
            "F7  Step into     F8  Step over",
            "F4  To cursor     F9  Breakpoint",
            "F10 Menu          ^Q  Exit",
            "",
            "On a Mac you may need fn+F-key.",
        ]),
    };
    let w = 38.min(area.width);
    let h = (body.len() as u16 + 4).min(area.height);
    let r = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    let base = on(t.black(), t.gray());
    shadow(buf, r, t);
    Clear.render(r, buf);
    let block = Block::bordered()
        .border_type(BorderType::Double)
        .border_style(on(t.white(), t.gray()))
        .style(base)
        .title_top(Line::from(format!(" {title} ")).centered());
    let inner = block.inner(r);
    block.render(r, buf);
    let mut text = Paragraph::new(body.iter().map(|s| Line::from(*s)).collect::<Vec<_>>());
    if d == Dialog::About {
        text = text.centered();
    }
    text.render(Rect { x: inner.x + 1, width: inner.width - 2, ..inner }, buf);
    let ok = "   OK   ";
    let at = Position::new(r.x + (w - ok.len() as u16) / 2, r.bottom() - 2);
    buf.set_string(at.x, at.y, ok, on(t.white(), t.green()));
}
