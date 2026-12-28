//! The shells, and what they and the programs in them say about themselves.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use alacritty_terminal::tty::{self, Options};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shell {
    pub name: &'static str,
    pub program: &'static str,
}

pub const WSL: Shell = Shell { name: "WSL", program: "wsl.exe" };
pub const POWERSHELL: Shell = Shell { name: "PowerShell", program: "powershell.exe" };

/// Those that are always there. The others are virtual machines.
pub const SHELLS: [Shell; 2] = [WSL, POWERSHELL];

const MACHINE: &str = "vm.exe";
/// Before the name of a machine in the settings.
const MARK: &str = "VM ";

/// To start in a folder, or in the home folder if there is none.
const IN_FOLDER: &str = r#"cd -- "$0" 2>/dev/null; exec "$@""#;

/// These make a shell send how the last command ended and its folder with every prompt, and a mark when it starts a
/// command.
const PROMPT_COMMAND: &str = r#"printf '\e]133;D;%s\a\e]9;9;%s\a' "$?" "$PWD"; export -n PROMPT_COMMAND PS0"#;
const PS0: &str = r"\e]133;C\a";
const PROFILE: &str = r#"
$global:VDITermPrompt = $function:prompt
function prompt {
    $failed = [int]!$?
    "$([char]27)]133;D;$failed$([char]7)$([char]27)]9;9;$($executionContext.SessionState.Path.CurrentLocation.ProviderPath)$([char]7)$(& $VDITermPrompt)"
}
$global:VDITermReadLine = $function:PSConsoleHostReadLine
if ($VDITermReadLine) {
    function PSConsoleHostReadLine { $line = & $VDITermReadLine; [Console]::Write("$([char]27)]133;C$([char]7) `b"); $line }
}
"#;

/// What a shell is started with.
pub struct Start {
    pub args: Vec<String>,
    pub folder: Option<PathBuf>,
    pub env: HashMap<String, String>,
}

impl Shell {
    /// The virtual machine with this name.
    pub fn machine(name: &str) -> Self {
        static NAMES: Mutex<Vec<&str>> = Mutex::new(Vec::new());
        let mut names = NAMES.lock().unwrap();
        let known = names.iter().find(|known| **known == name).copied();
        let name = known.unwrap_or_else(|| {
            let name = String::from(name).leak();
            names.push(name);
            name
        });
        Self { name, program: MACHINE }
    }

    pub fn is_machine(&self) -> bool {
        self.program == MACHINE
    }

    pub fn is_linux(&self) -> bool {
        *self != POWERSHELL
    }

    /// What the settings call it.
    pub fn saved(&self) -> String {
        format!("{}{}", if self.is_machine() { MARK } else { "" }, self.name)
    }

    pub fn from_saved(text: &str) -> Option<Self> {
        let machine = text.strip_prefix(MARK).filter(|name| is_name(name)).map(Self::machine);
        machine.or_else(|| SHELLS.into_iter().find(|shell| shell.name == text))
    }

    /// How to start it in `folder`, or in the home folder if that is empty.
    pub fn start(&self, folder: &str) -> Start {
        let home = std::env::home_dir();
        let mut env = HashMap::from([("COLORTERM".into(), "truecolor".into())]);
        let (args, folder) = if *self == WSL {
            // WSLENV names the variables Windows hands over to Linux programs.
            let shared = std::env::var("WSLENV").map_or(String::new(), |names| names + ":");
            env.insert("WSLENV".into(), shared + "COLORTERM:PROMPT_COMMAND:PS0");
            env.insert("PROMPT_COMMAND".into(), PROMPT_COMMAND.into());
            env.insert("PS0".into(), PS0.into());
            (vec!["--cd", if folder.is_empty() { "~" } else { folder }], home)
        } else {
            let folder = Some(PathBuf::from(folder)).filter(|folder| folder.is_dir());
            (vec!["-NoLogo", "-NoExit", "-Command", PROFILE], folder.or(home))
        };
        Start { args: args.into_iter().map(String::from).collect(), folder, env }
    }

    /// How to start it in a Windows console.
    pub fn options(&self, folder: &str) -> Options {
        let Start { args, folder, env } = self.start(folder);
        Options {
            shell: Some(tty::Shell::new(self.program.into(), args)),
            working_directory: folder,
            env,
            #[cfg(windows)]
            escape_args: true,
            ..Default::default()
        }
    }
}

/// What to run in a virtual machine, before the program that is a shell for us.
pub fn in_machine(folder: &str) -> Vec<String> {
    let folder = if folder.is_empty() { "." } else { folder };
    let env = [format!("PROMPT_COMMAND={PROMPT_COMMAND}"), format!("PS0={PS0}"), "COLORTERM=truecolor".into()];
    ["sh", "-c", IN_FOLDER, folder, "env"].map(String::from).into_iter().chain(env).collect()
}

/// Whether a virtual machine can have this name.
pub fn is_name(name: &str) -> bool {
    let inside = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    (1..=32).contains(&name.len()) && name.chars().all(inside) && !name.starts_with('-') && !name.ends_with('-')
}

/// To run a script of Linux in the home folder, without a window.
pub fn in_wsl(script: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let mut command = Command::new(WSL.program);
        command.args(["--cd", "~", "-e", "sh", "-c", script]).creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("sh");
        command.args(["-c", script]).current_dir(std::env::home_dir().unwrap_or_default());
        command
    }
}

/// What a program says it is doing. The later ones matter more to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Idle,
    Working,
    Done,
    Failed,
    /// It needs the user.
    Blocked,
}

/// Longer reports than this are not valid.
const LONGEST: usize = 4096;
const MOST: usize = 64;

/// What the output of a shell says besides its text.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// The one the shell was started in, until it shows a prompt. Empty for the home folder.
    pub folder: String,
    /// Whether the shell has shown a prompt. For the window to take.
    pub prompt: bool,
    /// Whether it has ever shown one. Not when WSL has stopped, because the user did not end the shell.
    pub prompted: bool,
    /// Whether the shell is running a command.
    pub busy: bool,
    /// Whether a program asked to tell keys such as Ctrl+Enter from Enter (the keyboard protocol of kitty).
    pub keys: bool,
    /// A command that has ended, and whether it did what it should. For the window to take.
    pub ended: Option<bool>,
    /// What programs say they are doing (OSC 7501), by the names they give to their parts.
    states: Vec<(String, State)>,
    /// The start of a report that is not complete yet.
    rest: Vec<u8>,
}

impl Report {
    pub fn new(folder: &str) -> Self {
        Self { folder: folder.into(), ..Self::default() }
    }

    pub fn state(&self) -> Option<State> {
        self.states.iter().map(|(_, state)| *state).max()
    }

    /// Returns what to send back to the program.
    pub fn read(&mut self, bytes: &[u8]) -> String {
        let mut reply = String::new();
        let joined;
        let bytes = if self.rest.is_empty() {
            bytes
        } else {
            joined = [&std::mem::take(&mut self.rest), bytes].concat();
            &joined
        };
        let mut from = 0;
        while let Some(start) = bytes[from..].iter().position(|&b| b == 0x1b).map(|at| from + at) {
            let text = &bytes[start + 1..];
            from = start + 1;
            if let [b'[', rest @ ..] = text {
                match rest.iter().position(|b| !(b' '..=b'?').contains(b)) {
                    Some(end) if rest[end] == b'u' => reply += &self.keyboard(&rest[..end]),
                    None if rest.len() < LONGEST => {
                        self.rest = bytes[start..].to_vec();
                        return reply;
                    }
                    _ => {}
                }
                continue;
            }
            if text.first().is_some_and(|&b| b != b']') {
                continue;
            }
            let end = text.iter().position(|&b| b == 7 || b == 0x1b);
            match end.map(|end| (end, &text[end..])) {
                Some((end, [7, ..])) => reply += &self.report(&text[1..end], "\x07"),
                Some((end, [_, b'\\', ..])) => reply += &self.report(&text[1..end], "\x1b\\"),
                Some((_, [_, _, ..])) => {}
                _ if text.len() < LONGEST => {
                    self.rest = bytes[start..].to_vec();
                    return reply;
                }
                _ => {}
            }
        }
        reply
    }

    /// Only the first flag of the protocol matters here.
    fn keyboard(&mut self, text: &[u8]) -> String {
        match text {
            b"?" => return format!("\x1b[?{}u", u8::from(self.keys)),
            [b'>', flags @ ..] => self.keys = flags.last().is_some_and(|digit| digit % 2 == 1),
            [b'<', ..] => self.keys = false,
            _ => {}
        }
        String::new()
    }

    fn report(&mut self, text: &[u8], end: &str) -> String {
        let Ok(text) = str::from_utf8(text) else { return String::new() };
        if let Some(folder) = text.strip_prefix("9;9;") {
            self.folder = folder.trim_matches('"').into();
            (self.prompt, self.prompted, self.busy, self.keys) = (true, true, false, false);
            self.states.retain(|(_, state)| matches!(state, State::Done | State::Failed));
        } else if let Some(code) = text.strip_prefix("133;D").filter(|_| self.busy) {
            // The user stops a command with Ctrl+C, and sees that.
            self.ended = (code != ";130").then_some(matches!(code, "" | ";" | ";0"));
        } else if text.starts_with("133;C") {
            self.busy = true;
            self.states.clear();
        } else if text == "7501;?" {
            return format!("\x1b]{text}{end}");
        } else if let Some(fields) = text.strip_prefix("7501;") {
            self.status(fields);
        }
        String::new()
    }

    fn status(&mut self, fields: &str) {
        let field = |name| fields.split(':').find_map(|field| field.strip_prefix(name)?.strip_prefix('='));
        let id = field("id").unwrap_or_default();
        let state = match field("state") {
            Some("clear") => {
                let part = format!("{id}/");
                return self.states.retain(|(known, _)| !id.is_empty() && known != id && !known.starts_with(&part));
            }
            Some("idle") => State::Idle,
            Some("working") => State::Working,
            Some("done") => State::Done,
            Some("error") => State::Failed,
            Some("blocked") => State::Blocked,
            _ => return,
        };
        self.states.retain(|(known, _)| known != id);
        if self.states.len() < MOST {
            self.states.push((id.into(), state));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shells_are_known_by_what_the_settings_call_them() {
        let machine = Shell::machine("dev-2");
        assert_eq!((machine, machine.is_machine(), machine.is_linux()), (Shell::machine("dev-2"), true, true));
        for (shell, text) in [(WSL, "WSL"), (POWERSHELL, "PowerShell"), (machine, "VM dev-2")] {
            assert_eq!((shell.saved().as_str(), Shell::from_saved(text)), (text, Some(shell)));
        }
        for text in ["", "dev-2", "VM ", "VM Dev", "VM -a", "VM a-", "VM a b", "VM --force"] {
            assert_eq!(Shell::from_saved(text), None, "{text}");
        }
    }

    fn after(output: &str) -> Report {
        read(output).0
    }

    fn read(output: &str) -> (Report, String) {
        let mut report = Report::default();
        let reply = report.read(output.as_bytes());
        let mut slowly = Report::default();
        let replies: String = output.as_bytes().chunks(1).map(|byte| slowly.read(byte)).collect();
        assert_eq!((&report, &reply), (&slowly, &replies), "the size of the reads does not matter");
        (report, reply)
    }

    #[test]
    fn a_prompt_gives_the_folder_and_ends_the_command() {
        let started = "\x1b[1m\x1b]9;9;/home/me/中文 x\x07$ make\r\n\x1b]133;C\x07";
        let report = after(started);
        assert_eq!((report.folder.as_str(), report.busy), ("/home/me/中文 x", true));
        let report = after(&format!("{started}ok\x1b]0;title\x07\x1b]9;9;\"C:\\tmp\"\x1b\\"));
        assert_eq!((report.folder.as_str(), report.busy), ("C:\\tmp", false));
    }

    #[test]
    fn a_shell_that_ends_before_its_first_prompt_did_not_work() {
        assert!(!after("bash: no such file\r\n").prompted);
        assert!(after("\x1b]9;9;/\x07$ exit\r\n\x1b]133;C\x07logout\r\n").prompted);
    }

    #[test]
    fn a_command_that_ends_says_whether_it_worked() {
        let after = |output: &str| after(output).ended;
        let command = "\x1b]133;D;0\x07\x1b]9;9;/\x07$ make\r\n\x1b]133;C\x07";
        assert_eq!(after(command), None, "there was no command before the first prompt");
        for (code, ended) in [("0", Some(true)), ("2", Some(false)), ("130", None)] {
            assert_eq!(after(&format!("{command}\x1b]133;D;{code}\x07\x1b]9;9;/\x07")), ended, "{code}");
        }
    }

    #[test]
    fn a_program_in_need_of_the_user_matters_most() {
        let blocked = "\x1b]7501;state=working:app=x\x07\x1b]7501;state=blocked:kind=question:id=a/b\x1b\\";
        assert_eq!(after(blocked).state(), Some(State::Blocked));
        assert_eq!(after(&format!("{blocked}\x1b]7501;id=a:state=clear\x07")).state(), Some(State::Working));
        assert_eq!(after(&format!("{blocked}\x1b]7501;state=clear\x07")).state(), None);
        assert_eq!(after(&format!("{blocked}\x1b]7501;state=nonsense\x07")).state(), Some(State::Blocked));
    }

    #[test]
    fn a_result_stays_after_the_program_but_other_states_do_not() {
        let prompt = "\x1b]9;9;/\x07";
        assert_eq!(after(&format!("\x1b]7501;state=blocked\x07{prompt}")).state(), None);
        assert_eq!(after(&format!("\x1b]7501;state=error\x07{prompt}")).state(), Some(State::Failed));
        assert_eq!(after(&format!("\x1b]7501;state=error\x07{prompt}\x1b]133;C\x07")).state(), None);
    }

    #[test]
    fn a_program_that_asks_is_told_that_reports_are_understood() {
        assert_eq!(read("\x1b]7501;?\x1b\\").1, "\x1b]7501;?\x1b\\");
        assert_eq!(read("\x1b]7501;?\x07").1, "\x1b]7501;?\x07");
        assert_eq!(read("7501;?").1, "");
    }

    #[test]
    fn a_program_can_ask_to_tell_ctrl_enter_from_enter() {
        assert_eq!(read("\x1b[31m\x1b[?u\x1b[c").1, "\x1b[?0u");
        let asked = "\x1b[<u\x1b[>5u\x1b[>4;2m\x1b[?25l\x1b[u";
        assert_eq!((after(asked).keys, read(&format!("{asked}\x1b[?u")).1.as_str()), (true, "\x1b[?1u"));
        assert!(!after("\x1b[>4u").keys, "it asked for something else");
        assert!(!after(&format!("{asked}\x1b[<u")).keys);
        assert!(
            !after(&format!("{asked}\x1b]9;9;/\x07$ ")).keys,
            "it was killed, and the shell does not know the keys"
        );
    }
}
