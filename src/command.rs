//! Every action the IDE can take, the menus that list them and the keys that trigger them.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    New, Open, Save, SaveAs, Close, Exit,
    Undo, Redo, Cut, Copy, Paste,
    Find, Replace, GotoLine,
    Run, Stop, UserScreen,
    RunToCursor, StepInto, StepOver, ToggleBreakpoint, AddWatch,
    Menu, NextPane, Zoom, ToggleWatches,
    Keys, About,
}

impl Cmd {
    /// What still has to be built before this command works, if anything.
    pub fn pending(self) -> Option<&'static str> {
        use Cmd::*;
        match self {
            New | Open | Save | SaveAs | Close | Undo | Redo | Cut | Copy | Paste | Find
            | Replace | GotoLine => Some("milestone 2, the editor"),
            Run | Stop => Some("milestone 3, running programs"),
            RunToCursor | StepInto | StepOver | ToggleBreakpoint | AddWatch => {
                Some("milestone 4, the debugger")
            }
            _ => None,
        }
    }

    pub fn from_key(k: KeyEvent) -> Option<Cmd> {
        use Cmd::*;
        let mods = k.modifiers & (KeyModifiers::ALT | KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        Some(match (mods, k.code) {
            (KeyModifiers::NONE, KeyCode::F(n)) => match n {
                1 => Keys, 2 => Save, 3 => Open, 4 => RunToCursor, 5 => Run, 6 => NextPane,
                7 => StepInto, 8 => StepOver, 9 => ToggleBreakpoint, 10 => Menu,
                _ => return None,
            },
            (KeyModifiers::CONTROL, KeyCode::F(2)) => Stop,
            (KeyModifiers::ALT, KeyCode::F(3)) => Close,
            (KeyModifiers::ALT, KeyCode::F(5)) => UserScreen,
            (KeyModifiers::ALT, KeyCode::Char('x')) | (KeyModifiers::CONTROL, KeyCode::Char('q')) => Exit,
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
        item("&New", "", Cmd::New),
        item("&Open...", "F3", Cmd::Open),
        item("&Save", "F2", Cmd::Save),
        item("Save &as...", "", Cmd::SaveAs),
        item("&Close", "Alt+F3", Cmd::Close),
        SEP,
        item("E&xit", "Ctrl+Q", Cmd::Exit),
    ]},
    Menu { title: "Edit", items: &[
        item("&Undo", "", Cmd::Undo),
        item("&Redo", "", Cmd::Redo),
        SEP,
        item("Cu&t", "", Cmd::Cut),
        item("&Copy", "", Cmd::Copy),
        item("&Paste", "", Cmd::Paste),
    ]},
    Menu { title: "Search", items: &[
        item("&Find...", "", Cmd::Find),
        item("&Replace...", "", Cmd::Replace),
        item("&Go to line...", "", Cmd::GotoLine),
    ]},
    Menu { title: "Run", items: &[
        item("&Run / continue", "F5", Cmd::Run),
        item("&Stop", "Ctrl+F2", Cmd::Stop),
        SEP,
        item("&User screen", "Alt+F5", Cmd::UserScreen),
    ]},
    Menu { title: "Debug", items: &[
        item("Step &into", "F7", Cmd::StepInto),
        item("Step &over", "F8", Cmd::StepOver),
        item("Run to &cursor", "F4", Cmd::RunToCursor),
        SEP,
        item("Toggle &breakpoint", "F9", Cmd::ToggleBreakpoint),
        item("Add &watch...", "", Cmd::AddWatch),
    ]},
    Menu { title: "Options", items: &[
        item("&Next pane", "F6", Cmd::NextPane),
        item("&Zoom pane", "", Cmd::Zoom),
        item("&Watches pane", "", Cmd::ToggleWatches),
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
