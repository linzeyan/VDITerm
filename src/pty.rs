use std::io::{self, ErrorKind, Read, Write};
use std::ops::Range;
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite};
use polling::{Event, PollMode, Poller};

#[cfg(windows)]
use crate::direct::Direct;
use crate::emoji;
use crate::history::History;
use crate::shell::{Report, Shell};
use crate::vms::Task;

/// How much output the terminal gets before the history takes rows from it. In so little the terminal does not need
/// more rows than it has, and uses those that are still in the processor's cache.
///
/// It has to be less than the 64 KiB after which the event loop stops by itself, or `Pty::parsing` would be wrong.
/// Only Windows can ask to be read again.
const PIECE: usize = if cfg!(windows) { 4 * 1024 } else { 64 * 1024 };

/// Where a shell runs.
pub enum Inner {
    Console(tty::Pty),
    #[cfg(windows)]
    Direct(Direct),
}

impl Inner {
    /// `task` is for a virtual machine that is not ready for a shell yet, and `mark` for the prompt.
    pub fn open(shell: Shell, folder: &str, task: Option<&Task>, size: WindowSize, mark: &str) -> io::Result<Self> {
        #[cfg(windows)]
        if shell.is_machine() {
            return Direct::new(crate::vms::shell(shell.name, folder, task), true, size).map(Self::Direct);
        }
        #[cfg(windows)]
        if shell == crate::shell::WSL {
            let start = shell.start(folder, mark);
            let mut wsl = std::process::Command::new(shell.program);
            wsl.args(start.args).arg("-e").envs(start.env);
            if let Some(folder) = start.folder {
                wsl.current_dir(folder);
            }
            return Direct::new(wsl, false, size).map(Self::Direct);
        }
        let _ = task;
        tty::new(&shell.options(folder, mark)?, size, 0).map(Self::Console)
    }

    /// For a pane whose shell cannot be started: a program that ends at once.
    pub fn stand_in(size: WindowSize) -> io::Result<Self> {
        let shell = tty::Shell::new("cmd.exe".into(), ["/d", "/c", "exit", "1"].map(String::from).into());
        tty::new(&tty::Options { shell: Some(shell), ..Default::default() }, size, 0).map(Self::Console)
    }

    /// What there is to read about a virtual machine, one notice on each line.
    pub fn notices(&mut self) -> Option<std::process::ChildStderr> {
        match self {
            Self::Console(_) => None,
            #[cfg(windows)]
            Self::Direct(pty) => pty.notices.take(),
        }
    }
}

impl Read for Inner {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Console(pty) => pty.reader().read(buf),
            #[cfg(windows)]
            Self::Direct(pty) => pty.read(buf),
        }
    }
}

impl Write for Inner {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        match self {
            Self::Console(pty) => pty.writer().write(text),
            #[cfg(windows)]
            Self::Direct(pty) => pty.write(text),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Asks to be read again after every read that returned something.
///
/// alacritty_terminal 0.26 stops after 64 KiB in one go. On Windows nothing wakes it for the rest,
/// so long output freezes until the next key press.
pub struct Pty<T> {
    inner: Inner,
    poller: Option<Arc<Poller>>,
    report: Arc<Mutex<Report>>,
    term: Arc<FairMutex<Term<T>>>,
    history: Arc<Mutex<History>>,
    /// Output that the terminal did not get yet.
    output: Vec<u8>,
    waiting: Range<usize>,
    /// Whether the event loop has the terminal. It keeps that until a read returns nothing.
    parsing: bool,
    /// The program has ended: the event loop reads what is left, all at once.
    ended: bool,
}

impl<T> Pty<T> {
    pub fn new(
        inner: Inner,
        report: Arc<Mutex<Report>>,
        term: Arc<FairMutex<Term<T>>>,
        history: Arc<Mutex<History>>,
    ) -> Self {
        Self {
            inner,
            poller: None,
            report,
            term,
            history,
            output: vec![0; 64 * 1024],
            waiting: 0..0,
            parsing: false,
            ended: false,
        }
    }

    fn read_again(&self) -> io::Result<()> {
        #[cfg(windows)]
        if let Some(poller) = &self.poller {
            use polling::os::iocp::{CompletionPacket, PollerIocpExt};
            poller.post(CompletionPacket::new(Event::readable(tty::PTY_READ_WRITE_TOKEN)))?;
        }
        Ok(())
    }
}

impl<T> Read for Pty<T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.parsing && !self.ended {
            self.parsing = false;
            return Err(ErrorKind::WouldBlock.into());
        }
        if !self.parsing {
            // Waits for the window. After this the event loop always gets the terminal, because it is next in line.
            let mut term = self.term.lock_unfair();
            self.history.lock().unwrap().take(&mut term);
        }
        if self.waiting.is_empty() {
            let got = self.inner.read(&mut self.output)?;
            let output = &mut self.output[..got];
            let reply = self.report.lock().unwrap().read(output);
            if !reply.is_empty() {
                // From here, because programs stop waiting when something else is answered first.
                self.inner.write_all(reply.as_bytes())?;
            }
            self.waiting = 0..emoji::join_output(output);
        }
        let piece = self.waiting.len().min(PIECE).min(buf.len());
        buf[..piece].copy_from_slice(&self.output[self.waiting.start..][..piece]);
        self.waiting.start += piece;
        self.parsing = piece > 0;
        if piece > 0 {
            self.read_again()?;
        }
        Ok(piece)
    }
}

impl<T> EventedReadWrite for Pty<T> {
    type Reader = Self;
    type Writer = Inner;

    unsafe fn register(&mut self, poller: &Arc<Poller>, event: Event, mode: PollMode) -> io::Result<()> {
        self.poller = Some(poller.clone());
        match &mut self.inner {
            Inner::Console(pty) => unsafe { pty.register(poller, event, mode) },
            #[cfg(windows)]
            Inner::Direct(pty) => {
                pty.register(poller);
                Ok(())
            }
        }
    }

    fn reregister(&mut self, poller: &Arc<Poller>, event: Event, mode: PollMode) -> io::Result<()> {
        match &mut self.inner {
            Inner::Console(pty) => pty.reregister(poller, event, mode),
            #[cfg(windows)]
            Inner::Direct(pty) => pty.reregister(poller, event),
        }
    }

    fn deregister(&mut self, poller: &Arc<Poller>) -> io::Result<()> {
        match &mut self.inner {
            Inner::Console(pty) => pty.deregister(poller),
            #[cfg(windows)]
            Inner::Direct(_) => Ok(()),
        }
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut Inner {
        &mut self.inner
    }
}

impl<T> EventedPty for Pty<T> {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        let event = match &mut self.inner {
            Inner::Console(pty) => pty.next_child_event(),
            #[cfg(windows)]
            Inner::Direct(pty) => {
                self.report.lock().unwrap().prompted &= pty.shell_ended();
                Some(pty.exited())
            }
        };
        self.ended |= matches!(event, Some(ChildEvent::Exited(_)));
        event
    }
}

impl<T> OnResize for Pty<T> {
    fn on_resize(&mut self, size: WindowSize) {
        match &mut self.inner {
            Inner::Console(pty) => pty.on_resize(size),
            #[cfg(windows)]
            Inner::Direct(pty) => pty.resize(size),
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use alacritty_terminal::event::{Event as Said, EventListener};
    use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;

    use crate::history::Rows;
    use crate::shell::{CMD, GIT_BASH, SHELLS};

    /// Sends the answers of the terminal back, as the window does.
    #[derive(Clone, Default)]
    struct Answers(Arc<std::sync::OnceLock<EventLoopSender>>, Arc<Mutex<Option<i32>>>);

    impl EventListener for Answers {
        fn send_event(&self, event: Said) {
            match event {
                Said::PtyWrite(text) => {
                    if let Some(pty) = self.0.get() {
                        let _ = pty.send(Msg::Input(text.into_bytes().into()));
                    }
                }
                Said::ChildExit(status) => *self.1.lock().unwrap() = status.code(),
                _ => {}
            }
        }
    }

    struct Rig {
        term: Arc<FairMutex<Term<Answers>>>,
        report: Arc<Mutex<Report>>,
        history: Arc<Mutex<History>>,
        pty: EventLoopSender,
        thread: std::thread::JoinHandle<()>,
        /// How the shell ended.
        code: Arc<Mutex<Option<i32>>>,
    }

    const SIZE: WindowSize = WindowSize { num_lines: 24, num_cols: 80, cell_width: 9, cell_height: 18 };

    impl Rig {
        fn new(pty: Inner) -> Self {
            let report = Arc::new(Mutex::new(Report::default()));
            let config = Config { scrolling_history: 100_000, ..Config::default() };
            let answers = Answers::default();
            let term = Arc::new(FairMutex::new(Term::new(config, &TermSize::new(80, 24), answers.clone())));
            let history = Arc::new(Mutex::new(History::new(80, 100_000)));
            let pty = Pty::new(pty, report.clone(), term.clone(), history.clone());
            let events = EventLoop::new(term.clone(), answers.clone(), pty, true, false).unwrap();
            let pty = events.channel();
            let _ = answers.0.set(pty.clone());
            let events = events.spawn();
            let thread = std::thread::spawn(move || drop(events.join()));
            Self { term, report, history, pty, thread, code: answers.1 }
        }

        fn text(&self) -> String {
            self.term.lock().renderable_content().display_iter.map(|cell| cell.c).collect()
        }

        fn wait(&self, what: &str, done: impl Fn(&Self) -> bool) {
            let start = Instant::now();
            while !done(self) {
                let report = self.report.lock().unwrap();
                assert!(start.elapsed() < Duration::from_secs(15), "no {what}: {report:?} {}", self.text());
                drop(report);
                std::thread::sleep(Duration::from_millis(16));
            }
        }

        fn wait_for(&self, folder: &str, busy: bool) {
            self.wait(&format!("{folder} {busy}"), |rig| {
                let report = rig.report.lock().unwrap();
                (report.folder.as_str(), report.busy) == (folder, busy)
            });
        }

        fn line(&self, text: &str) {
            let _ = self.pty.send(Msg::Input(format!("{text}\r").into_bytes().into()));
        }

        /// Until the next prompt.
        fn run(&self, text: &str) {
            self.report.lock().unwrap().prompt = false;
            self.line(text);
            self.wait(text, |rig| rig.report.lock().unwrap().prompt);
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = self.pty.send(Msg::Shutdown);
        }
    }

    #[test]
    fn powershell_tells_its_folder_and_when_it_is_busy() {
        let rig = Rig::new(Inner::open(SHELLS[1], "C:\\Windows", None, SIZE, "").unwrap());
        rig.wait_for("C:\\Windows", false);
        rig.line("cd C:\\Users; sleep 1");
        rig.wait_for("C:\\Windows", true);
        rig.wait_for("C:\\Users", false);
    }

    /// The folder is a share of this computer, for which it needs no other one.
    #[test]
    fn a_shell_on_a_network_share_tells_its_folder_and_a_shown_file_does_not() {
        let share = r"\\127.0.0.1\c$\Windows";
        if std::fs::read_dir(share).is_err() {
            return eprintln!("NOT TESTED: {share} needs the rights of an administrator");
        }
        for (shell, there) in [(SHELLS[1], share.to_string()), (GIT_BASH, share.replace('\\', "/"))] {
            if crate::programs::find(shell).is_none() {
                eprintln!("NOT TESTED: {} is not installed", shell.name);
                continue;
            }
            let rig = Rig::new(Inner::open(shell, "C:\\Windows", None, SIZE, "0123;").unwrap());
            rig.report.lock().unwrap().mark = "0123;".into();
            rig.wait("prompt", |rig| rig.report.lock().unwrap().prompted);
            rig.run(&format!("cd '{there}'"));
            assert_eq!(rig.report.lock().unwrap().folder, there);
            rig.run("cd C:/Users");
            let text = std::env::temp_dir().join(format!("vditerm-{}.txt", std::process::id()));
            std::fs::write(&text, format!("\x1b]9;9;{share}\x07{}", "line\n".repeat(20))).unwrap();
            rig.line(&format!("cat '{}'; sleep 2", text.display()));
            rig.wait("the file", |rig| rig.text().contains("line"));
            let folder = rig.report.lock().unwrap().folder.replace('/', "\\");
            assert_eq!(folder, r"C:\Users");
            let _ = std::fs::remove_file(text);
        }
    }

    /// What 「cd 到這裡」 types, read by the real shells. Each name has a command in it that makes a file.
    #[test]
    fn regression_fb20261231b_the_name_of_a_folder_is_not_a_command() {
        let top = std::env::temp_dir().join(format!("vditerm-names-{}", std::process::id()));
        let keys = "\u{7f}".repeat(100);
        for (shell, run) in [(SHELLS[1], "ni HIT"), (CMD, "copy nul HIT"), (GIT_BASH, "touch HIT")] {
            if crate::programs::find(shell).is_none() {
                eprintln!("NOT TESTED: {} is not installed", shell.name);
                continue;
            }
            let start = top.join(shell.program);
            let quotes = ['\'', '‘', '’', '‚', '‛'].map(|quote| (format!("x{quote};{run};{quote}"), true));
            let others = [
                ("it's 中文 a‘b’c‚d‛e".into(), true),
                (format!("x&{run}&rem x"), true),
                (format!("x$({run})`{run}`"), true),
                // Without them it is no folder that is there.
                (format!("x{keys}{run}&rem ;#x"), shell == GIT_BASH),
            ];
            std::fs::create_dir_all(&start).unwrap();
            let rig = Rig::new(Inner::open(shell, "C:\\Windows", None, SIZE, "").unwrap());
            rig.wait("prompt", |rig| rig.report.lock().unwrap().prompted);
            let to_drive = if shell.is_cmd() { "/d " } else { "" };
            let back = format!("cd {to_drive}\"{}\"", start.display());
            rig.run(&back);
            for (name, reached) in quotes.into_iter().chain(others) {
                let folder = start.join(&name);
                std::fs::create_dir(&folder).unwrap();
                rig.run(&format!("cd {to_drive}{}", crate::paths::typed(&folder.to_string_lossy(), shell, "")));
                rig.run(&run.replace("HIT", "HERE"));
                let made = start.join("HIT").exists() || folder.join("HIT").exists();
                let there = folder.join("HERE").exists();
                assert_eq!((made, there), (false, reached), "{name:?} in {}: {}", shell.name, rig.text());
                rig.run(&back);
            }
            rig.run("cd C:/");
        }
        let _ = std::fs::remove_dir_all(top);
    }

    #[test]
    fn regression_fb20261231d_only_a_shell_that_knows_pasted_text_keeps_that_on() {
        use alacritty_terminal::term::TermMode;
        let text = std::env::temp_dir().join(format!("vditerm-paste-{}.txt", std::process::id()));
        std::fs::write(&text, "\x1b[?2004hshown\r\n").unwrap();
        for (shell, show, knows) in [(SHELLS[1], "cat", false), (CMD, "type", false), (GIT_BASH, "cat", true)] {
            if crate::programs::find(shell).is_none() {
                eprintln!("NOT TESTED: {} is not installed", shell.name);
                continue;
            }
            let rig = Rig::new(Inner::open(shell, "C:\\Windows", None, SIZE, "").unwrap());
            rig.wait("prompt", |rig| rig.report.lock().unwrap().prompted);
            rig.run(&format!("{show} \"{}\"", text.display()));
            rig.wait("the file", |rig| rig.text().contains("shown "));
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(rig.term.lock().mode().contains(TermMode::BRACKETED_PASTE), knows, "{}", shell.name);
        }
        std::fs::remove_file(text).unwrap();
    }

    #[test]
    fn cmd_tells_its_folder_and_when_a_program_runs() {
        let rig = Rig::new(Inner::open(CMD, "C:\\Windows", None, SIZE, "").unwrap());
        rig.report.lock().unwrap().titles = true;
        rig.wait_for("C:\\Windows", false);
        rig.line("cd /d C:\\Users");
        rig.wait_for("C:\\Users", false);
        for times in [3, 2, 3] {
            rig.line(&format!("ping -n {times} 127.0.0.1"));
            rig.wait_for("C:\\Users", true);
            rig.wait_for("C:\\Users", false);
        }
    }

    #[test]
    fn a_pane_without_its_program_has_one_that_did_not_work() {
        let away = Shell::chosen("away", r"C:\no such folder\away.exe");
        assert!(Inner::open(away, "", None, SIZE, "").is_err());
        let rig = Rig::new(Inner::stand_in(SIZE).unwrap());
        rig.wait("end", |rig| rig.thread.is_finished());
        assert_eq!((*rig.code.lock().unwrap(), rig.report.lock().unwrap().prompted), (Some(1), false));
    }

    /// Where there is Linux.
    mod wsl {
        use super::*;

        fn direct(folder: &str) -> Rig {
            Rig::new(Inner::open(SHELLS[0], folder, None, SIZE, "").unwrap())
        }

        /// What a script prints in WSL, outside of the terminal.
        fn outside(script: &str) -> String {
            let out = crate::shell::in_wsl(script).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().into()
        }

        #[test]
        fn long_output_arrives_without_pressing_a_key() {
            let rig = direct("/tmp");
            rig.wait_for("/tmp", false);
            rig.line("clear; seq 200000; echo EN''D; cat");
            rig.wait("END", |rig| rig.text().contains("END"));
            let (mut term, mut history) = (rig.term.lock(), rig.history.lock().unwrap());
            history.take(&mut term);
            let rows = Rows { term: &term, history: &history };
            assert_eq!(rows.screen() - rows.first(), 100_000);
            let number =
                |row| rows.cells(row).iter().map(|cell| cell.c).collect::<String>().trim().parse().unwrap_or(0);
            let first: usize = number(rows.first());
            assert!((rows.first()..rows.screen()).all(|row| number(row) == first + row - rows.first()), "from {first}");
        }

        #[test]
        fn bash_tells_its_folder_and_when_it_is_busy() {
            let rig = direct("/usr/lib");
            rig.wait_for("/usr/lib", false);
            rig.line("cd /tmp; sleep 1");
            rig.wait_for("/usr/lib", true);
            rig.wait_for("/tmp", false);
            rig.line("env | rg -c '^(PS0|PROMPT_COMMAND)=' || echo NOT''HING");
            rig.wait("clean environment", |rig| rig.text().contains("NOTHING"));
        }

        #[test]
        fn a_program_that_asks_about_reports_gets_an_answer() {
            let rig = direct("/tmp");
            rig.wait_for("/tmp", false);
            rig.line(r"stty raw -echo; printf '\e]7501;?\a'; head -c 9 | od -An -c; stty sane");
            rig.wait("answer", |rig| rig.text().contains("033   ]   7   5   0   1   ;   ?  \\a"));
        }

        #[test]
        fn a_new_size_reaches_the_program() {
            let rig = direct("/tmp");
            rig.wait_for("/tmp", false);
            rig.line("trap 'stty size' WINCH; stty size");
            rig.wait("the first size", |rig| rig.text().contains("24 80"));
            rig.wait_for("/tmp", false);
            let _ = rig.pty.send(Msg::Resize(WindowSize { num_lines: 30, num_cols: 132, ..SIZE }));
            rig.wait("the new size", |rig| rig.text().contains("30 132"));
        }

        #[test]
        fn programs_get_the_usual_signals() {
            let rig = direct("/tmp");
            rig.wait_for("/tmp", false);
            rig.line("yes | head -1 >/dev/null; echo pipe ${PIPESTATUS[0]}");
            rig.wait("SIGPIPE", |rig| rig.text().contains("pipe 141"));
            rig.line("yes; echo stopped $?");
            rig.wait_for("/tmp", true);
            std::thread::sleep(Duration::from_millis(500));
            let _ = rig.pty.send(Msg::Input(b"\x03".as_slice().into()));
            rig.wait_for("/tmp", false);
        }

        #[test]
        fn a_long_paste_arrives_whole() {
            let rig = direct("/tmp");
            rig.wait_for("/tmp", false);
            rig.line("stty raw -echo; echo REA''DY; head -c 3000000 | md5sum; stty sane");
            rig.wait("READY", |rig| rig.text().contains("READY"));
            let text: Vec<u8> = (0..3_000_000u32).map(|i| b'a' + (i * i % 26) as u8).collect();
            std::fs::write(std::env::temp_dir().join("vditerm-paste"), &text).unwrap();
            let sum = outside("cat /mnt/c/Users/*/AppData/Local/Temp/vditerm-paste | md5sum");
            let _ = std::fs::remove_file(std::env::temp_dir().join("vditerm-paste"));
            assert_eq!(sum.len(), 35, "{sum}");
            let _ = rig.pty.send(Msg::Input(text.into()));
            rig.wait(&sum, |rig| rig.text().contains(&sum));
        }

        #[test]
        fn the_end_of_the_shell_ends_the_thread() {
            let rig = direct("/tmp");
            rig.wait_for("/tmp", false);
            rig.line("sleep 7654 & disown; exit 3");
            rig.wait("end", |rig| rig.thread.is_finished());
            outside("pkill -f 'sleep 765[4]'");
        }

        #[test]
        fn regression_fb20261228a_the_end_of_the_shell_does_not_wait_for_wsl() {
            #[link(name = "ntdll")]
            unsafe extern "system" {
                fn NtSuspendProcess(process: std::os::windows::io::RawHandle) -> i32;
                fn NtResumeProcess(process: std::os::windows::io::RawHandle) -> i32;
            }
            let Inner::Direct(pty) = Inner::open(SHELLS[0], "/tmp", None, SIZE, "").unwrap() else { unreachable!() };
            let wsl = pty.handle();
            let rig = Rig::new(Inner::Direct(pty));
            rig.wait_for("/tmp", false);
            assert_eq!(unsafe { NtSuspendProcess(wsl) }, 0);
            rig.line("exit 3");
            rig.wait("end", |rig| rig.thread.is_finished());
            assert_eq!(*rig.code.lock().unwrap(), Some(3));
            assert_eq!(unsafe { NtResumeProcess(wsl) }, 0);
        }

        #[test]
        fn wsl_that_stops_is_not_a_shell_that_ends() {
            for (last, usable) in [("exit 3", true), ("kill -9 $PPID", false)] {
                let rig = direct("/tmp");
                rig.wait_for("/tmp", false);
                rig.line(last);
                rig.wait("end", |rig| rig.thread.is_finished());
                assert_eq!(rig.report.lock().unwrap().prompted, usable, "{last}");
                assert_ne!(*rig.code.lock().unwrap(), Some(0), "{last}");
            }
        }

        #[test]
        fn closing_ends_the_programs() {
            let rig = direct("/tmp");
            rig.wait_for("/tmp", false);
            rig.line("sleep 6543");
            rig.wait_for("/tmp", true);
            // More than the program lets in.
            let _ = rig.pty.send(Msg::Input(vec![b'x'; 1_000_000].into()));
            std::thread::sleep(Duration::from_millis(300));
            assert_ne!(outside("pgrep -f 'sleep 654[3]'"), "");
            drop(rig);
            let start = Instant::now();
            while !outside("pgrep -f 'sleep 654[3]'").is_empty() {
                assert!(start.elapsed() < Duration::from_secs(5), "still there");
            }
        }

        #[test]
        fn regression_fb20261228b_closing_leaves_nothing_in_wsl() {
            let programs = ["", "sleep 5432", "cat", "yes"].repeat(4);
            let rigs: Vec<_> = programs.iter().map(|_| direct("/tmp")).collect();
            let inits = rigs.iter().zip(&programs).map(|(rig, program)| {
                rig.wait_for("/tmp", false);
                rig.line("clear; echo =$(ps -o ppid= -p $PPID)=");
                rig.wait("the program of WSL", |rig| rig.text().matches('=').count() == 2);
                let init = rig.text().split('=').nth(1).unwrap().trim().to_string();
                if !program.is_empty() {
                    rig.line(program);
                    rig.wait_for("/tmp", true);
                }
                init
            });
            let inits = inits.collect::<Vec<_>>().join(",");
            std::thread::sleep(Duration::from_millis(300));
            drop(rigs);
            let start = Instant::now();
            loop {
                let left = outside(&format!("ps -o pid=,stat=,args= -p {inits} --ppid {inits}"));
                if left.is_empty() {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(4), "of {inits} are left:\n{left}");
            }
        }

        #[test]
        fn windows_programs_run_from_the_shell() {
            let rig = direct("/mnt/c/Windows");
            rig.wait_for("/mnt/c/Windows", false);
            rig.line("System32/cmd.exe /c echo from win''dows");
            rig.wait("cmd", |rig| rig.text().contains("from windows"));
            rig.wait_for("/mnt/c/Windows", false);
            rig.line("System32/cmd.exe");
            rig.wait("prompt of cmd", |rig| rig.text().contains("C:\\Windows>"));
            rig.line("echo %OS%-inter^active");
            rig.wait("cmd that reads", |rig| rig.text().contains("Windows_NT-interactive"));
            rig.line("exit");
            rig.wait_for("/mnt/c/Windows", false);
        }

        #[test]
        fn what_claude_code_sends_arrives_as_it_is() {
            use alacritty_terminal::term::TermMode;
            let rig = direct("/tmp");
            rig.wait_for("/tmp", false);
            rig.line(r"printf '\e[?1003h\e[?1006h\e[2J\e[Hab\x0fcd'; sleep 1");
            rig.wait("the mouse", |rig| {
                let term = rig.term.lock();
                term.mode().contains(TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE)
                    && term.grid().cursor.point.column == 4
            });
            assert!(rig.text().starts_with("abcd "));
            rig.wait_for("/tmp", false);
            // What the window sends for the wheel.
            rig.line(r"stty raw -echo; echo REA''DY; head -c 11 | od -An -c; stty sane");
            rig.wait("READY", |rig| rig.text().contains("READY"));
            let _ = rig.pty.send(Msg::Input(b"\x1b[<64;10;5M".as_slice().into()));
            rig.wait("the wheel", |rig| rig.text().contains("[   <   6   4   ;   1   0   ;   5   M"));
        }
    }
}
