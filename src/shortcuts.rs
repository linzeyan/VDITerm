use std::fmt;

use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::panes::Direction;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    NewTab,
    /// A new tab with this one of `SHELLS`.
    Open(usize),
    CloseTab,
    ClosePane,
    /// Open a pane beside this one, or below it.
    Split {
        beside: bool,
    },
    /// Put this pane away, or bring the ones back that were.
    Fold,
    /// Show only one pane of the tab, and each time another one.
    Fill,
    NextTab,
    PreviousTab,
    Focus(Direction),
    Find,
    Copy,
    Paste,
    /// Empty the pane and its scrollback.
    Clear,
    Settings,
    /// Choose a computer to connect to.
    Hosts,
    /// The list of files.
    Files,
    /// Open the tab that was closed last.
    Reopen,
    /// Type into all panes of the tab at once.
    Together,
    /// Keep the scrollback in a file.
    Save,
    Tab(usize),
}

/// What each shortcut does, its name in the settings, and the keys it has until the user changes them.
pub const SHORTCUTS: [(Command, &str, &str); 36] = [
    (Command::NewTab, "新分頁", "Ctrl+Shift+T"),
    (Command::Open(0), "新分頁：WSL", "Ctrl+Shift+1"),
    (Command::Open(1), "新分頁：PowerShell", "Ctrl+Shift+2"),
    (Command::CloseTab, "關閉分頁", "Ctrl+Shift+W"),
    (Command::ClosePane, "關閉窗格", "Alt+Shift+W"),
    (Command::Split { beside: true }, "左右分割", "Alt+D"),
    (Command::Split { beside: false }, "上下分割", "Alt+Shift+D"),
    (Command::Fold, "收合窗格", "Alt+Z"),
    (Command::Fill, "佔滿分頁", "Alt+X"),
    (Command::Focus(Direction::Left), "到左邊窗格", "Alt+Left"),
    (Command::Focus(Direction::Right), "到右邊窗格", "Alt+Right"),
    (Command::Focus(Direction::Up), "到上面窗格", "Alt+Up"),
    (Command::Focus(Direction::Down), "到下面窗格", "Alt+Down"),
    (Command::Copy, "複製", "Alt+C"),
    (Command::Copy, "複製（第二組）", "Ctrl+Shift+C"),
    (Command::Paste, "貼上", "Alt+V"),
    (Command::Paste, "貼上（第二組）", "Ctrl+Shift+V"),
    (Command::Clear, "清空窗格", "Alt+K"),
    (Command::Find, "搜尋", "Ctrl+Shift+F"),
    (Command::Settings, "設定", "Ctrl+,"),
    (Command::Hosts, "SSH 主機", "Ctrl+Shift+H"),
    (Command::Files, "檔案", "Ctrl+Shift+E"),
    (Command::Reopen, "重新打開分頁", "Ctrl+Shift+Z"),
    (Command::Together, "同時輸入", "Ctrl+Shift+B"),
    (Command::Save, "另存捲動紀錄", "Ctrl+Shift+S"),
    (Command::NextTab, "下一個分頁", "Ctrl+Tab"),
    (Command::PreviousTab, "上一個分頁", "Ctrl+Shift+Tab"),
    (Command::Tab(0), "分頁 1", "Ctrl+1"),
    (Command::Tab(1), "分頁 2", "Ctrl+2"),
    (Command::Tab(2), "分頁 3", "Ctrl+3"),
    (Command::Tab(3), "分頁 4", "Ctrl+4"),
    (Command::Tab(4), "分頁 5", "Ctrl+5"),
    (Command::Tab(5), "分頁 6", "Ctrl+6"),
    (Command::Tab(6), "分頁 7", "Ctrl+7"),
    (Command::Tab(7), "分頁 8", "Ctrl+8"),
    (Command::Tab(8), "分頁 9", "Ctrl+9"),
];

const MODIFIERS: [(&str, ModifiersState); 3] =
    [("Ctrl+", ModifiersState::CONTROL), ("Alt+", ModifiersState::ALT), ("Shift+", ModifiersState::SHIFT)];

const NAMED: [(&str, NamedKey); 26] = [
    ("Tab", NamedKey::Tab),
    ("Enter", NamedKey::Enter),
    ("Space", NamedKey::Space),
    ("Backspace", NamedKey::Backspace),
    ("Insert", NamedKey::Insert),
    ("Delete", NamedKey::Delete),
    ("Home", NamedKey::Home),
    ("End", NamedKey::End),
    ("PageUp", NamedKey::PageUp),
    ("PageDown", NamedKey::PageDown),
    ("Left", NamedKey::ArrowLeft),
    ("Right", NamedKey::ArrowRight),
    ("Up", NamedKey::ArrowUp),
    ("Down", NamedKey::ArrowDown),
    ("F1", NamedKey::F1),
    ("F2", NamedKey::F2),
    ("F3", NamedKey::F3),
    ("F4", NamedKey::F4),
    ("F5", NamedKey::F5),
    ("F6", NamedKey::F6),
    ("F7", NamedKey::F7),
    ("F8", NamedKey::F8),
    ("F9", NamedKey::F9),
    ("F10", NamedKey::F10),
    ("F11", NamedKey::F11),
    ("F12", NamedKey::F12),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Press {
    Letter(char),
    Named(&'static str),
}

/// Keys pressed together, such as Ctrl+Shift+T.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chord {
    modifiers: ModifiersState,
    press: Press,
}

impl Chord {
    /// `key` is what the key gives without modifiers. Keys that programs need for typing are not accepted.
    pub fn pressed(key: &Key, modifiers: ModifiersState) -> Option<Self> {
        let press = match key {
            Key::Named(key) => Press::Named(NAMED.iter().find(|(_, named)| named == key)?.0),
            Key::Character(text) => Press::Letter(text.to_lowercase().chars().next()?),
            _ => return None,
        };
        let function = matches!(press, Press::Named(name) if name.starts_with('F'));
        let modifiers = modifiers & (ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT);
        let typing = !modifiers.control_key() && !modifiers.alt_key() && !function;
        (!typing).then_some(Self { modifiers, press })
    }

    pub fn parse(text: &str) -> Option<Self> {
        let (mut modifiers, mut rest) = (ModifiersState::empty(), text);
        for (name, modifier) in MODIFIERS {
            if let Some(after) = rest.strip_prefix(name) {
                (modifiers, rest) = (modifiers | modifier, after);
            }
        }
        let named = NAMED.iter().find(|(name, _)| *name == rest).map(|(_, key)| Key::Named(*key));
        let letter = || (rest.chars().count() == 1).then(|| Key::Character(rest.into()));
        Self::pressed(&named.or_else(letter)?, modifiers)
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (name, modifier) in MODIFIERS {
            if self.modifiers.contains(modifier) {
                f.write_str(name)?;
            }
        }
        match self.press {
            Press::Letter(c) => write!(f, "{}", c.to_uppercase()),
            Press::Named(name) => f.write_str(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_is_readable_unique_and_in_the_readme() {
        let readme = include_str!("../README.md");
        for (i, (_, name, keys)) in SHORTCUTS.iter().enumerate() {
            assert_eq!(Chord::parse(keys).unwrap().to_string(), *keys);
            assert!(SHORTCUTS[..i].iter().all(|other| other.2 != *keys), "{keys} is used twice");
            assert!(readme.contains(keys), "{name} ({keys}) is missing from the README");
        }
    }

    #[test]
    fn keys_needed_for_typing_cannot_become_shortcuts() {
        for keys in ["A", "Shift+A", "Enter", "Shift+Enter", "Left", "Ctrl+", "", "Ctrl+Nonsense"] {
            assert_eq!(Chord::parse(keys), None, "{keys}");
        }
        for keys in ["F5", "Shift+F5", "Ctrl+Alt+Shift+A", "Ctrl++", "Ctrl+=", "Alt+Space"] {
            assert_eq!(Chord::parse(keys).unwrap().to_string(), keys);
        }
    }
}
