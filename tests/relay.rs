//! The program that runs in WSL, started as VDITerm.exe does, but without WSL.

#![cfg(target_os = "linux")]

use std::fs::Permissions;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

const RELAY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/relay"));

fn frame(length: usize, size: [u16; 2], text: &str) -> Vec<u8> {
    let [rows, columns] = size.map(u16::to_le_bytes);
    [&(length as u32).to_le_bytes()[..], &rows, &columns, text.as_bytes()].concat()
}

#[test]
fn a_shell_gets_a_terminal_of_the_right_size() {
    let mut child = Command::new("bash")
        .args(["-c", include_str!("../src/start.sh"), "bash", &RELAY.len().to_string(), "24", "80", "mark"])
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut input, mut output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let mut seen = String::new();
    let mut until = |text: &str| {
        while !seen.contains(text) {
            let mut buffer = [0; 1024];
            let got = output.read(&mut buffer).unwrap();
            assert_ne!(got, 0, "no {text} in {seen:?}");
            seen += &String::from_utf8_lossy(&buffer[..got]);
        }
    };
    let line = |text: &str| frame(text.len(), [0; 2], text);
    input.write_all(RELAY).unwrap();
    input.write_all(&line("stty size; yes | head -1; test -t 0 && exec 5</dev/tty && echo $0 $TERM\r")).unwrap();
    until("24 80");
    until("-sh xterm-256color");
    input.write_all(&[frame(0, [30, 132], ""), line("stty size; ls /proc/self/fd; exit 7\r")].concat()).unwrap();
    until("30 132");
    until("\x1b]mark;007\x07");
    assert_eq!(child.wait().unwrap().code(), Some(7));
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
