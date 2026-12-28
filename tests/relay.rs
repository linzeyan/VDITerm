//! The program that runs in WSL, started as VDITerm.exe does, but without WSL.

#![cfg(target_os = "linux")]

use std::io::{Read, Write};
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
