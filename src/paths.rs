//! Paths of files, as text to type into a shell.

use std::path::Path;

use crate::shell::{Shell, WSL, is_near, is_wsl};

/// What to type for a file that Windows knows by this path. `drive` is the one of the virtual machine.
pub fn typed(path: &str, shell: Shell, drive: &str) -> String {
    let linux = if shell.is_unix() { linux(path, shell, drive) } else { None };
    let path = linux.as_deref().unwrap_or(path);
    if !path.contains(char::is_control) {
        return quoted(path, shell);
    } else if !shell.quotes_as_unix() {
        return quoted(&path.replace(char::is_control, ""), shell);
    }
    let octal = |c: char| c.to_string().bytes().map(|byte| format!("\\{byte:03o}")).collect();
    let inside = path.chars().map(|c| if c.is_control() || "'\\".contains(c) { octal(c) } else { c.to_string() });
    format!("$'{}'", inside.collect::<String>())
}

/// Pasted text for a shell that writes paths as Linux does, if it is nothing but paths of Windows, one on each line.
pub fn pasted(text: &str, shell: Shell, drive: &str) -> Option<String> {
    if !shell.is_unix() || text.trim().is_empty() {
        return None;
    }
    let paths = text.trim().lines().map(|line| {
        let line = line.trim();
        let inside = line.strip_prefix('"').and_then(|line| line.strip_suffix('"'));
        let path = inside.unwrap_or(line);
        let linux = linux(path, shell, drive)?;
        // A sentence can start with a path.
        let exists = || is_near(path, false) && Path::new(path).exists();
        (inside.is_some() || !path.contains(' ') || exists()).then(|| quoted(&linux, shell))
    });
    Some(paths.collect::<Option<Vec<_>>>()?.join(" "))
}

/// Where Linux finds a file of Windows, with the default place for the drives. A virtual machine has only C:. Git Bash
/// has all of Windows.
fn linux(path: &str, shell: Shell, own: &str) -> Option<String> {
    let (start, rest) = if let Some((drive, rest)) = path.split_once(':') {
        let [letter @ (b'a'..=b'z' | b'A'..=b'Z')] = drive.as_bytes() else { return None };
        match letter.to_ascii_lowercase() as char {
            _ if own.trim_end_matches(':').eq_ignore_ascii_case(drive) => (String::new(), rest),
            letter if shell.is_git_bash() => (format!("/{letter}"), rest),
            letter if letter == 'c' || shell == WSL => (format!("/mnt/{letter}"), rest),
            _ => return None,
        }
    } else if shell.is_git_bash() && path.starts_with(r"\\") {
        ("/".into(), &path[1..])
    } else {
        let (server, rest) = path.strip_prefix(r"\\")?.split_once('\\')?;
        (String::new(), rest.find('\\').filter(|_| shell == WSL && is_wsl(server)).map(|end| &rest[end..])?)
    };
    let valid = rest.starts_with(['\\', '/']) && !rest.contains(|c: char| r#"<>:"|?*"#.contains(c) || c.is_control());
    valid.then(|| start + &rest.replace('\\', "/"))
}

pub fn quoted(path: &str, shell: Shell) -> String {
    let others = if shell.quotes_as_unix() { "/._-+,:@%=" } else { r"\/._-+:" };
    if path.chars().all(|c| c.is_alphanumeric() || others.contains(c)) {
        return path.into();
    }
    let inside: String = if shell.quotes_as_unix() {
        let ends = |c| c == '\'' || c == '\\' && shell.may_be_fish();
        path.chars().map(|c| if ends(c) { format!(r"'\{c}'") } else { c.into() }).collect()
    } else if shell.is_powershell() {
        path.chars().map(|c| String::from(c).repeat(if "'‘’‚‛".contains(c) { 2 } else { 1 })).collect()
    } else {
        return format!("\"{path}\"");
    };
    format!("'{inside}'")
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
    use crate::shell::{CMD, GIT_BASH, POWERSHELL, POWERSHELL_7};

    #[test]
    fn paths_of_windows_are_typed_as_the_shell_knows_them() {
        for (path, wsl, powershell) in [
            (r"C:\Users\me\a.txt", "/mnt/c/Users/me/a.txt", r"C:\Users\me\a.txt"),
            (r"D:\中文 資料\it's", r"'/mnt/d/中文 資料/it'\''s'", r"'D:\中文 資料\it''s'"),
            (r"C:\a $(rm)", "'/mnt/c/a $(rm)'", r"'C:\a $(rm)'"),
            (r"\\wsl.localhost\Ubuntu\home\me", "/home/me", r"\\wsl.localhost\Ubuntu\home\me"),
            (r"\\server\share\x", r"''\\''\\'server'\\'share'\\'x'", r"\\server\share\x"),
        ] {
            assert_eq!((typed(path, WSL, "").as_str(), typed(path, POWERSHELL, "").as_str()), (wsl, powershell));
            assert_eq!(typed(path, POWERSHELL_7, ""), powershell);
        }
    }

    #[test]
    fn the_other_shells_of_windows_have_paths_and_quotes_of_their_own() {
        let nu = Shell::chosen("nu", r"D:\nu.exe");
        for (path, git_bash, others) in [
            (r"C:\Users\me\a.txt", "/c/Users/me/a.txt", r"C:\Users\me\a.txt"),
            (r"D:\中文 資料\it's", r"'/d/中文 資料/it'\''s'", r#""D:\中文 資料\it's""#),
            (r"C:\a&b", "'/c/a&b'", r#""C:\a&b""#),
            (r"\\server\share\x", "//server/share/x", r"\\server\share\x"),
        ] {
            assert_eq!(typed(path, GIT_BASH, ""), git_bash);
            assert_eq!((typed(path, CMD, "").as_str(), typed(path, nu, "").as_str()), (others, others));
        }
        assert_eq!(super::pasted("\"C:\\a b\"", GIT_BASH, "").as_deref(), Some("'/c/a b'"));
        assert_eq!(super::pasted(r"C:\a", CMD, ""), None);
    }

    /// A folder of a repository can have a command in its name. 「cd 到這裡」 must not run it.
    #[test]
    fn regression_fb20261231b_powershell_takes_five_characters_for_a_quote() {
        for shell in [POWERSHELL, POWERSHELL_7, Shell::chosen("pwsh", r"D:\pwsh.exe")] {
            assert_eq!(typed("C:\\x’;calc;‘", shell, ""), "'C:\\x’’;calc;‘‘'");
            assert_eq!(typed("C:\\a‘b’c‚d‛e'f’‘'g", shell, ""), "'C:\\a‘‘b’’c‚‚d‛‛e''f’’‘‘''g'");
        }
        assert_eq!(typed("/x’;calc;‘", WSL, ""), "'/x’;calc;‘'", "for the others it is a letter");
        assert_eq!(typed("C:\\x’;calc;‘", CMD, ""), "\"C:\\x’;calc;‘\"");
    }

    #[test]
    fn regression_fb20261231b_a_chosen_bash_runs_nothing_that_is_in_a_name() {
        for program in ["bash.exe", "ZSH.EXE", "sh.exe"] {
            let shell = Shell::chosen("own", &format!(r"D:\msys64\usr\bin\{program}"));
            assert_eq!(typed(r"C:\a$(calc)`calc`", shell, ""), r"'C:\a$(calc)`calc`'", "{program}");
            assert_eq!(typed(r"C:\it's", shell, ""), r"'C:\it'\''s'");
            assert_eq!(typed(r"C:\Users\me", shell, ""), r"'C:\Users\me'", "a backslash outside of quotes is lost");
        }
    }

    /// Of Linux it is not known which shell it is. In fish `\'` does not end a quote.
    #[test]
    fn regression_fb20261231b_a_backslash_is_outside_of_quotes_where_fish_can_be() {
        for shell in [WSL, Shell::machine("dev"), Shell::chosen("fish", r"D:\msys64\usr\bin\fish.exe")] {
            assert_eq!(typed(r"/x\';touch y;#", shell, ""), r"'/x'\\''\'';touch y;#'");
            assert_eq!(typed(r"/a\b\", shell, ""), r"'/a'\\'b'\\''");
        }
        assert_eq!(typed(r"D:\x", Shell::chosen("fish", r"D:\fish.exe"), ""), r"'D:'\\'x'");
    }

    /// A terminal takes them for keys: Ctrl+U or Backspace remove the quote that was typed before, and the rest of the
    /// name is a command. Windows allows U+007F in names, Linux all of them.
    #[test]
    fn regression_fb20261231c_no_control_character_of_a_name_is_typed() {
        let git = Shell::chosen("bash", r"D:\msys64\usr\bin\bash.exe");
        for (path, unix, others) in [
            ("/docs\x15touch x\n", r"$'/docs\025touch x\012'", None),
            ("/d'o\\c 中\x03", r"$'/d\047o\134c 中\003'", None),
            ("/a\u{85}b", r"$'/a\302\205b'", None),
            ("C:\\x\x7f\x7fni y;#", r"$'C:\134x\177\177ni y;#'", Some("C:\\xni y;#")),
            ("C:\\a\u{9b}’\x7f", r"$'C:\134a\302\233’\177'", Some("C:\\a’")),
        ] {
            for shell in [WSL, Shell::machine("dev"), GIT_BASH, git] {
                assert_eq!(typed(path, shell, ""), unix, "{}", shell.name);
            }
            for shell in [POWERSHELL, CMD, Shell::chosen("nu", r"D:\nu.exe")] {
                assert!(!typed(path, shell, "").contains(char::is_control), "{path:?} in {}", shell.name);
                assert!(others.is_none_or(|plain| typed(path, shell, "") == quoted(plain, shell)), "{path:?}");
            }
        }
    }

    #[test]
    fn a_virtual_machine_has_drive_c_and_is_a_drive_itself() {
        let machine = Shell::machine("dev");
        for (path, typed_there) in [
            (r"C:\a b", "'/mnt/c/a b'"),
            (r"V:\home\dev\x", "/home/dev/x"),
            (r"v:\", "/"),
            (r"D:\x", r"'D:'\\'x'"),
            (r"\\wsl$\Ubuntu\tmp", r"''\\''\\'wsl$'\\'Ubuntu'\\'tmp'"),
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

    /// The answer of another computer would change what is pasted, and Windows signs in to it to ask.
    #[cfg(target_os = "linux")]
    #[test]
    fn regression_fb20261231a_a_paste_asks_no_other_computer() {
        let file = format!(r"\\vditerm-{}\s\a b", std::process::id());
        std::fs::write(&file, "").unwrap();
        let pasted = pasted(&file, GIT_BASH, "");
        std::fs::remove_file(&file).unwrap();
        assert_eq!(pasted, None);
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
