//! Drop-down menus and dialog boxes.
use super::*;

pub fn drop_down(buf: &mut Buffer, app: &App, m: usize, selected: usize) {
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
        buf.set_string(r.right() - 2 - it.keys.len() as u16, y, it.keys, style);
    }
}

/// Returns where the text cursor belongs, if an input field has the focus.
pub fn dialog(buf: &mut Buffer, area: Rect, form: &Form, t: &Theme) -> Option<Position> {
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

/// Returns where the text cursor belongs.
pub fn picker<K>(buf: &mut Buffer, area: Rect, p: &Picker<K>, t: &Theme) -> Position {
    let (outer, field, list) = p.layout(area);
    shadow(buf, outer, t);
    Clear.render(outer, buf);
    let count = if p.loading { format!(" {}... ", p.total) } else { format!(" {} ", p.total) };
    Block::bordered()
        .border_type(BorderType::Double)
        .border_style(t.dialog_frame)
        .style(t.dialog)
        .title_top(Line::from(format!(" {} ", p.title)).centered())
        .title_bottom(Line::from(count).right_aligned())
        .render(outer, buf);
    let width = field.width as usize;
    buf.set_string(field.x, field.y, " ".repeat(width), t.field);
    let (text, col) = p.input.view(width);
    buf.set_stringn(field.x, field.y, text, width, t.field);
    for ((i, row), y) in p.rows().enumerate().skip(p.first(list.height as usize)).zip(list.y..list.bottom()) {
        let style = if i == p.selected { t.picked } else { t.list };
        buf.set_string(list.x, y, " ".repeat(width), style);
        buf.set_stringn(list.x, y, row, width, style);
    }
    Position::new(field.x + col as u16, field.y)
}

/// Suggestions under the word being typed.
pub fn completion(buf: &mut Buffer, app: &App) {
    let (Some(r), Some(p)) = (app.popup_rect(), &app.completion) else { return };
    let t = &app.theme;
    Clear.render(r, buf);
    Block::bordered().border_style(t.dialog_frame).style(t.dialog).render(r, buf);
    let width = r.width as usize - 2;
    for ((i, item), y) in p.rows().enumerate().skip(p.first(r.height as usize - 2)).zip(r.y + 1..r.bottom() - 1) {
        let style = if i == p.selected { t.picked } else { t.dialog };
        buf.set_string(r.x + 1, y, " ".repeat(width), style);
        buf.set_stringn(r.x + 2, y, &item.label, width - 1, style);
        let used = item.label.chars().count() + 3;
        if used + item.kind.chars().count() <= width {
            let x = r.right() - 2 - item.kind.chars().count() as u16;
            buf.set_string(x, y, &item.kind, style.add_modifier(Modifier::DIM));
        }
    }
}
