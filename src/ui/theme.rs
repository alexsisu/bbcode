//! Colour themes. Drawing code names a role; a theme is one table of roles.
use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeName { Terminal, Commander, Borland }

impl ThemeName {
    pub const ALL: [ThemeName; 3] = [ThemeName::Terminal, ThemeName::Commander, ThemeName::Borland];

    /// As written in the settings file.
    pub fn id(self) -> &'static str {
        match self {
            ThemeName::Terminal => "terminal",
            ThemeName::Commander => "mc",
            ThemeName::Borland => "borland",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == id)
    }
}

/// How a window's frame looks: at rest, focused, and its clickable marks.
#[derive(Clone, Copy)]
pub struct Frame { pub idle: Style, pub active: Style, pub mark: Style }

#[derive(Clone, Copy)]
pub struct Theme {
    pub name: ThemeName,
    // Editor
    pub text: Style,
    pub gutter: Style,
    pub keyword: Style,
    pub comment: Style,
    pub string: Style,
    pub number: Style,
    pub selection: Style,
    /// Whole-line bars: where execution is; breakpoints and errors.
    pub exec: Style,
    pub alert: Style,
    pub editor: Frame,
    // Other panes
    pub side: Style,
    pub side_frame: Frame,
    pub output: Style,
    pub output_frame: Frame,
    // Menu and status bars, with their highlighted letters and open title
    pub bar: Style,
    pub bar_key: Style,
    pub bar_open: Style,
    pub bar_open_key: Style,
    // Menus and dialogs
    pub dialog: Style,
    pub dialog_frame: Style,
    pub hotkey: Style,
    /// The chosen row or button.
    pub picked: Style,
    pub picked_key: Style,
    pub list: Style,
    pub button: Style,
    pub field: Style,
    /// Prefilled text that typing will replace.
    pub field_fresh: Style,
    pub shadow: Style,
    truecolor: bool,
}

const DOS: [u32; 16] = [
    0x000000, 0xAA0000, 0x00AA00, 0xAA5500, 0x0000AA, 0xAA00AA, 0x00AAAA, 0xAAAAAA,
    0x555555, 0xFF5555, 0x55FF55, 0xFFFF55, 0x5555FF, 0xFF55FF, 0x55FFFF, 0xFFFFFF,
];

/// The DOS palette: exact in truecolor terminals, nearest match in 256-colour ones.
fn dos(i: usize, truecolor: bool) -> Color {
    if truecolor { Color::from_u32(DOS[i]) } else { nearest(DOS[i]) }
}

fn nearest(rgb: u32) -> Color {
    let [_, r, g, b] = rgb.to_be_bytes();
    if r == g && g == b && r > 4 && r < 247 {
        return Color::Indexed(232 + ((r as u16 - 3) / 10).min(23) as u8);
    }
    // The 6x6x6 cube's levels are 0, 95, 135, 175, 215 and 255.
    let step = |v: u8| if v < 48 { 0 } else if v < 115 { 1 } else { (v - 35) / 40 };
    Color::Indexed(16 + 36 * step(r) + 6 * step(g) + step(b))
}

fn on(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg)
}

impl Theme {
    pub fn new(name: ThemeName, truecolor: bool) -> Self {
        match name {
            ThemeName::Terminal => Self::terminal(truecolor),
            ThemeName::Commander => Self::commander(truecolor),
            ThemeName::Borland => Self::borland(truecolor),
        }
    }

    pub fn with(self, name: ThemeName) -> Self {
        Self::new(name, self.truecolor)
    }

    /// Turbo Pascal: yellow on bright blue.
    fn borland(truecolor: bool) -> Self {
        let c = |i| dos(i, truecolor);
        let (black, red, green, blue, cyan, gray) = (c(0), c(1), c(2), c(4), c(6), c(7));
        let (dark, lime, yellow, aqua, white) = (c(8), c(10), c(11), c(14), c(15));
        let frame = |fg, bg| Frame { idle: on(fg, bg), active: on(white, bg), mark: on(lime, bg) };
        Theme {
            name: ThemeName::Borland,
            text: on(yellow, blue), gutter: on(gray, blue), keyword: on(white, blue), comment: on(gray, blue),
            string: on(aqua, blue), number: on(lime, blue), selection: on(blue, gray),
            exec: on(black, cyan), alert: on(white, red), editor: frame(gray, blue),
            side: on(black, cyan), side_frame: frame(black, cyan),
            output: on(gray, black), output_frame: frame(gray, black),
            bar: on(black, gray), bar_key: on(red, gray), bar_open: on(black, green), bar_open_key: on(red, green),
            dialog: on(black, gray), dialog_frame: on(white, gray), hotkey: on(red, gray),
            picked: on(white, green), picked_key: on(red, green), list: on(black, cyan), button: on(black, cyan),
            field: on(yellow, blue), field_fresh: on(blue, cyan), shadow: on(dark, black), truecolor,
        }
    }

    /// Midnight Commander's default skin, in the terminal's own 16 colours like the original.
    fn commander(truecolor: bool) -> Self {
        use Color::*;
        let frame = Frame { idle: on(Gray, Blue), active: on(White, Blue), mark: on(LightGreen, Blue) };
        Theme {
            name: ThemeName::Commander,
            text: on(Gray, Blue), gutter: on(Cyan, Blue), keyword: on(LightYellow, Blue), comment: on(Yellow, Blue),
            string: on(LightGreen, Blue), number: on(LightCyan, Blue), selection: on(Black, Cyan),
            exec: on(Black, Cyan), alert: on(White, Red), editor: frame,
            side: on(Gray, Blue), side_frame: frame,
            output: on(Gray, Black),
            output_frame: Frame { idle: on(Gray, Black), active: on(White, Black), mark: on(LightGreen, Black) },
            bar: on(Black, Cyan), bar_key: on(LightYellow, Cyan), bar_open: on(White, Black), bar_open_key: on(LightYellow, Black),
            dialog: on(Black, Gray), dialog_frame: on(Black, Gray), hotkey: on(Blue, Gray),
            picked: on(Black, Cyan), picked_key: on(Blue, Cyan), list: on(Black, Gray), button: on(Black, Gray),
            field: on(Black, Cyan), field_fresh: on(White, Cyan), shadow: on(DarkGray, Black), truecolor,
        }
    }

    /// The terminal's own foreground, background and accents, so it fits light and dark setups.
    fn terminal(truecolor: bool) -> Self {
        let plain = on(Color::Reset, Color::Reset);
        let fg = |c| plain.fg(c);
        let (bold, dim, reverse) =
            (plain.add_modifier(Modifier::BOLD), plain.add_modifier(Modifier::DIM), plain.add_modifier(Modifier::REVERSED));
        let frame = Frame { idle: dim, active: bold, mark: fg(Color::Green) };
        Theme {
            name: ThemeName::Terminal,
            text: plain, gutter: dim, keyword: fg(Color::Blue).add_modifier(Modifier::BOLD), comment: dim,
            string: fg(Color::Green), number: fg(Color::Magenta), selection: reverse,
            exec: on(Color::Black, Color::Cyan), alert: on(Color::White, Color::Red), editor: frame,
            side: plain, side_frame: frame, output: plain, output_frame: frame,
            bar: reverse, bar_key: reverse.add_modifier(Modifier::BOLD),
            bar_open: bold, bar_open_key: bold.add_modifier(Modifier::UNDERLINED),
            dialog: plain, dialog_frame: bold, hotkey: plain.add_modifier(Modifier::UNDERLINED),
            picked: reverse, picked_key: reverse.add_modifier(Modifier::UNDERLINED), list: plain, button: plain,
            field: plain.add_modifier(Modifier::UNDERLINED), field_fresh: reverse, shadow: dim, truecolor,
        }
    }

    /// A colour printed by the running program; `None` is its default.
    pub fn program(&self, c: vt100::Color) -> Option<Color> {
        match c {
            vt100::Color::Default => None,
            vt100::Color::Idx(i) if i < 16 && self.name == ThemeName::Borland => Some(dos(i as usize, self.truecolor)),
            vt100::Color::Idx(i) => Some(Color::Indexed(i)),
            vt100::Color::Rgb(r, g, b) if self.truecolor => Some(Color::Rgb(r, g, b)),
            vt100::Color::Rgb(r, g, b) => Some(nearest(u32::from_be_bytes([0, r, g, b]))),
        }
    }
}
