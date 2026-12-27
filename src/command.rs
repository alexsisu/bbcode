//! Every action the IDE can take, the menus that list them and the keys that trigger them.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    New, Open, Save, SaveAs, Close, Exit,
    Undo, Redo, Cut, Copy, Paste, SelectAll,
    Find, FindNext, Replace, GotoLine,
    Run, Debug, Stop, UserScreen, GotoError,
    RunToCursor, StepInto, StepOver, StepOut, Pause, ToggleBreakpoint, ClearBreakpoints, AddWatch,
    Menu, NextPane, Zoom, ToggleWatches,
    PickTheme, OpenFiles, FindFile, Navigator, Complete, Definition, SmartPython,
    Keys, About,
}

impl Cmd {
    /// Changes or copies text, so its key only counts while the editor has the focus.
    pub fn edits(self) -> bool {
        use Cmd::*;
        matches!(self, Undo | Redo | Cut | Copy | Paste | SelectAll | Complete)
    }

    pub fn from_key(k: KeyEvent) -> Option<Cmd> {
        use Cmd::*;
        let mods = k.modifiers & (KeyModifiers::ALT | KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        Some(match (mods, k.code) {
            (KeyModifiers::NONE, KeyCode::F(n)) => match n {
                1 => Keys, 2 => Save, 3 => Open, 4 => RunToCursor, 5 => Run, 6 => NextPane,
                12 => Definition, 7 => StepInto, 8 => StepOver, 9 => ToggleBreakpoint, 10 => Menu,
                _ => return None,
            },
            (KeyModifiers::CONTROL, KeyCode::F(2)) => Stop,
            (KeyModifiers::SHIFT, KeyCode::F(5)) => Debug,
            (KeyModifiers::SHIFT, KeyCode::F(8)) => StepOut,
            (KeyModifiers::CONTROL, KeyCode::F(7)) => AddWatch,
            (KeyModifiers::ALT, KeyCode::F(3)) => Close,
            (KeyModifiers::ALT, KeyCode::F(5)) => UserScreen,
            (KeyModifiers::ALT, KeyCode::Char('x')) => Exit,
            (KeyModifiers::CONTROL, KeyCode::Char(c)) => match c {
                'q' => Exit, 's' => Save, 'n' => New, 'o' => Open,
                ' ' => Complete, 'd' => Definition,
                'z' => Undo, 'y' => Redo, 'x' => Cut, 'c' => Copy, 'v' => Paste, 'a' => SelectAll,
                'f' => Find, 'l' => FindNext, 'k' => Replace, 'r' | 'p' => FindFile, 't' => Navigator, 'g' => GotoLine, 'e' => GotoError, 'b' => OpenFiles, 'w' => ToggleWatches, 'u' => AddWatch,
                _ => return None,
            },
            // Only some terminals can tell this from Ctrl+R; there, Cmd+Shift+R may arrive too.
            (m, KeyCode::Char('r' | 'R')) if m.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) => FindFile,
            (_, KeyCode::Char('r' | 'R')) if k.modifiers.contains(KeyModifiers::SUPER) => FindFile,
            _ => return None,
        })
    }
}

pub struct Item {
    /// `&` marks the hotkey letter.
    pub label: &'static str,
    pub keys: &'static str,
    /// `None` is a separator.
    pub cmd: Option<Cmd>,
}

pub struct Menu {
    pub title: &'static str,
    pub items: &'static [Item],
}

const fn item(label: &'static str, keys: &'static str, cmd: Cmd) -> Item {
    Item { label, keys, cmd: Some(cmd) }
}
const SEP: Item = Item { label: "", keys: "", cmd: None };

pub const MENUS: &[Menu] = &[
    Menu { title: "File", items: &[
        item("&New", "Ctrl+N", Cmd::New),
        item("&Open...", "F3", Cmd::Open),
        item("F&ind file...", "Ctrl+R", Cmd::FindFile),
        item("Open &files...", "Ctrl+B", Cmd::OpenFiles),
        item("&Save", "F2", Cmd::Save),
        item("Save &as...", "", Cmd::SaveAs),
        item("&Close", "Alt+F3", Cmd::Close),
        SEP,
        item("E&xit", "Ctrl+Q", Cmd::Exit),
    ]},
    Menu { title: "Edit", items: &[
        item("&Undo", "Ctrl+Z", Cmd::Undo),
        item("&Redo", "Ctrl+Y", Cmd::Redo),
        SEP,
        item("Cu&t", "Ctrl+X", Cmd::Cut),
        item("&Copy", "Ctrl+C", Cmd::Copy),
        item("&Paste", "Ctrl+V", Cmd::Paste),
        SEP,
        item("Select &all", "Ctrl+A", Cmd::SelectAll),
        item("Co&mplete word", "Ctrl+Space", Cmd::Complete),
    ]},
    Menu { title: "Search", items: &[
        item("&Find...", "Ctrl+F", Cmd::Find),
        item("Find &next", "Ctrl+L", Cmd::FindNext),
        item("&Replace...", "Ctrl+K", Cmd::Replace),
        item("&Go to line...", "Ctrl+G", Cmd::GotoLine),
        item("Go to &definition", "Ctrl+D", Cmd::Definition),
    ]},
    Menu { title: "Run", items: &[
        item("&Run / continue", "F5", Cmd::Run),
        item("&Debug / continue", "Shift+F5", Cmd::Debug),
        item("&Stop", "Ctrl+F2", Cmd::Stop),
        SEP,
        item("&User screen", "Alt+F5", Cmd::UserScreen),
        item("Go to &error", "Ctrl+E", Cmd::GotoError),
    ]},
    Menu { title: "Debug", items: &[
        item("Step &into", "F7", Cmd::StepInto),
        item("Step &over", "F8", Cmd::StepOver),
        item("Step o&ut", "Shift+F8", Cmd::StepOut),
        item("Run to &cursor", "F4", Cmd::RunToCursor),
        item("&Pause", "", Cmd::Pause),
        SEP,
        item("Toggle &breakpoint", "F9", Cmd::ToggleBreakpoint),
        item("C&lear breakpoints", "", Cmd::ClearBreakpoints),
        item("Add &watch...", "Ctrl+U", Cmd::AddWatch),
    ]},
    Menu { title: "Options", items: &[
        item("&Next pane", "F6", Cmd::NextPane),
        item("&Zoom pane", "", Cmd::Zoom),
        item("&Files pane", "Ctrl+T", Cmd::Navigator),
        item("&Watches pane", "Ctrl+W", Cmd::ToggleWatches),
        SEP,
        item("&Theme...", "", Cmd::PickTheme),
        item("&Smart Python...", "", Cmd::SmartPython),
    ]},
    Menu { title: "Help", items: &[
        item("&Keys", "F1", Cmd::Keys),
        item("&About", "", Cmd::About),
    ]},
];

/// Bottom-line hints; clickable.
pub const HINTS: &[(&str, &str, Cmd)] = &[
    ("F1", "Help", Cmd::Keys),
    ("F2", "Save", Cmd::Save),
    ("F3", "Open", Cmd::Open),
    ("F5", "Run", Cmd::Run),
    ("F6", "Pane", Cmd::NextPane),
    ("F8", "Step", Cmd::StepOver),
    ("F9", "Break", Cmd::ToggleBreakpoint),
    ("F10", "Menu", Cmd::Menu),
];

pub fn hotkey(label: &str) -> Option<char> {
    let i = label.find('&')?;
    label[i + 1..].chars().next().map(|c| c.to_ascii_lowercase())
}
