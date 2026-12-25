//! Drawing: the classic blue desktop, double-line active window and drop shadows.
use crate::{
    app::{App, Pane, MIN_SIZE},
    buffer::{cells, col_of, pos},
    command::{HINTS, MENUS},
    form::Form,
    highlight::Kind,
};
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
    /// A program's colour. The basic 16 use the DOS palette.
    fn terminal(self, c: vt100::Color, default: Color) -> Color {
        const DOS: [u32; 16] = [
            0x000000, 0xAA0000, 0x00AA00, 0xAA5500, 0x0000AA, 0xAA00AA, 0x00AAAA, 0xAAAAAA,
            0x555555, 0xFF5555, 0x55FF55, 0xFFFF55, 0x5555FF, 0xFF55FF, 0x55FFFF, 0xFFFFFF,
        ];
        match c {
            vt100::Color::Default => default,
            vt100::Color::Idx(i) => match DOS.get(i as usize) {
                Some(rgb) => self.c(*rgb, i),
                None => Color::Indexed(i),
            },
            vt100::Color::Rgb(r, g, b) if self.truecolor => Color::Rgb(r, g, b),
            vt100::Color::Rgb(r, g, b) => {
                let step = |v: u8| (v as u16 * 5 / 255) as u8;
                Color::Indexed(16 + 36 * step(r) + 6 * step(g) + step(b))
            }
        }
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
    fn aqua(self) -> Color { self.c(0x55FFFF, 87) }
    fn lime(self) -> Color { self.c(0x55FF55, 83) }
}

fn on(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg)
}

pub fn draw(f: &mut Frame, app: &App, t: Theme) {
    let area = f.area();
    if app.too_small() {
        let msg = format!("Make the window at least {}x{}", MIN_SIZE.0, MIN_SIZE.1);
        f.render_widget(Paragraph::new(msg).style(on(t.yellow(), t.blue())), area);
        return;
    }
    let mut cursor = None;
    let buf = f.buffer_mut();
    let l = app.layout();
    if let Some(r) = l.editor {
        cursor = editor(buf, r, app, t).filter(|_| app.focus == Pane::Editor && app.menu.is_none());
    }
    if let Some(r) = l.watches {
        side_pane(buf, r, app, t);
    }
    if let Some(r) = l.output {
        cursor = cursor.or(output(buf, r, app, t));
    }
    menu_bar(buf, app, t);
    status_bar(buf, app, t);
    if let Some((m, i)) = app.menu {
        drop_down(buf, app, m, i, t);
    }
    if let Some(form) = &app.form {
        cursor = dialog(buf, app.desk(), form, t);
    }
    if let Some(p) = cursor {
        f.set_cursor_position(p);
    }
}

/// Watches, variables and the call stack.
fn side_pane(buf: &mut Buffer, r: Rect, app: &App, t: Theme) {
    let title = if app.debugger.is_some() { "Debug" } else { "Watches" };
    let inner = window(buf, r, title, app, Pane::Watches, t);
    let base = on(t.black(), t.cyan());
    let rows = app.side_rows();
    for (i, y) in (app.side_scroll..rows.len()).zip(inner.y..inner.bottom()) {
        let style = if app.focus == Pane::Watches && i == app.side_row { on(t.white(), t.green()) } else { base };
        buf.set_string(inner.x, y, " ".repeat(inner.width as usize), style);
        let style = if rows[i].1 { style.add_modifier(Modifier::BOLD) } else { style };
        buf.set_stringn(inner.x, y, &rows[i].2, inner.width as usize, style);
    }
}

/// The program's terminal. Returns where its cursor is while it takes input.
fn output(buf: &mut Buffer, r: Rect, app: &App, t: Theme) -> Option<Position> {
    let Some(run) = &app.runner else {
        let inner = window(buf, r, "Output", app, Pane::Output, t);
        buf.set_stringn(inner.x, inner.y, "Press F5 to run your program.", inner.width as usize, on(t.gray(), t.black()));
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
    let inner = window(buf, r, &title, app, Pane::Output, t);
    let (rows, cols) = screen.size();
    for y in 0..rows.min(inner.height) {
        for x in 0..cols.min(inner.width) {
            let Some(c) = screen.cell(y, x).filter(|c| !c.is_wide_continuation()) else { continue };
            let mut style = on(t.terminal(c.fgcolor(), t.gray()), t.terminal(c.bgcolor(), t.black()));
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
fn editor(buf: &mut Buffer, r: Rect, app: &App, t: Theme) -> Option<Position> {
    let doc = &app.doc;
    let name: String = doc.name().chars().map(|c| if c.is_control() { '·' } else { c }).collect();
    let name = if app.stale() { format!("{name} (changed since start)") } else { name };
    let inner = window(buf, r, &name, app, Pane::Editor, t);
    let area = app.text_rect()?;
    let (top, left) = doc.scroll;
    let right = left + area.width as usize;
    let digits = app.gutter() as usize - 2;
    let selection = doc.buffer.selection();
    for (y, (n, text)) in doc.buffer.lines().iter().enumerate().skip(top).take(area.height as usize).enumerate() {
        let y = area.y + y as u16;
        buf.set_string(inner.x, y, format!("{:>digits$}", n + 1), on(t.gray(), t.blue()));
        let stop = doc.buffer.breakpoints().contains(&n);
        // One colour for the whole line: where execution is, a breakpoint, or the failed line.
        let bar = if app.exec_line() == Some(n) {
            Some(on(t.black(), t.cyan()))
        } else if stop || app.error_line() == Some(n) {
            Some(on(t.white(), t.red()))
        } else {
            None
        };
        if let Some(bar) = bar {
            buf.set_style(Rect::new(inner.x, y, inner.width, 1), bar);
        }
        let mark = if app.exec_line() == Some(n) { "►" } else if stop { "●" } else { " " };
        buf.set_string(inner.x + digits as u16, y, mark, bar.unwrap_or(on(t.gray(), t.blue())));
        let style = |byte: usize| {
            if let Some(bar) = bar {
                return bar;
            }
            if selection.is_some_and(|(a, b)| a <= pos(n, byte) && pos(n, byte) < b) {
                return on(t.blue(), t.gray());
            }
            on(match app.highlight.kind(n, byte) {
                Kind::Plain => t.yellow(),
                Kind::Keyword => t.white(),
                Kind::Comment => t.gray(),
                Kind::String => t.aqua(),
                Kind::Number => t.lime(),
            }, t.blue())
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
            buf.set_string(area.x + (end - left) as u16, y, " ", on(t.blue(), t.gray()));
        }
    }
    let c = doc.buffer.cursor;
    let col = col_of(&doc.buffer.lines()[c.line], c.col);
    let mark = if doc.buffer.modified() { "*" } else { "" };
    let at = Line::styled(format!(" {mark}{}:{} ", c.line + 1, col + 1), on(t.white(), t.blue()));
    buf.set_line(r.x + 2, r.bottom() - 1, &at, r.width.saturating_sub(4));
    ((top..top + area.height as usize).contains(&c.line) && (left..right).contains(&col))
        .then(|| Position::new(area.x + (col - left) as u16, area.y + (c.line - top) as u16))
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
        if it.cmd.is_none() {
            buf.set_string(r.x, y, format!("├{}┤", "─".repeat(r.width as usize - 2)), base);
            continue;
        }
        let bg = if i == selected { t.green() } else { t.gray() };
        let style = on(t.black(), bg);
        buf.set_string(r.x + 1, y, " ".repeat(r.width as usize - 2), style);
        let mut x = r.x + 2;
        let mut hot = false;
        for c in it.label.chars() {
            if c == '&' {
                hot = true;
                continue;
            }
            let s = if hot { on(t.red(), bg) } else { style };
            buf.set_string(x, y, c.to_string(), s);
            hot = false;
            x += 1;
        }
        buf.set_string(r.right() - 2 - it.keys.len() as u16, y, it.keys, style);
    }
}

/// Returns where the text cursor belongs, if an input field has the focus.
fn dialog(buf: &mut Buffer, area: Rect, form: &Form, t: Theme) -> Option<Position> {
    let l = form.layout(area);
    let base = on(t.black(), t.gray());
    shadow(buf, l.outer, t);
    Clear.render(l.outer, buf);
    Block::bordered()
        .border_type(BorderType::Double)
        .border_style(on(t.white(), t.gray()))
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
        let field = on(t.yellow(), t.blue());
        buf.set_string(r.x, r.y, " ".repeat(r.width as usize), field);
        let (text, col) = input.view(r.width as usize);
        let style = if input.fresh && i == form.focus { on(t.blue(), t.cyan()) } else { field };
        buf.set_stringn(r.x, r.y, text, r.width as usize, style);
        if i == form.focus {
            cursor = Some(Position::new(r.x + col as u16, r.y));
        }
    }
    if let Some(files) = &form.files {
        let list = on(t.black(), t.cyan());
        let first = form.first_file(l.files.height as usize);
        for (row, y) in (l.files.y..l.files.bottom()).enumerate() {
            let i = first + row;
            let style = if files.selected == Some(i) { on(t.white(), t.green()) } else { list };
            buf.set_string(l.files.x, y, " ".repeat(l.files.width as usize), style);
            if let Some(name) = files.shown.get(i) {
                buf.set_stringn(l.files.x + 1, y, name, l.files.width as usize - 1, style);
            }
        }
        let dir = format!(" {} ", files.dir.display());
        buf.set_stringn(l.outer.x + 2, l.outer.bottom() - 1, dir, l.outer.width as usize - 4, base);
    }
    if let Some(on_) = form.case {
        let style = if form.case_focused() { on(t.white(), t.green()) } else { base };
        buf.set_string(l.case.x, l.case.y, format!("[{}] Match case", if on_ { "x" } else { " " }), style);
    }
    for (i, (label, r)) in form.buttons.iter().zip(&l.buttons).enumerate() {
        // Without a focused button, Enter presses the first one.
        let active = form.focused_button().unwrap_or(0) == i;
        let style = if active { on(t.white(), t.green()) } else { on(t.black(), t.cyan()) };
        buf.set_stringn(r.x, r.y, format!("  {label}  "), r.width as usize, style);
    }
    cursor
}
