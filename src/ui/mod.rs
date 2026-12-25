//! Drawing: the classic blue desktop, double-line active window and drop shadows.
mod dialog;
mod editor;
mod panes;
pub mod theme;

use crate::{
    app::{App, Form, Pane, MIN_SIZE},
    command::{HINTS, MENUS},
    picker::Picker,
    editor::{
        buffer::{cells, col_of, pos},
        highlight::Kind,
    },
};
use dialog::{completion, dialog, drop_down, picker};
use editor::editor;
use panes::{navigator, output, side_pane};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph, Widget},
    Frame,
};
use theme::Theme;

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    if app.too_small() {
        let msg = format!("Make the window at least {}x{}", MIN_SIZE.0, MIN_SIZE.1);
        f.render_widget(Paragraph::new(msg).style(app.theme.text), area);
        return;
    }
    let mut cursor = None;
    let buf = f.buffer_mut();
    let l = app.layout();
    if let Some(r) = l.editor {
        cursor = editor(buf, r, app).filter(|_| app.focus == Pane::Editor && app.menu.is_none());
    }
    if let Some(r) = l.navigator {
        navigator(buf, r, app);
    }
    if let Some(r) = l.watches {
        side_pane(buf, r, app);
    }
    if let Some(r) = l.output {
        cursor = cursor.or(output(buf, r, app));
    }
    if app.focus == Pane::Editor && app.menu.is_none() {
        completion(buf, app);
    }
    menu_bar(buf, app);
    status_bar(buf, app);
    if let Some((m, i)) = app.menu {
        drop_down(buf, app, m, i);
    }
    if let Some(p) = &app.picker {
        cursor = Some(picker(buf, app.desk(), p, &app.theme));
    } else if let Some(form) = &app.form {
        cursor = dialog(buf, app.desk(), form, &app.theme);
    }
    if let Some(p) = cursor {
        f.set_cursor_position(p);
    }
}

fn window(buf: &mut Buffer, r: Rect, title: &str, app: &App, pane: Pane) -> Rect {
    let active = app.focus == pane;
    let t = &app.theme;
    let (fill, colors) = match pane {
        Pane::Editor => (t.text, t.editor),
        Pane::Watches | Pane::Navigator => (t.side, t.side_frame),
        Pane::Output => (t.output, t.output_frame),
    };
    let frame = if active { colors.active } else { colors.idle };
    let block = Block::bordered()
        .border_type(if active { BorderType::Double } else { BorderType::Plain })
        .border_style(frame)
        .style(fill)
        .title_top(Line::styled(format!(" {title} "), frame).centered());
    let inner = block.inner(r);
    Clear.render(r, buf);
    block.render(r, buf);
    if active {
        let mut button = |r: Rect, s: &str| {
            buf.set_string(r.x, r.y, format!("[{s}]"), frame);
            buf.set_string(r.x + 1, r.y, s, colors.mark);
        };
        button(App::zoom_button(r), if app.zoomed { "↕" } else { "↑" });
        if pane == Pane::Editor {
            button(App::close_button(r), "■");
        }
    }
    inner
}

fn menu_bar(buf: &mut Buffer, app: &App) {
    let t = &app.theme;
    buf.set_style(Rect::new(0, 0, app.size.width, 1), t.bar);
    for x in 0..app.size.width {
        buf[(x, 0)].set_symbol(" ");
    }
    for (i, m) in MENUS.iter().enumerate() {
        let r = app.menu_title_rect(i);
        let open = app.menu.is_some_and(|(open, _)| open == i);
        let (base, key) = if open { (t.bar_open, t.bar_open_key) } else { (t.bar, t.bar_key) };
        let line = Line::from(vec![
            Span::styled(" ", base),
            Span::styled(&m.title[..1], key),
            Span::styled(&m.title[1..], base),
            Span::styled(" ", base),
        ]);
        buf.set_line(r.x, 0, &line, r.width);
    }
}

fn status_bar(buf: &mut Buffer, app: &App) {
    let r = Rect::new(0, app.size.height - 1, app.size.width, 1);
    let t = &app.theme;
    let base = t.bar;
    let text = app.message.as_deref().map(|m| format!(" {m}")).unwrap_or_default();
    Clear.render(r, buf);
    Paragraph::new(text).style(base).render(r, buf);
    if app.message.is_none() {
        for (r, i) in app.hint_rects() {
            let (key, label, _) = HINTS[i];
            buf.set_string(r.x, r.y, key, t.bar_key);
            buf.set_string(r.x + key.len() as u16 + 1, r.y, label, base);
        }
    }
}

/// Darken what lies under a floating box, two columns right and one row down.
fn shadow(buf: &mut Buffer, r: Rect, t: &Theme) {
    let moved = Rect::new(r.x + 2, r.y + 1, r.width, r.height).intersection(buf.area);
    for p in moved.positions().filter(|p| !r.contains(*p)) {
        buf[p].set_style(Style::reset().patch(t.shadow));
    }
}
