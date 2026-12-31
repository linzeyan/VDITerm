//! The virtual machines of vm.exe, which is a program of its own. Everything here asks that program, in threads,
//! because a machine takes its time.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, Command, Stdio};
use std::sync::RwLock;
use std::thread;

use serde_json::Value;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use crate::bar::Question;
use crate::session::Message;
use crate::settings::Settings;
use crate::shell::{Shell, WSL, in_machine, is_name};
use crate::{App, Then, save, type_into, update};

/// In MB, of a new machine. A smaller one cannot start.
pub const LEAST_MEMORY: u32 = 512;
/// In GB, of a new machine.
pub const LEAST_DISK: u32 = 5;
pub const LARGEST_DISK: u32 = 1000;
/// The title of the dialog for an init script, and which files it shows.
const CHOOSE_SCRIPT: &str = "選擇初始化腳本";
const SCRIPTS: &str = "bash 腳本\0*.sh\0所有檔案\0*.*\0";
/// Of a new machine.
pub const USER: &str = "dev";
/// The systems that a new machine can have: what vm.exe calls it, its short and its full name, and how many MB it is.
pub const SYSTEMS: [(&str, &str, &str, u32); 9] = [
    ("ubuntu", "Ubuntu 24.04", "Ubuntu 24.04", 240),
    ("ubuntu26", "Ubuntu 26.04", "Ubuntu 26.04", 400),
    ("debian", "Debian", "Debian 13", 330),
    ("fedora", "Fedora", "Fedora 45", 580),
    ("arch", "Arch", "Arch Linux", 550),
    ("alpine", "Alpine", "Alpine 3.24", 180),
    ("rocky", "Rocky", "Rocky Linux 10", 570),
    ("alma", "AlmaLinux", "AlmaLinux 10", 520),
    ("opensuse", "openSUSE", "openSUSE Leap 16.1", 340),
];

fn system_name(system: &str) -> &str {
    SYSTEMS.iter().find(|(id, ..)| *id == system).map_or(system, |(_, name, ..)| name)
}

/// In the place of the name of a machine, for what is done to vm.exe itself.
pub const ITSELF: &str = "";

static PROGRAM: RwLock<PathBuf> = RwLock::new(PathBuf::new());

pub fn program() -> PathBuf {
    PROGRAM.read().unwrap().clone()
}

/// Use the program that the user chose, or the one next to ours.
pub fn use_program(settings: &Settings) {
    let chosen = PathBuf::from(&settings.vm_program);
    *PROGRAM.write().unwrap() = if settings.vm_program.is_empty() { beside() } else { chosen };
}

/// The one that VDITerm downloads.
fn beside() -> PathBuf {
    std::env::current_exe().map(|own| own.with_file_name("vm.exe")).unwrap_or_default()
}

/// What a vm.exe says about itself, which an old one does not.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub version: String,
    /// Whether it updates itself.
    pub updates: Option<bool>,
}

/// None if there is no such file.
fn about(program: &Path) -> Option<About> {
    if !program.is_file() {
        return None;
    }
    let out = command(program).arg("version").stdin(Stdio::null()).output();
    let json: Value = out.ok().and_then(|out| serde_json::from_slice(&out.stdout).ok()).unwrap_or_default();
    Some(About { version: json["version"].as_str().unwrap_or_default().into(), updates: json["updates"].as_bool() })
}

/// Whether vm.exe says that it has no QEMU.
fn lacks_qemu(json: &str) -> bool {
    serde_json::from_str::<Value>(json).is_ok_and(|json| json["path"] == "")
}

/// What vm.exe is told when the user chose this file: the zip itself, or the folder that QEMU is in.
fn qemu_at(file: &Path) -> &Path {
    file.parent().filter(|_| !is_zip(file)).unwrap_or(file)
}

fn is_zip(file: &Path) -> bool {
    file.extension().is_some_and(|end| end.eq_ignore_ascii_case("zip"))
}

/// Why there is still no QEMU, after `vm qemu` with this.
fn no_qemu(notice: &Notice, told: &str) -> Option<String> {
    let first = notice.text.lines().next().unwrap_or_default();
    match told {
        _ if notice.code != "qemu" => notice.say(ITSELF),
        "download" => Some(format!("下載 QEMU 失敗：{first}")),
        _ if is_zip(Path::new(told)) => Some("這個 zip 壞了，或不是從 vm 的發行版下載的那一份".into()),
        _ => Some(format!("這個資料夾的 QEMU 不能用： {first}")),
    }
}

/// What to say after vm.exe was told to update itself, if that did not help: whether it is newer now, or why it failed.
/// `needed` is for a new machine, which the vm.exe from before does not know.
fn not_updated(done: &Result<bool, String>, needed: bool) -> Option<String> {
    let why = match done {
        Err(why) => why,
        Ok(false) if needed => "還沒有新版本",
        Ok(_) => return None,
    };
    let old = if needed { "這個 vm.exe 太舊，不能新增虛擬機。" } else { "" };
    Some(format!("{old}更新失敗：{why}"))
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
    );
    command.arg("--json");
    command
}

/// To run a program in a machine that is on. It does not start the machine.
pub fn run(machine: &str, args: &[&str]) -> Command {
    let mut command = command(&program());
    command.args(["run", machine]).args(args);
    command
}

/// What vm.exe has to do before a pane has a shell.
#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    New(New),
    /// Run this script in a machine that is there. Empty for the one that it had the last time.
    Init(String),
}

/// Starts the machine, and does the task first if there is one. Does not say yet what to run there.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn shell(machine: &str, folder: &str, task: Option<&Task>) -> Command {
    let mut command = command(&program());
    match task {
        Some(Task::New(new)) => command.args(new.args()),
        Some(Task::Init(script)) => {
            command.args(["init", machine]).args(Some(script).filter(|script| !script.is_empty())).arg("--")
        }
        None => command.args(["shell", machine]),
    };
    command.args(in_machine(folder));
    command
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    Off,
    On,
    /// It waits until Windows has space on its disk.
    Full,
}

impl Power {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "未開機",
            Self::On => "執行中",
            Self::Full => "C 槽滿了",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub cpus: u32,
    /// In MB.
    pub memory: u32,
    /// In GB.
    pub disk: u32,
}

impl Size {
    fn args(&self) -> [String; 6] {
        let Self { cpus, memory, disk } = self;
        ["--cpu".into(), cpus.to_string(), "--mem".into(), format!("{memory}M"), "--disk".into(), format!("{disk}G")]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Machine {
    pub name: String,
    pub system: String,
    pub power: Power,
    pub size: Size,
    /// How much of the disk is in use, in GB.
    pub used: f64,
    /// The drive that it is for Windows, or nothing.
    pub drive: String,
    /// Whether it gets its new CPUs or memory when it starts again.
    pub resized: bool,
    /// How far its init script is: "running", "unfinished", "done", or nothing if it has none.
    pub init: String,
}

impl Machine {
    pub fn state(&self) -> &'static str {
        if self.init == "unfinished" { "初始化沒做完" } else { self.power.name() }
    }
}

/// A port of a machine that Windows reaches at localhost.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub windows: u16,
    pub machine: u16,
    /// Why Windows cannot use it, if so.
    pub problem: String,
    /// Whether the user added it. The others come and go with the programs in the machine.
    pub added: bool,
}

fn machines(json: &str) -> Option<Vec<Machine>> {
    let list: Value = serde_json::from_str(json).ok()?;
    let machine = |m: &Value| {
        let number = |name: &str| m[name].as_u64().map(|n| n as u32);
        let power = match m["state"].as_str()? {
            "stopped" => Power::Off,
            "running" => Power::On,
            _ => Power::Full,
        };
        Some(Machine {
            name: m["name"].as_str().filter(|name| is_name(name))?.into(),
            system: system_name(m["system"].as_str().unwrap_or("ubuntu")).into(),
            power,
            size: Size { cpus: number("cpus")?, memory: number("memoryMB")?, disk: number("diskGB")? },
            used: m["usedGB"].as_f64()?,
            drive: m["drive"].as_str()?.into(),
            resized: m["resized"].as_bool()?,
            init: m["init"].as_str().unwrap_or_default().into(),
        })
    };
    list.as_array()?.iter().map(machine).collect()
}

fn ports(json: &str) -> Option<Vec<Port>> {
    let list: Value = serde_json::from_str(json).ok()?;
    let port = |p: &Value| {
        let number = |name: &str| p[name].as_u64().and_then(|n| u16::try_from(n).ok());
        Some(Port {
            windows: number("windows")?,
            machine: number("machine")?,
            problem: p["problem"].as_str()?.into(),
            added: p["added"].as_bool()?,
        })
    };
    list.as_array()?.iter().map(port).collect()
}

/// The code of an error that is not a notice.
const FOREIGN: &str = "foreign";
/// The code of an error that the user can solve by getting QEMU.
const NO_QEMU: &str = "no qemu";
/// The text of the error when vm.exe does not know what it is told.
const USAGE: &str = "usage";

/// A line that vm.exe writes while it works.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notice {
    event: String,
    code: String,
    percent: u64,
    text: String,
}

impl Notice {
    /// Anything that is not a notice is an error of something else, such as ssh.
    fn read(line: &str) -> Self {
        let json: Value = serde_json::from_str(line).unwrap_or_default();
        let field = |name: &str| json[name].as_str().unwrap_or_default().to_string();
        if !json.is_object() {
            return Self { event: "error".into(), code: FOREIGN.into(), text: line.trim().into(), ..Self::default() };
        }
        let percent = json["percent"].as_u64().unwrap_or_default();
        Self { event: field("event"), code: field("code"), percent, text: field("text") }
    }

    pub fn failed(&self) -> bool {
        self.event == "error"
    }

    /// Whether it is from a vm.exe that does not know something that a newer one does.
    fn outdated(&self) -> bool {
        self.failed() && self.text == USAGE
    }

    /// What to tell the user about it, if anything.
    pub fn say(&self, machine: &str) -> Option<String> {
        let first = self.text.lines().next().unwrap_or_default();
        Some(match (self.event.as_str(), self.code.as_str()) {
            ("downloading", "qemu") => format!("正在下載 QEMU… {}%", self.percent),
            ("downloading", "vm") => format!("正在下載 vm.exe… {}%", self.percent),
            ("downloading", system) => format!("正在下載 {}… {}%", system_name(system), self.percent),
            ("starting", _) => format!("正在啟動 {machine}…"),
            ("hangs", _) => format!("{machine} 啟動到一半卡住，正在重新啟動…"),
            ("compacting", _) => "正在把 VM 沒在用的硬碟空間還給 Windows…".into(),
            ("waiting", _) => format!("別的 vm 指令正在用 {machine}，等它做完…"),
            ("init", _) => "正在執行初始化腳本…".into(),
            ("warning", _) => first.into(),
            ("error", "memory") => {
                format!("Windows 剩下的記憶體不夠開 {machine}。先關掉一些程式，或把它的記憶體調小")
            }
            ("error", "disk full") => format!("C 槽滿了，{machine} 先停住。清出空間後它會自己繼續"),
            ("error", "user") => "Linux 自己已經有這個使用者名稱，請換一個".into(),
            ("error", "missing") => format!("沒有 {machine} 這台虛擬機"),
            ("error", "exists") => format!("已經有 {machine} 這台虛擬機"),
            ("error", "busy") => format!("別的 vm 指令一直在用 {machine}"),
            ("error", NO_QEMU) => "還沒有 QEMU".into(),
            ("error", "qemu") => format!("QEMU 沒有準備好：{first}"),
            ("error", "download") => format!("下載 Linux 失敗：{first}"),
            ("error", "init") => {
                format!("初始化腳本失敗，{machine} 還留著。在「管理虛擬機」按它的「重跑初始化」：{first}")
            }
            ("error", "interrupted") => format!("{machine} 還沒開好就被關掉了"),
            ("error", "still on") => format!("{machine} 過了 90 秒還沒關機"),
            ("error", "lost") => format!("和 {machine} 的連線斷了，它可能已經關機"),
            ("error", "off") => format!("{machine} 沒有開機"),
            ("error", _) => first.into(),
            _ => return None,
        })
    }
}

/// Hear every notice, until the program ends.
pub fn listen(from: ChildStderr, hear: impl Fn(Notice) + Send + 'static) {
    thread::spawn(move || {
        BufReader::new(from).lines().map_while(Result::ok).for_each(|line| hear(Notice::read(&line)));
    });
}

/// Let vm.exe do something. Returns what it prints, or its last error.
fn ask(args: &[String], hear: impl Fn(Notice)) -> Result<String, Notice> {
    let error = |text: String| Notice { event: "error".into(), text, ..Notice::default() };
    let program = program();
    if !program.is_file() {
        return Err(error("找不到 vm.exe".into()));
    }
    let child = command(&program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = child.map_err(|e| error(format!("無法執行 {}：{e}", program.display())))?;
    let mut failure = None;
    for line in child.stderr.take().into_iter().flat_map(|from| BufReader::new(from).lines()).map_while(Result::ok) {
        match Notice::read(&line) {
            notice if notice.failed() => failure = Some(notice),
            notice => hear(notice),
        }
    }
    let mut out = String::new();
    let _ = child.stdout.take().map(|mut from| from.read_to_string(&mut out));
    match child.wait() {
        Ok(status) if status.success() => Ok(out),
        _ => Err(failure.unwrap_or_else(|| error("vm.exe 沒有做完".into()))),
    }
}

/// What the threads tell the window.
pub enum Answer {
    /// Whether there is a vm.exe next to ours, and what the one in use says.
    Machines(bool, Option<About>, Result<Vec<Machine>, String>),
    Ports(String, Result<Vec<Port>, String>),
    /// How far it is with a machine.
    Working(String, String),
    /// It is done with a machine. The last is how to try that again.
    Done(String, Result<(), Notice>, Later),
    /// How the download of vm.exe ended, and what was set when it began: whether to have machines, and with which.
    Downloaded(Result<(), String>, (bool, String)),
    NoQemu,
    /// Updating vm.exe ended: whether it is newer now, or why that failed.
    Updated(Result<bool, String>),
    /// It updates itself from now on, or not any more. Why that could not be set, if so.
    Switched(Option<String>),
    /// The user chose vm.exe, the script for a new machine or for this one, or QEMU and what is waiting for that.
    Program(PathBuf),
    Script(PathBuf),
    Init(String, PathBuf),
    Qemu(PathBuf, Vec<Later>),
}

/// What to do again when there is QEMU, or a newer vm.exe.
#[derive(Clone, Debug, PartialEq)]
pub enum Later {
    /// Start the shell of this pane.
    Pane(usize),
    /// Let vm.exe do something with a machine: its name, what to say meanwhile, and the arguments.
    Work(String, String, Vec<String>),
}

/// A machine that is not there yet.
#[derive(Clone, Debug, PartialEq)]
pub struct New {
    /// What vm.exe calls it.
    pub system: &'static str,
    /// Empty for the one that `Vms::free_name` proposes.
    pub name: String,
    /// Empty for `USER`.
    pub user: String,
    pub size: Size,
    /// Sets it up. Empty for none.
    pub script: String,
}

impl Default for New {
    fn default() -> Self {
        let size = Size { cpus: 2, memory: 2048, disk: 20 };
        Self { system: SYSTEMS[0].0, name: String::new(), user: String::new(), size, script: String::new() }
    }
}

impl New {
    #[cfg_attr(not(windows), allow(dead_code))]
    fn args(&self) -> Vec<String> {
        let script = (!self.script.is_empty()).then(|| ["--init".into(), self.script.clone()]);
        let user = if self.user.is_empty() { USER } else { &self.user };
        let names = ["new", &self.name, "--os", self.system, "--user", user].map(String::from);
        let start = names.into_iter().chain(self.size.args());
        start.chain(script.into_iter().flatten()).chain(["--".into()]).collect()
    }
}

/// The text that the user is typing about machines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Name,
    User,
    Port,
}

/// What the user wants with the machines.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Refresh,
    /// Choose where vm.exe is.
    Program,
    /// Use the vm.exe next to ours, and download it first if it is not there.
    Download,
    /// Let vm.exe look for a newer version now.
    Update,
    /// Let vm.exe update itself, or not.
    Updates(bool),
    /// Open a tab in a machine.
    Open(String),
    /// Show more about a machine, or less.
    Show(String),
    Start(String),
    Stop(String),
    Cut(String),
    Delete(String),
    /// Think about another size for the machine that is shown.
    Think(Size),
    Resize,
    /// Fill in what a new machine should be, or do not make one.
    Plan(Option<New>),
    Script,
    /// Choose a script and run it in a machine that is there.
    Init(String),
    /// Run the script that the machine had the last time.
    InitAgain(String),
    Make,
    Type(Option<Field>),
    AddPort,
    RemovePort(u16),
}

/// What is known about the machines, and what the user is doing with them.
#[derive(Default)]
pub struct Vms {
    /// Whether there is a vm.exe next to ours.
    pub downloaded: bool,
    pub about: Option<About>,
    /// Whether vm.exe just found that there is no newer version of it.
    pub newest: bool,
    /// None until vm.exe has answered.
    pub machines: Option<Vec<Machine>>,
    /// Why they are not known.
    pub problem: Option<String>,
    /// What is being done to a machine now.
    pub work: Vec<(String, String)>,
    /// What went wrong with a machine the last time.
    pub failed: Option<(String, String)>,
    /// The machine of which more is shown.
    pub shown: Option<String>,
    pub size: Option<Size>,
    pub ports: Option<Vec<Port>>,
    pub port: String,
    pub new: Option<New>,
    pub typing: Option<Field>,
    /// What could not be done without QEMU, or with an old vm.exe.
    waiting: Vec<Later>,
}

impl Vms {
    /// Whether this pane goes on as soon as there is QEMU, or a newer vm.exe.
    pub fn waits(&self, pane: usize) -> bool {
        self.work(ITSELF).is_some() && self.waiting.contains(&Later::Pane(pane))
    }

    pub fn list(&self) -> &[Machine] {
        self.machines.as_deref().unwrap_or_default()
    }

    pub fn find(&self, name: &str) -> Option<&Machine> {
        self.list().iter().find(|machine| machine.name == name)
    }

    pub fn work(&self, name: &str) -> Option<&str> {
        self.work.iter().find(|(machine, _)| machine == name).map(|(_, text)| text.as_str())
    }

    /// The user does not want vm.exe or QEMU now, and knows what went wrong with them.
    pub fn give_up(&mut self) {
        self.waiting.clear();
        self.failed.take_if(|(name, _)| name == ITSELF);
    }

    fn begin(&mut self, name: &str, what: &str) {
        self.work.retain(|(machine, _)| machine != name);
        self.work.push((name.into(), what.into()));
        self.failed = None;
    }

    pub fn field(&mut self) -> Option<&mut String> {
        match self.typing? {
            Field::Name => self.new.as_mut().map(|new| &mut new.name),
            Field::User => self.new.as_mut().map(|new| &mut new.user),
            Field::Port => Some(&mut self.port),
        }
    }

    /// The name of a new machine if the user does not give it one.
    pub fn free_name(&self) -> String {
        let system = self.new.as_ref().map_or(SYSTEMS[0].0, |new| new.system);
        let names = std::iter::once(system.into()).chain((2..).map(|number| format!("{system}-{number}")));
        names.into_iter().find(|name| self.find(name).is_none()).unwrap_or_default()
    }

    /// What is wrong with the name of the user of the new machine.
    pub fn user_problem(&self) -> Option<&'static str> {
        let name = self.new.as_ref()?.user.as_str();
        let inside = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
        let right =
            name.len() <= 32 && name.chars().all(inside) && !name.starts_with(|c: char| c == '-' || c.is_ascii_digit());
        (!right).then_some("只能用小寫英文、數字、「_」和「-」，最多 32 個字，開頭要是英文或「_」")
    }

    /// What is wrong with the name of the new machine.
    pub fn name_problem(&self) -> Option<&'static str> {
        let name = self.new.as_ref()?.name.as_str();
        if self.find(name).is_some() {
            Some("已經有這個名稱了")
        } else if name == "helper" || !name.is_empty() && !is_name(name) {
            Some("只能用小寫英文、數字和「-」，最多 32 個字，頭尾不能是「-」")
        } else {
            None
        }
    }

    /// The port to add, as vm.exe wants it. One number is for both sides.
    fn wanted_port(&self) -> Option<String> {
        let (windows, machine) = self.port.split_once([':', '：']).unwrap_or((&self.port, &self.port));
        let number = |text: &str| text.trim().parse::<u16>().ok().filter(|&port| port > 0);
        Some(format!("{}:{}", number(windows)?, number(machine)?))
    }

    /// The arguments to add that port to the machine that is shown, unless something else is being done to it.
    pub fn add_port(&self) -> Option<Vec<String>> {
        let name = self.shown.clone().filter(|name| self.work(name).is_none())?;
        Some(vec!["port".into(), name, self.wanted_port()?])
    }
}

impl App {
    fn vms_thread(&self, work: impl FnOnce(&dyn Fn(Answer)) + Send + 'static) {
        let app = self.proxy.clone();
        thread::spawn(move || work(&|answer| drop(app.send_event(Message::Vms(answer)))));
    }

    /// Read which machines there are, and the ports of the one that is shown.
    pub fn read_vms(&self) {
        if !self.settings.vms {
            return;
        }
        let shown = self.vms.shown.clone();
        self.vms_thread(move |tell| {
            const OLD: &str = "這個 vm.exe 不能用，可能是舊的版本";
            let all = ask(&["ls".into()], drop).map_err(|e| if e.code == FOREIGN { OLD.into() } else { e.text });
            let all = all.and_then(|json| machines(&json).ok_or_else(|| OLD.into()));
            tell(Answer::Machines(beside().is_file(), about(&program()), all));
            if let Some(name) = shown {
                let all = ask(&["port".into(), name.clone()], drop).map_err(|e| e.say(&name).unwrap_or_default());
                tell(Answer::Ports(name, all.map(|json| ports(&json).unwrap_or_default())));
            }
        });
    }

    /// Let vm.exe do something with a machine, and say meanwhile what that is.
    fn work_on(&mut self, name: &str, what: &str, args: Vec<String>) {
        self.vms.begin(name, what);
        let (name, again) = (String::from(name), Later::Work(name.into(), what.into(), args.clone()));
        self.vms_thread(move |tell| {
            let hear = |notice: Notice| {
                if let Some(text) = notice.say(&name) {
                    tell(Answer::Working(name.clone(), text));
                }
            };
            let done = ask(&args, hear);
            tell(Answer::Done(name.clone(), done.map(drop), again));
        });
        self.repaint_bar();
    }

    /// Whether a pane of this shell can be opened now.
    pub fn usable(&self, shell: Shell) -> bool {
        !shell.is_machine() || self.settings.vms && program().is_file()
    }

    /// The user turned the machines on or off, or chose another vm.exe.
    pub fn vms_changed(&mut self) {
        use_program(&self.settings);
        self.vms = Vms::default();
        self.read_vms();
        if self.settings.vms {
            self.vms_thread(|tell| {
                if ask(&["qemu".into()], drop).is_ok_and(|json| lacks_qemu(&json)) {
                    tell(Answer::NoQemu);
                }
            });
        }
    }

    /// Whether these settings can be used now. If the user wants machines and there is no vm.exe, ask for that first.
    pub fn has_vm(&mut self, settings: &mut Settings) -> bool {
        if !settings.vms || self.settings.vms || Path::new(&settings.vm_program).is_file() {
            return true;
        }
        settings.vm_program.clear();
        let there = beside().is_file();
        if !there {
            self.ask_for_vm(String::new());
        }
        there
    }

    fn ask_for_vm(&mut self, problem: String) {
        let question = Question {
            title: "需要 vm.exe 才能使用虛擬機".into(),
            text: "下載的會放在 VDITerm 的資料夾，不用安裝。\n電腦裡已經有的話，也可以自己選。".into(),
            yes: "下載 vm.exe",
            other: Some("設定 vm.exe 路徑"),
            problem,
            ..Question::default()
        };
        self.ask(question, Then::GetVm);
    }

    pub fn choose_vm(&mut self) {
        self.choose_file("選擇 vm.exe", "vm.exe\0vm*.exe\0", Answer::Program);
    }

    /// Download the vm.exe that is next to ours, and use it.
    pub fn get_vm(&mut self) {
        let before = (self.settings.vms, self.settings.vm_program.clone());
        self.vms.begin(ITSELF, "正在下載 vm.exe…");
        self.vms_thread(move |tell| tell(Answer::Downloaded(update::get_vm(), before)));
        self.repaint_bar();
    }

    /// Ask for QEMU, unless the user is already busy with that or with another question.
    fn ask_for_qemu(&mut self, problem: String) {
        match self.asking {
            Some((_, Then::GetQemu)) => {}
            _ if self.vms.work(ITSELF).is_some() => {}
            Some(_) => self.vms.waiting.clear(),
            None => {
                let question = Question {
                    title: "需要 QEMU 才能使用虛擬機".into(),
                    text: "下載約 48 MB，不用安裝，只需要做一次。\n電腦裡已經有的話，也可以自己選。".into(),
                    yes: "下載",
                    other: Some("設定路徑"),
                    problem,
                    ..Question::default()
                };
                self.ask(question, Then::GetQemu);
            }
        }
    }

    pub fn get_qemu(&mut self) {
        self.set_qemu("正在下載 QEMU…", "download".into());
    }

    fn set_qemu(&mut self, what: &str, how: String) {
        self.work_on(ITSELF, what, vec!["qemu".into(), how]);
        self.tell_waiting(what);
    }

    pub fn choose_qemu(&mut self) {
        let waiting = std::mem::take(&mut self.vms.waiting);
        let kinds = "QEMU\0qemu-system-x86_64.exe;qemu*.zip\0";
        self.choose_file("選擇 qemu-system-x86_64.exe，或下載好的 zip", kinds, |path| {
            Answer::Qemu(path, waiting)
        });
    }

    /// The vm.exe in use is too old for what this pane wants. Let it update itself, and then start the pane once more.
    fn update_vm(&mut self, pane: usize) {
        self.vms.waiting.push(Later::Pane(pane));
        self.update_vm_now();
        let now = self.vms.work(ITSELF).unwrap_or_default().to_string();
        self.tell_waiting(&now);
        self.repaint_bar();
    }

    fn update_vm_now(&mut self) {
        if self.vms.work(ITSELF).is_none() {
            self.vms.begin(ITSELF, "正在更新 vm.exe…");
            self.vms_thread(|tell| {
                let hear = |notice: Notice| {
                    if let Some(text) = notice.say(ITSELF) {
                        tell(Answer::Working(ITSELF.into(), text));
                    }
                };
                let before = about(&program());
                let done = ask(&["update".into()], hear).map(|_| about(&program()) != before);
                tell(Answer::Updated(done.map_err(|e| e.say(ITSELF).unwrap_or_default())));
            });
        }
    }

    /// Say in the panes that wait for QEMU or a newer vm.exe how far it is.
    fn tell_waiting(&mut self, text: &str) {
        for session in self.sessions.iter_mut().filter(|s| self.vms.waiting.contains(&Later::Pane(s.id))) {
            (session.view.note, session.title) = (Some(text.into()), session.shell.name.into());
        }
        self.dirty = true;
    }

    /// Getting QEMU or a newer vm.exe ended. Go on with what needed it, or say in the panes why they cannot.
    fn stop_waiting(&mut self, problem: Option<&str>) {
        if let Some(problem) = problem {
            for session in self.sessions.iter_mut().filter(|s| self.vms.waiting.contains(&Later::Pane(s.id))) {
                session.problem = Some(problem.into());
                session.title = format!("已結束：{}", session.title);
                session.show_end();
            }
            self.vms.failed = Some((ITSELF.into(), problem.into()));
            self.dirty = true;
            return;
        }
        for later in std::mem::take(&mut self.vms.waiting) {
            match later {
                Later::Pane(id) => self.start_over(id),
                Later::Work(name, what, args) => self.work_on(&name, &what, args),
            }
        }
    }

    pub fn on_vms(&mut self, event_loop: &ActiveEventLoop, order: Order) {
        let vms = &mut self.vms;
        match order {
            Order::Refresh => self.read_vms(),
            Order::Program => self.choose_vm(),
            Order::Download if beside().is_file() => {
                self.change(Settings { vm_program: String::new(), ..self.settings.clone() });
            }
            Order::Download => self.get_vm(),
            Order::Update => self.update_vm_now(),
            Order::Updates(on) => self.vms_thread(move |tell| {
                let set = ask(&["update".into(), if on { "on" } else { "off" }.into()], drop);
                tell(Answer::Switched(set.err().and_then(|e| e.say(ITSELF))));
            }),
            Order::Open(name) => drop(self.open(Shell::machine(&name), "")),
            Order::Show(name) => {
                let open = vms.shown.as_ref() != Some(&name);
                vms.shown = open.then_some(name);
                (vms.size, vms.ports, vms.typing) = (None, None, None);
                self.read_vms();
            }
            Order::Start(name) => self.work_on(&name, "正在啟動…", vec!["start".into(), name.clone()]),
            Order::Stop(name) => {
                let inside = |s: &&crate::Session| s.shell == Shell::machine(&name);
                let panes: Vec<_> = self.sessions.iter().filter(inside).map(|s| s.id).collect();
                self.act_asking(event_loop, &panes, Then::Stop(name.clone()), &format!("把 {name} 關機"));
            }
            Order::Cut(name) => self.ask_to_cut(name),
            Order::Delete(name) => {
                let title = format!("要刪除 {name} 嗎？");
                let text = "虛擬機和裡面所有的檔案都會刪掉，沒有辦法復原。\n要用滑鼠按「刪除」，按 Enter 不會刪。";
                let question =
                    Question { title, text: text.into(), yes: "刪除", destroys: true, ..Question::default() };
                self.ask(question, Then::Delete(name));
            }
            Order::Think(size) => vms.size = Some(size),
            Order::Resize => {
                if let Some((name, size)) = vms.shown.clone().zip(vms.size.take()) {
                    let args = ["set".into(), name.clone()].into_iter().chain(size.args()).collect();
                    self.work_on(&name, "正在調整…", args);
                }
            }
            Order::Plan(new) => {
                let typing = vms.typing.filter(|&field| field == Field::User).unwrap_or(Field::Name);
                vms.typing = new.is_some().then_some(typing);
                vms.new = new;
            }
            Order::Script => self.choose_file(CHOOSE_SCRIPT, SCRIPTS, Answer::Script),
            Order::Init(name) => {
                self.choose_file(CHOOSE_SCRIPT, SCRIPTS, move |path| Answer::Init(name, path));
            }
            Order::InitAgain(name) => self.init(&name, String::new()),
            Order::Make => self.make(),
            Order::Type(field) => vms.typing = field,
            Order::AddPort => {
                if let Some(args) = vms.add_port() {
                    (vms.port, vms.typing) = (String::new(), None);
                    self.work_on(&args[1].clone(), "正在新增 port…", args);
                }
            }
            Order::RemovePort(port) => {
                if let Some(name) = vms.shown.clone() {
                    let args = vec!["port".into(), name.clone(), port.to_string(), "--remove".into()];
                    self.work_on(&name, "正在移除 port…", args);
                }
            }
        }
        self.repaint_bar();
    }

    fn choose_file(
        &self,
        title: &'static str,
        kinds: &'static str,
        answer: impl FnOnce(PathBuf) -> Answer + Send + 'static,
    ) {
        if let Some(gui) = &self.gui {
            let app = self.proxy.clone();
            save::choose(&gui.window, title, kinds, move |path| drop(app.send_event(Message::Vms(answer(path)))));
        }
    }

    fn ask_to_cut(&mut self, name: String) {
        let title = format!("要強制關掉 {name} 嗎？");
        let text = "像直接拔掉電源，裡面還沒存的東西會不見。".into();
        self.ask(Question { title, text, yes: "強制關機", ..Question::default() }, Then::Cut(name));
    }

    pub fn stop_machine(&mut self, name: &str, cut: bool) {
        let args = ["stop", name].into_iter().chain(cut.then_some("--force")).map(String::from).collect();
        self.work_on(name, "正在關機…", args);
    }

    pub fn delete_machine(&mut self, name: &str) {
        self.work_on(name, "正在刪除…", vec!["rm".into(), name.into(), "--yes".into()]);
    }

    /// Make the new machine in a tab of its own, which shows how far it is and then has a shell in it.
    fn make(&mut self) {
        let Some(mut new) = self.vms.new.clone() else { return };
        if self.vms.name_problem().or(self.vms.user_problem()).is_some() {
            return;
        }
        if new.name.is_empty() {
            new.name = self.vms.free_name();
        }
        (self.vms.new, self.vms.typing) = (None, None);
        self.open_new(Shell::machine(&new.name.clone()), "", Some(&Task::New(new)));
    }

    /// Run a script in a tab of its own, which shows what it writes and then has a shell in the machine.
    fn init(&mut self, name: &str, script: String) {
        self.open_new(Shell::machine(name), "", Some(&Task::Init(script)));
    }

    pub fn vms_key(&mut self, event_loop: &ActiveEventLoop, field: Field, key: &Key, command: bool) {
        match (key, field) {
            (Key::Named(NamedKey::Escape), Field::Name | Field::User) => self.on_vms(event_loop, Order::Plan(None)),
            (Key::Named(NamedKey::Escape), Field::Port) => self.on_vms(event_loop, Order::Type(None)),
            (Key::Named(NamedKey::Enter), Field::Name | Field::User) => self.on_vms(event_loop, Order::Make),
            (Key::Named(NamedKey::Tab), Field::Name) => self.vms.typing = Some(Field::User),
            (Key::Named(NamedKey::Tab), Field::User) => self.vms.typing = Some(Field::Name),
            (Key::Named(NamedKey::Enter), Field::Port) => self.on_vms(event_loop, Order::AddPort),
            _ => self.vms.field().into_iter().for_each(|text| type_into(text, key, command)),
        }
        self.repaint_bar();
    }

    /// Hear what vm.exe says about the machine of a pane.
    pub fn hear_notice(&mut self, id: usize, notice: Notice) {
        let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) else { return };
        let text = notice.say(session.shell.name);
        if notice.event == "starting" {
            session.task = None;
        }
        if notice.outdated() && session.task.is_some() {
            self.update_vm(id);
        } else if notice.failed() {
            session.problem = text;
            session.show_end();
            if notice.code == NO_QEMU {
                self.vms.waiting.push(Later::Pane(id));
                self.ask_for_qemu(String::new());
            } else if let Some(Task::New(new)) = session.task.take() {
                self.vms.new.get_or_insert(new);
            }
        } else if notice.event == "warning" {
            self.vms.failed = Some(session.shell.name.into()).zip(text);
        } else if text.is_some() && !session.started {
            session.view.note = text;
        }
        self.dirty = true;
        if matches!(notice.event.as_str(), "starting" | "ready" | "init" | "done" | "error") {
            self.read_vms();
        }
    }

    pub fn hear_vms(&mut self, answer: Answer) {
        match answer {
            Answer::Machines(downloaded, about, Ok(all)) => {
                (self.vms.downloaded, self.vms.about) = (downloaded, about);
                for session in self.sessions.iter_mut().filter(|s| s.shell.is_machine()) {
                    let machine = all.iter().find(|machine| machine.name == session.shell.name);
                    session.drive = machine.map_or(String::new(), |machine| machine.drive.clone());
                }
                let gone = |name: &str| all.iter().all(|machine| machine.name != name);
                self.vms.shown.take_if(|name| gone(name));
                let default = self.settings.shell;
                let shell = if default.is_machine() && gone(default.name) { WSL } else { default };
                (self.vms.machines, self.vms.problem) = (Some(all), None);
                if shell != default {
                    self.change(Settings { shell, ..self.settings.clone() });
                }
            }
            Answer::Machines(downloaded, about, Err(problem)) => {
                (self.vms.downloaded, self.vms.about) = (downloaded, about);
                (self.vms.machines, self.vms.problem) = (None, Some(problem));
            }
            Answer::Ports(name, ports) if self.vms.shown.as_ref() == Some(&name) => match ports {
                Ok(ports) => self.vms.ports = Some(ports),
                Err(problem) => self.vms.failed = Some((name, problem)),
            },
            Answer::Ports(..) => {}
            Answer::Working(name, text) => {
                if name == ITSELF {
                    self.tell_waiting(&text);
                }
                self.vms
                    .work
                    .iter_mut()
                    .filter(|(machine, _)| *machine == name)
                    .for_each(|(_, now)| *now = text.clone());
            }
            // The user turned the machines off meanwhile.
            Answer::Done(..) | Answer::NoQemu | Answer::Updated(_) if !self.settings.vms => {}
            Answer::NoQemu => self.ask_for_qemu(String::new()),
            Answer::Downloaded(done, before) => {
                self.vms.work.retain(|(machine, _)| machine != ITSELF);
                let now = (self.settings.vms, self.settings.vm_program.clone());
                match done {
                    Err(why) => {
                        self.vms.failed = Some((ITSELF.into(), format!("下載 vm.exe 失敗：{why}")));
                        if self.asking.is_none() {
                            self.ask_for_vm(format!("下載失敗：{why}"));
                        }
                    }
                    Ok(()) if now != before => self.read_vms(),
                    Ok(()) if now == (true, String::new()) => self.vms_changed(),
                    Ok(()) => {
                        let settings = self.settings.clone();
                        self.change(Settings { vms: true, vm_program: String::new(), ..settings });
                    }
                }
            }
            Answer::Done(name, done, Later::Work(_, _, args)) if name == ITSELF => {
                self.vms.work.retain(|(machine, _)| *machine != name);
                let problem = done.err().and_then(|notice| no_qemu(&notice, args.last()?));
                self.stop_waiting(problem.as_deref());
                if let Some(problem) = problem {
                    self.ask_for_qemu(problem);
                }
                self.read_vms();
            }
            Answer::Switched(problem) => {
                self.vms.failed = problem.map(|why| (ITSELF.into(), why));
                self.read_vms();
            }
            Answer::Updated(done) => {
                self.vms.work.retain(|(machine, _)| machine != ITSELF);
                self.vms.newest = done.is_ok();
                let problem = not_updated(&done, !self.vms.waiting.is_empty());
                self.stop_waiting(problem.as_deref());
                if problem.is_some() {
                    self.vms.waiting.clear();
                }
                self.read_vms();
            }
            Answer::Done(name, done, again) => {
                self.vms.work.retain(|(machine, _)| *machine != name);
                match done {
                    Err(notice) if notice.code == "still on" => self.ask_to_cut(name),
                    Err(notice) if notice.code == NO_QEMU => {
                        self.vms.failed = Some(name.clone()).zip(notice.say(&name));
                        self.vms.waiting.push(again);
                        self.ask_for_qemu(String::new());
                    }
                    Err(notice) => self.vms.failed = Some(name.clone()).zip(notice.say(&name)),
                    Ok(()) => {}
                }
                self.read_vms();
            }
            Answer::Program(path) => {
                let vm_program = path.to_string_lossy().into_owned();
                self.change(Settings { vms: true, vm_program, ..self.settings.clone() });
            }
            Answer::Qemu(path, waiting) => {
                self.vms.waiting = waiting;
                self.set_qemu("正在檢查選的 QEMU…", qemu_at(&path).to_string_lossy().into_owned());
            }
            Answer::Script(path) => {
                if let Some(new) = &mut self.vms.new {
                    new.script = path.to_string_lossy().into_owned();
                }
            }
            Answer::Init(name, path) => self.init(&name, path.to_string_lossy().into_owned()),
        }
        self.repaint_bar();
    }
}

/// How much memory this computer has, in MB.
pub fn all_memory() -> u32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut memory =
            MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..unsafe { std::mem::zeroed() } };
        if unsafe { GlobalMemoryStatusEx(&mut memory) } != 0 {
            return (memory.ullTotalPhys >> 20) as u32;
        }
    }
    16 * 1024
}

pub fn all_cpus() -> u32 {
    thread::available_parallelism().map_or(1, |cpus| cpus.get() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_of_vm_are_read_and_other_text_is_not() {
        let dev = r#"[{"name":"dev","system":"debian","state":"running","cpus":2,"memoryMB":2048,"usedGB":4.5,"diskGB":20,"drive":"V:","resized":true,"init":"done"}]"#;
        let size = Size { cpus: 2, memory: 2048, disk: 20 };
        let machine = Machine {
            name: "dev".into(),
            system: "Debian".into(),
            power: Power::On,
            size,
            used: 4.5,
            drive: "V:".into(),
            resized: true,
            init: "done".into(),
        };
        assert_eq!(machines(dev), Some(vec![machine]));
        assert_eq!(machines(&dev.replace("running", "waiting for disk space")).unwrap()[0].power, Power::Full);
        assert_eq!(machines(&dev.replace(r#","init":"done""#, "")).unwrap()[0].init, "", "vm 0.3.2 does not say it");
        assert_eq!(machines("[]"), Some(Vec::new()));
        for other in ["", "NAME STATE", r#"{"name":"dev"}"#, r#"[{"name":"dev"}]"#, &dev.replace("dev", "$(x)")] {
            assert_eq!(machines(other), None, "{other}");
        }
        let port = Port { windows: 8080, machine: 80, problem: String::new(), added: true };
        assert_eq!(ports(r#"[{"windows":8080,"machine":80,"problem":"","added":true}]"#), Some(vec![port]));
    }

    #[test]
    fn a_notice_says_what_matters_to_the_user() {
        let say = |line: &str| Notice::read(line).say("dev");
        let downloading = |code: &str| say(&format!(r#"{{"event":"downloading","code":"{code}","percent":43}}"#));
        assert_eq!(downloading("arch").as_deref(), Some("正在下載 Arch… 43%"));
        assert_eq!(downloading("qemu").as_deref(), Some("正在下載 QEMU… 43%"));
        assert_eq!(downloading("vm").as_deref(), Some("正在下載 vm.exe… 43%"));
        let failed = |code: &str| say(&format!(r#"{{"event":"error","code":"{code}","text":"no network\nx"}}"#));
        assert_eq!(failed("download").as_deref(), Some("下載 Linux 失敗：no network"));
        assert_eq!(failed("qemu").as_deref(), Some("QEMU 沒有準備好：no network"));
        assert_eq!(failed("no qemu").as_deref(), Some("還沒有 QEMU"));
        assert_eq!(say(r#"{"event":"ready","text":"dev is ready"}"#), None);
        assert!(say(r#"{"event":"error","code":"memory","text":"x"}"#).unwrap().contains("記憶體不夠"));
        assert_eq!(say(r#"{"event":"error","text":"one\ntwo"}"#).as_deref(), Some("one"));
        let other = Notice::read("ssh: something");
        assert_eq!((other.failed(), other.say("dev").as_deref()), (true, Some("ssh: something")));
    }

    #[test]
    fn a_script_runs_before_the_shell_and_again_without_its_name() {
        let args = |script: &str| {
            let command = shell("dev", "", Some(&Task::Init(script.into())));
            command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        assert_eq!(args(r"D:\a b\init.sh")[..5], ["--json", "init", "dev", r"D:\a b\init.sh", "--"]);
        assert_eq!(args("")[..4], ["--json", "init", "dev", "--"]);
    }

    #[test]
    fn qemu_is_only_asked_for_if_vm_says_that_it_has_none() {
        assert!(lacks_qemu(r#"{"path":""}"#));
        for other in [r#"{"path":"C:\\qemu"}"#, "{}", "", "unknown command"] {
            assert!(!lacks_qemu(other), "{other}");
        }
    }

    #[test]
    fn the_user_is_told_what_is_wrong_with_their_qemu() {
        let notice = |code: &str| Notice {
            code: code.into(),
            text: "it has no qemu-img.exe\nx".into(),
            ..Notice::read(r#"{"event":"error"}"#)
        };
        let said = |told: &str| no_qemu(&notice("qemu"), told).unwrap();
        assert_eq!(said("download"), "下載 QEMU 失敗：it has no qemu-img.exe");
        assert!(said("other.ZIP").contains("zip 壞了") && !said("other.ZIP").contains("qemu-img"));
        assert!(said("my qemu").contains("資料夾") && said("my qemu").ends_with("qemu-img.exe"));
        assert_eq!(no_qemu(&notice("other"), "download").as_deref(), Some("it has no qemu-img.exe"));
    }

    #[test]
    fn a_vm_that_does_not_know_a_new_machine_is_updated_once() {
        let outdated = |line: &str| Notice::read(line).outdated();
        assert!(outdated(r#"{"event":"error","text":"usage"}"#));
        assert!(!outdated(r#"{"event":"error","code":"download","text":"no network"}"#));

        assert_eq!(not_updated(&Ok(true), true), None);
        let same = not_updated(&Ok(false), true);
        assert!(same.is_some_and(|why| why.contains("還沒有新版本")), "it would be tried again and again");
        assert_eq!(not_updated(&Ok(false), false), None, "the user only wanted to know");
        let failed = |needed| not_updated(&Err("no network".into()), needed).unwrap();
        assert!(failed(true).contains("太舊") && failed(true).ends_with("更新失敗：no network"));
        assert_eq!(failed(false), "更新失敗：no network");
    }

    #[test]
    fn what_went_wrong_is_gone_when_the_user_gives_up() {
        for (name, stays) in [(ITSELF, false), ("dev", true)] {
            let mut vms = Vms { waiting: vec![Later::Pane(3)], ..Vms::default() };
            vms.failed = Some((name.into(), "下載失敗".into()));
            vms.give_up();
            assert_eq!((vms.waiting.len(), vms.failed.is_some()), (0, stays), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn qemu_is_the_folder_of_its_program_or_a_zip() {
        for (chosen, told) in [
            (r"C:\my qemu\qemu-system-x86_64.exe", r"C:\my qemu"),
            (r"D:\qemu-11.2.0-1-windows-amd64.zip", r"D:\qemu-11.2.0-1-windows-amd64.zip"),
            (r"D:\QEMU.ZIP", r"D:\QEMU.ZIP"),
        ] {
            assert_eq!(qemu_at(Path::new(chosen)), Path::new(told));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_vm_says_its_version_unless_it_is_too_old() {
        let folder = std::env::temp_dir().join(format!("vditerm-versions-{}", std::process::id()));
        let program = |name: &str, does: &str| {
            let path = folder.join(name);
            // Not written by this program: another test could start something while it is still open for that, and then
            // it cannot be run.
            let make = r#"mkdir -p "${1%/*}"; printf '#!/bin/sh\n%s\n' "$2" >"$1"; chmod +x "$1""#;
            let made = Command::new("sh").args(["-c", make, "sh"]).arg(&path).arg(does).status();
            assert!(made.unwrap().success());
            about(&path)
        };
        let says = |json: &str| format!(r#"[ "$*" = "--json version" ] && echo '{json}'"#);
        let about_it = |version: &str, updates| Some(About { version: version.into(), updates });
        let off = program("off", &says(r#"{"version":"0.4.0","updates":false}"#));
        assert_eq!(off, about_it("0.4.0", Some(false)));
        assert_eq!(program("older", &says(r#"{"version":"0.2.0"}"#)), about_it("0.2.0", None));
        assert_eq!(program("oldest", "echo usage >&2; exit 2"), Some(About::default()));
        assert_eq!(about(&folder.join("none")), None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_pane_waits_only_while_qemu_is_on_its_way() {
        let mut vms = Vms { waiting: vec![Later::Pane(3)], ..Vms::default() };
        assert!(!vms.waits(3), "the user can close it");
        vms.work = vec![(ITSELF.into(), "正在下載 QEMU… 1%".into())];
        assert!(vms.waits(3) && !vms.waits(4));
    }

    #[test]
    fn a_port_is_one_number_or_two() {
        let wanted = |text: &str| Vms { port: text.into(), ..Vms::default() }.wanted_port();
        assert_eq!(wanted("3000").as_deref(), Some("3000:3000"));
        assert_eq!(wanted(" 8080 : 80 ").as_deref(), Some("8080:80"));
        assert_eq!(wanted("8080：80").as_deref(), Some("8080:80"), "typed with an input method for Chinese");
        for wrong in ["", "0", "80:", "a", "70000", "1:2:3"] {
            assert_eq!(wanted(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_new_machine_is_called_like_its_system_or_the_next_number() {
        let mut vms = Vms::default();
        for expected in ["ubuntu", "ubuntu-2", "ubuntu-3"] {
            assert_eq!(vms.free_name(), expected);
            let size = New::default().size;
            let new = Machine {
                name: expected.into(),
                system: "Ubuntu".into(),
                power: Power::Off,
                size,
                used: 1.0,
                drive: String::new(),
                resized: false,
                init: String::new(),
            };
            vms.machines.get_or_insert_default().push(new);
        }
        vms.new = Some(New { system: "debian", ..New::default() });
        assert_eq!(vms.free_name(), "debian");
    }

    #[test]
    fn a_new_machine_is_made_with_its_sizes_and_script() {
        let size = Size { cpus: 4, memory: 1536, disk: 30 };
        let mut new = New { name: "work".into(), size, ..New::default() };
        assert_eq!(new.args().join(" "), "new work --os ubuntu --user dev --cpu 4 --mem 1536M --disk 30G --");
        (new.user, new.script) = ("me".into(), r"C:\my script.sh".into());
        assert_eq!(new.args()[4..6], ["--user", "me"]);
        assert_eq!(new.args()[12..], ["--init", r"C:\my script.sh", "--"]);
    }
}
