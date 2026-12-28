//! The virtual machines of vm.exe, which is a program of its own. Everything here asks that program, in threads,
//! because a machine takes its time.

use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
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
use crate::{App, Then, save, type_into};

/// In MB, of a new machine. A smaller one cannot start.
pub const LEAST_MEMORY: u32 = 512;
/// In GB, of a new machine.
pub const LEAST_DISK: u32 = 5;
pub const LARGEST_DISK: u32 = 1000;

static PROGRAM: RwLock<PathBuf> = RwLock::new(PathBuf::new());

pub fn program() -> PathBuf {
    PROGRAM.read().unwrap().clone()
}

/// Use the program that the user chose, or the one next to ours.
pub fn use_program(settings: &Settings) {
    let chosen = PathBuf::from(&settings.vm_program);
    let beside = || std::env::current_exe().map(|own| own.with_file_name("vm.exe")).unwrap_or_default();
    *PROGRAM.write().unwrap() = if settings.vm_program.is_empty() { beside() } else { chosen };
}

fn command() -> Command {
    let mut command = Command::new(program());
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
    let mut command = command();
    command.args(["run", machine]).args(args);
    command
}

/// Starts the machine, and makes it first if it is new. Does not say yet what to run there.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn shell(machine: &str, folder: &str, new: Option<&New>) -> Command {
    let mut command = command();
    match new {
        Some(new) => command.args(new.args()),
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
    pub power: Power,
    pub size: Size,
    /// How much of the disk is in use, in GB.
    pub used: f64,
    /// The drive that it is for Windows, or nothing.
    pub drive: String,
    /// Whether it gets its new CPUs or memory when it starts again.
    pub resized: bool,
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
            power,
            size: Size { cpus: number("cpus")?, memory: number("memoryMB")?, disk: number("diskGB")? },
            used: m["usedGB"].as_f64()?,
            drive: m["drive"].as_str()?.into(),
            resized: m["resized"].as_bool()?,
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

    /// What to tell the user about it, if anything.
    pub fn say(&self, machine: &str) -> Option<String> {
        let first = self.text.lines().next().unwrap_or_default();
        Some(match (self.event.as_str(), self.code.as_str()) {
            ("downloading", _) => format!("正在下載 Ubuntu… {}%", self.percent),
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
            ("error", "missing") => format!("沒有 {machine} 這台虛擬機"),
            ("error", "exists") => format!("已經有 {machine} 這台虛擬機"),
            ("error", "busy") => format!("別的 vm 指令一直在用 {machine}"),
            ("error", "download") => format!("下載 Ubuntu 失敗：{first}"),
            ("error", "init") => format!("初始化腳本失敗，{machine} 還留著：{first}"),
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
    let child = command().args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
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
    Machines(Result<Vec<Machine>, String>),
    Ports(String, Result<Vec<Port>, String>),
    /// How far it is with a machine.
    Working(String, String),
    /// It is done with a machine.
    Done(String, Result<(), Notice>),
    /// The user chose vm.exe, or the script for a new machine.
    Program(PathBuf),
    Script(PathBuf),
}

/// A machine that is not there yet.
#[derive(Clone, Debug, PartialEq)]
pub struct New {
    pub name: String,
    pub size: Size,
    /// Sets it up. Empty for none.
    pub script: String,
}

impl Default for New {
    fn default() -> Self {
        Self { name: String::new(), size: Size { cpus: 2, memory: 2048, disk: 20 }, script: String::new() }
    }
}

impl New {
    #[cfg_attr(not(windows), allow(dead_code))]
    fn args(&self) -> Vec<String> {
        let script = (!self.script.is_empty()).then(|| ["--init".into(), self.script.clone()]);
        let start = ["new".into(), self.name.clone()].into_iter().chain(self.size.args());
        start.chain(script.into_iter().flatten()).chain(["--".into()]).collect()
    }
}

/// The text that the user is typing about machines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Name,
    Port,
}

/// What the user wants with the machines.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Refresh,
    /// Choose where vm.exe is.
    Program,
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
    Make,
    Type(Option<Field>),
    AddPort,
    RemovePort(u16),
}

/// What is known about the machines, and what the user is doing with them.
#[derive(Default)]
pub struct Vms {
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
}

impl Vms {
    pub fn list(&self) -> &[Machine] {
        self.machines.as_deref().unwrap_or_default()
    }

    pub fn find(&self, name: &str) -> Option<&Machine> {
        self.list().iter().find(|machine| machine.name == name)
    }

    pub fn work(&self, name: &str) -> Option<&str> {
        self.work.iter().find(|(machine, _)| machine == name).map(|(_, text)| text.as_str())
    }

    pub fn field(&mut self) -> Option<&mut String> {
        match self.typing? {
            Field::Name => self.new.as_mut().map(|new| &mut new.name),
            Field::Port => Some(&mut self.port),
        }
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
            tell(Answer::Machines(all.and_then(|json| machines(&json).ok_or_else(|| OLD.into()))));
            if let Some(name) = shown {
                let all = ask(&["port".into(), name.clone()], drop).map_err(|e| e.say(&name).unwrap_or_default());
                tell(Answer::Ports(name, all.map(|json| ports(&json).unwrap_or_default())));
            }
        });
    }

    /// Let vm.exe do something with a machine, and say meanwhile what that is.
    fn work_on(&mut self, name: &str, what: &str, args: Vec<String>) {
        self.vms.work.retain(|(machine, _)| machine != name);
        self.vms.work.push((name.into(), what.into()));
        self.vms.failed = None;
        let name = String::from(name);
        self.vms_thread(move |tell| {
            let hear = |notice: Notice| {
                if let Some(text) = notice.say(&name) {
                    tell(Answer::Working(name.clone(), text));
                }
            };
            let done = ask(&args, hear);
            tell(Answer::Done(name.clone(), done.map(drop)));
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
    }

    pub fn on_vms(&mut self, event_loop: &ActiveEventLoop, order: Order) {
        let vms = &mut self.vms;
        match order {
            Order::Refresh => self.read_vms(),
            Order::Program => self.choose_file("選擇 vm.exe", "vm.exe\0vm*.exe\0", Answer::Program),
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
                let text = "虛擬機和裡面所有的檔案都會刪掉，沒有辦法復原。".into();
                self.ask(Question { title, text, yes: "刪除" }, Then::Delete(name));
            }
            Order::Think(size) => vms.size = Some(size),
            Order::Resize => {
                if let Some((name, size)) = vms.shown.clone().zip(vms.size.take()) {
                    let args = ["set".into(), name.clone()].into_iter().chain(size.args()).collect();
                    self.work_on(&name, "正在調整…", args);
                }
            }
            Order::Plan(new) => {
                vms.typing = new.is_some().then_some(Field::Name);
                vms.new = new;
            }
            Order::Script => self.choose_file("選擇初始化腳本", "bash 腳本\0*.sh\0所有檔案\0*.*\0", Answer::Script),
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

    fn choose_file(&self, title: &'static str, kinds: &'static str, answer: fn(PathBuf) -> Answer) {
        if let Some(gui) = &self.gui {
            let app = self.proxy.clone();
            save::choose(&gui.window, title, kinds, move |path| drop(app.send_event(Message::Vms(answer(path)))));
        }
    }

    fn ask_to_cut(&mut self, name: String) {
        let title = format!("要強制關掉 {name} 嗎？");
        let text = "像直接拔掉電源，裡面還沒存的東西會不見。".into();
        self.ask(Question { title, text, yes: "強制關機" }, Then::Cut(name));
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
        let Some(new) = self.vms.new.clone() else { return };
        if new.name.is_empty() || self.vms.name_problem().is_some() {
            return;
        }
        (self.vms.new, self.vms.typing) = (None, None);
        self.open_new(Shell::machine(&new.name), "", Some(&new));
    }

    pub fn vms_key(&mut self, event_loop: &ActiveEventLoop, field: Field, key: &Key, command: bool) {
        match (key, field) {
            (Key::Named(NamedKey::Escape), Field::Name) => self.on_vms(event_loop, Order::Plan(None)),
            (Key::Named(NamedKey::Escape), Field::Port) => self.on_vms(event_loop, Order::Type(None)),
            (Key::Named(NamedKey::Enter), Field::Name) => self.on_vms(event_loop, Order::Make),
            (Key::Named(NamedKey::Enter), Field::Port) => self.on_vms(event_loop, Order::AddPort),
            _ => self.vms.field().into_iter().for_each(|text| type_into(text, key, command)),
        }
        self.repaint_bar();
    }

    /// Hear what vm.exe says about the machine of a pane.
    pub fn hear_notice(&mut self, id: usize, notice: Notice) {
        let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) else { return };
        let text = notice.say(session.shell.name);
        if notice.failed() {
            session.problem = text;
            session.show_end();
        } else if notice.event == "warning" {
            self.vms.failed = Some(session.shell.name.into()).zip(text);
        } else if text.is_some() && !session.started {
            session.view.note = text;
        }
        self.dirty = true;
        if matches!(notice.event.as_str(), "starting" | "ready" | "error") {
            self.read_vms();
        }
    }

    pub fn hear_vms(&mut self, answer: Answer) {
        match answer {
            Answer::Machines(Ok(all)) => {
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
            Answer::Machines(Err(problem)) => (self.vms.machines, self.vms.problem) = (None, Some(problem)),
            Answer::Ports(name, ports) if self.vms.shown.as_ref() == Some(&name) => match ports {
                Ok(ports) => self.vms.ports = Some(ports),
                Err(problem) => self.vms.failed = Some((name, problem)),
            },
            Answer::Ports(..) => {}
            Answer::Working(name, text) => {
                self.vms
                    .work
                    .iter_mut()
                    .filter(|(machine, _)| *machine == name)
                    .for_each(|(_, now)| *now = text.clone());
            }
            Answer::Done(name, done) => {
                self.vms.work.retain(|(machine, _)| *machine != name);
                match done {
                    Err(notice) if notice.code == "still on" => self.ask_to_cut(name),
                    Err(notice) => self.vms.failed = Some(name.clone()).zip(notice.say(&name)),
                    Ok(()) => {}
                }
                self.read_vms();
            }
            Answer::Program(path) => {
                let vm_program = path.to_string_lossy().into_owned();
                self.change(Settings { vm_program, ..self.settings.clone() });
            }
            Answer::Script(path) => {
                if let Some(new) = &mut self.vms.new {
                    new.script = path.to_string_lossy().into_owned();
                }
            }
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
        let dev = r#"[{"name":"dev","state":"running","cpus":2,"memoryMB":2048,"usedGB":4.5,"diskGB":20,"drive":"V:","resized":true}]"#;
        let size = Size { cpus: 2, memory: 2048, disk: 20 };
        let machine =
            Machine { name: "dev".into(), power: Power::On, size, used: 4.5, drive: "V:".into(), resized: true };
        assert_eq!(machines(dev), Some(vec![machine]));
        assert_eq!(machines(&dev.replace("running", "waiting for disk space")).unwrap()[0].power, Power::Full);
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
        assert_eq!(say(r#"{"event":"downloading","percent":43,"text":"x"}"#).as_deref(), Some("正在下載 Ubuntu… 43%"));
        assert_eq!(say(r#"{"event":"ready","text":"dev is ready"}"#), None);
        assert!(say(r#"{"event":"error","code":"memory","text":"x"}"#).unwrap().contains("記憶體不夠"));
        assert_eq!(say(r#"{"event":"error","text":"one\ntwo"}"#).as_deref(), Some("one"));
        let other = Notice::read("ssh: something");
        assert_eq!((other.failed(), other.say("dev").as_deref()), (true, Some("ssh: something")));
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
    fn a_new_machine_is_made_with_its_sizes_and_script() {
        let size = Size { cpus: 4, memory: 1536, disk: 30 };
        let mut new = New { name: "dev".into(), size, script: String::new() };
        assert_eq!(new.args().join(" "), "new dev --cpu 4 --mem 1536M --disk 30G --");
        new.script = r"C:\my script.sh".into();
        assert_eq!(new.args()[8..], ["--init", r"C:\my script.sh", "--"]);
    }
}
