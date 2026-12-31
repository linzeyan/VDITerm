use std::ops::Range;

use alacritty_terminal::term::cell::Cell;

use crate::history::Rows;

/// A web address in the terminal, and the cells it is in.
#[derive(Debug, PartialEq)]
pub struct Link {
    /// Filled in by the window.
    pub pane: usize,
    pub range: Range<usize>,
    pub url: String,
}

fn is_web(url: &str) -> bool {
    let ends = |c: char| c == '"' || c.is_whitespace() || c.is_control();
    (url.starts_with("http://") || url.starts_with("https://")) && !url.contains(ends)
}

fn is_part(c: char) -> bool {
    c.is_ascii_graphic() && !r#"<>"`{}|\^[]"#.contains(c)
}

/// The link at a place: one a program marked, or text that looks like a web address.
pub fn at<T>(rows: &Rows<T>, at: usize) -> Option<Link> {
    let (first, cells) = rows.around(at);
    let pointed = at - first;
    let marked = cells[pointed].hyperlink();
    let other = |cell: &Cell| match &marked {
        Some(link) => cell.hyperlink().as_ref() != Some(link),
        None => !is_part(cell.c),
    };
    if other(&cells[pointed]) {
        return None;
    }
    let start = cells[..pointed].iter().rposition(other).map_or(0, |i| i + 1);
    let end = cells[pointed..].iter().position(other).map_or(cells.len(), |i| pointed + i);
    if let Some(link) = marked {
        let range = first + start..first + end;
        return is_web(link.uri()).then(|| Link { pane: 0, range, url: link.uri().into() });
    }
    let (first, pointed) = (first + start, pointed - start);
    let text: String = cells[start..end].iter().map(|cell| cell.c).collect();
    let start = (0..=pointed).rev().find(|&start| is_web(&text[start..]))?;
    let mut url = &text[start..];
    while let Some(c) = url.chars().last() {
        let open = |c| url.matches(c).count();
        if !(".,:;!?'*".contains(c) || c == ')' && open(')') > open('(')) {
            break;
        }
        url = &url[..url.len() - 1];
    }
    let end = start + url.len();
    (pointed < end).then(|| Link { pane: 0, range: first + start..first + end, url: url.into() })
}

/// Open a web address in the browser.
pub fn open(url: &str) {
    #[cfg(windows)]
    {
        use std::ptr::null;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let url: Vec<u16> = url.encode_utf16().chain([0]).collect();
        unsafe { ShellExecuteW(std::ptr::null_mut(), null(), url.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    }
    #[cfg(not(windows))]
    eprintln!("{url}");
}

/// Let the programs that the terminal starts open a window in front of ours.
pub fn let_windows_come_to_front() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::Rig;

    fn link(text: &str, row: usize, column: usize) -> Option<String> {
        let mut rig = Rig::new(40, 5, 1000);
        rig.feed(text);
        at(&rig.rows(), row * 40 + column).map(|link| link.url)
    }

    #[test]
    fn an_address_ends_where_the_text_around_it_starts() {
        for (text, url) in [
            ("see https://a.b/c?d=e#f, or", "https://a.b/c?d=e#f"),
            ("(see https://a.b/c).", "https://a.b/c"),
            ("[x](https://a.b/c_(d))", "https://a.b/c_(d)"),
            ("url=http://127.0.0.1:80/ ok", "http://127.0.0.1:80/"),
            ("網址 https://a.b/c，然後", "https://a.b/c"),
            ("\"https://a.b/c\"", "https://a.b/c"),
        ] {
            assert_eq!(link(text, 0, 10).as_deref(), Some(url), "{text}");
        }
    }

    #[test]
    fn only_the_address_itself_can_be_opened() {
        assert_eq!(link("see https://a.b/c now", 0, 1), None);
        assert_eq!(link("see https://a.b/c now", 0, 17), None);
        assert_eq!(link("see https://a.b/c.", 0, 17), None);
        assert_eq!(link("file:///etc/passwd", 0, 8), None);
        assert_eq!(link("", 0, 0), None);
    }

    #[test]
    fn an_address_can_continue_on_the_next_line() {
        let long = format!("go https://a.b/{} end", "x".repeat(50));
        for (line, column) in [(0, 5), (0, 39), (1, 0), (1, 20)] {
            assert_eq!(link(&long, line, column), Some(format!("https://a.b/{}", "x".repeat(50))));
        }
        assert_eq!(link("https://a.b/c\r\nd", 1, 0), None);
    }

    #[test]
    fn marked_text_opens_its_address_only_if_that_is_on_the_web() {
        let marked = |url: &str| link(&format!("\x1b]8;;{url}\x1b\\here\x1b]8;;\x1b\\ x"), 0, 2);
        assert_eq!(marked("https://a.b/c").as_deref(), Some("https://a.b/c"));
        assert_eq!(marked("file:///c:/windows/system32/calc.exe"), None);
        assert_eq!(marked("https://a.b/it's?q=中文").as_deref(), Some("https://a.b/it's?q=中文"));
        for bad in ["https://a.b/\" --flag \"x", "https://a.b/ --flag", "https://a.b/\u{a0}x", "https://a.b/\u{85}x"] {
            assert_eq!(marked(bad), None, "{bad:?} would be more than one argument of the browser");
        }
    }
}
