//! The list of files, at the left of the window.

use super::*;
use crate::files::{Do, Files, Row};

const LINE: f32 = 24.0;
const STEP: f32 = 14.0;
const FOLDERS: Color32 = Color32::from_rgb(0xdc, 0xb6, 0x7a);

pub fn show(
    ui: &mut Ui,
    area: Rect,
    shown: &Shown,
    files: &Files,
    scroll: &mut f32,
    popup: &mut Option<Popup>,
    field: &mut Rect,
) -> Option<Action> {
    let mut chosen = None;
    let theme = shown.settings.theme;
    let hover = hover_color(theme);
    let behind = ui.interact(area, Id::new("files"), Sense::click());
    ui.painter().rect_filled(area, 0.0, strip_color(theme));
    ui.painter().vline(area.right() - 0.5, area.y_range(), Stroke::new(1.0_f32, hover));

    let (top, mut below) = area.split_top_bottom_at_y(area.top() + HEIGHT);
    let tool = |i: usize| {
        let right = top.right() - ROUND - i as f32 * ROW;
        Rect::from_min_max(pos2(right - ROW, top.top()), pos2(right, top.bottom())).shrink(2.0)
    };
    let tools = [
        (CROSS, with_keys("關閉檔案列表", shown.settings, Command::Files), Action::Run(Command::Files)),
        (REFRESH, "重新整理".into(), Action::File(Do::Refresh)),
        (UP, "上一層資料夾".into(), Action::File(Do::Up)),
    ];
    for (i, (icon, name, action)) in tools.into_iter().enumerate() {
        let response = button_as(ui, tool_id(icon), tool(i), icon, None, false, hover);
        hint(ui, &response, || name);
        if response.clicked() {
            chosen = Some(action);
        }
    }
    let path = top.with_max_x(tool(2).left()).shrink(ROUND);
    let response = ui.interact(path, Id::new("path"), Sense::click());
    if let Some(typed) = &files.typing {
        *field = path;
        text_field(ui, path, theme);
        write_end(ui, path.shrink2(vec2(6.0, 0.0)), &format!("{typed}{}▏", shown.preedit), BRIGHT);
    } else {
        if response.hovered() {
            ui.painter().rect_filled(path, ROUND, pointed_color(&response, hover));
        }
        hint(ui, &response, || format!("{}\n點一下改成別的資料夾", files.root).trim().into());
        write_path(ui, path.shrink2(vec2(6.0, 0.0)), &files.root);
        if response.clicked() {
            chosen = Some(Action::File(Do::Edit));
        }
    }

    if files.apart {
        let at = Rect::from_min_size(below.min, vec2(below.width(), ROW)).shrink2(vec2(8.0, 2.0));
        below.min.y += ROW;
        ui.painter().rect_filled(at, ROUND, color(theme.background));
        if button(ui, at, "回到目前窗格的資料夾", None, false, hover) {
            chosen = Some(Action::File(Do::Follow));
        }
    }
    if files.missing {
        let at = Rect::from_min_size(below.min, vec2(below.width(), LINE)).shrink2(vec2(12.0, 0.0));
        write(ui, at, "讀不到這個資料夾", MUTED);
    } else if files.empty() {
        let at = Rect::from_min_size(below.min, vec2(below.width(), LINE)).shrink2(vec2(12.0, 0.0));
        write(ui, at, "這個資料夾是空的", MUTED);
    }

    let mut menu = |row: Row, pointer: Option<Pos2>| *popup = pointer.map(|at| Popup::File(row, at));
    let list = |ui: &mut Ui, range: std::ops::Range<usize>| {
        for row in &files.rows[range] {
            let Row { path, name, depth, folder, unfolded } = row;
            let (at, _) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), Sense::hover());
            let response = ui.interact(at, file_id(path), Sense::click());
            let marked = files.chosen.as_ref() == Some(path);
            if response.hovered() || marked {
                ui.painter().rect_filled(at, 0.0, pointed_color(&response, hover));
            }
            if marked {
                ui.painter().rect_filled(at.with_max_x(at.left() + 3.0), 0.0, ACCENT);
            }
            let x = at.left() + 14.0 + *depth as f32 * STEP;
            let draw = |x: f32, icon: &str, size: f32, color| {
                ui.painter().text(
                    pos2(x, at.center().y),
                    Align2::CENTER_CENTER,
                    icon,
                    FontId::proportional(size),
                    color,
                );
            };
            if *folder {
                draw(x, if *unfolded { CHEVRON } else { CLOSED }, 9.0, MUTED);
            }
            draw(x + 16.0, if *folder { FOLDER } else { PAGE }, 14.0, if *folder { FOLDERS } else { MUTED });
            let space = at.with_min_x(x + 28.0).with_max_x(at.right() - 8.0);
            write(ui, space, name, if name.starts_with('.') { MUTED } else { BRIGHT });
            hint(ui, &response, || if fits(ui, space, name) { String::new() } else { name.clone() });
            let path = path.clone();
            if response.secondary_clicked() {
                menu(row.clone(), response.interact_pointer_pos());
                chosen = Some(Action::File(Do::Choose(path)));
            } else if response.double_clicked() && !folder {
                chosen = Some(Action::File(Do::Insert(path)));
            } else if response.clicked() {
                chosen = Some(Action::File(if *folder { Do::Fold(path) } else { Do::Choose(path) }));
            }
        }
    };
    ui.scope_builder(UiBuilder::new().max_rect(below.with_max_x(below.right() - 2.0)), |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        style_scroll_bar(ui, theme);
        let view = ScrollArea::vertical().id_salt("files").scroll_source(ScrollSource::SCROLL_BAR).auto_shrink(false);
        let view = view.vertical_scroll_offset(*scroll).show_rows(ui, LINE, files.rows.len(), list);
        *scroll = view.state.offset.y;
    });
    if behind.secondary_clicked() && !files.root.is_empty() {
        let (path, name) = (files.root.clone(), String::new());
        menu(Row { path, name, depth: 0, folder: true, unfolded: true }, behind.interact_pointer_pos());
    }
    chosen
}

/// Without its first folders if it is too long.
fn write_path(ui: &Ui, area: Rect, path: &str) {
    let wide = |text: &str| ui.painter().layout_no_wrap(text.into(), regular(), BRIGHT).size().x > area.width();
    let (mut text, mut rest) = (path.to_string(), path);
    while wide(&text)
        && let Some(end) = rest.get(1..).and_then(|rest| rest.find(['/', '\\']))
    {
        rest = &rest[end + 1..];
        text = format!("…{rest}");
    }
    write_end(ui, area, &text, BRIGHT);
}

pub fn file_id(path: &str) -> Id {
    Id::new(("file", path))
}

pub fn tool_id(icon: &str) -> Id {
    Id::new(("files", icon))
}
