//! The shells, and what they and the programs in them say about themselves.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use alacritty_terminal::tty::{self, Options};

use crate::programs;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shell {
    pub name: &'static str,
    pub program: &'static str,
}

pub const WSL: Shell = Shell { name: "WSL", program: "wsl.exe" };
pub const POWERSHELL: Shell = Shell { name: "PowerShell", program: "powershell.exe" };
pub const POWERSHELL_7: Shell = Shell { name: "PowerShell 7", program: "pwsh.exe" };
/// Known by the program that shows where Git is. What runs is another one there.
pub const GIT_BASH: Shell = Shell { name: "Git Bash", program: "git-bash.exe" };
pub const CMD: Shell = Shell { name: "命令提示字元", program: "cmd.exe" };

/// Those that are always there. The others are `OTHERS`, virtual machines, and programs that the user chose.
pub const SHELLS: [Shell; 2] = [WSL, POWERSHELL];
/// Those that are shown if they are on this computer.
pub const OTHERS: [Shell; 3] = [POWERSHELL_7, GIT_BASH, CMD];

const MACHINE: &str = "vm.exe";
/// Before the name of a machine in the settings.
const MARK: &str = "VM ";

/// To start in a folder, or in the home folder if there is none.
const IN_FOLDER: &str = r#"cd -- "$0" 2>/dev/null; exec "$@""#;

/// These make a shell send how the last command ended and its folder with every prompt, and a mark when it starts a
/// command. What a program said about pasted text ends with the prompt.
const PROMPT_COMMAND: &str = r#"printf '\e]133;D;%s\a\e]9;9;%s\a\e[?2004l' "$?" "$PWD"; export -n PROMPT_COMMAND PS0"#;
const PS0: &str = r"\e]133;C\a";
const PROFILE: &str = r#"
$global:VDITermPrompt = $function:prompt
function prompt {
    $failed = [int]!$?
    "$([char]27)]133;D;$failed$([char]7)$([char]27)]9;9;$($executionContext.SessionState.Path.CurrentLocation.ProviderPath)$([char]7)$([char]27)[?2004l$(& $VDITermPrompt)"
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
        Self { name: kept(name), program: MACHINE }
    }

    /// A program that the user chose, by its whole path.
    pub fn chosen(name: &str, path: &str) -> Self {
        Self { name: kept(name), program: kept(path) }
    }

    pub fn is_machine(&self) -> bool {
        self.program == MACHINE
    }

    pub fn is_chosen(&self) -> bool {
        self.program.contains('\\')
    }

    /// Whether its files are those of Linux.
    pub fn is_linux(&self) -> bool {
        *self == WSL || self.is_machine()
    }

    /// Whether it writes paths and quotes as Linux does.
    pub fn is_unix(&self) -> bool {
        self.is_linux() || self.is_git_bash()
    }

    pub fn is_powershell(&self) -> bool {
        self.runs(POWERSHELL.program) || self.runs(POWERSHELL_7.program)
    }

    pub fn is_git_bash(&self) -> bool {
        self.runs(GIT_BASH.program)
    }

    pub fn is_cmd(&self) -> bool {
        self.runs(CMD.program)
    }

    /// Whether it may be fish. Of the shell in Linux nothing is known.
    pub fn may_be_fish(&self) -> bool {
        self.is_linux() || self.runs("fish.exe")
    }

    /// Whether it quotes text as Linux does, even if its paths are those of Windows.
    pub fn quotes_as_unix(&self) -> bool {
        self.is_unix() || self.may_be_fish() || ["bash.exe", "zsh.exe", "sh.exe"].iter().any(|own| self.runs(own))
    }

    fn runs(&self, program: &str) -> bool {
        self.program.rsplit(['\\', '/']).next().is_some_and(|own| own.eq_ignore_ascii_case(program))
    }

    /// What a tab shows of a title. Windows puts the path of the program there, and cmd what it runs behind that.
    pub fn title<'a>(&self, title: &'a str) -> &'a str {
        let (path, runs) = title.split_once(" - ").unwrap_or((title, ""));
        let file = path.rsplit('\\').next().unwrap_or(path);
        if path.get(1..3) != Some(":\\") || !file.to_ascii_lowercase().ends_with(".exe") {
            title
        } else if !runs.is_empty() {
            runs
        } else if self.runs(file) {
            self.name
        } else {
            file
        }
    }

    /// What the settings call it.
    pub fn saved(&self) -> String {
        match self {
            Self { name, .. } if self.is_machine() => format!("{MARK}{name}"),
            Self { name, program } if self.is_chosen() => format!("{name}|{program}"),
            Self { name, .. } => (*name).into(),
        }
    }

    pub fn from_saved(text: &str) -> Option<Self> {
        let machine = text.strip_prefix(MARK).filter(|name| is_name(name)).map(Self::machine);
        let chosen = text.split_once('|').map(|(name, path)| Self::chosen(name, path));
        let chosen = chosen.filter(|shell| shell.is_chosen() && !shell.name.is_empty());
        machine.or(chosen).or_else(|| SHELLS.into_iter().chain(OTHERS).find(|shell| shell.name == text))
    }

    /// How to start it in `folder`, or in the home folder if that is empty. The prompts of Windows that can be in a
    /// folder of another computer put `mark` before it.
    pub fn start(&self, folder: &str, mark: &str) -> Start {
        let home = std::env::home_dir();
        let marked = |prompt: &str| prompt.replace("]9;9;", &format!("]9;9;{mark}"));
        let profile = marked(PROFILE);
        let mut env = HashMap::from([("COLORTERM".into(), "truecolor".into())]);
        let (args, folder) = if *self == WSL {
            // WSLENV names the variables Windows hands over to Linux programs.
            let shared = std::env::var("WSLENV").map_or(String::new(), |names| names + ":");
            env.insert("WSLENV".into(), shared + "COLORTERM:PROMPT_COMMAND:PS0");
            env.insert("PROMPT_COMMAND".into(), PROMPT_COMMAND.into());
            env.insert("PS0".into(), PS0.into());
            (vec!["--cd", if folder.is_empty() || folder.contains('"') { "~" } else { folder }], home)
        } else {
            let args = if self.is_powershell() {
                vec!["-NoLogo", "-NoExit", "-Command", &profile]
            } else if self.is_git_bash() {
                env.insert("PROMPT_COMMAND".into(), marked(PROMPT_COMMAND).replace("$PWD", "$(pwd -W)"));
                env.insert("PS0".into(), PS0.to_owned() + r" \010");
                env.insert("CHERE_INVOKING".into(), "1".into());
                vec!["--login", "-i"]
            } else {
                if self.is_cmd() {
                    let prompt = std::env::var("PROMPT").unwrap_or("$P$G".into());
                    env.insert("PROMPT".into(), format!(r"$e]9;9;$P$e\$e[?2004l{prompt}"));
                }
                Vec::new()
            };
            let folder = Some(PathBuf::from(folder)).filter(|folder| folder.is_dir());
            (args, folder.or(home))
        };
        Start { args: args.into_iter().map(String::from).collect(), folder, env }
    }

    /// How to start it in a Windows console. Fails if its program is not there.
    pub fn options(&self, folder: &str, mark: &str) -> io::Result<Options> {
        let missing = || io::Error::other(format!("找不到 {}", self.program));
        let mut program = programs::find(*self).ok_or_else(missing)?;
        if self.is_git_bash() {
            program = program.with_file_name(r"bin\bash.exe");
        }
        let Start { args, folder, env } = self.start(folder, mark);
        Ok(Options {
            shell: Some(tty::Shell::new(format!("\"{}\"", program.display()), args)),
            working_directory: folder,
            env,
            #[cfg(windows)]
            escape_args: true,
            ..Default::default()
        })
    }
}

/// The same text, for as long as the program runs.
fn kept(text: &str) -> &'static str {
    static TEXTS: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    let mut texts = TEXTS.lock().unwrap();
    let known = texts.iter().find(|known| **known == text).copied();
    known.unwrap_or_else(|| {
        let text = String::from(text).leak();
        texts.push(text);
        text
    })
}

/// What to run in a virtual machine, before the program that is a shell for us.
pub fn in_machine(folder: &str) -> Vec<String> {
    let folder = if folder.is_empty() { "." } else { folder };
    let env = [format!("PROMPT_COMMAND={PROMPT_COMMAND}"), format!("PS0={PS0}"), "COLORTERM=truecolor".into()];
    ["sh", "-c", IN_FOLDER, folder, "env"].map(String::from).into_iter().chain(env).collect()
}

/// What only the prompt of one pane says before its folder.
pub fn new_mark() -> String {
    format!("{:016x};", RandomState::new().hash_one(0))
}

/// Whether the files of WSL are on this server.
pub fn is_wsl(server: &str) -> bool {
    ["wsl.localhost", "wsl$"].iter().any(|name| server.eq_ignore_ascii_case(name))
}

/// Whether Windows can look at a folder without asking another computer, or if it may do that for `shares`. An empty
/// one is the home folder.
pub fn is_near(folder: &str, shares: bool) -> bool {
    let path = folder.replace('\\', "/");
    let near = match path.strip_prefix("//") {
        Some(share) => shares || share.split_once('/').is_some_and(|(server, _)| is_wsl(server)),
        None if folder.starts_with('/') => !path.starts_with("/??/"),
        None => folder.is_empty() || matches!(path.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z', b':', b'/', ..]),
    };
    near && !folder.contains(char::is_control)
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
    /// Whether its title shows that it runs a program, as that of cmd does.
    pub titles: bool,
    /// What its own prompt says before the folder. Empty if it does not.
    pub mark: String,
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
            let own = folder.strip_prefix(&self.mark).filter(|_| !self.mark.is_empty());
            let named = own.unwrap_or(folder).trim_matches('"');
            if is_near(named, own.is_some()) {
                self.folder = named.into();
            }
            (self.prompt, self.prompted, self.busy, self.keys) = (true, true, false, false);
            self.states.retain(|(_, state)| matches!(state, State::Done | State::Failed));
        } else if let Some(code) = text.strip_prefix("133;D").filter(|_| self.busy) {
            // The user stops a command with Ctrl+C, and sees that.
            self.ended = (code != ";130").then_some(matches!(code, "" | ";" | ";0"));
            self.busy = false;
        } else if text.starts_with("133;C") {
            self.busy = true;
            self.states.clear();
        } else if let Some(title) = text.strip_prefix("0;").filter(|_| self.titles) {
            self.busy |= title.contains(" - ");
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
        let chosen = Shell::chosen("nu 中文", r"D:\my tools\nu.exe");
        for (shell, text) in [
            (WSL, "WSL"),
            (POWERSHELL, "PowerShell"),
            (POWERSHELL_7, "PowerShell 7"),
            (GIT_BASH, "Git Bash"),
            (CMD, "命令提示字元"),
            (machine, "VM dev-2"),
            (chosen, r"nu 中文|D:\my tools\nu.exe"),
        ] {
            assert_eq!((shell.saved().as_str(), Shell::from_saved(text)), (text, Some(shell)));
        }
        for text in
            ["", "dev-2", "VM ", "VM Dev", "VM -a", "VM a-", "VM a b", "VM --force", "|", r"|D:\a.exe", "-f|vm.exe"]
        {
            assert_eq!(Shell::from_saved(text), None, "{text}");
        }
    }

    #[test]
    fn only_wsl_and_machines_have_the_files_of_linux() {
        for shell in [POWERSHELL, POWERSHELL_7, GIT_BASH, CMD, Shell::chosen("nu", r"D:\nu.exe")] {
            assert!(!shell.is_linux(), "{}", shell.name);
        }
        let own_git = Shell::chosen("git-bash", r"D:\Git\git-bash.exe");
        assert!([WSL, Shell::machine("a"), GIT_BASH, own_git].iter().all(Shell::is_unix));
        assert!(![POWERSHELL, POWERSHELL_7, CMD, Shell::chosen("nu", r"D:\nu.exe")].iter().any(Shell::is_unix));
    }

    /// The program is what counts, not whether VDITerm found it or the user chose it.
    #[test]
    fn each_shell_is_started_in_a_way_that_it_tells_its_folder() {
        let folder = std::env::temp_dir();
        let start = |shell: Shell| shell.start(&folder.to_string_lossy(), "");
        for shell in [POWERSHELL_7, Shell::chosen("pwsh", r"D:\7 preview\PWSH.EXE")] {
            assert_eq!(start(shell).args, start(POWERSHELL).args, "{}", shell.name);
        }
        for shell in [CMD, Shell::chosen("cmd", r"D:\cmd.exe")] {
            assert!(start(shell).args.is_empty());
            assert!(start(shell).env["PROMPT"].starts_with(r"$e]9;9;$P$e\"), "{}", start(shell).env["PROMPT"]);
        }
        let other = start(Shell::chosen("nu", r"D:\nu.exe"));
        assert_eq!((other.args.len(), other.env.len(), other.folder), (0, 1, Some(folder)), "nothing it does not know");
    }

    /// How `wsl.exe` reads a quote inside of an argument is not known, and Linux allows one in names.
    #[test]
    fn wsl_gets_no_folder_with_a_quote() {
        let args = |folder: &str| WSL.start(folder, "").args;
        assert_eq!(args("/a b'c"), ["--cd", "/a b'c"]);
        assert_eq!([args(""), args("/x\" -e touch y \"")], [["--cd", "~"]; 2]);
    }

    #[test]
    fn a_program_is_started_where_it_is_or_not_at_all() {
        let file = std::env::temp_dir().join(format!("vditerm {}", std::process::id())).join("git-bash.exe");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        let git = Shell::chosen("git-bash", &file.to_string_lossy());
        let args = ["--login", "-i"].map(String::from).into();
        let bash = format!("\"{}\"", file.with_file_name(r"bin\bash.exe").display());
        assert_eq!(git.options("", "").unwrap().shell, Some(tty::Shell::new(bash, args)), "its name has a space");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        assert_eq!(git.options("", "").unwrap_err().to_string(), format!("找不到 {}", file.display()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn git_bash_tells_its_folder_as_windows_knows_it() {
        for shell in [GIT_BASH, Shell::chosen("git-bash", r"D:\Git\git-bash.exe")] {
            let mark = new_mark();
            let Start { args, env, .. } = shell.start("/tmp", &mark);
            assert_eq!((args.join(" ").as_str(), env["CHERE_INVOKING"].as_str()), ("--login -i", "1"));
            // Only the bash of Git has this option.
            let script = r#"pwd() { [ "$*" = -W ] && echo "//nas/work/中文 x"; }
                printf %s "${PS0@P}"; (exit 3); eval "$PROMPT_COMMAND""#;
            let out = Command::new("bash").args(["-c", script]).envs(env).output().unwrap();
            let mut report = Report { mark, ..Report::default() };
            report.read(&out.stdout);
            assert_eq!((report.folder.as_str(), report.ended), ("//nas/work/中文 x", Some(false)));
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
        let report = after(&format!("{started}ok\x1b]133;D;0\x07\x1b]133;A\x07> "));
        assert!(!report.busy, "not every program says where it is");
    }

    /// Windows signs in to the computer that a path names. The one who writes the output of an ssh session, or a file
    /// that is shown, must not choose that computer.
    #[test]
    fn regression_fb20261231a_shown_text_names_no_other_computer() {
        let after = |folder: &str| {
            let mut report = Report::new(r"C:\Users\me");
            report.busy = true;
            report.read(format!("\x1b]9;9;{folder}\x07").as_bytes());
            assert_eq!((report.prompt, report.prompted, report.busy), (true, true, false), "a prompt all the same");
            report.folder
        };
        for bad in [
            r"\\h.example\s",
            "//h.example/s",
            r"/\h.example\s",
            r"\/h.example/s",
            r"\\?\UNC\h.example\s",
            r"\\.\UNC\h.example\s",
            r"\??\UNC\h.example\s",
            "/??/UNC/h.example/s",
            r"/??\UNC\h.example\s",
            "\"\\\\h.example\\s\"",
            r"\\wsl.localhost.h.example\s",
            r"\\wsl$@h.example\s",
            r"\\wsl.localhost",
            "\u{1}\\\\h.example\\s",
            "\\\u{7f}\\h.example\\s",
            "\u{85}//h.example/s",
            r"~\\h.example\s",
            "/home/me\n/etc",
            "C:relative",
            "C:",
            "relative",
        ] {
            assert_eq!(after(bad), r"C:\Users\me", "{bad:?}");
        }
        for good in [
            r"D:\",
            "c:/src/中文 x",
            "/",
            "/home/me/中文 x",
            r"\\wsl.localhost\Ubuntu\home",
            r"\\WSL$\Ubuntu",
            "//wsl.localhost/a",
        ] {
            assert_eq!(after(good), good);
        }
    }

    /// Somebody who works on a network share is there already, so the list of files can follow.
    #[test]
    fn only_the_own_prompt_can_name_a_network_share() {
        let mark = new_mark();
        let after = |mark: &str, report: &str| {
            let mut own = Report { mark: mark.into(), ..Report::new("/") };
            own.read(format!("\x1b]9;9;{report}\x07").as_bytes());
            own.folder
        };
        for share in [r"\\nas\work 中文", "//nas/work"] {
            assert_eq!(after(&mark, &format!("{mark}{share}")), share);
            assert_eq!(after(&mark, &format!("{}{share}", new_mark())), "/", "the mark of another pane");
            assert_eq!(after(&mark, share), "/");
            assert_eq!(after("", share), "/", "a pane without a mark");
        }
        assert_eq!(after(&mark, &format!("{mark}//nas/a\nb")), "/");
        assert_eq!(after(&mark, "C:/src"), "C:/src", "other programs can tell a folder too");
        let powershell = POWERSHELL.start("", &mark).args.pop().unwrap();
        assert!(powershell.contains(&format!("]9;9;{mark}$(")), "{powershell}");
    }

    /// A shell that knows pasted text says so after this, with each prompt. For one that does not, what a program left
    /// on would run each pasted line without a question.
    #[cfg(target_os = "linux")]
    #[test]
    fn regression_fb20261231d_a_prompt_ends_what_output_said_about_pasted_text() {
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::term::{Config, Term, TermMode, test::TermSize};
        use alacritty_terminal::vte::ansi::Processor;
        for shell in [WSL, GIT_BASH] {
            let script = r#"pwd() { echo /; }; printf '\e[?2004h'; eval "$PROMPT_COMMAND""#;
            let env = shell.start("", "").env;
            let out = Command::new("bash").args(["-c", script]).envs(env).output().unwrap().stdout;
            let mut term = Term::new(Config::default(), &TermSize::new(80, 24), VoidListener);
            <Processor>::new().advance(&mut term, &out);
            assert!(!term.mode().contains(TermMode::BRACKETED_PASTE), "{}", shell.name);
        }
    }

    #[test]
    fn cmd_tells_in_its_title_that_it_runs_a_program() {
        let after = |output: &str| {
            let mut report = Report { titles: true, ..Report::default() };
            report.read(output.as_bytes());
            report
        };
        let prompt = "\x1b]9;9;C:\\tmp\x1b\\C:\\tmp>";
        let title = |text: &str| format!("\x1b]0;C:\\Windows\\cmd.exe{text}\x07");
        assert!(!after(&format!("{}{prompt}", title(""))).busy);
        let running = format!("{}{prompt}ping\r\n{}", title(""), title(" - ping  -t localhost"));
        assert!(after(&running).busy);
        let report = after(&format!("{running}{}{prompt}", title("")));
        assert_eq!((report.busy, report.ended), (false, None), "it does not tell whether that worked");
        assert!(!super::tests::after(&running).busy, "in the title of others it means nothing");
    }

    #[test]
    fn a_title_does_not_start_with_the_path_of_a_program() {
        let own = Shell::chosen("nu", r"D:\tools\nu.exe");
        for (shell, title, shown) in [
            (POWERSHELL, r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", "PowerShell"),
            (CMD, r"C:\WINDOWS\system32\CMD.EXE", "命令提示字元"),
            (CMD, r"C:\Windows\System32\cmd.exe - ping  -t localhost", "ping  -t localhost"),
            (own, r"D:\tools\nu.exe", "nu"),
            (POWERSHELL, r"C:\Windows\System32\cmd.exe", "cmd.exe"),
            (CMD, "mine - ping", "mine - ping"),
            (WSL, "me@pc: ~", "me@pc: ~"),
            (WSL, r"vim C:\a.exe", r"vim C:\a.exe"),
            (WSL, "中文", "中文"),
            (WSL, "", ""),
        ] {
            assert_eq!(shell.title(title), shown, "{title}");
        }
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
