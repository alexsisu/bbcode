//! Drawing: the classic blue desktop, double-line active window and drop shadows.
use crate::{
    app::{App, Pane, MIN_SIZE},
    buffer::{cells, col_of, pos},
    command::{Cmd, HINTS, MENUS},
    form::Form,
    highlight::Kind,
    theme::Theme,
};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph, Widget},
    Frame,
};
use unicode_width::UnicodeWidthStr;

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
    if let Some(r) = l.watches {
        side_pane(buf, r, app);
    }
    if let Some(r) = l.output {
        cursor = cursor.or(output(buf, r, app));
    }
    menu_bar(buf, app);
    status_bar(buf, app);
    if let Some((m, i)) = app.menu {
        drop_down(buf, app, m, i);
    }
    if let Some(form) = &app.form {
        cursor = dialog(buf, app.desk(), form, &app.theme);
    }
    if let Some(p) = cursor {
        f.set_cursor_position(p);
    }
}

/// Watches, variables and the call stack.
fn side_pane(buf: &mut Buffer, r: Rect, app: &App) {
    let title = if app.debugger.is_some() { "Debug" } else { "Watches" };
    let inner = window(buf, r, title, app, Pane::Watches);
    let t = &app.theme;
    let rows = app.side_rows();
    for (i, y) in (app.side_scroll..rows.len()).zip(inner.y..inner.bottom()) {
        let style = if app.focus == Pane::Watches && i == app.side_row { t.picked } else { t.side };
        buf.set_string(inner.x, y, " ".repeat(inner.width as usize), style);
        let style = if rows[i].1 { style.add_modifier(Modifier::BOLD) } else { style };
        buf.set_stringn(inner.x, y, &rows[i].2, inner.width as usize, style);
    }
}

/// The program's terminal. Returns where its cursor is while it takes input.
fn output(buf: &mut Buffer, r: Rect, app: &App) -> Option<Position> {
    let Some(run) = &app.runner else {
        let inner = window(buf, r, "Output", app, Pane::Output);
        buf.set_stringn(inner.x, inner.y, "Press F5 to run your program.", inner.width as usize, app.theme.output);
        return None;
    };
    let state = match &run.ended {
        None => format!("running, {}", run.python),
        Some(s) => s.signal().map_or(format!("exit code {}", s.exit_code()), String::from),
    };
    let screen = run.screen();
    let back = screen.scrollback();
    let mut title = format!("Output: {state}");
    if back > 0 {
        title += &format!(", {back} lines back");
    }
    let inner = window(buf, r, &title, app, Pane::Output);
    let t = &app.theme;
    let (rows, cols) = screen.size();
    for y in 0..rows.min(inner.height) {
        for x in 0..cols.min(inner.width) {
            let Some(c) = screen.cell(y, x).filter(|c| !c.is_wide_continuation()) else { continue };
            let mut style = t.output;
            style.fg = t.program(c.fgcolor()).or(style.fg);
            style.bg = t.program(c.bgcolor()).or(style.bg);
            for (set, m) in [
                (c.bold(), Modifier::BOLD), (c.dim(), Modifier::DIM), (c.italic(), Modifier::ITALIC),
                (c.underline(), Modifier::UNDERLINED), (c.inverse(), Modifier::REVERSED),
            ] {
                if set {
                    style = style.add_modifier(m);
                }
            }
            let text = if c.has_contents() { c.contents() } else { " " };
            buf.set_stringn(inner.x + x, inner.y + y, text, (inner.width - x) as usize, style);
        }
    }
    let (y, x) = screen.cursor_position();
    let typing = app.focus == Pane::Output && app.menu.is_none() && run.running() && back == 0 && !screen.hide_cursor();
    (typing && y < inner.height && inner.width > 0)
        .then(|| Position::new(inner.x + x.min(inner.width - 1), inner.y + y))
}

/// Returns where the cursor is, if it is in view.
fn editor(buf: &mut Buffer, r: Rect, app: &App) -> Option<Position> {
    let doc = &app.doc;
    let t = &app.theme;
    let name: String = doc.name().chars().map(|c| if c.is_control() { '·' } else { c }).collect();
    let name = if app.stale() { format!("{name} (changed since start)") } else { name };
    let inner = window(buf, r, &name, app, Pane::Editor);
    let area = app.text_rect()?;
    let (top, left) = doc.scroll;
    let right = left + area.width as usize;
    let digits = app.gutter() as usize - 2;
    let selection = doc.buffer.selection();
    for (y, (n, text)) in doc.buffer.lines().iter().enumerate().skip(top).take(area.height as usize).enumerate() {
        let y = area.y + y as u16;
        buf.set_string(inner.x, y, format!("{:>digits$}", n + 1), t.gutter);
        let stop = doc.buffer.breakpoints().contains(&n);
        // One colour for the whole line: where execution is, a breakpoint, or the failed line.
        let bar = if app.exec_line() == Some(n) {
            Some(t.exec)
        } else if stop || app.error_line() == Some(n) {
            Some(t.alert)
        } else {
            None
        };
        if let Some(bar) = bar {
            buf.set_style(Rect::new(inner.x, y, inner.width, 1), bar);
        }
        let mark = if app.exec_line() == Some(n) { "►" } else if stop { "●" } else { " " };
        buf.set_string(inner.x + digits as u16, y, mark, bar.unwrap_or(t.gutter));
        let style = |byte: usize| {
            if let Some(bar) = bar {
                return bar;
            }
            if selection.is_some_and(|(a, b)| a <= pos(n, byte) && pos(n, byte) < b) {
                return t.selection;
            }
            match app.highlight.kind(n, byte) {
                Kind::Plain => t.text,
                Kind::Keyword => t.keyword,
                Kind::Comment => t.comment,
                Kind::String => t.string,
                Kind::Number => t.number,
            }
        };
        let mut end = 0;
        for c in cells(text).take_while(|c| c.col < right) {
            end = c.col + c.width;
            if end <= left {
                continue;
            }
            let whole = c.col >= left && end <= right;
            // A tab or wide character cut by an edge shows as blanks.
            let blank = " ".repeat(end.min(right) - c.col.max(left));
            let x = area.x + (c.col.max(left) - left) as u16;
            buf.set_string(x, y, if whole { c.text } else { &blank }, style(c.byte));
        }
        // Show that a selection includes the line break.
        if end >= left && end < right && selection.is_some_and(|(a, b)| a <= pos(n, text.len()) && b.line > n) {
            buf.set_string(area.x + (end - left) as u16, y, " ", t.selection);
        }
    }
    let c = doc.buffer.cursor;
    let col = col_of(&doc.buffer.lines()[c.line], c.col);
    let mark = if doc.buffer.modified() { "*" } else { "" };
    let at = Line::styled(format!(" {mark}{}:{} ", c.line + 1, col + 1), t.editor.active);
    buf.set_line(r.x + 2, r.bottom() - 1, &at, r.width.saturating_sub(4));
    ((top..top + area.height as usize).contains(&c.line) && (left..right).contains(&col))
        .then(|| Position::new(area.x + (col - left) as u16, area.y + (c.line - top) as u16))
}

fn window(buf: &mut Buffer, r: Rect, title: &str, app: &App, pane: Pane) -> Rect {
    let active = app.focus == pane;
    let t = &app.theme;
    let (fill, colors) = match pane {
        Pane::Editor => (t.text, t.editor),
        Pane::Watches => (t.side, t.side_frame),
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

fn drop_down(buf: &mut Buffer, app: &App, m: usize, selected: usize) {
    let r = app.menu_rect(m);
    let t = &app.theme;
    let base = t.dialog;
    shadow(buf, r, t);
    Clear.render(r, buf);
    Block::bordered().style(base).render(r, buf);
    for (i, it) in MENUS[m].items.iter().enumerate() {
        let y = r.y + 1 + i as u16;
        if y + 1 >= r.bottom() {
            break;
        }
        if it.cmd.is_none() {
            buf.set_string(r.x, y, format!("├{}┤", "─".repeat(r.width as usize - 2)), base);
            continue;
        }
        let (style, key) = if i == selected { (t.picked, t.picked_key) } else { (base, t.hotkey) };
        buf.set_string(r.x + 1, y, " ".repeat(r.width as usize - 2), style);
        let mut x = r.x + 2;
        let mut hot = false;
        for c in it.label.chars() {
            if c == '&' {
                hot = true;
                continue;
            }
            let s = if hot { key } else { style };
            buf.set_string(x, y, c.to_string(), s);
            hot = false;
            x += 1;
        }
        let current = matches!(it.cmd, Some(Cmd::Theme(n)) if n == t.name);
        let keys = if current { "✓" } else { it.keys };
        buf.set_string(r.right() - 2 - keys.width() as u16, y, keys, style);
    }
}

/// Returns where the text cursor belongs, if an input field has the focus.
fn dialog(buf: &mut Buffer, area: Rect, form: &Form, t: &Theme) -> Option<Position> {
    let l = form.layout(area);
    let base = t.dialog;
    shadow(buf, l.outer, t);
    Clear.render(l.outer, buf);
    Block::bordered()
        .border_type(BorderType::Double)
        .border_style(t.dialog_frame)
        .style(base)
        .title_top(Line::from(format!(" {} ", form.title)).centered())
        .render(l.outer, buf);
    let body: Vec<_> = form.body.iter().map(|s| Line::from(s.as_str())).collect();
    Paragraph::new(body).style(base).render(l.body, buf);

    let mut cursor = None;
    for (i, ((label, input), r)) in form.fields.iter().zip(&l.fields).enumerate() {
        if r.is_empty() {
            continue;
        }
        buf.set_string(l.outer.x + 2, r.y, label, base);
        let field = t.field;
        buf.set_string(r.x, r.y, " ".repeat(r.width as usize), field);
        let (text, col) = input.view(r.width as usize);
        let style = if input.fresh && i == form.focus { t.field_fresh } else { field };
        buf.set_stringn(r.x, r.y, text, r.width as usize, style);
        if i == form.focus {
            cursor = Some(Position::new(r.x + col as u16, r.y));
        }
    }
    if let Some(files) = &form.files {
        let list = t.list;
        let first = form.first_file(l.files.height as usize);
        for (row, y) in (l.files.y..l.files.bottom()).enumerate() {
            let i = first + row;
            let style = if files.selected == Some(i) { t.picked } else { list };
            buf.set_string(l.files.x, y, " ".repeat(l.files.width as usize), style);
            if let Some(name) = files.shown.get(i) {
                buf.set_stringn(l.files.x + 1, y, name, l.files.width as usize - 1, style);
            }
        }
        let dir = format!(" {} ", files.dir.display());
        buf.set_stringn(l.outer.x + 2, l.outer.bottom() - 1, dir, l.outer.width as usize - 4, base);
    }
    if let Some(on_) = form.case {
        let style = if form.case_focused() { t.picked } else { base };
        buf.set_string(l.case.x, l.case.y, format!("[{}] Match case", if on_ { "x" } else { " " }), style);
    }
    for (i, (label, r)) in form.buttons.iter().zip(&l.buttons).enumerate() {
        // Without a focused button, Enter presses the first one.
        let active = form.focused_button().unwrap_or(0) == i;
        let style = if active { t.picked } else { t.button };
        buf.set_stringn(r.x, r.y, format!("  {label}  "), r.width as usize, style);
    }
    cursor
}
