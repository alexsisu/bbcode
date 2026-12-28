//! The text pane.
use super::*;

/// Returns where the cursor is, if it is in view.
pub fn editor(buf: &mut Buffer, r: Rect, app: &App) -> Option<Position> {
    let doc = &app.files.doc();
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
            if selection.is_some_and(|(a, b)| a <= pos(n, byte) && pos(n, byte) < b) {
                return t.selection;
            }
            if let Some(bar) = bar {
                return bar;
            }
            match doc.colors.kind(n, byte) {
                Kind::Plain => t.text,
                Kind::Keyword => t.keyword,
                Kind::Function => t.function,
                Kind::Import => t.import,
                Kind::Constant => t.constant,
                Kind::Call => t.call,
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
