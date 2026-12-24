//! Linux programs without a Windows console in between.

use std::io::{self, ErrorKind, PipeReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::tty::{ChildEvent, PTY_CHILD_EVENT_TOKEN, PTY_READ_WRITE_TOKEN};
use polling::os::iocp::{CompletionPacket, PollerIocpExt};
use polling::{Event, Poller};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// `src/relay.rs`, a Linux program. It is the first that goes in, and is gone from the disk when it runs.
const RELAY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/relay"));
const START: &str = include_str!("start.sh");

pub struct Direct {
    child: Child,
    /// What the relay writes, until there is somebody to tell about it.
    from: Option<PipeReader>,
    output: Receiver<Vec<u8>>,
    /// Output that was longer than what was asked for.
    rest: Vec<u8>,
    input: Sender<Vec<u8>>,
}

impl Direct {
    /// `wsl` starts WSL in the right folder, but does not say yet what to run.
    pub fn new(mut wsl: Command, size: WindowSize) -> io::Result<Self> {
        let (from, to) = io::pipe()?;
        let (rows, columns) = (size.num_lines.to_string(), size.num_cols.to_string());
        wsl.args(["-e", "bash", "-c", START, "bash", &RELAY.len().to_string(), &rows, &columns]);
        // Without this its own errors are UTF-16.
        wsl.env("WSL_UTF8", "1");
        wsl.stdin(Stdio::piped()).stdout(to.try_clone()?).stderr(to).creation_flags(CREATE_NO_WINDOW);
        let mut child = wsl.spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        let (input, frames) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            stdin.write_all(RELAY)?;
            frames.into_iter().try_for_each(|frame| stdin.write_all(&frame))
        });
        // Replaced by `register`.
        let (_, output) = mpsc::channel();
        Ok(Self { child, from: Some(from), output, rest: Vec::new(), input })
    }

    pub fn register(&mut self, poller: &Arc<Poller>) {
        let Some(mut from) = self.from.take() else { return };
        let (poller, (sender, output)) = (poller.clone(), mpsc::sync_channel(1));
        self.output = output;
        thread::spawn(move || {
            let mut buffer = vec![0; 64 * 1024];
            while let Ok(got @ 1..) = from.read(&mut buffer) {
                if sender.send(buffer[..got].to_vec()).is_err() {
                    return;
                }
                let _ = poller.post(CompletionPacket::new(Event::readable(PTY_READ_WRITE_TOKEN)));
            }
            let _ = poller.post(CompletionPacket::new(Event::readable(PTY_CHILD_EVENT_TOKEN)));
        });
    }

    pub fn reregister(&self, poller: &Arc<Poller>, event: Event) -> io::Result<()> {
        if event.writable {
            poller.post(CompletionPacket::new(Event::writable(PTY_READ_WRITE_TOKEN)))?;
        }
        Ok(())
    }

    /// Its output has ended, so it has too, or will in a moment.
    pub fn exited(&mut self) -> ChildEvent {
        ChildEvent::Exited(self.child.wait().ok())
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
        // Also stops the thread that writes, if the program did not read what was typed.
        let _ = self.child.kill();
    }
}
