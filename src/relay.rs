//! Runs in WSL: gives the shell a terminal, and passes on what goes in and out. `build.rs` compiles it.

use std::collections::VecDeque;
use std::fs::{self, DirBuilder, File};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, exit};
use std::{env, ptr};

const MOST: usize = 64 * 1024;

/// What zsh reads first. It makes zsh say the same as bash does with `PROMPT_COMMAND` and `PS0`, which zsh does not know.
const ZSHENV: &str = r#"
if (( $+VDITERM_ZDOTDIR )); then
    export ZDOTDIR=$VDITERM_ZDOTDIR
    unset VDITERM_ZDOTDIR
else
    unset ZDOTDIR
fi
unset PROMPT_COMMAND PS0
_vditerm_prompt() { printf '\e]133;D;%s\a\e]9;9;%s\a\e[?2004l' $? "$PWD" >$TTY }
_vditerm_start() { printf '\e]133;C\a' >$TTY }
precmd_functions+=(_vditerm_prompt)
preexec_functions+=(_vditerm_start)
[[ ! -r ${ZDOTDIR-$HOME}/.zshenv ]] || source "${ZDOTDIR-$HOME}/.zshenv"
"#;

const TIOCSCTTY: i32 = 0x540e;
const TIOCSWINSZ: i32 = 0x5414;
const FIONBIO: i32 = 0x5421;
const FIOCLEX: i32 = 0x5451;
const IUTF8: u32 = 0o40000;
const PIDFD_OPEN: isize = 434;
const POLLIN: i16 = 1;
const POLLOUT: i16 = 4;

#[repr(C)]
struct Size {
    rows: u16,
    columns: u16,
    pixels: [u16; 2],
}

#[repr(C)]
struct Watched {
    fd: i32,
    wanted: i16,
    happened: i16,
}

/// More than there is on any system. The first are those for input.
type Modes = [u32; 32];

unsafe extern "C" {
    fn openpty(ours: *mut i32, shells: *mut i32, name: *mut u8, modes: *const Modes, size: *const Size) -> i32;
    fn ioctl(fd: i32, request: i32, ...) -> i32;
    fn tcgetattr(fd: i32, modes: *mut Modes) -> i32;
    fn tcsetattr(fd: i32, when: i32, modes: *const Modes) -> i32;
    fn setsid() -> i32;
    fn poll(list: *mut Watched, count: usize, timeout: i32) -> i32;
    fn syscall(number: isize, ...) -> isize;
}

fn works(result: i32) -> io::Result<()> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Our end of a new terminal, and the end of the shell.
fn terminal(size: &Size) -> io::Result<(File, File)> {
    let (mut ours, mut shells, mut modes) = (0, 0, [0; 32]);
    unsafe {
        works(openpty(&mut ours, &mut shells, ptr::null_mut(), ptr::null(), size))?;
        works(ioctl(ours, FIOCLEX))?;
        works(ioctl(shells, FIOCLEX))?;
        works(ioctl(ours, FIONBIO, &1))?;
        works(tcgetattr(shells, &mut modes))?;
        modes[0] |= IUTF8;
        works(tcsetattr(shells, 0, &modes))?;
        Ok((File::from_raw_fd(ours), File::from_raw_fd(shells)))
    }
}

/// Everything that is there now, up to MOST.
fn output<'a>(mut terminal: &File, buffer: &'a mut [u8]) -> &'a [u8] {
    let mut size = 0;
    while size < buffer.len() {
        match terminal.read(&mut buffer[size..]) {
            Ok(got @ 1..) => size += got,
            _ => break,
        }
    }
    &buffer[..size]
}

/// Let zsh look for its files in `folder`, a new one with only ours.
fn prepare_zsh(zsh: &mut Command, folder: &str) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(folder)?;
    fs::write(format!("{folder}/.zshenv"), ZSHENV)?;
    if let Some(theirs) = env::var_os("ZDOTDIR") {
        zsh.env("VDITERM_ZDOTDIR", theirs);
    }
    zsh.env("ZDOTDIR", folder);
    Ok(())
}

/// `folder` is a path that is free.
fn serve(size: Size, end: &str, folder: &str) -> io::Result<i32> {
    let (mut terminal, shells) = terminal(&size)?;
    let program = env::var("SHELL").unwrap_or("/bin/sh".into());
    let mut command = Command::new(&program);
    command.arg0(format!("-{}", program.rsplit('/').next().unwrap_or_default()));
    command.env("TERM", "xterm-256color");
    if program.ends_with("/zsh") {
        // Without this it works, but does not say anything.
        let _ = prepare_zsh(&mut command, folder);
    }
    command.stdin(shells.try_clone()?).stdout(shells.try_clone()?).stderr(shells);
    unsafe { command.pre_exec(|| works(setsid()).and_then(|()| works(ioctl(0, TIOCSCTTY, 0)))) };
    let mut shell = command.spawn().map_err(|e| io::Error::other(format!("{program}: {e}")))?;
    drop(command);
    let ended = unsafe { syscall(PIDFD_OPEN, shell.id(), 0) } as i32;
    works(ended)?;

    let (mut stdin, mut stdout) = (unsafe { File::from_raw_fd(0) }, unsafe { File::from_raw_fd(1) });
    let (mut buffer, mut frames, mut typed) = (vec![0; MOST], Vec::new(), VecDeque::new());
    loop {
        let room = if typed.is_empty() { 0 } else { POLLOUT };
        let mut list = [(ended, POLLIN), (0, POLLIN), (terminal.as_raw_fd(), POLLIN | room)]
            .map(|(fd, wanted)| Watched { fd, wanted, happened: 0 });
        if let Err(e) = works(unsafe { poll(list.as_mut_ptr(), list.len(), -1) }) {
            if e.kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        let [ended, input, screen] = list.map(|watched| watched.happened);
        if screen & POLLOUT != 0 {
            match terminal.write(typed.as_slices().0) {
                Ok(written) => drop(typed.drain(..written)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
        if screen & POLLIN != 0 {
            stdout.write_all(output(&terminal, &mut buffer))?;
        }
        if ended != 0 {
            while let rest @ [_, ..] = output(&terminal, &mut buffer) {
                stdout.write_all(rest)?;
            }
            let status = shell.wait()?;
            let code = status.code().or(status.signal().map(|signal| 128 + signal)).unwrap_or(1);
            write!(stdout, "\x1b]{end};{code:03}\x07")?;
            return Ok(code);
        }
        if input != 0 {
            let got = stdin.read(&mut buffer)?;
            if got == 0 {
                return Ok(0);
            }
            frames.extend_from_slice(&buffer[..got]);
            let mut used = 0;
            // A length and that much text, or 0 and a new size.
            while let Some((&[a, b, c, d, rows, rows2, columns, columns2], rest)) = frames[used..].split_first_chunk() {
                let length = u32::from_le_bytes([a, b, c, d]) as usize;
                let Some(text) = rest.get(..length) else { break };
                if length == 0 {
                    let [rows, columns] = [[rows, rows2], [columns, columns2]].map(u16::from_le_bytes);
                    let size = Size { rows, columns, pixels: [0; 2] };
                    works(unsafe { ioctl(terminal.as_raw_fd(), TIOCSWINSZ, &size) })?;
                }
                typed.extend(text);
                used += 8 + length;
            }
            frames.drain(..used);
        }
    }
}

fn main() {
    let mut args = env::args();
    let own = args.next().unwrap_or_default();
    let _ = fs::remove_file(&own);
    let mut number = || args.next().and_then(|number| number.parse().ok()).unwrap_or(24);
    let size = Size { rows: number(), columns: number(), pixels: [0; 2] };
    let code = serve(size, &args.next().unwrap_or_default(), &own).unwrap_or_else(|e| {
        eprintln!("VDITerm: {e}");
        1
    });
    let _ = fs::remove_dir_all(own);
    exit(code)
}
