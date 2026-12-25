//! The side pane and the program's terminal.
use super::*;

/// Watches, variables and the call stack.
pub fn side_pane(buf: &mut Buffer, r: Rect, app: &App) {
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
pub fn output(buf: &mut Buffer, r: Rect, app: &App) -> Option<Position> {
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
