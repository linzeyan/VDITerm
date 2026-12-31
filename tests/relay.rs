//! The program that runs in WSL, started as VDITerm.exe does, but without WSL.

#![cfg(target_os = "linux")]

use std::fs::Permissions;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const RELAY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/relay"));

fn frame(length: usize, size: [u16; 2], text: &str) -> Vec<u8> {
    let [rows, columns] = size.map(u16::to_le_bytes);
    [&(length as u32).to_le_bytes()[..], &rows, &columns, text.as_bytes()].concat()
}

struct Pane {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    seen: String,
}

impl Pane {
    fn new(shell: &str, set: impl FnOnce(&mut Command)) -> Self {
        let mut command = Command::new("bash");
        command.args(["-c", include_str!("../src/start.sh"), "bash", &RELAY.len().to_string(), "24", "80", "mark"]);
        command.env("SHELL", shell).stdin(Stdio::piped()).stdout(Stdio::piped());
        set(&mut command);
        let mut child = command.spawn().unwrap();
        let (mut input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        input.write_all(RELAY).unwrap();
        Self { child, input, output, seen: String::new() }
    }

    fn line(&mut self, text: &str) {
        self.input.write_all(&frame(text.len() + 1, [0; 2], &format!("{text}\r"))).unwrap();
    }

    /// Read until this was said, and forget everything up to there.
    fn until(&mut self, text: &str) {
        while !self.seen.contains(text) {
            let mut buffer = [0; 1024];
            let got = self.output.read(&mut buffer).unwrap();
            assert_ne!(got, 0, "no {text:?} in {:?}", self.seen);
            self.seen += &String::from_utf8_lossy(&buffer[..got]);
        }
        self.seen = self.seen.split_once(text).unwrap().1.into();
    }
}

#[test]
fn a_shell_gets_a_terminal_of_the_right_size() {
    let mut pane = Pane::new("/bin/sh", |_| {});
    pane.line("stty size; yes | head -1; test -t 0 && exec 5</dev/tty && echo $0 $TERM");
    pane.until("24 80");
    pane.until("-sh xterm-256color");
    pane.input.write_all(&frame(0, [30, 132], "")).unwrap();
    pane.line("stty size; ls /proc/self/fd; exit 7");
    pane.until("30 132");
    pane.until("\x1b]mark;007\x07");
    assert_eq!(pane.child.wait().unwrap().code(), Some(7));
}

#[test]
fn zsh_tells_its_folder_and_when_it_is_busy() {
    let Some(zsh) = ["/bin/zsh", "/usr/bin/zsh"].into_iter().find(|zsh| Path::new(zsh).exists()) else {
        assert!(std::env::var_os("CI").is_none(), "zsh is not installed");
        return eprintln!("NOT TESTED: zsh is not installed");
    };
    let top = std::env::temp_dir().join(format!("vditerm zsh {}", std::process::id()));
    let [home, other, temp] = ["home", "other", "temp"].map(|name| top.join(name));
    for (folder, name) in [(&home, "home"), (&other, "other")] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(".zshenv"), format!("env_from={name} skip_global_compinit=1\n")).unwrap();
        std::fs::write(folder.join(".zshrc"), format!("rc_from={name}; PS1='$ '\n")).unwrap();
    }
    std::fs::create_dir(&temp).unwrap();
    for theirs in [None, Some(&other)] {
        let mut pane = Pane::new(zsh, |command| {
            command.env("HOME", &home).env("TMPDIR", &temp).env("PROMPT_COMMAND", "echo").current_dir("/usr");
            match theirs {
                Some(folder) => command.env("ZDOTDIR", folder),
                None => command.env_remove("ZDOTDIR"),
            };
        });
        pane.until("\x1b]133;D;0\x07\x1b]9;9;/usr\x07\x1b[?2004l");
        pane.until("\x1b[?2004h");
        pane.line("cd '/usr/bin'; (exit 3)");
        pane.until("\x1b]133;C\x07");
        pane.until("\x1b]133;D;3\x07\x1b]9;9;/usr/bin\x07");
        pane.line("echo $env_from $rc_from ${ZDOTDIR-none} ${VDITERM_ZDOTDIR-none} ${PROMPT_COMMAND-none}.");
        pane.until(&match theirs {
            Some(folder) => format!("\x07other other {} none none.", folder.display()),
            None => "\x07home home none none none.".into(),
        });
        pane.line("exit 7");
        pane.until("\x1b]mark;007\x07");
        assert_eq!(pane.child.wait().unwrap().code(), Some(7));
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "it leaves nothing behind");
    }
    std::fs::remove_dir_all(top).unwrap();
}

#[test]
fn what_is_typed_before_the_relay_is_there_is_kept() {
    // As in Alpine, where head reads on after what it was asked for.
    let folder = std::env::temp_dir().join("a-head-that-reads-on");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("head"), "#!/bin/sh\ncat | /usr/bin/head \"$@\"\n").unwrap();
    std::fs::set_permissions(folder.join("head"), Permissions::from_mode(0o755)).unwrap();
    let relay = "#!/bin/sh\nrm \"$0\"; exec cat\n";
    let mut child = Command::new("bash")
        .args(["-c", include_str!("../src/start.sh"), "bash", &relay.len().to_string(), "24", "80", "mark"])
        .env("PATH", format!("{}:{}", folder.display(), std::env::var("PATH").unwrap()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(format!("{relay}typed").as_bytes()).unwrap();
    assert_eq!(String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap(), "typed");
}
