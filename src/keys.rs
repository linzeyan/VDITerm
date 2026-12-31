use alacritty_terminal::term::TermMode;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::shell::Shell;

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

/// Text to paste without what a terminal takes for keys, and with one kind of line break. An escape character could end
/// the bracketed paste early, and Ctrl+C or Ctrl+O run what comes after or before them.
pub fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.replace(|c: char| c.is_control() && !"\t\n".contains(c), "")
}

/// What is sent where a line break runs the line: nothing after the last line with text, or that would run too.
pub fn to_run(text: &str) -> &str {
    let end = text.trim_end().len();
    &text[..text[end..].find('\n').map_or(text.len(), |at| end + at)]
}

/// Whether each pasted line runs at once. Any output can say that it does not, but cmd and PowerShell never know.
pub fn runs_lines(shell: Shell, mode: TermMode) -> bool {
    !mode.contains(TermMode::BRACKETED_PASTE) || shell.is_cmd() || shell.is_powershell()
}

pub fn paste(text: &str, shell: Shell, mode: TermMode) -> Vec<u8> {
    let text = clean(text);
    let text = if runs_lines(shell, mode) { to_run(&text) } else { &text }.replace('\n', "\r");
    if mode.contains(TermMode::BRACKETED_PASTE) { format!("\x1b[200~{text}\x1b[201~") } else { text }.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{CMD, GIT_BASH, POWERSHELL, POWERSHELL_7, WSL};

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
        let pasted = paste("a\r\nb\x1b[201~rm\r\n", WSL, TermMode::BRACKETED_PASTE);
        assert_eq!(pasted, b"\x1b[200~a\rb[201~rm\r\x1b[201~");
        assert_eq!(paste("a\nb\r\n", WSL, TermMode::empty()), b"a\rb");
    }

    /// The output of a program can fill the clipboard. Ctrl+C ends the paste, and the rest runs without Enter.
    #[test]
    fn regression_fb20261231d_a_paste_presses_no_keys() {
        for key in ('\0'..' ').chain('\x7f'..'\u{a0}').filter(|key| !"\t\r\n".contains(*key)) {
            for mode in [TermMode::empty(), TermMode::BRACKETED_PASTE] {
                let text = |key: &str| paste(&format!("ls{key}\ttouch 中\u{a0}x"), WSL, mode);
                assert_eq!(text(&key.to_string()), text(""), "{key:?}");
            }
        }
    }

    /// What the question counts is what is sent: a line break that it does not see runs a command.
    #[test]
    fn regression_fb20261231d_every_line_break_that_is_sent_is_counted() {
        for (text, sent) in [
            ("touch x\rls", "touch x\rls"),
            ("touch x\r\nls\nls", "touch x\rls\rls"),
            ("touch x\n ", "touch x"),
            ("touch x\r\n\t", "touch x"),
            ("touch x\n \n\r\t \n", "touch x"),
            ("touch x\x01\r\x01\n", "touch x"),
            ("\ntouch x\n", "\rtouch x"),
            ("a \nb \n", "a \rb "),
            ("cd ", "cd "),
            ("\n", ""),
        ] {
            let lines = to_run(&clean(text)).lines().count();
            let now = String::from_utf8(paste(text, WSL, TermMode::empty())).unwrap();
            assert_eq!(
                (now.as_str(), lines),
                (sent, sent.split('\r').filter(|_| !sent.is_empty()).count()),
                "{text:?}"
            );
        }
    }

    /// Any output can say that pasted text is known as such, but cmd and PowerShell run each line all the same.
    #[test]
    fn regression_fb20261231d_output_does_not_turn_the_question_off() {
        let on = TermMode::BRACKETED_PASTE;
        for shell in [CMD, POWERSHELL, POWERSHELL_7, Shell::chosen("cmd", r"D:\cmd.exe")] {
            assert!(runs_lines(shell, on) && runs_lines(shell, TermMode::empty()), "{}", shell.name);
            assert_eq!(paste("touch x\n", shell, on), b"\x1b[200~touch x\x1b[201~", "{}", shell.name);
        }
        assert!(![WSL, GIT_BASH, Shell::machine("dev")].iter().any(|shell| runs_lines(*shell, on)));
        assert!([WSL, GIT_BASH, Shell::machine("dev")].iter().all(|shell| runs_lines(*shell, TermMode::empty())));
    }
}
