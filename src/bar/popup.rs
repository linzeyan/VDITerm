//! What opens over the terminal until the user chooses something or clicks elsewhere.

use super::*;
use crate::files::{Do, Row};
use crate::hosts::matching;

const EDGE: f32 = 4.0;
const RULE: f32 = 9.0;
/// How many computers are shown at once.
const HOSTS: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Popup {
    Menu,
    /// The computers to connect to.
    Hosts {
        filter: String,
        marked: usize,
        top: usize,
    },
    /// What to do with a file, where the user clicked.
    File(Row, Pos2),
}

impl Popup {
    /// Mark another computer, out of `count`.
    pub fn mark(&mut self, by: isize, count: usize) {
        if let Popup::Hosts { marked, top, .. } = self {
            *marked = marked.saturating_add_signed(by).min(count.saturating_sub(1));
            *top = (*top).min(*marked).max((*marked + 1).saturating_sub(HOSTS));
        }
    }
}

struct Entry<'a> {
    icon: &'a str,
    name: &'a str,
    keys: String,
    bold: bool,
    usable: bool,
    action: Action,
}

/// None is a rule between the others.
type Line<'a> = Option<Entry<'a>>;

/// Returns where it is, and what the user chose.
pub fn show(
    ui: &mut Ui,
    popup: &Popup,
    more: Rect,
    shown: &Shown,
    icons: &mut Icons,
    field: &mut Rect,
) -> (Rect, Option<Action>) {
    match popup {
        Popup::Menu => {
            let entry = |icon, name, command| {
                let keys = shown.settings.keys_of(command).map_or(String::new(), |keys| keys.to_string());
                let bold = name == shown.settings.shell.name;
                let usable = match command {
                    Command::Reopen => shown.reopen,
                    Command::Fold => shown.folds,
                    Command::Together => shown.split,
                    _ => true,
                };
                Some(Entry { icon, name, keys, bold, usable, action: Action::Run(command) })
            };
            let mut lines: Vec<_> =
                SHELLS.iter().enumerate().map(|(i, shell)| entry("", shell.name, Command::Open(i))).collect();
            lines.extend(shown.shells.iter().chain(&shown.settings.programs).map(|&shell| {
                Some(Entry {
                    icon: "",
                    name: shell.name,
                    keys: String::new(),
                    bold: shown.settings.shell == shell,
                    usable: true,
                    action: Action::Open(shell),
                })
            }));
            lines.extend(shown.vms.list().iter().map(|machine| {
                Some(Entry {
                    icon: MACHINE,
                    name: &machine.name,
                    keys: machine.power.name().into(),
                    bold: shown.settings.shell == Shell::machine(&machine.name),
                    usable: true,
                    action: Action::Open(Shell::machine(&machine.name)),
                })
            }));
            lines.push(entry(COMPUTER, "SSH 主機", Command::Hosts));
            if shown.settings.vms {
                let (icon, name, action) = (MACHINE, "管理虛擬機", Action::Show(Some(Panel::Machines)));
                lines.push(Some(Entry { icon, name, keys: String::new(), bold: false, usable: true, action }));
            }
            lines.extend([
                None,
                entry(UNDO, "重新打開分頁", Command::Reopen),
                entry(FOLDER, "檔案", Command::Files),
                entry(DOCK, "收合窗格", Command::Fold),
                entry(KEYBOARD, "同時輸入", Command::Together),
                entry(SAVE, "另存捲動紀錄", Command::Save),
                None,
                entry(GEAR, "設定", Command::Settings),
            ]);
            if matches!(shown.update, update::State::Installed(_)) {
                let (keys, action) = (String::new(), Action::Restart);
                lines.push(Some(Entry {
                    icon: REFRESH,
                    name: "重新啟動以更新",
                    keys,
                    bold: false,
                    usable: true,
                    action,
                }));
            }
            menu(ui, more.left_bottom() + vec2(-NEW, 2.0), lines, shown.settings.theme, icons)
        }
        Popup::File(Row { path, folder, .. }, at) => {
            let entry = |icon, name, usable, what| {
                Some(Entry { icon, name, keys: String::new(), bold: false, usable, action: Action::File(what) })
            };
            let path = || path.clone();
            let mut lines = vec![
                entry(PASTE, "貼上路徑", true, Do::Insert(path())),
                entry(COPY, "複製路徑", true, Do::Copy(path())),
                None,
            ];
            if *folder {
                lines.extend([
                    entry(ENTER, "cd 到這裡", !shown.busy, Do::Enter(path())),
                    entry(ADD, "在這裡開新分頁", true, Do::Tab(path())),
                    entry(FOLDER, "只看這個資料夾", true, Do::Root(path())),
                ]);
            }
            lines.push(entry(OPEN, "在檔案總管顯示", true, Do::Reveal(path())));
            menu(ui, *at, lines, shown.settings.theme, icons)
        }
        Popup::Hosts { filter, marked, top } => hosts(ui, shown, (filter, *marked, *top), field),
    }
}

fn sheet(ui: &mut Ui, area: Rect, theme: &Theme) {
    ui.interact(area, Id::new("popup"), Sense::click_and_drag());
    let shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(110) };
    ui.painter().add(shadow.as_shape(area, 8.0));
    let edge = Stroke::new(1.0_f32, hover_color(theme));
    ui.painter().rect(area, 8.0, strip_color(theme), edge, StrokeKind::Inside);
}

fn menu(ui: &mut Ui, at: Pos2, lines: Vec<Line>, theme: &Theme, icons: &mut Icons) -> (Rect, Option<Action>) {
    let height = |line: &Line| if line.is_none() { RULE } else { ROW };
    let size = vec2(MENU, lines.iter().map(height).sum::<f32>() + 2.0 * EDGE);
    let window = ui.ctx().content_rect();
    let area = Rect::from_min_size(at.min(window.max - size - Vec2::splat(EDGE)).max(Pos2::ZERO), size);
    sheet(ui, area, theme);
    let (mut chosen, mut y) = (None, area.top() + EDGE);
    for line in lines {
        let high = height(&line);
        let at = Rect::from_min_size(pos2(area.left(), y), vec2(MENU, high)).shrink2(vec2(EDGE, 0.0));
        y += high;
        let Some(Entry { icon, name, keys, bold, usable, action }) = line else {
            ui.painter().hline(area.x_range(), at.center().y, Stroke::new(1.0_f32, hover_color(theme)));
            continue;
        };
        let shell = match action {
            Action::Run(Command::Open(shell)) => Some(SHELLS[shell]),
            Action::Open(shell) => Some(shell).filter(|shell| !shell.is_machine()),
            _ => None,
        };
        let id = menu_id(shell.filter(Shell::is_chosen).map_or(name, |shell| shell.program));
        let response = ui.interact(at, id, Sense::click());
        if response.contains_pointer() && usable {
            ui.painter().rect_filled(at, ROUND, pointed_color(&response, hover_color(theme)));
        }
        let (color, faint) = if usable { (BRIGHT, MUTED) } else { (DIM, DIM) };
        let center = at.left_center() + vec2(20.0, 0.0);
        if let Some(shell) = shell {
            draw_icon(ui, icons, shell, center);
        }
        ui.painter().text(center, Align2::CENTER_CENTER, icon, FontId::proportional(ICON), color);
        let font = if bold { FontId::new(TEXT, FontFamily::Name("bold".into())) } else { regular() };
        let inside = at.with_max_x(at.right() - 12.0);
        let name_at = at.left_center() + vec2(40.0, 0.0);
        ui.painter().with_clip_rect(inside).text(name_at, Align2::LEFT_CENTER, name, font, color);
        ui.painter().text(inside.right_center(), Align2::RIGHT_CENTER, keys, regular(), faint);
        if response.clicked() && usable {
            chosen = Some(action);
        }
    }
    (area, chosen)
}

pub fn menu_id(name: &str) -> Id {
    Id::new(("menu", name))
}

fn hosts(
    ui: &mut Ui,
    shown: &Shown,
    (filter, marked, top): (&str, usize, usize),
    field: &mut Rect,
) -> (Rect, Option<Action>) {
    let (theme, window) = (shown.settings.theme, ui.ctx().content_rect());
    let names = matching(shown.hosts.unwrap_or_default(), filter);
    let marked = marked.min(names.len().saturating_sub(1));
    let top = top.min(marked);
    let size = vec2(FIND, ROW * (names.len().clamp(1, HOSTS) + 1) as f32 + 3.0 * EDGE);
    let area = Rect::from_min_size(pos2((window.center().x - FIND / 2.0).max(0.0), HEIGHT + 8.0), size);
    sheet(ui, area, theme);
    let inside = area.shrink(EDGE);
    *field = inside.with_max_y(inside.top() + ROW);
    text_field(ui, *field, theme);
    ui.painter().text(field.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, SEARCH, regular(), MUTED);
    let count = ui.painter().text(
        field.right_center() - vec2(10.0, 0.0),
        Align2::RIGHT_CENTER,
        shown.hosts.map_or(String::new(), |_| format!("{} 台", names.len())),
        regular(),
        MUTED,
    );
    let typed = format!("{filter}{}▏", shown.preedit);
    let empty = typed == "▏";
    let text = if empty { "▏要連線的主機" } else { &typed };
    let space = Rect::from_min_max(field.min + vec2(34.0, 0.0), pos2(count.left() - GAP, field.bottom()));
    write_end(ui, space, text, if empty { MUTED } else { BRIGHT });

    let line = |i: usize| field.translate(vec2(0.0, EDGE + (i + 1) as f32 * ROW));
    if names.is_empty() {
        let text = match shown.hosts {
            None => "正在讀取 WSL 裡的 ~/.ssh/config…",
            Some([]) => "WSL 裡的 ~/.ssh/config 沒有主機",
            Some(_) => "找不到",
        };
        write(ui, line(0).shrink2(vec2(10.0, 0.0)), text, MUTED);
    }
    let mut chosen = None;
    for (i, name) in names.into_iter().enumerate().skip(top).take(HOSTS) {
        let at = line(i - top);
        let response = ui.interact(at, menu_id(name), Sense::click());
        if i == marked || response.contains_pointer() {
            ui.painter().rect_filled(at, ROUND, pointed_color(&response, hover_color(theme)));
        }
        draw_name(ui, at, name, i == marked);
        if response.clicked() {
            chosen = Some(Action::Connect(name.into()));
        }
    }
    (area, chosen)
}

fn draw_name(ui: &mut Ui, at: Rect, name: &str, marked: bool) {
    if marked {
        ui.painter().rect_stroke(at, ROUND, Stroke::new(1.0_f32, ACCENT), StrokeKind::Inside);
    }
    write(ui, at.shrink2(vec2(10.0, 0.0)), name, BRIGHT);
}

/// How many computers are in the list.
pub fn matches(hosts: &[String], popup: &Popup) -> usize {
    if let Popup::Hosts { filter, .. } = popup { matching(hosts, filter).len() } else { 0 }
}

/// What to connect to when the user presses Enter.
pub fn host<'a>(hosts: &'a [String], popup: &Popup) -> Option<&'a str> {
    let Popup::Hosts { filter, marked, .. } = popup else { return None };
    let names = matching(hosts, filter);
    // Text that was pasted can leave fewer than before.
    names.get((*marked).min(names.len().saturating_sub(1))).copied()
}

/// To start with nothing typed.
pub const ALL_HOSTS: Popup = Popup::Hosts { filter: String::new(), marked: 0, top: 0 };
