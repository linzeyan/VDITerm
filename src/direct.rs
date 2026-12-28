//! Linux programs without a Windows console in between.

use std::hash::{BuildHasher, RandomState};
use std::io::{self, ErrorKind, PipeReader, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::thread;

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::tty::{ChildEvent, PTY_CHILD_EVENT_TOKEN, PTY_READ_WRITE_TOKEN};
use polling::os::iocp::{CompletionPacket, PollerIocpExt};
use polling::{Event, Poller};
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject};

/// `src/relay.rs`, a Linux program. It is the first that goes in, and is gone from the disk when it runs.
const RELAY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/relay"));
const START: &str = include_str!("start.sh");

/// How long WSL gets to end by itself, in milliseconds.
const LONGEST_END: u32 = 5000;

pub struct Direct {
    child: Option<Child>,
    /// What the relay says last, before the exit code of the shell.
    end: String,
    code: Arc<OnceLock<u32>>,
    /// What the relay writes, until there is somebody to tell about it.
    from: Option<PipeReader>,
    output: Receiver<Vec<u8>>,
    /// Output that was longer than what was asked for.
    rest: Vec<u8>,
    input: Sender<Vec<u8>>,
    /// What vm.exe says about the machine. WSL says such things in the pane.
    pub notices: Option<ChildStderr>,
}

impl Direct {
    /// `linux` starts a program of Linux in the right folder, but does not say yet which one.
    pub fn new(mut linux: Command, apart: bool, size: WindowSize) -> io::Result<Self> {
        let (from, to) = io::pipe()?;
        let (rows, columns) = (size.num_lines.to_string(), size.num_cols.to_string());
        let end = format!("\x1b]{:016x};", RandomState::new().hash_one(0));
        linux.args(["bash", "-c", START, "bash", &RELAY.len().to_string(), &rows, &columns, &end[2..18]]);
        // Without this the errors of WSL are UTF-16.
        linux.env("WSL_UTF8", "1");
        linux.stdin(Stdio::piped()).stdout(to.try_clone()?).creation_flags(CREATE_NO_WINDOW);
        linux.stderr(if apart { Stdio::piped() } else { to.into() });
        let mut child = linux.spawn()?;
        let notices = child.stderr.take();
        let mut stdin = child.stdin.take().unwrap();
        let (input, frames) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            stdin.write_all(RELAY)?;
            frames.into_iter().try_for_each(|frame| stdin.write_all(&frame))
        });
        // Replaced by `register`.
        let (_, output) = mpsc::channel();
        let (code, from, rest) = (Arc::default(), Some(from), Vec::new());
        Ok(Self { child: Some(child), end, code, from, output, rest, input, notices })
    }

    pub fn register(&mut self, poller: &Arc<Poller>) {
        let Some(mut from) = self.from.take() else { return };
        let (poller, (sender, output)) = (poller.clone(), mpsc::sync_channel(1));
        self.output = output;
        let (end, code) = (self.end.clone(), self.code.clone());
        thread::spawn(move || {
            let tell = |token| poller.post(CompletionPacket::new(Event::readable(token)));
            let (mut buffer, mut last) = (vec![0; 64 * 1024], Vec::new());
            while let Ok(got @ 1..) = from.read(&mut buffer) {
                if sender.send(buffer[..got].to_vec()).is_ok() {
                    let _ = tell(PTY_READ_WRITE_TOKEN);
                }
                if let Some(ended) = exit_code(&mut last, &buffer[..got], &end) {
                    let _ = code.set(ended);
                    let _ = tell(PTY_CHILD_EVENT_TOKEN);
                }
            }
            let _ = tell(PTY_CHILD_EVENT_TOKEN);
        });
    }

    pub fn reregister(&self, poller: &Arc<Poller>, event: Event) -> io::Result<()> {
        if event.writable {
            poller.post(CompletionPacket::new(Event::writable(PTY_READ_WRITE_TOKEN)))?;
        }
        Ok(())
    }

    /// Whether it was the shell that ended, and not WSL.
    pub fn shell_ended(&self) -> bool {
        self.code.get().is_some()
    }

    /// The shell has ended. If the relay did not say so, WSL has too, or will in a moment.
    pub fn exited(&mut self) -> ChildEvent {
        let code = self.code.get().map(|&code| ExitStatus::from_raw(code));
        ChildEvent::Exited(code.or_else(|| self.child.as_mut()?.wait().ok()))
    }

    #[cfg(test)]
    pub fn handle(&self) -> std::os::windows::io::RawHandle {
        self.child.as_ref().unwrap().as_raw_handle()
    }

    pub fn resize(&self, size: WindowSize) {
        self.send(0, [size.num_lines, size.num_cols], &[]);
    }

    fn send(&self, length: u32, size: [u16; 2], text: &[u8]) {
        let [rows, columns] = size.map(u16::to_le_bytes);
        let _ = self.input.send([&length.to_le_bytes()[..], &rows, &columns, text].concat());
    }
}

impl Read for Direct {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.rest.is_empty() {
            self.rest = match self.output.try_recv() {
                Ok(output) => output,
                Err(TryRecvError::Empty) => return Err(ErrorKind::WouldBlock.into()),
                Err(TryRecvError::Disconnected) => return Ok(0),
            };
        }
        let got = self.rest.len().min(buf.len());
        buf[..got].copy_from_slice(&self.rest[..got]);
        self.rest.drain(..got);
        Ok(got)
    }
}

impl Write for Direct {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        if !text.is_empty() {
            self.send(text.len() as u32, [0, 0], text);
        }
        Ok(text.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Direct {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        thread::spawn(move || {
            unsafe { WaitForSingleObject(child.as_raw_handle(), LONGEST_END) };
            let _ = child.kill();
        });
    }
}

/// What the relay says the shell ended with. `last` keeps the end of the output before this.
fn exit_code(last: &mut Vec<u8>, output: &[u8], end: &str) -> Option<u32> {
    let length = end.len() + "255\x07".len();
    last.extend_from_slice(&output[output.len().saturating_sub(length)..]);
    last.drain(..last.len().saturating_sub(length));
    let code = last.strip_prefix(end.as_bytes())?.strip_suffix(b"\x07")?;
    str::from_utf8(code).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_is_seen_in_pieces_of_any_size() {
        let (end, output) = ("\x1b]0123456789abcdef;", "logout\r\n\x1b]0123456789abcdef;130\x07");
        for size in 1..=output.len() {
            let mut last = Vec::new();
            let codes: Vec<_> =
                output.as_bytes().chunks(size).filter_map(|piece| exit_code(&mut last, piece, end)).collect();
            assert_eq!(codes, [130], "{size}");
        }
        assert_eq!(exit_code(&mut Vec::new(), b"\x1b]fedcba9876543210;000\x07", end), None);
    }
}
