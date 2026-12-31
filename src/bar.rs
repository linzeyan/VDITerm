mod files;
mod popup;
mod vms;

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::epaint::ClippedShape;
use egui::scroll_area::ScrollSource;
use egui::style::ScrollStyle;
use egui::{
    Align2, Color32, ColorImage, Context, CornerRadius, Event, FontData, FontDefinitions, FontFamily, FontId, Id, Pos2,
    RawInput, Rect, Response, RichText, ScrollArea, Sense, Shadow, Shape, Stroke, StrokeKind, TextureHandle,
    TextureOptions, TexturesDelta, Ui, UiBuilder, Vec2, ViewportId, pos2, vec2,
};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};

use crate::files::{Do, Files};
use crate::fonts::{self, Font};
use crate::icons::icon;
use crate::programs;
use crate::screen::{THEMES, Theme};
use crate::settings::{CELL, CURSORS, LETTER_SPACING, LINE_HEIGHT, PADDING, SCROLLBACK, Settings};
use crate::shell::{SHELLS, Shell, State};
use crate::shortcuts::{Command, SHORTCUTS};
use crate::update::{self, VERSION};
use crate::vms::{ITSELF, Order, Vms};
pub use popup::{ALL_HOSTS, Popup, host, matches};

const HEIGHT: f32 = 36.0;
const TAB: f32 = 220.0;
const NEW: f32 = 40.0;
const MORE: f32 = 30.0;
const MENU: f32 = 280.0;
const PANEL: f32 = 360.0;
const FIND: f32 = 420.0;
const DIALOG: f32 = 440.0;
/// The width of each button at the end of the strip.
const WINDOW: f32 = 46.0;
/// Always left free in the strip, to move the window by.
const GRIP: f32 = 40.0;
const ROW: f32 = 32.0;
const GAP: f32 = 6.0;
/// Between two settings in one row, wider than between the choices of one setting.
const APART: f32 = 20.0;
const TEXT: f32 = 14.0;
const ICON: f32 = 16.0;
const ROUND: f32 = 4.0;
const ACCENT: Color32 = Color32::from_rgb(0x3b, 0x8e, 0xea);
/// Behind white text.
const AGREE: Color32 = Color32::from_rgb(0x24, 0x72, 0xc8);
const DESTROY: Color32 = Color32::from_rgb(0xc4, 0x2b, 0x1c);
const CLOSE: Color32 = Color32::from_rgb(0xe8, 0x11, 0x23);
const BRIGHT: Color32 = Color32::WHITE;
const MUTED: Color32 = Color32::from_rgb(0xb8, 0xb8, 0xb8);
/// What went wrong.
const WRONG: Color32 = Color32::from_rgb(0xf5, 0xa6, 0x23);
/// What cannot be used now.
const DIM: Color32 = Color32::from_rgb(0x78, 0x78, 0x78);

/// How long the pointer has to stay before a hint is shown, and how long that stays.
const HINT_AFTER: Duration = Duration::from_millis(500);
const HINT_FOR: Duration = Duration::from_secs(5);

/// From the icon font that comes with Windows.
const ADD: &str = "\u{e710}";
const BACK: &str = "\u{e72b}";
const CHEVRON: &str = "\u{e70d}";
const CROSS: &str = "\u{e8bb}";
const GEAR: &str = "\u{e713}";
const SEARCH: &str = "\u{e721}";
const MINIMIZE: &str = "\u{e921}";
const MAXIMIZE: &str = "\u{e922}";
const RESTORE: &str = "\u{e923}";
const CLOSED: &str = "\u{e76c}";
const COMPUTER: &str = "\u{e968}";
const COPY: &str = "\u{e8c8}";
const ENTER: &str = "\u{e756}";
const FOLDER: &str = "\u{f12b}";
const MACHINE: &str = "\u{e977}";
const DOCK: &str = "\u{e90c}";
const KEYBOARD: &str = "\u{e765}";
const OPEN: &str = "\u{e8a7}";
const PAGE: &str = "\u{e7c3}";
const PASTE: &str = "\u{e77f}";
const REFRESH: &str = "\u{e72c}";
const SAVE: &str = "\u{e74e}";
const UNDO: &str = "\u{e7a7}";
const UP: &str = "\u{e74a}";

/// What can be open at the right of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Panel {
    Settings,
    Machines,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Select(usize),
    Close(usize),
    /// Put the first tab in the place of the second.
    Move(usize, usize),
    Rename(usize),
    Run(Command),
    /// Open a tab with an ssh connection.
    Connect(String),
    File(Do),
    Open(Shell),
    /// Let the user choose a program that is not in the list of shells.
    ChooseShell,
    Show(Option<Panel>),
    Vm(Order),
    Change(Settings),
    /// Wait for new keys for this one of `SHORTCUTS`.
    Record(Option<usize>),
    /// What the user chose when asked.
    Answer(bool),
    /// The other thing that the question offers.
    Other,
    /// Look for a newer version, or install the one that was found.
    Update,
    Restart,
    Sponsor,
    Drag,
    Minimize,
    Maximize,
    Quit,
}

pub struct Label<'a> {
    pub shell: Shell,
    pub title: &'a str,
    /// What the user should know about its programs.
    pub state: Option<State>,
}

/// Something that the user has to answer first.
#[derive(Default)]
pub struct Question {
    pub title: String,
    pub text: String,
    /// What the button to agree says.
    pub yes: &'static str,
    /// Whether that cannot be undone. Then Enter does not agree, only a click does.
    pub destroys: bool,
    /// What the button for another way to agree says.
    pub other: Option<&'static str>,
    /// What went wrong the last time, or nothing.
    pub problem: String,
}

pub struct Shown<'a> {
    pub tabs: &'a [Label<'a>],
    pub active: usize,
    /// The new name of the active tab, while the user types it.
    pub name: Option<&'a str>,
    /// What the user is looking for, and how much of it there is.
    pub find: Option<(&'a str, &'a str)>,
    pub question: Option<&'a Question>,
    pub maximized: bool,
    pub settings: &'a Settings,
    /// The font family in use.
    pub font: &'a str,
    pub panel: Option<Panel>,
    pub vms: &'a Vms,
    /// The shells of `shell::OTHERS` that are there.
    pub shells: &'a [Shell],
    pub recording: Option<usize>,
    /// The computers to connect to, when they are known.
    pub hosts: Option<&'a [String]>,
    /// The list of files, if it is open, and its width in points.
    pub files: Option<(&'a Files, f32)>,
    /// What an input method shows until the user has chosen.
    pub preedit: &'a str,
    /// Whether a program is running in the focused pane.
    pub busy: bool,
    /// Whether the active tab shows more than one pane.
    pub split: bool,
    /// Whether the active tab has something to fold, or to bring back.
    pub folds: bool,
    /// Whether a tab was closed that can be opened again.
    pub reopen: bool,
    pub update: &'a update::State,
}

/// Says what the thing under the pointer is.
struct Hint {
    area: Rect,
    text: String,
    open: bool,
    /// When it opens, or closes if it is open. None after that.
    next: Option<Instant>,
}

/// Those of the shells, by their programs. Read when they are shown for the first time.
type Icons = HashMap<&'static str, Option<TextureHandle>>;

/// The tab strip, its menu, and the settings when they are open.
pub struct Bar {
    egui: Context,
    renderer: EguiSoftwareRender,
    events: Vec<Event>,
    /// What is painted now, and how large the window was.
    painted: (Vec<ClippedShape>, usize, usize),
    /// Letters that `renderer` does not know yet.
    textures: TexturesDelta,
    started: Instant,
    icons: Icons,
    /// The panel that was open last. Of each one, how far down it is scrolled, and how high it is.
    panel: Panel,
    scroll: [(f32, f32); 2],
    /// Where the list of files started, and how far down it is scrolled.
    files: (String, f32),
    /// The fonts to choose from, while that list is open.
    fonts: Option<Vec<String>>,
    /// Where the user is typing, in points.
    pub field: Rect,
    /// What covers part of the terminal.
    pub popup: Option<Popup>,
    hint: Option<Hint>,
    pub dirty: bool,
    /// Whether to paint even if nothing looks different.
    pub stale: bool,
}

impl Bar {
    /// `terminal` is for characters that the fonts of Windows itself do not have.
    pub fn new(terminal: Font) -> Self {
        let egui = Context::default();
        egui.all_styles_mut(|style| style.spacing.scroll = ScrollStyle::solid());

        let mut fonts = FontDefinitions::empty();
        let installed = [
            ("regular", fonts::open("Segoe UI", false)),
            ("bold", fonts::open("Segoe UI", true)),
            ("chinese", fonts::open("Microsoft JhengHei UI", false)),
            ("terminal", Some(terminal)),
            ("icons", fonts::open("Segoe MDL2 Assets", false)),
        ];
        for (name, font) in installed.into_iter().filter_map(|(name, font)| Some((name, font?))) {
            // They live as long as the program, and the last one is shared with the terminal.
            let index = font.index();
            let font = Box::leak(Box::new(font));
            fonts.font_data.insert(name.into(), Arc::new(FontData { index, ..FontData::from_static(font.data()) }));
        }
        let family = |first: &str| {
            let names = [first, "chinese", "terminal", "icons"].map(String::from);
            names.into_iter().filter(|name| fonts.font_data.contains_key(name)).collect::<Vec<_>>()
        };
        let families = [
            (FontFamily::Proportional, family("regular")),
            (FontFamily::Monospace, family("regular")),
            (FontFamily::Name("bold".into()), family("bold")),
        ];
        fonts.families.extend(families);
        egui.set_fonts(fonts);

        Self {
            egui,
            // Its cache keeps several copies of the window, and is slower when something changed.
            renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra).with_caching(false),
            events: Vec::new(),
            painted: Default::default(),
            textures: TexturesDelta::default(),
            started: Instant::now(),
            icons: Icons::new(),
            panel: Panel::Settings,
            scroll: Default::default(),
            files: Default::default(),
            fonts: None,
            field: Rect::ZERO,
            popup: None,
            hint: None,
            dirty: true,
            stale: true,
        }
    }

    pub fn height(scale: f64) -> usize {
        (HEIGHT as f64 * scale).round() as usize
    }

    pub fn panel_width(scale: f64) -> usize {
        (PANEL as f64 * scale).round() as usize
    }

    pub fn event(&mut self, event: Event) {
        self.events.push(event);
        self.dirty = true;
    }

    /// Move the panel or the list of files up or down by a distance in points.
    pub fn scroll(&mut self, down: f32, files: bool) {
        let place = if files { &mut self.files.1 } else { &mut self.scroll[self.panel as usize].0 };
        *place = (*place + down).max(0.0);
        self.dirty = true;
    }

    /// Whether something is painted over the terminal, other than a question.
    pub fn over(&self) -> bool {
        self.popup.is_some() || self.hint.as_ref().is_some_and(|hint| hint.open)
    }

    /// When to call `turn_hint`.
    pub fn wake(&self) -> Option<Instant> {
        self.hint.as_ref()?.next
    }

    /// Show the hint, or remove it if it is shown.
    pub fn turn_hint(&mut self) {
        if let Some(hint) = &mut self.hint {
            hint.open = !hint.open;
            hint.next = hint.open.then(|| Instant::now() + HINT_FOR);
        }
    }

    /// Handle what the user did since the last call. Returns what that asks for, and whether to paint.
    pub fn update(&mut self, shown: &Shown, scale: f64, (width, height): (usize, usize)) -> (Option<Action>, bool) {
        let whole = shown.panel.is_some() || shown.files.is_some() || self.over() || shown.question.is_some();
        let rows = if whole { height } else { Self::height(scale).min(height) };
        let points = vec2(width as f32, rows as f32) / scale as f32;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, points)),
            time: Some(self.started.elapsed().as_secs_f64()),
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale as f32);

        let gone = input.events.contains(&Event::PointerGone);

        let mut action = None;
        let before = self.scroll;
        let out = self.egui.run_ui(input, |ui| {
            ui.data_mut(|data| data.insert_temp(Id::NULL, None::<(Rect, String)>));
            let (top, below) = ui.ctx().content_rect().split_top_bottom_at_y(HEIGHT);
            if let Some(panel) = shown.panel {
                self.panel = panel;
                let scroll = &mut self.scroll[panel as usize];
                let side = below.with_min_x(below.right() - PANEL);
                let clicked = match panel {
                    Panel::Settings => settings(ui, side, shown, &mut self.fonts, scroll),
                    Panel::Machines => vms::show(ui, side, shown, scroll, &mut self.field),
                };
                action = action.take().or(clicked);
            }
            if let Some((list, width)) = shown.files {
                if self.files.0 != list.root {
                    self.files = (list.root.clone(), 0.0);
                }
                let side = below.with_max_x(below.left() + width);
                let clicked = files::show(ui, side, shown, list, &mut self.files.1, &mut self.popup, &mut self.field);
                action = action.take().or(clicked);
            }
            let open = matches!(self.popup, Some(Popup::Menu));
            let (clicked, more, toggled) = strip(ui, top, shown, &mut self.icons, open, &mut self.field);
            action = action.take().or(clicked);
            if toggled {
                self.popup = (!open).then_some(Popup::Menu);
            } else if let Some(popup) = &self.popup {
                let (area, clicked) = popup::show(ui, popup, more, shown, &mut self.icons, &mut self.field);
                let outside = |pos: Pos2| !area.contains(pos) && !(open && more.contains(pos));
                let elsewhere = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(outside));
                if elsewhere || clicked.is_some() {
                    self.popup = None;
                }
                action = clicked.or(action.take());
            }
            if let Some(question) = shown.question {
                action = ask(ui, question, shown.settings.theme);
            }
            let pointed = ui.data(|data| data.get_temp::<Option<(Rect, String)>>(Id::NULL)).flatten();
            let pressed = ui.input(|i| i.pointer.any_pressed());
            let before = self.hint.take();
            let used = pressed || self.popup.is_some();
            self.hint = pointed.map(|(area, text)| match before {
                _ if used => Hint { area, text, open: false, next: None },
                Some(hint) if hint.area == area => Hint { text, ..hint },
                _ => Hint { area, text, open: false, next: Some(Instant::now() + HINT_AFTER) },
            });
            if let Some(Hint { area, text, open: true, .. }) = &self.hint {
                show_hint(ui, *area, text, shown.settings.theme);
            }
        });
        // The scroll bar follows one frame after the height, and egui forgets a pointer that is gone in the next one.
        self.dirty = self.scroll != before || gone;
        let painted = (out.shapes, width, rows);
        let changed = std::mem::take(&mut self.stale) || painted != self.painted || !out.textures_delta.is_empty();
        self.painted = painted;
        self.textures.append(out.textures_delta);
        (action, changed)
    }

    /// Paint over the top of `pixels`, and over the terminal where the menu, the settings or a question are.
    pub fn paint(&mut self, pixels: &mut [u32]) {
        let (shapes, width, rows) = self.painted.clone();
        let scale = self.egui.pixels_per_point();
        let shapes = self.egui.tessellate(shapes, scale);
        let pixels = &mut pixels[..width * rows];
        // SAFETY: each u32 is four bytes: blue, green, red, and one that is not used.
        let pixels = unsafe { std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast(), pixels.len()) };
        let mut target = BufferMutRef::new(pixels, width, rows);
        self.renderer.render(&mut target, &shapes, &std::mem::take(&mut self.textures), scale);
    }
}

fn color(hex: u32) -> Color32 {
    let [_, r, g, b] = hex.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

fn strip_color(theme: &Theme) -> Color32 {
    color(theme.lighter(18))
}

fn hover_color(theme: &Theme) -> Color32 {
    color(theme.lighter(35))
}

fn regular() -> FontId {
    FontId::proportional(TEXT)
}

/// The colour behind something that is under the pointer.
fn pointed_color(response: &Response, hover: Color32) -> Color32 {
    if response.is_pointer_button_down_on() { hover.gamma_multiply(1.3) } else { hover }
}

/// Say what this is when the pointer stays on it.
fn hint(ui: &Ui, response: &Response, text: impl FnOnce() -> String) {
    if response.hovered() {
        let hint = Some((response.rect, text())).filter(|(_, text)| !text.is_empty());
        ui.data_mut(|data| data.insert_temp(Id::NULL, hint));
    }
}

fn show_hint(ui: &Ui, of: Rect, text: &str, theme: &Theme) {
    let text = ui.painter().layout(text.into(), regular(), BRIGHT, FIND);
    let (size, window) = (text.size() + vec2(20.0, 12.0), ui.ctx().content_rect().shrink(GAP));
    let at = pos2(of.left() + ROUND, of.bottom() + ROUND).min(window.max - size).max(window.min);
    let area = Rect::from_min_size(at, size);
    let edge = Stroke::new(1.0_f32, color(theme.lighter(80)));
    ui.painter().rect(area, ROUND, strip_color(theme), edge, StrokeKind::Inside);
    ui.painter().galley(area.min + vec2(10.0, 6.0), text, BRIGHT);
}

/// A name, and the keys that do the same.
fn with_keys(name: &str, settings: &Settings, command: Command) -> String {
    settings.keys_of(command).map_or(name.into(), |keys| format!("{name}（{keys}）"))
}

fn fits(ui: &Ui, area: Rect, text: &str) -> bool {
    ui.painter().layout_no_wrap(text.into(), regular(), MUTED).size().x <= area.width()
}

/// Bars that look like that of the terminal.
fn style_scroll_bar(ui: &mut Ui, theme: &Theme) {
    let visuals = ui.visuals_mut();
    visuals.extreme_bg_color = strip_color(theme);
    let widgets = &mut visuals.widgets;
    for (look, white) in [(&mut widgets.inactive, 80), (&mut widgets.hovered, 110), (&mut widgets.active, 130)] {
        look.bg_fill = color(theme.lighter(white));
    }
}

fn strip(
    ui: &mut Ui,
    area: Rect,
    shown: &Shown,
    icons: &mut Icons,
    menu_open: bool,
    field: &mut Rect,
) -> (Option<Action>, Rect, bool) {
    let mut action = None;
    let &Shown { tabs, active, name, find, settings, .. } = shown;
    let (background, hover) = (color(settings.theme.background), hover_color(settings.theme));
    ui.painter().rect_filled(area, 0.0, strip_color(settings.theme));
    let free = ui.interact(area, Id::new("strip"), Sense::click_and_drag());
    if free.double_clicked() {
        action = Some(Action::Maximize);
    } else if free.drag_started() {
        action = Some(Action::Drag);
    }
    let buttons = area.with_min_x(area.right() - 3.0 * WINDOW);
    let end = buttons.left() - find.map_or(GRIP, |_| FIND);
    let width = ((end - NEW - MORE) / tabs.len().max(1) as f32).clamp(1.0, TAB);

    for (i, &Label { shell, title, state }) in tabs.iter().enumerate() {
        let tab = Rect::from_min_max(pos2(i as f32 * width, 4.0), pos2((i + 1) as f32 * width, area.bottom()));
        let cross = Rect::from_center_size(pos2(tab.right() - 18.0, tab.center().y), Vec2::splat(22.0));
        let on_tab = ui.interact(tab, Id::new(("tab", i)), Sense::click_and_drag());
        // On a narrow tab it would leave no room to choose that tab.
        let on_cross = (i == active || width > 60.0)
            .then(|| ui.interact(cross.expand(3.0).intersect(tab), Id::new(("close", i)), Sense::click()));
        if on_cross.as_ref().is_some_and(Response::clicked) || on_tab.middle_clicked() {
            action = Some(Action::Close(i));
        } else if on_tab.double_clicked() {
            action = Some(Action::Rename(i));
        } else if on_tab.clicked() || on_tab.drag_started() && i != active {
            action = Some(Action::Select(i));
        } else if on_tab.dragged()
            && let Some(at) = on_tab.interact_pointer_pos()
        {
            let place = ((at.x / width) as usize).min(tabs.len() - 1);
            action = (place != active).then_some(Action::Move(active, place)).or(action);
        }

        let hovered = on_tab.contains_pointer();
        let text = if i == active { BRIGHT } else { MUTED };
        if i == active || hovered {
            let round = CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 };
            ui.painter().rect_filled(tab, round, if i == active { background } else { hover });
        } else if i + 1 != active {
            ui.painter().vline(tab.right(), tab.y_range().shrink(8.0), Stroke::new(1.0_f32, hover));
        }
        let at = pos2(tab.left() + 20.0, tab.center().y);
        let drawn = width > 60.0;
        if drawn {
            draw_icon(ui, icons, shell, at);
        }
        let mut left = tab.left() + if drawn { 36.0 } else { 12.0 };
        let state = state.and_then(mark);
        if let Some((draw, _)) = state {
            ui.painter().add(draw(pos2(left + 4.0, tab.center().y)));
            left += 14.0;
        }
        let space = Rect::from_min_max(pos2(left, tab.top()), pos2(cross.left() - 4.0, tab.bottom()));
        if let Some(name) = name.filter(|_| i == active) {
            *field = space.shrink2(vec2(0.0, 4.0)).expand2(vec2(4.0, 0.0));
            text_field(ui, *field, settings.theme);
            write(ui, space, name, if name.starts_with('▏') { MUTED } else { BRIGHT });
        } else {
            write(ui, space, title, text);
            hint(ui, &on_tab, || {
                let title = if fits(ui, space, title) { "" } else { title };
                [title, state.map_or("", |(_, means)| means)].join("\n").trim().into()
            });
        }
        if let Some(on_cross) = on_cross.filter(|_| i == active || hovered) {
            if on_cross.contains_pointer() {
                ui.painter().rect_filled(cross, ROUND, pointed_color(&on_cross, hover.gamma_multiply(1.6)));
            }
            ui.painter().text(cross.center(), Align2::CENTER_CENTER, CROSS, FontId::proportional(10.0), text);
            hint(ui, &on_cross, || match i == active {
                true => with_keys("關閉分頁", settings, Command::CloseTab),
                false => "關閉分頁".into(),
            });
        }
    }

    let left = tabs.len() as f32 * width;
    let new = Rect::from_min_size(pos2(left, 0.0), vec2(NEW, area.height()));
    let more = Rect::from_min_size(new.right_top(), vec2(MORE, area.height()));
    let on_new = button_as(ui, button_id(ADD, None), new.shrink(ROUND), ADD, None, false, hover);
    hint(ui, &on_new, || with_keys("新分頁", settings, Command::NewTab));
    if on_new.clicked() {
        action = Some(Action::Open(settings.shell));
    }
    ui.painter().vline(new.right(), new.y_range().shrink(9.0), Stroke::new(1.0_f32, hover));
    let on_more =
        button_as(ui, button_id(CHEVRON, None), more.shrink2(vec2(2.0, ROUND)), CHEVRON, None, menu_open, hover);
    let toggled = on_more.clicked();
    let installed = matches!(shown.update, update::State::Installed(_));
    if installed {
        ui.painter().circle_filled(more.right_top() + vec2(-7.0, 10.0), 3.0, ACCENT);
    }
    hint(ui, &on_more, || if installed { "選單：新版裝好了，重新啟動後使用" } else { "選單" }.into());

    let (size, resize) = if shown.maximized { (RESTORE, "還原") } else { (MAXIMIZE, "最大化") };
    let icons_at =
        [(MINIMIZE, "最小化", Action::Minimize), (size, resize, Action::Maximize), (CROSS, "關閉視窗", Action::Quit)];
    for (i, (icon, name, act)) in icons_at.into_iter().enumerate() {
        let at = Rect::from_min_size(buttons.min + vec2(i as f32 * WINDOW, 0.0), vec2(WINDOW, area.height()));
        let response = ui.interact(at, Id::new(("window", i)), Sense::click());
        let pointed = response.contains_pointer();
        if pointed {
            let hover = if act == Action::Quit { CLOSE } else { hover };
            ui.painter().rect_filled(at, 0.0, pointed_color(&response, hover));
        }
        hint(ui, &response, || name.into());
        let color = if pointed { BRIGHT } else { MUTED };
        ui.painter().text(at.center(), Align2::CENTER_CENTER, icon, FontId::proportional(10.0), color);
        if response.clicked() {
            action = Some(act);
        }
    }

    if let Some((find, count)) = find {
        *field = Rect::from_min_max(pos2(buttons.left() - FIND, 0.0), buttons.left_bottom()).shrink(ROUND);
        let field = *field;
        text_field(ui, field, settings.theme);
        let at = field.left_center() + vec2(10.0, 0.0);
        ui.painter().text(at, Align2::LEFT_CENTER, SEARCH, regular(), MUTED);
        let at = field.right_center() - vec2(10.0, 0.0);
        let count = ui.painter().text(at, Align2::RIGHT_CENTER, count, regular(), MUTED);
        let space = Rect::from_min_max(field.min + vec2(34.0, 0.0), pos2(count.left() - GAP, field.bottom()));
        write_end(ui, space, find, if find.starts_with('▏') { MUTED } else { BRIGHT });
    }
    (action, more, toggled)
}

fn text_field(ui: &Ui, area: Rect, theme: &Theme) {
    let edge = Stroke::new(1.0_f32, ACCENT);
    ui.painter().rect(area, ROUND, color(theme.background), edge, StrokeKind::Inside);
}

/// Draws itself around a point, and says what it means.
type Mark = (fn(Pos2) -> Shape, &'static str);

/// Not only the colours differ, because not everyone can see those.
fn mark(state: State) -> Option<Mark> {
    const FAILED: Color32 = Color32::from_rgb(0xf1, 0x4c, 0x4c);
    match state {
        State::Idle => None,
        State::Working => Some((|at| Shape::circle_stroke(at, 3.25, Stroke::new(1.5_f32, ACCENT)), "執行中")),
        State::Done => Some((|at| Shape::circle_filled(at, 4.0, Color32::from_rgb(0x23, 0xd1, 0x8b)), "完成")),
        State::Failed => Some((
            |at| {
                let line =
                    |x| Shape::line_segment([at - vec2(x, 3.5), at + vec2(x, 3.5)], Stroke::new(2.0_f32, FAILED));
                Shape::Vec(vec![line(3.5), line(-3.5)])
            },
            "失敗",
        )),
        State::Blocked => Some((
            |at| {
                let corners = [vec2(0.0, -4.5), vec2(4.5, 3.5), vec2(-4.5, 3.5)].map(|corner| at + corner);
                Shape::convex_polygon(corners.into(), WRONG, Stroke::NONE)
            },
            "在等你",
        )),
    }
}

/// Ask something in the middle of the window. Nothing else can be clicked meanwhile.
fn ask(ui: &mut Ui, question: &Question, theme: &Theme) -> Option<Action> {
    const LINE: f32 = 20.0;
    const INSIDE: f32 = DIALOG - 48.0;
    let &Question { ref title, ref text, yes: agree, destroys, other, ref problem } = question;
    let window = ui.ctx().content_rect();
    ui.interact(window, Id::new("behind"), Sense::click_and_drag());
    ui.painter().rect_filled(window, 0.0, Color32::from_black_alpha(120));
    let problem = (!problem.is_empty()).then(|| ui.painter().layout(problem.clone(), regular(), WRONG, INSIDE));
    let first = problem.as_ref().map_or(0.0, |problem| problem.size().y + GAP);
    let size = vec2(DIALOG, 100.0 + ROW + first + text.lines().count() as f32 * LINE);
    let (area, hover) = (Rect::from_center_size(window.center(), size), hover_color(theme));
    ui.painter().rect(area, 8.0, strip_color(theme), Stroke::new(1.0_f32, hover), StrokeKind::Inside);
    let at = area.min + vec2(24.0, 20.0);
    ui.painter().text(at, Align2::LEFT_TOP, title, FontId::proportional(18.0), BRIGHT);
    let at = at + vec2(0.0, 36.0);
    if let Some(problem) = problem {
        ui.painter().galley(at, problem, WRONG);
    }
    for (i, line) in text.lines().enumerate() {
        let at = at + vec2(0.0, first + i as f32 * LINE);
        write(ui, Rect::from_min_size(at, vec2(INSIDE, LINE)), line, MUTED);
    }
    let mut right = area.max - vec2(24.0, 20.0);
    let mut place = |text: &str| {
        let width = ui.painter().layout_no_wrap(text.into(), regular(), BRIGHT).size().x + 24.0;
        let place = Rect::from_two_pos(right, right - vec2(width.max(100.0), ROW));
        right.x = place.left() - GAP;
        place
    };
    let yes = place(agree);
    let other = other.map(|other| (other, place(other)));
    let no = place("取消");
    let agreed = ui.interact(yes, answer_id(agree), Sense::click());
    let fill = if destroys { DESTROY } else { AGREE };
    let fill = if agreed.contains_pointer() { fill.lerp_to_gamma(Color32::BLACK, 0.15) } else { fill };
    ui.painter().rect_filled(yes, ROUND, fill);
    ui.painter().text(yes.center(), Align2::CENTER_CENTER, agree, regular(), BRIGHT);
    let refused = offer(ui, theme, answer_id("取消"), no, "取消", false, true);
    let other = other.is_some_and(|(text, at)| offer(ui, theme, answer_id(text), at, text, false, true));
    if other {
        return Some(Action::Other);
    }
    (agreed.clicked() || refused).then_some(Action::Answer(agreed.clicked()))
}

fn draw_icon(ui: &Ui, icons: &mut Icons, shell: Shell, center: Pos2) {
    let sign = |sign, color| {
        ui.painter().text(center, Align2::CENTER_CENTER, sign, FontId::proportional(ICON), color);
    };
    if shell.is_machine() {
        return sign(MACHINE, Color32::from_rgb(0xe9, 0x8a, 0x5b));
    }
    let icon = icons.entry(shell.program).or_insert_with(|| {
        let size = (ICON * ui.pixels_per_point()).round() as usize;
        let pixels = icon(&programs::find(shell)?, size)?;
        let pixels = pixels.into_iter().map(|[r, g, b, a]| Color32::from_rgba_premultiplied(r, g, b, a)).collect();
        let image = ColorImage::new([size, size], pixels);
        Some(ui.ctx().load_texture(shell.program, image, TextureOptions::LINEAR))
    });
    let Some(icon) = icon else { return sign(ENTER, MUTED) };
    let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(icon.id(), Rect::from_center_size(center, Vec2::splat(ICON)), whole, Color32::WHITE);
}

/// A number to change, by how much at once, and the smallest and largest.
type Number<'a> = (&'a mut u32, u32, RangeInclusive<u32>);

/// Buttons to make a number smaller or larger. `background` is behind them.
fn step(
    ui: &mut Ui,
    theme: &Theme,
    background: Color32,
    at: Rect,
    name: &str,
    shown: &str,
    (number, by, range): Number,
) {
    let width = (at.width() / 4.0).min(ROW * 2.0);
    ui.painter().rect_filled(at, ROUND, background);
    ui.painter().text(at.center(), Align2::CENTER_CENTER, shown, regular(), BRIGHT);
    let now = *number;
    for (sign, at, next) in [
        ("−", at.with_max_x(at.left() + width), now.saturating_sub(by)),
        ("+", at.with_min_x(at.right() - width), now + by),
    ] {
        let next = next.clamp(*range.start(), *range.end());
        if next == now {
            ui.painter().text(at.center(), Align2::CENTER_CENTER, sign, regular(), DIM);
        } else if button_as(ui, step_id(name, sign), at, sign, None, false, hover_color(theme)).clicked() {
            *number = next;
        }
    }
}

/// The frame of what is at the right of the window. `back` is what to say about the way to the settings, if there is one.
/// `list` returns what has to be on screen now.
fn panel(
    ui: &mut Ui,
    area: Rect,
    (title, close, back): (&str, String, Option<String>),
    theme: &Theme,
    scroll: &mut (f32, f32),
    list: impl FnOnce(&mut Ui) -> Option<Rect>,
) -> Option<Action> {
    let mut action = None;
    let hover = hover_color(theme);
    ui.painter().rect_filled(area, 0.0, strip_color(theme));
    let (top, below) = area.split_top_bottom_at_y(area.top() + 48.0);
    let font = FontId::proportional(18.0);
    let left = if back.is_some() { 32.0 + ROW / 2.0 + GAP } else { 20.0 };
    ui.painter().text(top.left_center() + vec2(left, 0.0), Align2::LEFT_CENTER, title, font, BRIGHT);
    if let Some(back) = back {
        let arrow = Rect::from_center_size(top.left_center() + vec2(32.0, 0.0), Vec2::splat(ROW));
        let on_arrow = button_as(ui, button_id(BACK, None), arrow, BACK, None, false, hover);
        hint(ui, &on_arrow, || back);
        if on_arrow.clicked() {
            action = Some(Action::Show(Some(Panel::Settings)));
        }
    }
    let cross = Rect::from_center_size(top.right_center() - vec2(32.0, 0.0), Vec2::splat(ROW));
    let on_cross = button_as(ui, button_id(CROSS, None), cross, CROSS, None, false, hover);
    hint(ui, &on_cross, || close);
    if on_cross.clicked() {
        action = Some(Action::Show(None));
    }

    let inside = below.with_min_x(below.left() + 20.0);
    ui.scope_builder(UiBuilder::new().max_rect(inside), |ui| {
        style_scroll_bar(ui, theme);
        let view = ScrollArea::vertical().scroll_source(ScrollSource::SCROLL_BAR).auto_shrink(false);
        let view = view.vertical_scroll_offset(scroll.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, GAP);
            let wanted = list(ui);
            ui.add_space(20.0);
            wanted
        });
        *scroll = (view.state.offset.y, view.content_size.y);
        if let Some(wanted) = view.inner {
            let (above, below) =
                (wanted.top() - view.inner_rect.top(), wanted.bottom() + GAP - view.inner_rect.bottom());
            scroll.0 += below.clamp(0.0, above.max(0.0));
        }
    });
    if scroll.0 > 0.0 {
        ui.painter().hline(area.x_range(), below.top(), Stroke::new(1.0_f32, hover));
    }
    action
}

fn settings(
    ui: &mut Ui,
    area: Rect,
    shown: &Shown,
    fonts: &mut Option<Vec<String>>,
    scroll: &mut (f32, f32),
) -> Option<Action> {
    let &Shown { settings, recording, .. } = shown;
    let mut changed = settings.clone();
    let mut action = None;
    let (background, hover) = (color(settings.theme.background), hover_color(settings.theme));
    let choice = |ui: &mut Ui, at: Rect, text: &str, value: Option<&str>, on: bool| {
        ui.painter().rect_filled(at, ROUND, background);
        button(ui, at, text, value, on, hover)
    };
    let step = |ui: &mut Ui, at: Rect, name: &str, shown: &str, number: Number| {
        step(ui, settings.theme, background, at, name, shown, number);
    };

    let list = |ui: &mut Ui| {
        heading(ui, "文字大小");
        let at = row(ui, ROW);
        let percent = format!("{:.0}%", settings.cell as f32 / Settings::default().cell as f32 * 100.0);
        step(ui, at, "文字大小", &percent, (&mut changed.cell, 1, CELL));

        let [left, right] = halves(row(ui, 32.0), APART);
        heading_at(ui, left, "列高");
        heading_at(ui, right, "字距");
        let [left, right] = halves(row(ui, ROW), APART);
        let percent = format!("{}%", settings.line_height);
        step(ui, left, "列高", &percent, (&mut changed.line_height, 10, LINE_HEIGHT));
        let pixels = format!("{} px", settings.letter_spacing);
        step(ui, right, "字距", &pixels, (&mut changed.letter_spacing, 1, LETTER_SPACING));

        let [left, right] = halves(row(ui, 32.0), APART);
        heading_at(ui, left, "內距");
        heading_at(ui, right, "游標");
        let [left, right] = halves(row(ui, ROW), APART);
        step(ui, left, "內距", &format!("{} px", settings.padding), (&mut changed.padding, 2, PADDING));
        let width = (right.width() + GAP) / CURSORS.len() as f32;
        for (i, (name, shape)) in CURSORS.into_iter().enumerate() {
            let at = Rect::from_min_size(right.min + vec2(i as f32 * width, 0.0), vec2(width - GAP, ROW));
            if choice(ui, at, name, None, shape == settings.cursor) {
                changed.cursor = shape;
            }
        }

        heading(ui, "配色");
        for themes in THEMES.chunks(2) {
            for (theme, at) in themes.iter().zip(halves(row(ui, ROW), GAP)) {
                if choice(ui, at, theme.name, None, theme == settings.theme) {
                    changed.theme = theme;
                }
            }
        }

        heading(ui, "預設 shell");
        let machines = shown.vms.list().iter().map(|machine| Shell::machine(&machine.name));
        let shells = SHELLS.into_iter().chain(shown.shells.iter().copied()).chain(machines);
        for shells in shells.collect::<Vec<_>>().chunks(2) {
            for (&shell, at) in shells.iter().zip(halves(row(ui, ROW), GAP)) {
                if choice(ui, at, shell.name, None, shell == settings.shell) {
                    changed.shell = shell;
                }
            }
        }
        for &shell in &settings.programs {
            let at = row(ui, ROW);
            let remove = at.with_min_x(at.right() - 56.0);
            let at = at.with_max_x(remove.left() - GAP);
            ui.painter().rect_filled(at, ROUND, background);
            let response = button_as(ui, program_id(shell), at, "", None, shell == settings.shell, hover);
            let color = if shell == settings.shell || response.contains_pointer() { BRIGHT } else { MUTED };
            write(ui, at.shrink2(vec2(12.0, 0.0)), shell.name, color);
            hint(ui, &response, || shell.program.into());
            if response.clicked() {
                changed.shell = shell;
            }
            if offer(ui, settings.theme, remove_id(shell), remove, "移除", false, true) {
                changed.programs.retain(|program| *program != shell);
                if changed.shell == shell {
                    changed.shell = SHELLS[0];
                }
            }
        }
        let at = row(ui, ROW);
        if choice(ui, at, "選擇其他程式", None, false) {
            action = Some(Action::ChooseShell);
        }

        heading(ui, "字型");
        let at = row(ui, ROW);
        let open = fonts.is_some();
        if choice(ui, at, shown.font, Some(if open { "收起" } else { "選擇" }), open) {
            *fonts = if open { None } else { Some(fonts::families()) };
        }
        for font in fonts.iter().flatten() {
            let at = row(ui, ROW);
            if choice(ui, at, font, None, font == shown.font) {
                changed.font = font.clone();
            }
        }

        heading(ui, "捲動紀錄");
        for sizes in SCROLLBACK.chunks(2) {
            for (&lines, at) in sizes.iter().zip(halves(row(ui, ROW), GAP)) {
                if choice(ui, at, &format!("{} 萬行", lines / 10_000), None, lines == settings.scrollback) {
                    changed.scrollback = lines;
                }
            }
        }
        let hint = "每個窗格寫滿 10 萬行約用 4 到 20 MB 記憶體。\n改少時，多出來的舊內容會立刻丟掉。";
        let at = row(ui, 40.0);
        ui.painter().text(at.min, Align2::LEFT_TOP, hint, regular(), MUTED);

        heading(ui, "關閉");
        let at = row(ui, ROW);
        if choice(ui, at, "有程式在執行時先問", Some(if settings.ask { "開" } else { "關" }), settings.ask) {
            changed.ask = !settings.ask;
        }

        heading(ui, "更新");
        let [left, right] = halves(row(ui, ROW), GAP);
        if choice(ui, left, "自動更新", Some(if settings.update { "開" } else { "關" }), settings.update) {
            changed.update = !settings.update;
        }
        let (name, act) = match shown.update {
            update::State::Installed(_) => ("重新啟動", Action::Restart),
            update::State::Found(_) => ("下載並安裝", Action::Update),
            _ => ("檢查更新", Action::Update),
        };
        if matches!(shown.update, update::State::Working(_)) {
            ui.painter().rect_filled(right, ROUND, background);
            ui.painter().text(right.center(), Align2::CENTER_CENTER, name, regular(), DIM);
        } else if choice(ui, right, name, None, false) {
            action = Some(act);
        }
        let hint = format!("目前版本 {VERSION}\n{}", shown.update.text());
        let at = row(ui, 40.0);
        ui.painter().text(at.min, Align2::LEFT_TOP, hint, regular(), MUTED);

        heading(ui, "虛擬機");
        let at = row(ui, ROW);
        if !settings.vms && shown.vms.work(ITSELF).is_some() {
            let inside = at.shrink2(vec2(12.0, 0.0));
            ui.painter().rect_filled(at, ROUND, background);
            ui.painter().text(inside.left_center(), Align2::LEFT_CENTER, "虛擬機功能", regular(), DIM);
            ui.painter().text(inside.right_center(), Align2::RIGHT_CENTER, "關", regular(), DIM);
        } else if choice(ui, at, "虛擬機功能", Some(if settings.vms { "開" } else { "關" }), settings.vms) {
            changed.vms = !settings.vms;
        }
        if settings.vms {
            action = vms::programs(ui, shown).map(Action::Vm).or(action.take());
            if shown.vms.problem.is_none() {
                let at = row(ui, ROW);
                if choice(ui, at, "管理虛擬機", None, false) {
                    action = Some(Action::Show(Some(Panel::Machines)));
                }
            }
        } else if !vms::news(ui, shown.vms) {
            let at = row(ui, 20.0);
            ui.painter().text(at.min, Align2::LEFT_TOP, "用 vm.exe 開 Linux 虛擬機。關掉不會刪除。", regular(), MUTED);
        }

        heading(ui, "快捷鍵");
        let hint = match recording {
            Some(_) => "按下新的按鍵，要含 Ctrl 或 Alt。\nEsc 不改，Backspace 不設按鍵。",
            None => "點一個，再按新的按鍵。\n如果按鍵已經有別的項目在用，會改給這一個。",
        };
        let at = row(ui, 40.0);
        ui.painter().text(at.min, Align2::LEFT_TOP, hint, regular(), MUTED);
        for (i, (_, name, _)) in SHORTCUTS.iter().enumerate() {
            let waiting = recording == Some(i);
            let keys = settings.keys[i].map_or("無".into(), |keys| keys.to_string());
            let at = row(ui, ROW);
            if choice(ui, at, name, Some(if waiting { "請按鍵…" } else { &keys }), waiting) {
                action = Some(Action::Record((!waiting).then_some(i)));
            }
        }
        let default = Settings::default().keys;
        if settings.keys != default {
            let at = row(ui, ROW);
            if choice(ui, at, "快捷鍵全部改回預設", None, false) {
                changed.keys = default;
            }
        }

        heading(ui, "贊助");
        let at = row(ui, ROW);
        if choice(ui, at, "贊助開發", None, false) {
            action = Some(Action::Sponsor);
        }
        let at = row(ui, 20.0);
        ui.painter().text(at.min, Align2::LEFT_TOP, "完全自願，不會解鎖任何功能。", regular(), MUTED);
        None
    };
    let title = ("設定", with_keys("關閉設定", settings, Command::Settings), None);
    let left = panel(ui, area, title, settings.theme, scroll, list);
    left.or(action).or_else(|| (changed != *settings).then_some(Action::Change(changed)))
}

/// Room for the next line of a panel.
fn row(ui: &mut Ui, height: f32) -> Rect {
    ui.allocate_exact_size(vec2(PANEL - 40.0, height), Sense::hover()).0
}

fn halves(row: Rect, gap: f32) -> [Rect; 2] {
    let width = (row.width() - gap) / 2.0;
    [row.with_max_x(row.left() + width), row.with_min_x(row.right() - width)]
}

fn heading(ui: &mut Ui, text: &str) {
    let at = row(ui, 32.0);
    heading_at(ui, at, text);
}

fn heading_at(ui: &mut Ui, at: Rect, text: &str) {
    ui.painter().text(at.left_bottom(), Align2::LEFT_BOTTOM, text, regular(), BRIGHT);
}

fn button_id(text: &str, value: Option<&str>) -> Id {
    Id::new(("button", text, value.is_some()))
}

/// Not the same as of a button behind the question, or egui would take the two for one.
fn answer_id(text: &str) -> Id {
    Id::new(("answer", text))
}

fn program_id(shell: Shell) -> Id {
    Id::new(("program", shell.program))
}

fn remove_id(shell: Shell) -> Id {
    Id::new(("remove", shell.program))
}

fn step_id(name: &str, sign: &str) -> Id {
    Id::new((name, sign))
}

/// Returns whether it was clicked. `value` is shown at the right, `on` marks the choice in use.
fn button(ui: &mut Ui, area: Rect, text: &str, value: Option<&str>, on: bool, hover: Color32) -> bool {
    button_as(ui, button_id(text, value), area, text, value, on, hover).clicked()
}

/// A button on a background of its own. Returns whether it was clicked, which does nothing if it is not `usable`.
fn offer(ui: &mut Ui, theme: &Theme, id: Id, area: Rect, text: &str, on: bool, usable: bool) -> bool {
    ui.painter().rect_filled(area, ROUND, color(theme.background));
    if !usable {
        ui.painter().text(area.center(), Align2::CENTER_CENTER, text, regular(), DIM);
    }
    usable && button_as(ui, id, area, text, None, on, hover_color(theme)).clicked()
}

fn button_as(ui: &mut Ui, id: Id, area: Rect, text: &str, value: Option<&str>, on: bool, hover: Color32) -> Response {
    let response = ui.interact(area, id, Sense::click());
    let pointed = response.contains_pointer();
    if on || pointed {
        ui.painter().rect_filled(area, ROUND, pointed_color(&response, hover));
    }
    if on && text != CHEVRON {
        ui.painter().rect_stroke(area, ROUND, Stroke::new(1.0_f32, ACCENT), StrokeKind::Inside);
    }
    let color = if on || pointed { BRIGHT } else { MUTED };
    let font =
        if [ADD, BACK, CHEVRON, CROSS, REFRESH, UP].contains(&text) { FontId::proportional(12.0) } else { regular() };
    if let Some(value) = value {
        let inside = area.shrink2(vec2(12.0, 0.0));
        ui.painter().text(inside.left_center(), Align2::LEFT_CENTER, text, font.clone(), color);
        ui.painter().text(inside.right_center(), Align2::RIGHT_CENTER, value, font, BRIGHT);
    } else {
        ui.painter().text(area.center(), Align2::CENTER_CENTER, text, font, color);
    }
    response
}

/// One line of text, cut off with "…" if it is too long.
fn write(ui: &mut Ui, area: Rect, text: &str, color: Color32) {
    if area.is_positive() {
        let label = egui::Label::new(RichText::new(text).size(TEXT).color(color)).truncate().selectable(false);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(area).layout(layout), |ui| {
            ui.add(label.show_tooltip_when_elided(false))
        });
    }
}

/// One line of text, of which the end is shown if it is too long.
fn write_end(ui: &Ui, area: Rect, text: &str, color: Color32) {
    let text = ui.painter().layout_no_wrap(text.into(), regular(), color);
    let x = area.left().min(area.right() - text.size().x);
    ui.painter().with_clip_rect(area).galley(pos2(x, area.center().y - text.size().y / 2.0), text, color);
}

#[cfg(test)]
mod tests {
    use super::files::{file_id, tool_id};
    use super::popup::menu_id;
    use super::vms::id;
    use super::*;
    use crate::shell::{CMD, GIT_BASH};
    use crate::shortcuts::Chord;
    use crate::vms::{About, Field, Machine, New, Port, Power, Size};
    use egui::{Modifiers, PointerButton};

    const W: usize = 1000;
    /// High enough to show all settings without scrolling.
    const H: usize = 2800;
    const LEFT: PointerButton = PointerButton::Primary;

    struct Rig {
        bar: Bar,
        settings: Settings,
        tabs: usize,
        active: usize,
        panel: Option<Panel>,
        vms: Vms,
        shells: Vec<Shell>,
        question: Option<Question>,
        hosts: Vec<String>,
        files: Option<Files>,
        busy: bool,
        split: bool,
        folds: bool,
        reopen: bool,
        update: update::State,
        height: usize,
        pixels: Vec<u32>,
    }

    fn label() -> Label<'static> {
        Label { shell: SHELLS[0], title: "a title that is too long for its tab", state: Some(State::Working) }
    }

    impl Rig {
        fn new(tabs: usize, panel: Option<Panel>, settings: Settings) -> Self {
            let bar = Bar::new(crate::screen::Screen::new(1.0, &settings).unwrap().font());
            let mut rig = Self {
                bar,
                settings,
                tabs,
                active: 0,
                panel,
                vms: Vms::default(),
                shells: Vec::new(),
                question: None,
                hosts: vec!["web".into(), "db-1".into(), "db-2".into()],
                files: None,
                busy: false,
                split: true,
                folds: true,
                reopen: true,
                update: update::State::Unknown,
                height: H,
                pixels: vec![0; W * H],
            };
            assert_eq!(rig.draw(), None);
            rig
        }

        fn draw(&mut self) -> Option<Action> {
            let shown = Shown {
                tabs: &(0..self.tabs).map(|_| label()).collect::<Vec<_>>(),
                active: self.active,
                name: None,
                find: None,
                question: self.question.as_ref(),
                maximized: true,
                settings: &self.settings,
                font: "",
                panel: self.panel,
                vms: &self.vms,
                shells: &self.shells,
                recording: None,
                hosts: Some(&self.hosts),
                files: self.files.as_ref().map(|files| (files, 300.0)),
                preedit: "",
                busy: self.busy,
                split: self.split,
                folds: self.folds,
                reopen: self.reopen,
                update: &self.update,
            };
            let (action, changed) = self.bar.update(&shown, 1.0, (W, self.height));
            if changed {
                self.bar.paint(&mut self.pixels);
            }
            action
        }

        fn click(&mut self, id: Id, button: PointerButton) -> Option<Action> {
            assert_eq!(self.draw(), None);
            let pos = self.bar.egui.read_response(id).expect("it is on screen").rect.center();
            self.click_at(pos, button)
        }

        fn click_at(&mut self, pos: Pos2, button: PointerButton) -> Option<Action> {
            self.bar.event(Event::PointerMoved(pos));
            for pressed in [true, false] {
                self.bar.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
            }
            self.draw()
        }

        fn drag(&mut self, from: Pos2, to: Pos2) -> Vec<Action> {
            let press = |pos, pressed| Event::PointerButton { pos, button: LEFT, pressed, modifiers: Modifiers::NONE };
            let mut actions = Vec::new();
            let steps = (0..=10).map(|i| Event::PointerMoved(from.lerp(to, i as f32 / 10.0)));
            for (i, event) in steps.enumerate() {
                self.bar.event(event);
                if i == 0 {
                    self.bar.event(press(from, true));
                }
                let action = self.draw();
                if let Some(Action::Move(_, to)) = action {
                    self.active = to;
                }
                actions.extend(action);
            }
            self.bar.event(press(to, false));
            actions.extend(self.draw());
            actions
        }

        fn choose(&mut self, text: &str, value: Option<&str>) -> Option<Action> {
            self.click(button_id(text, value), LEFT)
        }
    }

    #[test]
    fn a_click_does_what_the_thing_under_the_pointer_says() {
        let mut rig = Rig::new(2, None, Settings { shell: SHELLS[1], ..Settings::default() });
        assert_eq!(rig.click(Id::new(("tab", 1)), LEFT), Some(Action::Select(1)));
        assert_eq!(rig.click(Id::new(("close", 1)), LEFT), Some(Action::Close(1)));
        assert_eq!(rig.click(Id::new(("tab", 1)), PointerButton::Middle), Some(Action::Close(1)));
        assert_eq!(rig.choose(ADD, None), Some(Action::Open(SHELLS[1])), "the default shell");
        assert_eq!(rig.click_at(pos2(700.0, 16.0), LEFT), None);
        assert!(rig.pixels[Bar::height(1.0) * W..].iter().all(|&pixel| pixel == 0), "painted over the terminal");
    }

    #[test]
    fn the_end_of_the_strip_controls_the_window() {
        let mut rig = Rig::new(30, None, Settings::default());
        for (i, action) in [Action::Minimize, Action::Maximize, Action::Quit].into_iter().enumerate() {
            assert_eq!(rig.click(Id::new(("window", i)), LEFT), Some(action));
        }
        let mut rig = Rig::new(30, None, Settings::default());
        let free = pos2(W as f32 - 3.0 * WINDOW - GRIP / 2.0, 16.0);
        assert_eq!(rig.click_at(free, LEFT), None);
        assert_eq!(rig.click_at(free, LEFT), Some(Action::Maximize));
        assert_eq!(rig.drag(free, pos2(300.0, 300.0)), [Action::Drag]);
    }

    #[test]
    fn tabs_are_renamed_with_two_clicks_and_moved_by_dragging() {
        let mut rig = Rig::new(3, None, Settings::default());
        let tab = |i: usize| pos2((i as f32 + 0.5) * TAB, 16.0);
        assert_eq!(rig.click_at(tab(0), LEFT), Some(Action::Select(0)));
        assert_eq!(rig.click_at(tab(0), LEFT), Some(Action::Rename(0)));
        assert_eq!(rig.drag(tab(0), tab(2)), [Action::Move(0, 1), Action::Move(1, 2)]);
        assert_eq!(rig.drag(tab(2), tab(0)), [Action::Move(2, 1), Action::Move(1, 0)]);
        assert_eq!(rig.drag(tab(1), tab(1) + vec2(20.0, 0.0))[0], Action::Select(1));
    }

    #[test]
    fn a_question_blocks_everything_else() {
        let mut rig = Rig::new(2, Some(Panel::Settings), Settings::default());
        let (title, text) = ("要關閉嗎？".into(), "有程式在執行\n\n1".into());
        rig.question = Some(Question { title, text, yes: "關閉", ..Question::default() });
        assert_eq!(rig.click(Id::new(("tab", 1)), LEFT), None);
        assert_eq!(rig.click(step_id("文字大小", "+"), LEFT), None);
        assert_eq!(rig.click(answer_id("取消"), LEFT), Some(Action::Answer(false)));
        assert_eq!(rig.click(answer_id("關閉"), LEFT), Some(Action::Answer(true)));
    }

    #[test]
    fn regression_fb20261230a_a_restart_is_agreed_to_while_the_settings_offer_it_too() {
        let mut rig = Rig::new(1, Some(Panel::Settings), Settings::default());
        rig.update = update::State::Installed("9.0.0".into());
        rig.draw();
        assert_eq!(rig.choose("重新啟動", None), Some(Action::Restart));
        rig.question = Some(Question { yes: "重新啟動", ..Question::default() });
        rig.draw();
        assert_eq!(rig.click(answer_id("重新啟動"), LEFT), Some(Action::Answer(true)));
    }

    #[test]
    fn a_question_can_offer_two_ways_and_say_what_went_wrong() {
        let mut rig = Rig::new(2, None, Settings::default());
        for problem in ["", "下載失敗：無法連到 GitHub（12029），而且這段話長到一行放不下，要接到下一行才看得完"]
        {
            rig.question = Some(Question {
                title: "需要 vm.exe 才能使用虛擬機".into(),
                text: "one\ntwo".into(),
                yes: "下載 vm.exe",
                other: Some("設定 vm.exe 路徑"),
                problem: problem.into(),
                ..Question::default()
            });
            rig.draw();
            assert_eq!(rig.click(answer_id("設定 vm.exe 路徑"), LEFT), Some(Action::Other));
            assert_eq!(rig.click(answer_id("取消"), LEFT), Some(Action::Answer(false)));
            assert_eq!(rig.click(answer_id("下載 vm.exe"), LEFT), Some(Action::Answer(true)));
            let place = |name| rig.bar.egui.read_response(answer_id(name)).unwrap().rect;
            let [no, other, yes] = ["取消", "設定 vm.exe 路徑", "下載 vm.exe"].map(place);
            assert!(no.right() < other.left() && other.right() < yes.left(), "side by side");
            assert!(yes.right() - no.left() <= DIALOG - 48.0, "inside of the dialog");
        }
    }

    #[test]
    fn the_menu_runs_a_command_and_then_closes() {
        let mut rig = Rig::new(1, None, Settings::default());
        for (name, command) in [
            ("WSL", Command::Open(0)),
            ("PowerShell", Command::Open(1)),
            ("SSH 主機", Command::Hosts),
            ("重新打開分頁", Command::Reopen),
            ("收合窗格", Command::Fold),
            ("另存捲動紀錄", Command::Save),
            ("設定", Command::Settings),
        ] {
            assert_eq!(rig.choose(CHEVRON, None), None);
            assert_eq!(rig.bar.popup, Some(Popup::Menu));
            assert_eq!(rig.click(menu_id(name), LEFT), Some(Action::Run(command)));
            assert_eq!(rig.bar.popup, None);
        }
    }

    #[test]
    fn the_menu_does_not_offer_what_would_do_nothing() {
        let mut rig = Rig::new(1, None, Settings::default());
        (rig.split, rig.folds, rig.reopen) = (false, false, false);
        assert_eq!(rig.choose(CHEVRON, None), None);
        for name in ["重新打開分頁", "收合窗格", "同時輸入"] {
            assert_eq!(rig.click(menu_id(name), LEFT), None, "{name}");
            assert_eq!(rig.bar.popup, Some(Popup::Menu), "{name}");
        }
        (rig.split, rig.reopen) = (true, true);
        assert_eq!(rig.click(menu_id("同時輸入"), LEFT), Some(Action::Run(Command::Together)));
    }

    #[test]
    fn a_hint_appears_when_the_pointer_stays_and_goes_away_by_itself() {
        let mut rig = Rig::new(2, None, Settings::default());
        let open = |rig: &Rig| rig.bar.hint.as_ref().filter(|hint| hint.open).map(|hint| hint.text.clone());
        let wait = |rig: &mut Rig| {
            assert!(rig.bar.wake().is_some());
            rig.bar.turn_hint();
            rig.draw();
        };
        let tab = pos2(100.0, 16.0);
        rig.bar.event(Event::PointerMoved(tab));
        rig.draw();
        assert_eq!((open(&rig), rig.bar.over()), (None, false));
        wait(&mut rig);
        assert_eq!(open(&rig).as_deref(), Some("a title that is too long for its tab\n執行中"));
        assert!(rig.bar.over());
        assert!(rig.pixels[Bar::height(1.0) * W..].iter().any(|&pixel| pixel != 0), "it is below the tab");

        rig.bar.event(Event::PointerGone);
        while rig.bar.dirty {
            rig.draw();
        }
        assert_eq!(open(&rig), None, "the pointer went from the tab right into the terminal");
        rig.bar.event(Event::PointerMoved(tab));
        rig.draw();
        wait(&mut rig);
        assert!(rig.bar.over());
        wait(&mut rig);
        assert_eq!((open(&rig), rig.bar.wake()), (None, None), "or it would cover the terminal for ever");
        rig.bar.event(Event::PointerMoved(tab + vec2(5.0, 0.0)));
        rig.draw();
        assert_eq!(rig.bar.wake(), None, "not again on the same tab");

        let new = rig.bar.egui.read_response(button_id(ADD, None)).unwrap().rect.center();
        rig.bar.event(Event::PointerMoved(new));
        rig.draw();
        wait(&mut rig);
        assert_eq!(open(&rig).as_deref(), Some("新分頁（Ctrl+Shift+T）"));
        assert_eq!(rig.click_at(new, LEFT), Some(Action::Open(SHELLS[0])));
        assert_eq!((open(&rig), rig.bar.wake()), (None, None), "the user knows what it is");

        assert_eq!(rig.choose(CHEVRON, None), None);
        rig.draw();
        rig.bar.popup = None;
        rig.draw();
        assert_eq!((open(&rig), rig.bar.wake()), (None, None), "and what the menu is, after closing it");
    }

    #[test]
    fn text_can_be_read_in_every_theme() {
        let light = |color: Color32| {
            let part = |value: u8| match value as f64 / 255.0 {
                value if value <= 0.04045 => value / 12.92,
                value => ((value + 0.055) / 1.055).powf(2.4),
            };
            0.2126 * part(color.r()) + 0.7152 * part(color.g()) + 0.0722 * part(color.b())
        };
        let contrast = |text, behind| (light(text) + 0.05) / (light(behind) + 0.05);
        for theme in &THEMES {
            for behind in [color(theme.background), strip_color(theme), hover_color(theme)] {
                assert!(contrast(MUTED, behind) >= 4.5, "{}: {:.2}", theme.name, contrast(MUTED, behind));
            }
        }
        assert!(contrast(BRIGHT, AGREE) >= 4.5);
    }

    #[test]
    fn a_host_is_found_by_typing_and_chosen_with_a_click() {
        let mut rig = Rig::new(1, None, Settings::default());
        rig.bar.popup = Some(ALL_HOSTS);
        rig.draw();
        assert_eq!(rig.click(menu_id("web"), LEFT), Some(Action::Connect("web".into())));
        assert_eq!(rig.bar.popup, None);
        rig.bar.popup = Some(Popup::Hosts { filter: "db".into(), marked: 0, top: 0 });
        let mut popup = rig.bar.popup.clone().unwrap();
        for (by, name) in [(0, "db-1"), (1, "db-2"), (1, "db-2"), (-5, "db-1")] {
            popup.mark(by, matches(&rig.hosts, &popup));
            assert_eq!(host(&rig.hosts, &popup), Some(name));
        }
        let far = Popup::Hosts { filter: "web".into(), marked: 2, top: 2 };
        assert_eq!(host(&rig.hosts, &far), Some("web"));
        (0..2).for_each(|_| assert_eq!(rig.draw(), None));
        assert!(rig.bar.egui.read_response(menu_id("web")).is_none(), "it does not have the letters");
        assert_eq!(rig.click_at(pos2(900.0, 900.0), LEFT), None);
        assert_eq!(rig.bar.popup, None);
    }

    #[test]
    fn a_long_list_of_hosts_moves_with_the_mark() {
        let mut popup = ALL_HOSTS;
        for (by, expected) in
            [(9, (9, 0)), (3, (12, 3)), (100, (24, 15)), (-3, (21, 15)), (-10, (11, 11)), (-90, (0, 0))]
        {
            popup.mark(by, 25);
            assert!(matches!(popup, Popup::Hosts { marked, top, .. } if (marked, top) == expected), "{popup:?}");
        }
    }

    #[test]
    fn files_are_folded_chosen_and_used_with_the_mouse() {
        let folder = std::env::temp_dir().join(format!("vditerm-list-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("file"), "").unwrap();
        let (send, answers) = std::sync::mpsc::channel();
        let mut files = Files::open(move |listing| send.send(listing).unwrap());
        files.follow(SHELLS[1], &folder.to_string_lossy());
        files.answer(answers.recv().unwrap());
        std::fs::remove_dir_all(&folder).unwrap();
        let [sub, file] = [0, 1].map(|i| files.rows[i].path.clone());
        let mut rig = Rig::new(1, None, Settings::default());
        rig.files = Some(files);
        // Painting takes long here.
        rig.bar.egui.options_mut(|options| options.input_options.max_double_click_delay = 5.0);
        rig.draw();

        let right = PointerButton::Secondary;
        let act = |what| Some(Action::File(what));
        assert_eq!(rig.click(file_id(&file), LEFT), act(Do::Choose(file.clone())));
        let at = rig.bar.egui.read_response(file_id(&file)).unwrap().rect.center();
        assert_eq!(rig.click_at(at, LEFT), act(Do::Insert(file.clone())), "two clicks");
        assert_eq!(rig.click(file_id(&sub), LEFT), act(Do::Fold(sub.clone())));
        assert_eq!(rig.click(tool_id(UP), LEFT), act(Do::Up));
        assert_eq!(rig.click(Id::new("path"), LEFT), act(Do::Edit));

        assert_eq!(rig.click(file_id(&file), right), act(Do::Choose(file.clone())));
        assert_eq!(rig.click(menu_id("複製路徑"), LEFT), act(Do::Copy(file.clone())));
        assert_eq!(rig.bar.popup, None);
        rig.busy = true;
        rig.click(file_id(&sub), right);
        assert_eq!(rig.click(menu_id("cd 到這裡"), LEFT), None, "a program is running");
        rig.busy = false;
        rig.bar.popup = None;
        rig.click(file_id(&sub), right);
        assert_eq!(rig.click(menu_id("cd 到這裡"), LEFT), act(Do::Enter(sub)));
        assert_eq!(rig.click_at(pos2(100.0, 900.0), right), None);
        let root = rig.files.as_ref().unwrap().root.clone();
        assert_eq!(rig.click(menu_id("在這裡開新分頁"), LEFT), act(Do::Tab(root)), "the folder of the list");
    }

    #[test]
    fn a_click_elsewhere_or_on_the_arrow_closes_the_menu() {
        let mut rig = Rig::new(1, None, Settings::default());
        for close in [pos2(900.0, 700.0), pos2(TAB + NEW + MORE / 2.0, 16.0)] {
            assert_eq!(rig.choose(CHEVRON, None), None);
            assert_eq!(rig.bar.popup, Some(Popup::Menu));
            assert_eq!(rig.draw(), None);
            assert_eq!(rig.click_at(close, LEFT), None);
            assert_eq!(rig.bar.popup, None);
        }
    }

    #[test]
    fn buttons_stay_reachable_with_many_tabs() {
        let mut rig = Rig::new(40, None, Settings::default());
        assert_eq!(rig.click(Id::new(("tab", 20)), LEFT), Some(Action::Select(20)), "not closed");
        assert_eq!(rig.choose(ADD, None), Some(Action::Open(SHELLS[0])));
        assert_eq!(rig.choose(CHEVRON, None), None);
        assert_eq!(rig.click(menu_id("設定"), LEFT), Some(Action::Run(Command::Settings)));
    }

    #[test]
    fn each_setting_changes_only_itself() {
        let old = Settings::default();
        let mut rig = Rig::new(1, Some(Panel::Settings), old.clone());
        for (name, sign, new) in [
            ("文字大小", "−", Settings { cell: 8, ..old.clone() }),
            ("文字大小", "+", Settings { cell: 10, ..old.clone() }),
            ("列高", "−", Settings { line_height: 90, ..old.clone() }),
            ("列高", "+", Settings { line_height: 110, ..old.clone() }),
            ("字距", "+", Settings { letter_spacing: 1, ..old.clone() }),
            ("內距", "+", Settings { padding: 10, ..old.clone() }),
        ] {
            assert_eq!(rig.click(step_id(name, sign), LEFT), Some(Action::Change(new)), "{name} {sign}");
        }
        rig.draw();
        assert!(rig.bar.egui.read_response(step_id("字距", "−")).is_none(), "already the smallest");
        assert_eq!(rig.choose("PowerShell", None), Some(Action::Change(Settings { shell: SHELLS[1], ..old.clone() })));
        assert_eq!(rig.choose("Campbell", None), Some(Action::Change(Settings { theme: &THEMES[2], ..old.clone() })));
        assert_eq!(rig.choose("5 萬行", None), Some(Action::Change(Settings { scrollback: 50_000, ..old.clone() })));
        let underline = Settings { cursor: CURSORS[2].1, ..old.clone() };
        assert_eq!(rig.choose("底線", None), Some(Action::Change(underline)));
        let quiet = Settings { ask: false, ..old.clone() };
        assert_eq!(rig.choose("有程式在執行時先問", Some("")), Some(Action::Change(quiet)));
        assert_eq!(rig.choose("自動更新", Some("")), Some(Action::Change(Settings { update: false, ..old.clone() })));
        assert_eq!(rig.choose("WSL", None), None, "already chosen");
        assert_eq!(rig.choose("關閉窗格", Some("")), Some(Action::Record(Some(4))));
        assert_eq!(rig.choose("贊助開發", None), Some(Action::Sponsor));
        assert_eq!(rig.choose(CROSS, None), Some(Action::Show(None)));

        assert_eq!(rig.choose("", Some("")), None, "opens the list of fonts");
        let font = fonts::families().remove(0);
        assert_eq!(rig.choose(&font, None), Some(Action::Change(Settings { font, ..old })));

        let mut content = rig.pixels.chunks(W).skip(Bar::height(1.0)).flat_map(|row| &row[..W - PANEL as usize]);
        assert!(content.all(|&pixel| pixel == 0), "painted over the terminal");
    }

    #[test]
    fn shells_that_are_there_and_programs_of_the_user_can_be_opened_and_be_the_default() {
        let long = "a program with a name that is much too long for the menu and the settings";
        let programs = vec![Shell::chosen(long, r"D:\a\nu.exe"), Shell::chosen("設定", r"D:\b\設定.exe")];
        let old = Settings { programs: programs.clone(), ..Settings::default() };
        let mut rig = Rig::new(1, Some(Panel::Settings), old.clone());
        rig.shells = vec![GIT_BASH, CMD];
        rig.draw();
        let to = |shell| Some(Action::Change(Settings { shell, ..old.clone() }));
        assert_eq!(rig.choose("Git Bash", None), to(GIT_BASH));
        for shell in &programs {
            assert_eq!(rig.click(program_id(*shell), LEFT), to(*shell));
        }
        assert_eq!(rig.choose("選擇其他程式", None), Some(Action::ChooseShell));
        for (name, shell) in
            [("命令提示字元", CMD), (programs[0].program, programs[0]), (programs[1].program, programs[1])]
        {
            assert_eq!(rig.choose(CHEVRON, None), None);
            assert_eq!(rig.click(menu_id(name), LEFT), Some(Action::Open(shell)));
        }
        assert_eq!(rig.choose(CHEVRON, None), None);
        assert_eq!(rig.click(menu_id("設定"), LEFT), Some(Action::Run(Command::Settings)), "not the program");
    }

    #[test]
    fn wsl_is_the_default_after_the_program_that_was_is_removed() {
        let programs = vec![Shell::chosen("a", r"D:\a.exe"), Shell::chosen("b", r"D:\b.exe")];
        let old = Settings { shell: programs[0], programs: programs.clone(), ..Settings::default() };
        let mut rig = Rig::new(1, Some(Panel::Settings), old.clone());
        for (removed, left, shell) in [(0, 1, SHELLS[0]), (1, 0, programs[0])] {
            let new = Settings { shell, programs: vec![programs[left]], ..old.clone() };
            assert_eq!(rig.click(remove_id(programs[removed]), LEFT), Some(Action::Change(new)));
        }
    }

    fn machine(name: &str, power: Power) -> Machine {
        let size = Size { cpus: 2, memory: 2048, disk: 20 };
        let system = "Ubuntu".into();
        Machine {
            name: name.into(),
            system,
            power,
            size,
            used: 4.4,
            drive: String::new(),
            resized: false,
            init: String::new(),
        }
    }

    #[test]
    fn machines_are_only_there_when_the_user_wants_them() {
        let mut rig = Rig::new(1, Some(Panel::Settings), Settings::default());
        let on = Settings { vms: true, ..Settings::default() };
        assert_eq!(rig.choose("虛擬機功能", Some("")), Some(Action::Change(on.clone())));
        assert!(rig.bar.egui.read_response(button_id("管理虛擬機", None)).is_none());
        rig.settings = on.clone();
        rig.vms.machines = Some(vec![machine("dev", Power::On), machine("old", Power::Off)]);
        rig.draw();
        assert_eq!(rig.choose("管理虛擬機", None), Some(Action::Show(Some(Panel::Machines))));
        let dev = Shell::machine("dev");
        assert_eq!(rig.choose("dev", None), Some(Action::Change(Settings { shell: dev, ..on })));
        for (name, action) in
            [("old", Action::Open(Shell::machine("old"))), ("管理虛擬機", Action::Show(Some(Panel::Machines)))]
        {
            assert_eq!(rig.choose(CHEVRON, None), None);
            assert_eq!(rig.click(menu_id(name), LEFT), Some(action));
        }
    }

    #[test]
    fn regression_fb20261230b_the_machines_lead_back_to_the_same_place_in_the_settings() {
        let mut rig = Rig::new(1, Some(Panel::Settings), Settings { vms: true, ..Settings::default() });
        rig.vms.machines = Some(Vec::new());
        rig.height = 800;
        rig.draw();
        rig.bar.scroll(600.0, false);
        rig.draw();
        let place = |rig: &mut Rig| {
            (0..2).for_each(|_| assert_eq!(rig.draw(), None));
            rig.bar.egui.read_response(button_id("管理虛擬機", None)).expect("it is on screen").rect
        };
        let before = place(&mut rig);
        assert_eq!(rig.choose("管理虛擬機", None), Some(Action::Show(Some(Panel::Machines))));
        rig.panel = Some(Panel::Machines);
        rig.draw();
        assert_eq!(rig.choose(BACK, None), Some(Action::Show(Some(Panel::Settings))));
        rig.panel = Some(Panel::Settings);
        assert_eq!(place(&mut rig), before);
    }

    #[test]
    fn a_vm_that_is_gone_can_be_downloaded_or_chosen_again() {
        let act = |order| Some(Action::Vm(order));
        for panel in [Panel::Settings, Panel::Machines] {
            let mut rig = Rig::new(1, Some(panel), Settings { vms: true, ..Settings::default() });
            let there = |rig: &mut Rig, what: &str| {
                (0..2).for_each(|_| assert_eq!(rig.draw(), None));
                rig.bar.egui.read_response(id("", what)).is_some()
            };
            assert!(!there(&mut rig, "下載"), "not before it is known whether that is needed");
            rig.vms.problem = Some("找不到 vm.exe".into());
            rig.draw();
            assert_eq!(rig.click(id("", "下載"), LEFT), act(Order::Download));
            assert_eq!(rig.click(id("", "路徑"), LEFT), act(Order::Program));
            rig.vms.work = vec![(ITSELF.into(), "正在下載 vm.exe…".into())];
            assert!(!there(&mut rig, "下載"), "not twice");
            assert!(there(&mut rig, "路徑"), "a slow download is not the only way");
        }
    }

    #[test]
    fn the_user_changes_between_the_downloaded_vm_and_their_own() {
        let mut rig = Rig::new(1, Some(Panel::Settings), Settings { vms: true, ..Settings::default() });
        let act = |order| Some(Action::Vm(order));
        (rig.vms.machines, rig.vms.downloaded) = (Some(Vec::new()), true);
        rig.draw();
        assert_eq!(rig.click(id("", "下載"), LEFT), None, "it is in use");
        assert_eq!(rig.click(id("", "路徑"), LEFT), act(Order::Program));
        rig.settings.vm_program = r"D:\vm.exe".into();
        rig.draw();
        assert_eq!(rig.click(id("", "下載"), LEFT), act(Order::Download));
        assert_eq!(rig.click(id("", "路徑"), LEFT), act(Order::Program), "another one");
    }

    #[test]
    fn the_user_looks_for_a_newer_vm_and_turns_its_updates_off() {
        let mut rig = Rig::new(1, Some(Panel::Settings), Settings { vms: true, ..Settings::default() });
        let act = |order| Some(Action::Vm(order));
        rig.vms.machines = Some(Vec::new());
        for (updates, order) in [(true, Order::Updates(false)), (false, Order::Updates(true))] {
            rig.vms.about = Some(About { version: "0.4.0".into(), updates: Some(updates) });
            rig.draw();
            assert_eq!(rig.click(id("", "自動更新"), LEFT), act(order));
        }
        assert_eq!(rig.click(id("", "檢查更新"), LEFT), act(Order::Update));
        rig.vms.work = vec![(ITSELF.into(), "正在更新 vm.exe…".into())];
        rig.vms.about = Some(About { version: "0.3.1".into(), updates: None });
        (0..2).for_each(|_| assert_eq!(rig.draw(), None));
        for (what, why) in [("檢查更新", "not twice"), ("自動更新", "it does not say whether that is on")] {
            assert!(rig.bar.egui.read_response(id("", what)).is_none(), "{why}");
        }
    }

    #[test]
    fn machines_cannot_be_turned_on_twice_while_vm_is_downloaded() {
        let mut rig = Rig::new(1, Some(Panel::Settings), Settings::default());
        rig.vms.work = vec![(ITSELF.into(), "正在下載 vm.exe…".into())];
        (0..2).for_each(|_| assert_eq!(rig.draw(), None));
        assert!(rig.bar.egui.read_response(button_id("虛擬機功能", Some(""))).is_none());
        rig.vms.work.clear();
        rig.vms.failed = Some((ITSELF.into(), "下載 vm.exe 失敗：x".into()));
        rig.draw();
        let on = Settings { vms: true, ..Settings::default() };
        assert_eq!(rig.choose("虛擬機功能", Some("")), Some(Action::Change(on)), "again");
    }

    #[test]
    fn each_machine_has_its_own_buttons() {
        let mut rig = Rig::new(1, Some(Panel::Machines), Settings { vms: true, ..Settings::default() });
        rig.vms.machines = Some(vec![machine("dev", Power::On), machine("old", Power::Off)]);
        rig.draw();
        let act = |order| Some(Action::Vm(order));
        for (name, what, order) in [
            ("dev", "打開", Order::Open("dev".into())),
            ("dev", "關機", Order::Stop("dev".into())),
            ("old", "開機", Order::Start("old".into())),
            ("old", "調整", Order::Show("old".into())),
        ] {
            assert_eq!(rig.click(id(name, what), LEFT), act(order), "{name} {what}");
        }

        let port = |windows, added| Port { windows, machine: 80, problem: String::new(), added };
        (rig.vms.shown, rig.vms.ports) = (Some("dev".into()), Some(vec![port(80, false), port(8080, true)]));
        let size = Size { cpus: 2, memory: 2048, disk: 20 };
        rig.draw();
        for (what, sign, size) in [
            ("dev CPU", "−", Size { cpus: 1, ..size }),
            ("dev 記憶體", "+", Size { memory: 2560, ..size }),
            ("dev 硬碟", "+", Size { disk: 25, ..size }),
        ] {
            assert_eq!(rig.click(step_id(what, sign), LEFT), act(Order::Think(size)), "{what}");
        }
        (0..2).for_each(|_| assert_eq!(rig.draw(), None));
        assert!(rig.bar.egui.read_response(step_id("dev 硬碟", "−")).is_none(), "a disk can only grow");
        assert!(rig.bar.egui.read_response(id("dev", "套用")).is_none(), "nothing has changed");
        rig.vms.size = Some(Size { cpus: 1, ..size });
        rig.draw();
        assert_eq!(rig.click(id("dev", "套用"), LEFT), act(Order::Resize));
        assert_eq!(rig.click(id("dev", "移除 8080"), LEFT), act(Order::RemovePort(8080)));
        assert!(rig.bar.egui.read_response(id("dev", "移除 80")).is_none(), "it comes and goes with its program");
        assert_eq!(rig.click(id("", "port"), LEFT), act(Order::Type(Some(Field::Port))));
        assert_eq!(rig.click(id("dev", "執行初始化腳本"), LEFT), act(Order::Init("dev".into())));
        assert!(rig.bar.egui.read_response(id("dev", "重跑初始化")).is_none(), "it has no script yet");
        for init in ["unfinished", "done"] {
            rig.vms.machines.as_mut().unwrap()[0].init = init.into();
            rig.draw();
            assert_eq!(rig.click(id("dev", "重跑初始化"), LEFT), act(Order::InitAgain("dev".into())), "{init}");
            assert_eq!(rig.click(id("dev", "執行初始化腳本"), LEFT), act(Order::Init("dev".into())), "{init}");
        }
        rig.vms.machines.as_mut().unwrap()[0].init = "running".into();
        (0..2).for_each(|_| assert_eq!(rig.draw(), None));
        for what in ["重跑初始化", "執行初始化腳本"] {
            assert!(rig.bar.egui.read_response(id("dev", what)).is_none(), "not twice at the same time: {what}");
        }
        assert_eq!(rig.click(id("dev", "強制關機"), LEFT), act(Order::Cut("dev".into())));
        assert_eq!(rig.click(id("dev", "刪除"), LEFT), act(Order::Delete("dev".into())));

        rig.vms.work = vec![("dev".into(), "正在關機…".into())];
        (0..2).for_each(|_| assert_eq!(rig.draw(), None));
        for what in ["關機", "套用", "執行初始化腳本", "刪除"] {
            assert!(rig.bar.egui.read_response(id("dev", what)).is_none(), "{what}");
        }
        assert!(rig.bar.egui.read_response(id("old", "開機")).is_some());
    }

    #[test]
    fn what_the_user_opens_is_on_screen_below_many_machines() {
        let mut rig = Rig::new(1, Some(Panel::Machines), Settings { vms: true, ..Settings::default() });
        let names = ["a", "b", "c", "d", "e"];
        rig.vms.machines = Some(names.map(|name| machine(name, Power::Off)).into());
        rig.height = 700;
        let bottom = |rig: &mut Rig, name: &str, what: &str| {
            (0..3).for_each(|_| assert_eq!(rig.draw(), None));
            rig.bar.egui.read_response(id(name, what)).map(|button| button.rect.bottom())
        };
        assert!(bottom(&mut rig, "", "新增").is_some());
        rig.vms.new = Some(New::default());
        assert!(bottom(&mut rig, "", "建立").is_some_and(|y| y < 700.0));
        rig.vms.new = None;
        rig.bar.scroll(-1000.0, false);
        assert!(bottom(&mut rig, "a", "打開").is_some_and(|y| y > 100.0), "the user can still scroll");
        rig.vms.shown = Some("e".into());
        assert!(bottom(&mut rig, "e", "刪除").is_some_and(|y| y < 700.0));
    }

    #[test]
    fn a_new_machine_needs_names_that_are_right_and_free() {
        let mut rig = Rig::new(1, Some(Panel::Machines), Settings { vms: true, ..Settings::default() });
        rig.vms.machines = Some(vec![machine("dev", Power::On)]);
        rig.draw();
        assert_eq!(rig.click(id("", "新增"), LEFT), Some(Action::Vm(Order::Plan(Some(New::default())))));
        for (name, user, right) in [
            ("dev", "", false),
            ("Dev", "", false),
            ("helper", "", false),
            ("", "Me", false),
            ("", "2me", false),
            ("", "-me", false),
            ("dev-2", "my_name-2", true),
            ("", "", true),
        ] {
            rig.vms.new = Some(New { name: name.into(), user: user.into(), ..New::default() });
            (0..2).for_each(|_| assert_eq!(rig.draw(), None));
            assert_eq!(rig.bar.egui.read_response(id("", "建立")).is_some(), right, "{name} {user}");
        }
        let debian = Order::Plan(Some(New { system: "debian", ..New::default() }));
        assert_eq!(rig.click(id("", "Debian"), LEFT), Some(Action::Vm(debian)));
        assert_eq!(rig.click(id("", "使用者"), LEFT), Some(Action::Vm(Order::Type(Some(Field::User)))));
        assert_eq!(rig.click(id("", "建立"), LEFT), Some(Action::Vm(Order::Make)));
        assert_eq!(rig.click(id("", "取消"), LEFT), Some(Action::Vm(Order::Plan(None))));
    }

    #[test]
    fn an_update_is_installed_and_then_used() {
        let mut rig = Rig::new(1, Some(Panel::Settings), Settings::default());
        assert_eq!(rig.choose("檢查更新", None), Some(Action::Update));
        rig.update = update::State::Working("正在檢查…");
        rig.draw();
        rig.draw();
        assert!(rig.bar.egui.read_response(button_id("檢查更新", None)).is_none(), "it would do nothing");
        rig.update = update::State::Found("9.0.0".into());
        rig.draw();
        assert_eq!(rig.choose("下載並安裝", None), Some(Action::Update));
        rig.update = update::State::Installed("9.0.0".into());
        rig.draw();
        assert_eq!(rig.choose("重新啟動", None), Some(Action::Restart));
        assert_eq!(rig.choose(CHEVRON, None), None);
        assert_eq!(rig.click(menu_id("重新啟動以更新"), LEFT), Some(Action::Restart));
    }

    #[test]
    fn it_paints_only_when_something_looks_different() {
        let mut rig = Rig::new(1, Some(Panel::Settings), Settings::default());
        while rig.bar.dirty {
            rig.draw();
        }
        let paints = |rig: &mut Rig, at: Pos2| {
            rig.pixels.fill(1);
            rig.bar.event(Event::PointerMoved(at));
            rig.draw();
            rig.pixels.iter().any(|&pixel| pixel != 1)
        };
        let button = rig.bar.egui.read_response(button_id("Campbell", None)).unwrap().rect;
        assert!(paints(&mut rig, button.center()), "it is highlighted");
        assert!(!paints(&mut rig, button.center() + vec2(3.0, 0.0)));
        rig.bar.stale = true;
        assert!(paints(&mut rig, button.center()));
    }

    #[test]
    fn shortcuts_can_be_reset() {
        let mut changed = Settings { cell: 12, ..Settings::default() };
        changed.bind(0, Chord::parse("Ctrl+T"));
        let mut rig = Rig::new(1, Some(Panel::Settings), changed);
        let reset = Settings { cell: 12, ..Settings::default() };
        assert_eq!(rig.choose("快捷鍵全部改回預設", None), Some(Action::Change(reset)));
    }
}
