//! Paths of files, as text to type into a shell.

use std::path::Path;

use crate::shell::{Shell, WSL};

/// What to type for a file that Windows knows by this path. `drive` is the one of the virtual machine.
pub fn typed(path: &str, shell: Shell, drive: &str) -> String {
    let linux = if shell.is_linux() { linux(path, shell, drive) } else { None };
    quoted(linux.as_deref().unwrap_or(path), shell)
}

/// Pasted text for a shell of Linux, if it is nothing but paths of Windows, one on each line.
pub fn pasted(text: &str, shell: Shell, drive: &str) -> Option<String> {
    if !shell.is_linux() || text.trim().is_empty() {
        return None;
    }
    let paths = text.trim().lines().map(|line| {
        let line = line.trim();
        let inside = line.strip_prefix('"').and_then(|line| line.strip_suffix('"'));
        let path = inside.unwrap_or(line);
        let linux = linux(path, shell, drive)?;
        // A sentence can start with a path.
        (inside.is_some() || !path.contains(' ') || Path::new(path).exists()).then(|| quoted(&linux, shell))
    });
    Some(paths.collect::<Option<Vec<_>>>()?.join(" "))
}

/// Where Linux finds a file of Windows, with the default place for the drives. A virtual machine has only C:.
fn linux(path: &str, shell: Shell, own: &str) -> Option<String> {
    let (start, rest) = if let Some((drive, rest)) = path.split_once(':') {
        let [letter @ (b'a'..=b'z' | b'A'..=b'Z')] = drive.as_bytes() else { return None };
        match letter.to_ascii_lowercase() as char {
            _ if own.trim_end_matches(':').eq_ignore_ascii_case(drive) => (String::new(), rest),
            letter if letter == 'c' || shell == WSL => (format!("/mnt/{letter}"), rest),
            _ => return None,
        }
    } else {
        let (server, rest) = path.strip_prefix(r"\\")?.split_once('\\')?;
        let wsl = ["wsl.localhost", "wsl$"].iter().any(|name| server.eq_ignore_ascii_case(name));
        (String::new(), rest.find('\\').filter(|_| wsl && shell == WSL).map(|end| &rest[end..])?)
    };
    let valid = rest.starts_with(['\\', '/']) && !rest.contains(|c: char| r#"<>:"|?*"#.contains(c) || c.is_control());
    valid.then(|| start + &rest.replace('\\', "/"))
}

pub fn quoted(path: &str, shell: Shell) -> String {
    let (others, quote) = if shell.is_linux() { ("/._-+,:@%=", r"'\''") } else { (r"\/._-+:", "''") };
    if path.chars().all(|c| c.is_alphanumeric() || others.contains(c)) {
        return path.into();
    }
    format!("'{}'", path.replace('\'', quote))
}

/// The folder that a file or a folder is in. The outermost one is in itself.
pub fn parent(path: &str) -> &str {
    let inner = path.strip_suffix(['/', '\\']).unwrap_or(path);
    match inner.rfind(['/', '\\']) {
        Some(end) if end == 0 || inner[..end].ends_with(':') => &path[..=end],
        Some(end) => &path[..end],
        None => path,
    }
}

pub fn join(folder: &str, name: &str) -> String {
    let separator = if folder.contains('\\') { '\\' } else { '/' };
    format!("{}{separator}{name}", folder.trim_end_matches(separator))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::POWERSHELL;

    #[test]
    fn paths_of_windows_are_typed_as_the_shell_knows_them() {
        for (path, wsl, powershell) in [
            (r"C:\Users\me\a.txt", "/mnt/c/Users/me/a.txt", r"C:\Users\me\a.txt"),
            (r"D:\中文 資料\it's", r"'/mnt/d/中文 資料/it'\''s'", r"'D:\中文 資料\it''s'"),
            (r"C:\a $(rm)", "'/mnt/c/a $(rm)'", r"'C:\a $(rm)'"),
            (r"\\wsl.localhost\Ubuntu\home\me", "/home/me", r"\\wsl.localhost\Ubuntu\home\me"),
            (r"\\server\share\x", r"'\\server\share\x'", r"\\server\share\x"),
        ] {
            assert_eq!((typed(path, WSL, "").as_str(), typed(path, POWERSHELL, "").as_str()), (wsl, powershell));
        }
    }

    #[test]
    fn a_virtual_machine_has_drive_c_and_is_a_drive_itself() {
        let machine = Shell::machine("dev");
        for (path, typed_there) in [
            (r"C:\a b", "'/mnt/c/a b'"),
            (r"V:\home\dev\x", "/home/dev/x"),
            (r"v:\", "/"),
            (r"D:\x", r"'D:\x'"),
            (r"\\wsl$\Ubuntu\tmp", r"'\\wsl$\Ubuntu\tmp'"),
        ] {
            assert_eq!(typed(path, machine, "V:"), typed_there);
        }
        assert_eq!(super::pasted(r"V:\etc", machine, "V:").as_deref(), Some("/etc"));
        assert_eq!(super::pasted(r"V:\etc", machine, ""), None);
    }

    #[test]
    fn only_text_that_is_all_paths_is_changed() {
        let pasted = |text| pasted(text, WSL, "");
        assert_eq!(pasted("C:\\a\\b.txt\r\n").as_deref(), Some("/mnt/c/a/b.txt"));
        assert_eq!(pasted("c:/a/b").as_deref(), Some("/mnt/c/a/b"));
        assert_eq!(pasted("\"C:\\a b\\c\"\r\n\"C:\\d\"").as_deref(), Some("'/mnt/c/a b/c' /mnt/c/d"));
        assert_eq!(pasted(r"\\wsl$\Ubuntu\tmp").as_deref(), Some("/tmp"));
        for text in [
            "",
            "ls",
            "/home/me",
            "https://a.b/c",
            r"C:\no such folder is here",
            r"C:\a.c:12: error",
            "C:\\a\nls",
            r"copy C:\a",
            r"\\server\share\x",
        ] {
            assert_eq!(pasted(text), None, "{text}");
        }
        assert_eq!(super::pasted(r"C:\a", POWERSHELL, ""), None);
    }

    #[test]
    fn folders_go_up_to_the_outermost_one() {
        for (path, up) in [
            ("/home/me", "/home"),
            ("/home", "/"),
            ("/", "/"),
            (r"C:\a\b", r"C:\a"),
            (r"C:\a", r"C:\"),
            (r"C:\", r"C:\"),
        ] {
            assert_eq!(parent(path), up);
        }
        assert_eq!((join("/", "a"), join("/a", "b"), join(r"C:\", "a")), ("/a".into(), "/a/b".into(), r"C:\a".into()));
    }
}
