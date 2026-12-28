use alacritty_terminal::term::TermMode;
use winit::keyboard::{Key, ModifiersState, NamedKey};

pub fn encode(key: &Key, mods: ModifiersState, mode: TermMode) -> Option<Vec<u8>> {
    let (shift, alt, ctrl) = (mods.shift_key(), mods.alt_key(), mods.control_key());
    let modifier = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    let letter = |last: char, plain: &str| match modifier {
        1 => format!("\x1b{plain}{last}"),
        m => format!("\x1b[1;{m}{last}"),
    };
    let cursor = |last| {
        let app = mode.contains(TermMode::APP_CURSOR);
        letter(last, if app { "O" } else { "[" })
    };
    let tilde = |n: u8| match modifier {
        1 => format!("\x1b[{n}~"),
        m => format!("\x1b[{n};{m}~"),
    };
    let alt_prefix = |s: &str| format!("{}{s}", if alt { "\x1b" } else { "" });

    let out = match key {
        Key::Named(named) => match named {
            NamedKey::Enter if ctrl && mode.contains(TermMode::DISAMBIGUATE_ESC_CODES) => {
                format!("\x1b[13;{modifier}u")
            }
            NamedKey::Enter if shift => "\x1b\r".into(),
            NamedKey::Enter => alt_prefix("\r"),
            NamedKey::Backspace => alt_prefix(if ctrl { "\x17" } else { "\x7f" }),
            NamedKey::Tab if shift => "\x1b[Z".into(),
            NamedKey::Tab => alt_prefix("\t"),
            NamedKey::Escape => alt_prefix("\x1b"),
            NamedKey::Space => alt_prefix(if ctrl { "\0" } else { " " }),
            NamedKey::ArrowUp => cursor('A'),
            NamedKey::ArrowDown => cursor('B'),
            NamedKey::ArrowRight => cursor('C'),
            NamedKey::ArrowLeft => cursor('D'),
            NamedKey::End => cursor('F'),
            NamedKey::Home => cursor('H'),
            NamedKey::Insert => tilde(2),
            NamedKey::Delete => tilde(3),
            NamedKey::PageUp => tilde(5),
            NamedKey::PageDown => tilde(6),
            NamedKey::F1 => letter('P', "O"),
            NamedKey::F2 => letter('Q', "O"),
            NamedKey::F3 => letter('R', "O"),
            NamedKey::F4 => letter('S', "O"),
            NamedKey::F5 => tilde(15),
            NamedKey::F6 => tilde(17),
            NamedKey::F7 => tilde(18),
            NamedKey::F8 => tilde(19),
            NamedKey::F9 => tilde(20),
            NamedKey::F10 => tilde(21),
            NamedKey::F11 => tilde(23),
            NamedKey::F12 => tilde(24),
            _ => return None,
        },
        // Ctrl+Alt is how Windows reports AltGr, so the text is already final.
        Key::Character(s) if ctrl && alt => s.to_string(),
        Key::Character(s) if ctrl => {
            let code = match s.chars().next()? {
                c @ ('a'..='z' | 'A'..='Z' | '@' | '[' | '\\' | ']' | '^' | '_') => c as u8 & 0x1f,
                '/' => 0x1f,
                '?' => 0x7f,
                _ => return None,
            };
            char::from(code).to_string()
        }
        Key::Character(s) => alt_prefix(s),
        _ => return None,
    };
    Some(out.into_bytes())
}

/// Escape characters are dropped so pasted text cannot end the bracketed paste early and run as input.
/// Without the last line break if the program cannot tell pasted text from typed text: it would run a command at once.
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r").replace('\x1b', "");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.trim_end_matches('\r').as_bytes().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(key: NamedKey, mods: ModifiersState, mode: TermMode) -> Vec<u8> {
        encode(&Key::Named(key), mods, mode).unwrap()
    }

    fn text(s: &str, mods: ModifiersState) -> Option<Vec<u8>> {
        encode(&Key::Character(s.into()), mods, TermMode::empty())
    }

    #[test]
    fn shift_enter_is_a_newline_not_a_submit() {
        let none = ModifiersState::empty();
        assert_eq!(named(NamedKey::Enter, none, TermMode::empty()), b"\r");
        assert_eq!(named(NamedKey::Enter, ModifiersState::SHIFT, TermMode::empty()), b"\x1b\r");
    }

    #[test]
    fn control_enter_differs_from_enter_only_for_programs_that_asked() {
        let (ctrl, asked) = (ModifiersState::CONTROL, TermMode::DISAMBIGUATE_ESC_CODES);
        assert_eq!(named(NamedKey::Enter, ctrl, TermMode::empty()), b"\r");
        assert_eq!(named(NamedKey::Enter, ctrl, asked), b"\x1b[13;5u");
        assert_eq!(named(NamedKey::Enter, ModifiersState::empty(), asked), b"\r");
        assert_eq!(named(NamedKey::Enter, ModifiersState::SHIFT, asked), b"\x1b\r");
    }

    #[test]
    fn control_backspace_deletes_a_word() {
        assert_eq!(named(NamedKey::Backspace, ModifiersState::CONTROL, TermMode::empty()), b"\x17");
        assert_eq!(named(NamedKey::Backspace, ModifiersState::empty(), TermMode::empty()), b"\x7f");
    }

    #[test]
    fn arrows_follow_application_mode_until_modified() {
        let none = ModifiersState::empty();
        let app = TermMode::APP_CURSOR;
        assert_eq!(named(NamedKey::ArrowUp, none, TermMode::empty()), b"\x1b[A");
        assert_eq!(named(NamedKey::ArrowUp, none, app), b"\x1bOA");
        assert_eq!(named(NamedKey::ArrowLeft, ModifiersState::CONTROL, app), b"\x1b[1;5D");
    }

    #[test]
    fn control_alt_and_altgr_text() {
        assert_eq!(text("c", ModifiersState::CONTROL).unwrap(), b"\x03");
        assert_eq!(text("b", ModifiersState::ALT).unwrap(), b"\x1bb");
        assert_eq!(text("@", ModifiersState::CONTROL | ModifiersState::ALT).unwrap(), b"@");
        assert_eq!(text("中", ModifiersState::empty()).unwrap(), "中".as_bytes());
        assert_eq!(text("5", ModifiersState::CONTROL), None);
    }

    #[test]
    fn paste_cannot_escape_its_brackets() {
        let pasted = paste("a\r\nb\x1b[201~rm", TermMode::BRACKETED_PASTE);
        assert_eq!(pasted, b"\x1b[200~a\rb[201~rm\x1b[201~");
        assert_eq!(paste("a\nb\r\n", TermMode::empty()), b"a\rb");
    }
}
