//! Colour themes. Drawing code names a role; a theme is one table of roles.
use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeName {
    Jellybeans, Terminal, Commander, Borland, TurboModern, Spaceduck, NightOwl, Woolly, Helsing, SolarizedDark, SolarizedLight,
}

impl ThemeName {
    pub const ALL: [ThemeName; 11] = [
        Self::Jellybeans, Self::Terminal, Self::Commander, Self::Borland, Self::TurboModern, Self::SolarizedDark, Self::SolarizedLight,
        Self::Spaceduck, Self::NightOwl, Self::Woolly, Self::Helsing,
    ];

    /// The name in the settings file, and the one shown.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Jellybeans => ("jellybeans", "Jellybeans"),
            Self::Terminal => ("terminal", "Terminal colors"),
            Self::Commander => ("mc", "Midnight Commander"),
            Self::Borland => ("borland", "Borland blue"),
            Self::TurboModern => ("turbo-modern", "Turbo Pascal Modern"),
            Self::Spaceduck => ("spaceduck", "Spaceduck"),
            Self::NightOwl => ("night-owl", "Night Owlish"),
            Self::Woolly => ("woolly", "Woolly Pro"),
            Self::Helsing => ("helsing", "Helsing (light)"),
            Self::SolarizedDark => ("solarized-dark", "Solarized dark"),
            Self::SolarizedLight => ("solarized-light", "Solarized light"),
        }
    }
    pub fn id(self) -> &'static str { self.names().0 }
    pub fn label(self) -> &'static str { self.names().1 }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == id)
    }
}

/// The few colours a modern theme is described by.
struct Palette {
    bg: u32, fg: u32, dim: u32, comment: u32, keyword: u32, function: u32, string: u32, number: u32,
    /// Selected text, and the background of side panes, bars and dialogs.
    select: u32, panel: u32, bar: u32, raised: u32,
    accent: u32, red: u32,
}

// Colours are taken from the published themes; see "Themes" in the README for credits.
/// As Vim shows it with 256 colours.
const JELLYBEANS: Palette = Palette {
    bg: 0x121212, fg: 0xD7D7D7, dim: 0x5F5F5F, comment: 0x808080, keyword: 0x8787AF, function: 0xFFD787,
    string: 0x87AF5F, number: 0xD75F5F, select: 0x3A3A3A, panel: 0x121212, bar: 0x3A3A3A, raised: 0x262626,
    accent: 0xFFD787, red: 0x870000,
};
const TURBO_MODERN: Palette = Palette {
    bg: 0x252B36, fg: 0xECEFF4, dim: 0x8492A6, comment: 0x8492A6, keyword: 0xFFFFFF, function: 0xFFD75F,
    string: 0x88C0D0, number: 0xE5F6FF, select: 0x2E4A7F, panel: 0x232838, bar: 0x4C566A, raised: 0x3B4252,
    accent: 0xFFD75F, red: 0xA03A45,
};
const SPACEDUCK: Palette = Palette {
    bg: 0x16172D, fg: 0xECF0C1, dim: 0x686F9A, comment: 0x818596, keyword: 0xB3A1E6, function: 0x5CCC96,
    string: 0x00A3CC, number: 0xF2CE00, select: 0x30365F, panel: 0x1B1C36, bar: 0x30365F, raised: 0x1B1C36,
    accent: 0xE39400, red: 0xB02A00,
};
const NIGHT_OWL: Palette = Palette {
    bg: 0x011627, fg: 0xD6DEEB, dim: 0x6C7A89, comment: 0x637777, keyword: 0xC792EA, function: 0x82AAFF,
    string: 0xECC48D, number: 0xF78C6C, select: 0x1D3B53, panel: 0x01111D, bar: 0x0B2942, raised: 0x0B2942,
    accent: 0x7FDBCA, red: 0x9E2B2B,
};
const WOOLLY: Palette = Palette {
    bg: 0x353535, fg: 0xE1DFDD, dim: 0x8A8A8A, comment: 0x8F8E8D, keyword: 0xFF7518, function: 0xE0B0FF,
    string: 0xFFCC00, number: 0x00FF9C, select: 0x5E5D5C, panel: 0x2A2A2A, bar: 0x252525, raised: 0x454545,
    accent: 0xFFCC00, red: 0xA03030,
};
const HELSING: Palette = Palette {
    bg: 0xF4F1EA, fg: 0x2A2A2A, dim: 0x8F897F, comment: 0x6B6B6B, keyword: 0x7C6EE6, function: 0x3A7BD5,
    string: 0x4C9A5F, number: 0xC47A2C, select: 0xE6DCC8, panel: 0xEAE5DC, bar: 0xD6D0C4, raised: 0xEAE5DC,
    accent: 0x3A7BD5, red: 0xC0392B,
};
const SOLARIZED_DARK: Palette = Palette {
    bg: 0x002B36, fg: 0x93A1A1, dim: 0x586E75, comment: 0x657B83, keyword: 0x859900, function: 0x268BD2,
    string: 0x2AA198, number: 0xD33682, select: 0x0F4B59, panel: 0x073642, bar: 0x0B4452, raised: 0x073642,
    accent: 0xB58900, red: 0xDC322F,
};
const SOLARIZED_LIGHT: Palette = Palette {
    bg: 0xFDF6E3, fg: 0x586E75, dim: 0x93A1A1, comment: 0x839496, keyword: 0x859900, function: 0x268BD2,
    string: 0x2AA198, number: 0xD33682, select: 0xDDD6C1, panel: 0xEEE8D5, bar: 0xDDD6C1, raised: 0xEEE8D5,
    accent: 0x268BD2, red: 0xDC322F,
};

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
    pub import: Style,
    pub constant: Style,
    pub function: Style,
    pub call: Style,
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

fn light(rgb: u32) -> bool {
    let [_, r, g, b] = rgb.to_be_bytes().map(u32::from);
    r * 299 + g * 587 + b * 114 > 140_000
}

fn on(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg)
}

impl Theme {
    pub fn new(name: ThemeName, truecolor: bool) -> Self {
        match name {
            ThemeName::Jellybeans => Self::jellybeans(truecolor),
            ThemeName::Terminal => Self::terminal(truecolor),
            ThemeName::Commander => Self::commander(truecolor),
            ThemeName::Borland => Self::borland(truecolor),
            ThemeName::TurboModern => Self::modern(name, TURBO_MODERN, truecolor),
            ThemeName::Spaceduck => Self::modern(name, SPACEDUCK, truecolor),
            ThemeName::NightOwl => Self::modern(name, NIGHT_OWL, truecolor),
            ThemeName::Woolly => Self::modern(name, WOOLLY, truecolor),
            ThemeName::Helsing => Self::modern(name, HELSING, truecolor),
            ThemeName::SolarizedDark => Self::modern(name, SOLARIZED_DARK, truecolor),
            ThemeName::SolarizedLight => Self::modern(name, SOLARIZED_LIGHT, truecolor),
        }
    }

    pub fn with(self, name: ThemeName) -> Self {
        Self::new(name, self.truecolor)
    }

    /// The default. Unlike the others it leaves ordinary calls alone, and slants nothing.
    fn jellybeans(truecolor: bool) -> Self {
        let t = Self::modern(ThemeName::Jellybeans, JELLYBEANS, truecolor);
        let import = if truecolor { Color::from_u32(0x87AFD7) } else { nearest(0x87AFD7) };
        Theme { import: t.text.fg(import), constant: t.function, call: t.text, comment: t.comment.remove_modifier(Modifier::ITALIC), ..t }
    }

    /// Turbo Pascal: yellow on bright blue.
    fn borland(truecolor: bool) -> Self {
        let c = |i| dos(i, truecolor);
        let (black, red, green, blue, cyan, gray) = (c(0), c(1), c(2), c(4), c(6), c(7));
        let (dark, lime, yellow, aqua, white) = (c(8), c(10), c(11), c(14), c(15));
        let frame = |fg, bg| Frame { idle: on(fg, bg), active: on(white, bg), mark: on(lime, bg) };
        Theme {
            name: ThemeName::Borland,
            text: on(yellow, blue), gutter: on(gray, blue), keyword: on(white, blue), import: on(white, blue), constant: on(white, blue),
            function: on(yellow, blue), call: on(yellow, blue), comment: on(gray, blue),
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

    /// Midnight Commander's default skin, in the GNOME terminal's colours. They are fixed:
    /// palettes like Solarized turn the bright ones into grays and make it unreadable.
    fn commander(truecolor: bool) -> Self {
        let c = |rgb| if truecolor { Color::from_u32(rgb) } else { nearest(rgb) };
        let (black, red, blue, cyan, gray) = (c(0x171421), c(0xC01C28), c(0x12488B), c(0x2AA1B3), c(0xD0CFCC));
        let (dark, green, yellow, aqua, white) = (c(0x5E5C64), c(0x33DA7A), c(0xF5C211), c(0x6FDDEB), c(0xFFFFFF));
        let sand = c(0xD3B58D);
        let frame = |bg| Frame { idle: on(gray, bg), active: on(white, bg), mark: on(green, bg) };
        Theme {
            name: ThemeName::Commander,
            text: on(gray, blue), gutter: on(aqua, blue), keyword: on(yellow, blue), import: on(yellow, blue), constant: on(yellow, blue),
            function: on(white, blue), call: on(white, blue),
            comment: on(sand, blue), string: on(green, blue), number: on(aqua, blue), selection: on(black, cyan),
            exec: on(black, cyan), alert: on(white, red), editor: frame(blue),
            side: on(gray, blue), side_frame: frame(blue), output: on(gray, black), output_frame: frame(black),
            bar: on(black, cyan), bar_key: on(white, cyan).add_modifier(Modifier::BOLD),
            bar_open: on(white, black), bar_open_key: on(yellow, black),
            dialog: on(black, gray), dialog_frame: on(black, gray), hotkey: on(blue, gray),
            picked: on(black, cyan), picked_key: on(white, cyan), list: on(black, gray), button: on(black, gray),
            field: on(black, cyan), field_fresh: on(white, cyan), shadow: on(dark, black), truecolor,
        }
    }

    /// The terminal's own foreground, background and accents, so it fits light and dark setups.
    fn terminal(truecolor: bool) -> Self {
        let plain = on(Color::Reset, Color::Reset);
        let fg = |c| plain.fg(c);
        let (bold, dim, reverse) =
            (plain.add_modifier(Modifier::BOLD), plain.add_modifier(Modifier::DIM), plain.add_modifier(Modifier::REVERSED));
        let frame = Frame { idle: dim, active: bold, mark: fg(Color::Green) };
        let keyword = fg(Color::Blue).add_modifier(Modifier::BOLD);
        Theme {
            name: ThemeName::Terminal,
            text: plain, gutter: dim, keyword, import: keyword, constant: keyword, function: fg(Color::Cyan), call: fg(Color::Cyan), comment: dim,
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

    /// Any theme that is just a palette.
    fn modern(name: ThemeName, p: Palette, truecolor: bool) -> Self {
        let c = |rgb| if truecolor { Color::from_u32(rgb) } else { nearest(rgb) };
        let (bg, fg, dim, accent) = (c(p.bg), c(p.fg), c(p.dim), c(p.accent));
        let (panel, bar, raised, select) = (c(p.panel), c(p.bar), c(p.raised), c(p.select));
        let frame = |bg| Frame { idle: on(dim, bg), active: on(accent, bg), mark: on(fg, bg) };
        // Dark text on a light accent, light text on a dark one.
        let ink = if light(p.accent) { c(0x101010) } else { c(0xFFFFFF) };
        Theme {
            name,
            text: on(fg, bg), gutter: on(dim, bg), keyword: on(c(p.keyword), bg), import: on(c(p.keyword), bg), constant: on(c(p.keyword), bg),
            function: on(c(p.function), bg), call: on(c(p.function), bg),
            comment: on(c(p.comment), bg).add_modifier(Modifier::ITALIC),
            string: on(c(p.string), bg), number: on(c(p.number), bg), selection: on(fg, select),
            exec: on(ink, accent), alert: on(c(0xFFFFFF), c(p.red)), editor: frame(bg),
            side: on(fg, panel), side_frame: frame(panel), output: on(fg, panel), output_frame: frame(panel),
            bar: on(fg, bar), bar_key: on(fg, bar).add_modifier(Modifier::BOLD), bar_open: on(ink, accent), bar_open_key: on(ink, accent),
            dialog: on(fg, raised), dialog_frame: on(accent, raised), hotkey: on(fg, raised).add_modifier(Modifier::UNDERLINED),
            picked: on(ink, accent), picked_key: on(ink, accent).add_modifier(Modifier::UNDERLINED),
            list: on(fg, raised), button: on(fg, bar), field: on(fg, bg), field_fresh: on(fg, select),
            shadow: on(dim, c(if light(p.bg) { p.bar } else { (p.bg >> 1) & 0x7F7F7F })), truecolor,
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

/// Every theme with fixed colours has to be readable whatever the terminal's palette.
#[test]
fn text_stands_out() {
    fn luminance(c: Option<Color>) -> f64 {
        let Some(Color::Rgb(r, g, b)) = c else { panic!("not a fixed colour: {c:?}") };
        let f = |v: u8| (v as f64 / 255.0).powf(2.2);
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    }
    for name in ThemeName::ALL.into_iter().filter(|n| *n != ThemeName::Terminal) {
        let t = Theme::new(name, true);
        for (role, s) in [
            ("text", t.text), ("gutter", t.gutter), ("keyword", t.keyword), ("import", t.import), ("constant", t.constant),
            ("function", t.function), ("call", t.call),
            ("comment", t.comment), ("string", t.string), ("number", t.number), ("selection", t.selection),
            ("exec", t.exec), ("alert", t.alert), ("side", t.side), ("output", t.output), ("bar", t.bar),
            ("bar_key", t.bar_key), ("dialog", t.dialog), ("hotkey", t.hotkey), ("picked", t.picked),
            ("button", t.button), ("field", t.field), ("frame", t.editor.active),
        ] {
            let (a, b) = (luminance(s.fg), luminance(s.bg));
            let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(contrast > 2.3, "{name:?} {role}: {contrast:.1}");
        }
    }
}
