//! The virtual machines, at the right of the window.

use super::*;
use crate::vms::{
    About, Field, ITSELF, LARGEST_DISK, LEAST_DISK, LEAST_MEMORY, Machine, New, Port, Power, SYSTEMS, Size, USER,
    all_cpus, all_memory,
};

const INSIDE: f32 = 12.0;
const LINE: f32 = 20.0;
/// The names of the numbers, left of them.
const NAMES: f32 = 64.0;
/// The name of the form for a new machine. No machine can have it.
const FORM: &str = "";

pub fn show(ui: &mut Ui, area: Rect, shown: &Shown, scroll: &mut (f32, f32), field: &mut Rect) -> Option<Action> {
    let (theme, vms) = (shown.settings.theme, shown.vms);
    let mut order = None;
    let title = ("虛擬機", "關閉面板".into(), Some(with_keys("回到設定", shown.settings, Command::Settings)));
    let left = panel(ui, area, title, theme, scroll, |ui| {
        if vms.problem.is_some() {
            order = programs(ui, shown);
            return None;
        }
        news(ui, vms);
        let Some(machines) = &vms.machines else {
            note(ui, 0.0, "正在讀取…", MUTED);
            return None;
        };
        let open = (vms.shown.clone(), vms.new.is_some());
        let before = ui.data_mut(|data| {
            let last = data.get_temp_mut_or_default::<(Option<String>, bool)>(id(FORM, "open"));
            std::mem::replace(last, open.clone())
        });
        let mut opened = None;
        if machines.is_empty() && vms.new.is_none() {
            note(ui, 0.0, "還沒有虛擬機。", MUTED);
        }
        for machine in machines {
            let at = card(ui, theme, |ui| describe(ui, shown, machine, field, &mut order));
            if before.0 != open.0 && open.0.as_ref() == Some(&machine.name) {
                opened = Some(at);
            }
        }
        if let Some(new) = &vms.new {
            let at = card(ui, theme, |ui| form(ui, shown, new, field, &mut order));
            if !before.1 {
                opened = Some(at);
            }
        } else {
            let at = row(ui, ROW);
            if offer(ui, theme, id(FORM, "新增"), at, "新增虛擬機", false, true) {
                order = Some(Order::Plan(Some(New::default())));
            }
        }
        opened
    });
    left.or(order.map(Action::Vm))
}

/// Which vm.exe is in use, and what else could be: the one that VDITerm downloads, or one of the user.
pub fn programs(ui: &mut Ui, shown: &Shown) -> Option<Order> {
    let (theme, vms, chosen) = (shown.settings.theme, shown.vms, !shown.settings.vm_program.is_empty());
    let mut order = None;
    match &vms.problem {
        Some(problem) => note(ui, 0.0, problem, WRONG),
        None if vms.machines.is_none() => {
            note(ui, 0.0, "正在讀取…", MUTED);
            return None;
        }
        None => {}
    }
    let [left, right] = halves(row(ui, ROW), GAP);
    let (text, ours, usable) = match (vms.downloaded, chosen) {
        (true, true) => ("改用下載的", false, true),
        (true, false) => ("下載的 vm.exe", true, true),
        (false, _) => ("下載 vm.exe", false, vms.work(ITSELF).is_none()),
    };
    if offer(ui, theme, id(FORM, "下載"), left, text, ours, usable) && !ours {
        order = Some(Order::Download);
    }
    let text = if chosen { "自己選的 vm.exe" } else { "設定 vm.exe 路徑" };
    if offer(ui, theme, id(FORM, "路徑"), right, text, chosen, true) {
        order = Some(Order::Program);
    }
    if chosen {
        let at = row(ui, LINE);
        write_end(ui, at, &shown.settings.vm_program, MUTED);
    }
    if let Some(About { version, updates }) = &vms.about {
        let [left, right] = halves(row(ui, ROW), GAP);
        if let Some(on) = *updates {
            ui.painter().rect_filled(left, ROUND, color(theme.background));
            let value = Some(if on { "開" } else { "關" });
            if button_as(ui, id(FORM, "自動更新"), left, "自動更新", value, on, hover_color(theme)).clicked() {
                order = Some(Order::Updates(!on));
            }
        }
        if offer(ui, theme, id(FORM, "檢查更新"), right, "檢查更新", false, vms.work(ITSELF).is_none()) {
            order = Some(Order::Update);
        }
        let newest = if vms.newest { "，已經是最新版" } else { "" };
        if !version.is_empty() {
            note(ui, 0.0, &format!("vm.exe 版本 {version}{newest}"), MUTED);
        }
        note(ui, 0.0, "自動更新只在有虛擬機開著時檢查，每天一次。", MUTED);
        note(ui, 0.0, "更新後，開著的虛擬機要關機再開才會用新版。", MUTED);
    }
    news(ui, vms);
    order
}

/// What is being done to vm.exe itself, or went wrong with that. Returns whether there is anything.
pub fn news(ui: &mut Ui, vms: &Vms) -> bool {
    let failed = vms.failed.as_ref().filter(|(name, _)| name == ITSELF).map(|(_, text)| (text.as_str(), WRONG));
    let news = vms.work(ITSELF).map(|text| (text, BRIGHT)).or(failed);
    news.into_iter().for_each(|(text, color)| note(ui, 0.0, text, color));
    news.is_some()
}

pub fn id(machine: &str, what: &str) -> Id {
    Id::new(("machine", machine, what))
}

fn card(ui: &mut Ui, theme: &Theme, content: impl FnOnce(&mut Ui)) -> Rect {
    let behind = ui.painter().add(Shape::Noop);
    let top = ui.cursor().top();
    ui.add_space(GAP);
    content(ui);
    ui.add_space(GAP);
    let area = Rect::from_x_y_ranges(row(ui, 0.0).x_range(), top..=ui.cursor().top() - GAP);
    ui.painter().set(behind, Shape::rect_filled(area, 8.0, color(theme.background)));
    ui.add_space(GAP);
    area
}

/// Room for the next line of a card.
fn line(ui: &mut Ui, height: f32) -> Rect {
    row(ui, height).shrink2(vec2(INSIDE, 0.0))
}

/// Text that goes on in the next line if it is too long.
fn note(ui: &mut Ui, inside: f32, text: &str, color: Color32) {
    let text = ui.painter().layout(text.into(), regular(), color, PANEL - 40.0 - 2.0 * inside);
    let at = row(ui, text.size().y.max(LINE));
    ui.painter().galley(at.min + vec2(inside, 0.0), text, color);
}

fn act(ui: &mut Ui, theme: &Theme, id: Id, at: Rect, text: &str, usable: bool) -> bool {
    ui.painter().rect_filled(at, ROUND, strip_color(theme));
    if !usable {
        ui.painter().text(at.center(), Align2::CENTER_CENTER, text, regular(), DIM);
    }
    usable && button_as(ui, id, at, text, None, false, hover_color(theme)).clicked()
}

fn columns<const N: usize>(row: Rect) -> [Rect; N] {
    let width = (row.width() + GAP) / N as f32;
    std::array::from_fn(|i| Rect::from_min_size(row.min + vec2(i as f32 * width, 0.0), vec2(width - GAP, row.height())))
}

fn gigabytes(memory: u32) -> String {
    format!("{} GB", memory as f32 / 1024.0)
}

fn describe(ui: &mut Ui, shown: &Shown, machine: &Machine, field: &mut Rect, order: &mut Option<Order>) {
    let (theme, vms) = (shown.settings.theme, shown.vms);
    let Machine { name, system, power, size, used, init, .. } = machine;
    let (on, open) = (*power != Power::Off, vms.shown.as_ref() == Some(name));

    let at = line(ui, 24.0);
    let middle = at.left_center() + vec2(5.0, 0.0);
    let state = match power {
        Power::Off => None,
        Power::On => mark(State::Done),
        Power::Full => mark(State::Blocked),
    };
    ui.painter().add(match state {
        Some((draw, _)) => draw(middle),
        None => Shape::circle_stroke(middle, 3.5, Stroke::new(1.5_f32, MUTED)),
    });
    let bold = FontId::new(TEXT, FontFamily::Name("bold".into()));
    let state = ui.painter().text(at.right_center(), Align2::RIGHT_CENTER, power.name(), regular(), MUTED);
    let room = ui.painter().with_clip_rect(at.with_max_x(state.left() - GAP).intersect(ui.clip_rect()));
    room.text(at.left_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, name, bold, BRIGHT);
    let work = vms.work(name);
    if let Some(work) = work {
        note(ui, INSIDE, work, BRIGHT);
    } else {
        let Size { cpus, memory, disk } = *size;
        let about = format!("{system} · {cpus} CPU · {} · 硬碟 {used:.1}／{disk} GB", gigabytes(memory));
        note(ui, INSIDE, &about, MUTED);
        match init.as_str() {
            "running" => note(ui, INSIDE, "正在執行初始化腳本…", BRIGHT),
            "unfinished" => note(ui, INSIDE, "初始化腳本沒有做完。", WRONG),
            _ => {}
        }
        if let Some((_, problem)) = vms.failed.as_ref().filter(|(machine, _)| machine == name) {
            note(ui, INSIDE, problem, WRONG);
        }
    }

    let [first, second, third] = columns(line(ui, ROW));
    if act(ui, theme, id(name, "打開"), first, "打開", true) {
        *order = Some(Order::Open(name.clone()));
    }
    let (text, wanted) =
        if on { ("關機", Order::Stop(name.clone())) } else { ("開機", Order::Start(name.clone())) };
    if act(ui, theme, id(name, text), second, text, work.is_none()) {
        *order = Some(wanted);
    }
    if act(ui, theme, id(name, "調整"), third, if open { "收起" } else { "調整" }, true) {
        *order = Some(Order::Show(name.clone()));
    }
    let idle = work.is_none() && init != "running";
    let rerun = |ui: &mut Ui, at| act(ui, theme, id(name, "重跑初始化"), at, "重跑初始化", idle);
    if init == "unfinished" {
        let at = line(ui, ROW);
        if rerun(ui, at) {
            *order = Some(Order::InitAgain(name.clone()));
        }
    }
    if !open {
        return;
    }

    ui.add_space(GAP);
    let mut wanted = vms.size.unwrap_or(*size);
    numbers(ui, theme, name, &mut wanted, size.disk);
    if wanted != vms.size.unwrap_or(*size) {
        *order = Some(Order::Think(wanted));
    }
    let later = "CPU 和記憶體在下次開機時生效。";
    if wanted != *size {
        if on && (wanted.cpus, wanted.memory) != (size.cpus, size.memory) {
            note(ui, INSIDE, later, MUTED);
        }
        if wanted.disk != size.disk {
            note(ui, INSIDE, "硬碟加大後不能再縮小。", MUTED);
        }
        let at = line(ui, ROW);
        if act(ui, theme, id(name, "套用"), at, "套用", work.is_none()) {
            *order = Some(Order::Resize);
        }
    } else if machine.resized {
        note(ui, INSIDE, later, MUTED);
    }

    let at = line(ui, 28.0);
    heading_at(ui, at, "在 Windows 的 localhost 可以連的 port");
    let again = Rect::from_center_size(at.right_center() - vec2(12.0, 0.0), Vec2::splat(24.0));
    let again = button_as(ui, id(name, REFRESH), again, REFRESH, None, false, hover_color(theme));
    hint(ui, &again, || "重新整理".into());
    if again.clicked() {
        *order = Some(Order::Refresh);
    }
    match vms.ports.as_deref() {
        None => note(ui, INSIDE, "正在讀取…", MUTED),
        Some([]) if on => note(ui, INSIDE, "裡面的程式開始監聽後，會自動出現在這裡。", MUTED),
        Some([]) => {}
        Some(ports) => ports.iter().for_each(|port| describe_port(ui, theme, name, port, work.is_none(), order)),
    }
    let at = line(ui, ROW);
    let add = at.with_min_x(at.right() - 72.0);
    let typed = (vms.port.as_str(), "例如 3000 或 8080:80");
    if entry(ui, shown, Field::Port, at.with_max_x(add.left() - GAP), typed, field) {
        *order = Some(Order::Type(Some(Field::Port)));
    }
    if act(ui, theme, id(name, "新增"), add, "新增", vms.add_port().is_some()) {
        *order = Some(Order::AddPort);
    }

    ui.add_space(GAP);
    let mut at = line(ui, ROW);
    if init == "done" {
        let [left, right] = columns(at);
        if rerun(ui, left) {
            *order = Some(Order::InitAgain(name.clone()));
        }
        at = right;
    }
    let text = if init.is_empty() { "執行初始化腳本" } else { "執行別的腳本" };
    if act(ui, theme, id(name, "執行初始化腳本"), at, text, idle) {
        *order = Some(Order::Init(name.clone()));
    }
    let [cut, delete] = columns(line(ui, ROW));
    if act(ui, theme, id(name, "強制關機"), cut, "強制關機", on) {
        *order = Some(Order::Cut(name.clone()));
    }
    if act(ui, theme, id(name, "刪除"), delete, "刪除", work.is_none()) {
        *order = Some(Order::Delete(name.clone()));
    }
}

fn describe_port(ui: &mut Ui, theme: &Theme, name: &str, port: &Port, usable: bool, order: &mut Option<Order>) {
    let &Port { windows, machine, ref problem, added } = port;
    let at = line(ui, 24.0);
    let to = if windows == machine { String::new() } else { format!(" → {machine}") };
    let color = if problem.is_empty() { BRIGHT } else { WRONG };
    ui.painter().text(at.left_center(), Align2::LEFT_CENTER, format!("{windows}{to}"), regular(), color);
    if !added {
        ui.painter().text(at.right_center(), Align2::RIGHT_CENTER, "自動", regular(), MUTED);
    } else if act(ui, theme, id(name, &format!("移除 {windows}")), at.with_min_x(at.right() - 56.0), "移除", usable)
    {
        *order = Some(Order::RemovePort(windows));
    }
    if problem == "in use or reserved on Windows" {
        note(ui, INSIDE, "Windows 上已經有程式在用這個 port。", WRONG);
    } else if !problem.is_empty() {
        note(ui, INSIDE, problem, WRONG);
    }
}

/// The CPUs, the memory and the disk of a machine. The disk can only grow.
fn numbers(ui: &mut Ui, theme: &Theme, machine: &str, size: &mut Size, least_disk: u32) {
    let (memory, disk) = (gigabytes(size.memory), format!("{} GB", size.disk));
    let by = |now: u32, small: u32, from: u32| if now < from { small } else { 2 * small };
    let (memory_by, disk_by) = (by(size.memory, 512, 4096), by(size.disk, 5, 40));
    let numbers: [(&str, String, Number); 3] = [
        ("CPU", format!("{} 核", size.cpus), (&mut size.cpus, 1, 1..=all_cpus())),
        ("記憶體", memory, (&mut size.memory, memory_by, LEAST_MEMORY..=all_memory())),
        ("硬碟", disk, (&mut size.disk, disk_by, least_disk..=LARGEST_DISK.max(least_disk))),
    ];
    for (name, shown, number) in numbers {
        let at = line(ui, ROW);
        ui.painter().text(at.left_center(), Align2::LEFT_CENTER, name, regular(), MUTED);
        let at = at.with_min_x(at.left() + NAMES);
        step(ui, theme, strip_color(theme), at, &format!("{machine} {name}"), &shown, number);
    }
}

/// A text field. Returns whether the user wants to type into it. `typed` is what is in it, and what to say if that is
/// nothing.
fn entry(ui: &mut Ui, shown: &Shown, this: Field, at: Rect, typed: (&str, &str), field: &mut Rect) -> bool {
    let theme = shown.settings.theme;
    let typing = shown.vms.typing == Some(this);
    let name = match this {
        Field::Name => "名稱",
        Field::User => "使用者",
        Field::Port => "port",
    };
    let response = ui.interact(at, id(FORM, name), Sense::click());
    if typing {
        *field = at;
        text_field(ui, at, theme);
    } else {
        ui.painter().rect_filled(at, ROUND, strip_color(theme));
    }
    let (text, preedit) = (typed.0, if typing { shown.preedit } else { "" });
    let end = if typing { "▏" } else { "" };
    let inside = at.shrink2(vec2(10.0, 0.0));
    if text.is_empty() && preedit.is_empty() {
        write_end(ui, inside, &format!("{end}{}", typed.1), MUTED);
    } else {
        write_end(ui, inside, &format!("{text}{preedit}{end}"), BRIGHT);
    }
    response.clicked()
}

fn form(ui: &mut Ui, shown: &Shown, new: &New, field: &mut Rect, order: &mut Option<Order>) {
    let (theme, vms) = (shown.settings.theme, shown.vms);
    let at = line(ui, 24.0);
    let bold = FontId::new(TEXT, FontFamily::Name("bold".into()));
    ui.painter().text(at.left_center(), Align2::LEFT_CENTER, "新的虛擬機", bold, BRIGHT);

    for some in SYSTEMS.chunks(3) {
        for (at, (system, name, ..)) in columns::<3>(line(ui, ROW)).into_iter().zip(some) {
            ui.painter().rect_filled(at, ROUND, strip_color(theme));
            if button_as(ui, id(FORM, name), at, name, None, *system == new.system, hover_color(theme)).clicked() {
                *order = Some(Order::Plan(Some(New { system, ..new.clone() })));
            }
        }
    }
    let fields = [
        (Field::Name, "名稱", &new.name, vms.free_name(), vms.name_problem()),
        (Field::User, "使用者", &new.user, USER.into(), vms.user_problem()),
    ];
    let right = fields.iter().all(|(.., problem)| problem.is_none());
    for (this, label, typed, otherwise, problem) in fields {
        let at = line(ui, ROW);
        ui.painter().text(at.left_center(), Align2::LEFT_CENTER, label, regular(), MUTED);
        if entry(ui, shown, this, at.with_min_x(at.left() + NAMES), (typed, &otherwise), field) {
            *order = Some(Order::Type(Some(this)));
        }
        if let Some(problem) = problem {
            note(ui, INSIDE, problem, WRONG);
        }
    }
    let mut size = new.size;
    numbers(ui, theme, FORM, &mut size, LEAST_DISK);
    if size != new.size {
        *order = Some(Order::Plan(Some(New { size, ..new.clone() })));
    }

    let at = line(ui, ROW);
    ui.painter().text(at.left_center(), Align2::LEFT_CENTER, "腳本", regular(), MUTED);
    let at = at.with_min_x(at.left() + NAMES);
    if new.script.is_empty() {
        if act(ui, theme, id(FORM, "腳本"), at, "選擇初始化腳本", true) {
            *order = Some(Order::Script);
        }
    } else {
        let remove = at.with_min_x(at.right() - 56.0);
        let name = new.script.rsplit(['\\', '/']).next().unwrap_or_default();
        write_end(ui, at.with_max_x(remove.left() - GAP), name, BRIGHT);
        if act(ui, theme, id(FORM, "移除腳本"), remove, "移除", true) {
            *order = Some(Order::Plan(Some(New { script: String::new(), ..new.clone() })));
        }
    }
    for (.., title, megabytes) in SYSTEMS.iter().filter(|(system, ..)| *system == new.system) {
        note(ui, INSIDE, &format!("{title}，第一次要下載約 {megabytes} MB。"), MUTED);
    }

    let [make, cancel] = columns(line(ui, ROW));
    if act(ui, theme, id(FORM, "建立"), make, "建立", right) {
        *order = Some(Order::Make);
    }
    if act(ui, theme, id(FORM, "取消"), cancel, "取消", true) {
        *order = Some(Order::Plan(None));
    }
}
