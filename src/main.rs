#![windows_subsystem = "windows"]

mod bar;
#[cfg(windows)]
mod direct;
mod emoji;
mod files;
mod find;
mod fonts;
mod history;
mod hosts;
mod icons;
mod keys;
mod layout;
mod links;
mod panes;
mod paths;
mod programs;
mod pty;
mod save;
mod screen;
mod selection;
mod session;
mod settings;
mod shell;
mod shortcuts;
#[cfg(all(test, target_os = "linux"))]
mod stress;
mod update;
mod vms;

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::term::TermMode;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, ResizeDirection, UserAttentionType, Window, WindowId};

use bar::{Action, Bar, Label, Panel, Popup, Question, Shown};
use files::Files;
use find::{Pattern, Step};
use history::Rows;
use layout::{Saved, Store, Tab};
use links::Link;
use panes::{Area, Tree};
use screen::Screen;
use selection::Kind;
use session::{Message, Session};
use settings::{CELL, FILES, Settings};
use shell::{SHELLS, Shell, State, WSL};
use shortcuts::{Chord, Command};
use vms::{Task, Vms};

const FRAME: Duration = Duration::from_millis(16);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const FOCUSED_BORDER: u32 = 0x3b8eea;
/// Around all panes while the user types into them at once.
const TOGETHER_BORDER: u32 = 0xf5a623;
const SMALLEST_PANE: (u16, u16) = (20, 4);
/// A shell that takes longer than this to start says so.
const SLOW_START: Duration = Duration::from_millis(500);
/// In milliseconds. The old window closes then, even if the new one is not there.
#[cfg(windows)]
const LONGEST_START: u32 = 60_000;
/// Between two steps while a selection is held past the edge of its pane.
const EDGE_STEP: Duration = Duration::from_millis(40);
/// How many closed tabs can be opened again.
const CLOSED: usize = 10;

struct Gui {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    screen: Screen,
    bar: Bar,
    has_icon: bool,
}

struct Search {
    text: String,
    pattern: Option<Pattern>,
    /// The number of the current match, and how many there are.
    found: Option<(usize, usize)>,
}

/// What the pointer is moving until the button is let go.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    /// The divider before this pane.
    Divider(usize),
    /// The edge of the list of files.
    Files,
    /// The scroll bar of this pane, held this far below its top.
    ScrollBar(usize, f64),
    /// The text selection of the focused pane.
    Selection,
    /// Nothing here: the click opened a link, or Windows is resizing the window.
    Other,
}

/// What happens when the user agrees.
enum Then {
    Close(Vec<usize>),
    Quit {
        restart: bool,
    },
    Paste(String),
    /// Switch off this virtual machine, cut its power, or delete it.
    Stop(String),
    Cut(String),
    Delete(String),
    /// Download vm.exe, or QEMU for it.
    GetVm,
    GetQemu,
}

struct App {
    proxy: EventLoopProxy<Message>,
    gui: Option<Gui>,
    size: (usize, usize),
    sessions: Vec<Session>,
    tabs: Vec<Tab>,
    active: usize,
    search: Option<Search>,
    /// The new name of the active tab, while the user types it.
    name: Option<String>,
    asking: Option<(Question, Then)>,
    /// The tabs that were closed, by their places and what `layout` writes for them.
    closed: Vec<(usize, String)>,
    /// Whether the user types into all panes of the tab at once.
    together: bool,
    /// The list of files, while it is open.
    files: Option<Files>,
    /// The computers to connect to, as they were the last time.
    hosts: Option<Vec<String>>,
    update: update::State,
    /// Whether to start again after the window has closed.
    restart: bool,
    /// Where the tabs are kept for the next time, unless another window does that.
    store: Option<Store>,
    settings: Settings,
    /// What is open at the right of the window.
    panel: Option<Panel>,
    vms: Vms,
    /// The shells of `shell::OTHERS` that are there.
    shells: Vec<Shell>,
    /// The shortcut that gets the next keys pressed.
    recording: Option<usize>,
    next_id: usize,
    modifiers: ModifiersState,
    focused: bool,
    preedit: String,
    caret: Area,
    pointer: PhysicalPosition<f64>,
    pressed: Option<MouseButton>,
    /// Whether the button that is down was pressed on the tab strip or the settings.
    pressed_on_bar: bool,
    dragging: Option<Drag>,
    /// The web address the pointer is on, while Ctrl is down.
    link: Option<Link>,
    cursor: CursorIcon,
    hovered: Point<usize>,
    click: (Instant, Point<usize>, u8),
    wheel: f64,
    /// How many steps larger to make the text.
    zoom: i32,
    edge_step: Instant,
    dirty: bool,
    drawn: Instant,
}

impl App {
    fn new(proxy: EventLoopProxy<Message>, settings: Settings) -> Self {
        Self {
            proxy,
            gui: None,
            size: (0, 0),
            sessions: Vec::new(),
            tabs: Vec::new(),
            active: 0,
            search: None,
            name: None,
            asking: None,
            closed: Vec::new(),
            together: false,
            files: None,
            hosts: None,
            update: update::State::default(),
            restart: false,
            store: Store::open(),
            settings,
            panel: None,
            vms: Vms::default(),
            shells: Vec::new(),
            recording: None,
            next_id: 0,
            modifiers: ModifiersState::empty(),
            focused: true,
            preedit: String::new(),
            caret: Area::default(),
            pointer: PhysicalPosition::default(),
            pressed: None,
            pressed_on_bar: false,
            dragging: None,
            link: None,
            cursor: CursorIcon::Default,
            hovered: Point::default(),
            click: (Instant::now() - DOUBLE_CLICK, Point::default(), 0),
            wheel: 0.0,
            zoom: 0,
            edge_step: Instant::now(),
            dirty: true,
            drawn: Instant::now() - FRAME,
        }
    }

    fn scale(&self) -> f64 {
        self.gui.as_ref().map_or(1.0, |gui| gui.window.scale_factor())
    }

    /// The window below the tab strip, between the files and the panel.
    fn content(&self) -> Area {
        let top = Bar::height(self.scale());
        let side = if self.panel.is_some() { Bar::panel_width(self.scale()) } else { 0 };
        let wanted = (self.settings.files_width as f64 * self.scale()) as usize;
        let x = if self.files.is_some() { wanted.min(self.size.0 / 2) } else { 0 };
        Area { x, y: top, w: self.size.0.saturating_sub(x + side), h: self.size.1.saturating_sub(top) }
    }

    /// Whether something covers part of the terminal.
    fn covered(&self) -> bool {
        self.asking.is_some() || self.gui.as_ref().is_some_and(|gui| gui.bar.popup.is_some())
    }

    fn border(&self) -> usize {
        (2.0 * self.scale()) as usize
    }

    fn grid(&self, area: Area) -> WindowSize {
        let screen = &self.gui.as_ref().expect("window exists").screen;
        WindowSize {
            num_cols: (area.w / screen.cell_w).max(2) as u16,
            num_lines: (area.h / screen.cell_h).max(1) as u16,
            cell_width: screen.cell_w as u16,
            cell_height: screen.cell_h as u16,
        }
    }

    fn padding(&self) -> usize {
        (self.settings.padding as f64 * self.scale()) as usize
    }

    /// A pane without its border, its text, and its scroll bar. A pane alone in its tab has no border.
    fn parts(&self, frame: Area, alone: bool) -> [Area; 3] {
        let inside = if alone { frame } else { frame.inside(self.border()) };
        let strip = self.strip().min(inside.w);
        let text = Area { w: inside.w - strip, ..inside }.inside(self.padding());
        [inside, text, Area { x: inside.x + inside.w - strip, w: strip, ..inside }]
    }

    /// How wide the scroll bar is.
    fn strip(&self) -> usize {
        (10.0 * self.scale()) as usize
    }

    fn session(&self, id: usize) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    fn focused(&self) -> Option<&Session> {
        self.session(self.tabs.get(self.active)?.focus)
    }

    fn focused_mut(&mut self) -> Option<&mut Session> {
        let id = self.tabs.get(self.active)?.focus;
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    fn spawn(&mut self, shell: Shell, folder: &str, task: Option<&Task>, size: WindowSize) -> Option<usize> {
        let (shell, folder) = if self.usable(shell) { (shell, folder) } else { (WSL, "") };
        match Session::spawn(self.next_id, shell, folder, task, size, &self.settings, self.proxy.clone()) {
            Ok(mut session) => {
                let machine = self.vms.find(shell.name).filter(|_| shell.is_machine());
                session.drive = machine.map_or(String::new(), |machine| machine.drive.clone());
                self.sessions.push(session);
            }
            Err(e) => {
                alert(&format!("無法啟動 {}：{e}", shell.name));
                return None;
            }
        }
        self.next_id += 1;
        Some(self.next_id - 1)
    }

    fn open(&mut self, shell: Shell, folder: &str) -> Option<&mut Session> {
        self.open_new(shell, folder, None)
    }

    /// `task` is for a virtual machine that is not ready for a shell yet.
    fn open_new(&mut self, shell: Shell, folder: &str, task: Option<&Task>) -> Option<&mut Session> {
        let size = self.grid(self.parts(self.content(), true)[1]);
        let id = self.spawn(shell, folder, task, size)?;
        self.tabs.push(Tab { tree: Tree::Pane(id), focus: id, name: String::new() });
        self.select(self.tabs.len() - 1);
        self.focused_mut()
    }

    /// Start the shell of a pane once more, in its place.
    fn start_over(&mut self, id: usize) {
        let Some(old) = self.sessions.iter_mut().find(|s| s.id == id) else { return };
        let (folder, app) = (old.folder(), self.proxy.clone());
        match Session::spawn(id, old.shell, &folder, old.task.as_ref(), old.size, &self.settings, app) {
            Ok(new) => *old = new,
            Err(e) => alert(&format!("無法啟動 {}：{e}", old.shell.name)),
        }
        self.layout();
    }

    /// Open the tabs of the last time again. Returns false if there are none.
    fn restore(&mut self) -> bool {
        let Some(saved) = self.store.as_ref().and_then(Store::load) else { return false };
        let active = saved.active;
        let opened = self.open_saved(saved, 0);
        if opened {
            self.select(active);
        }
        opened
    }

    /// Put saved tabs at this place among the others. Returns false if a shell cannot start.
    fn open_saved(&mut self, saved: Saved, at: usize) -> bool {
        let (content, first) = (self.content(), self.next_id);
        for tab in &saved.tabs {
            let areas = tab.tree.areas(content);
            for &(id, frame) in &areas {
                let (shell, folder) = &saved.panes[id];
                let size = self.grid(self.parts(frame, areas.len() == 1)[1]);
                if self.spawn(*shell, folder, None, size).is_none() {
                    self.sessions.retain(|s| s.id < first);
                    return false;
                }
            }
        }
        let tabs = saved.tabs.into_iter().map(|mut tab| {
            tab.tree.shift(first);
            tab.focus += first;
            tab
        });
        self.tabs.splice(at..at, tabs);
        true
    }

    /// Open the tab that was closed last again, without its programs.
    fn reopen(&mut self) {
        let Some((at, saved)) = self.closed.pop() else { return };
        let at = at.min(self.tabs.len());
        if layout::read(&saved).is_some_and(|saved| self.open_saved(saved, at)) {
            self.active += usize::from(at <= self.active);
            self.select(at);
        }
    }

    fn pane(&self, id: usize) -> (Shell, String) {
        self.session(id).map_or((self.settings.shell, String::new()), |s| (s.shell, s.folder()))
    }

    /// Keep the tabs for the next time. Not only at the end, because the computer can be switched off.
    fn remember(&mut self) {
        if matches!(self.dragging, Some(Drag::Divider(_))) {
            return;
        }
        let Some(mut store) = self.store.take() else { return };
        match store.save(layout::write(&self.tabs, self.active, |id| self.pane(id))) {
            Ok(()) => self.store = Some(store),
            Err(e) => alert(&format!("無法記住分頁：{e}")),
        }
    }

    /// Open another pane like the focused one and in the same folder, beside it or below it.
    fn split(&mut self, beside: bool) {
        let Some(session) = self.focused() else { return };
        let (id, shell, frame, folder) = (session.id, session.shell, session.view.frame, session.folder());
        let size = self.grid(self.parts(frame.halves(beside, 0.5)[1], false)[1]);
        if size.num_cols < SMALLEST_PANE.0 || size.num_lines < SMALLEST_PANE.1 {
            return;
        }
        if let Some(new) = self.spawn(shell, &folder, None, size) {
            self.tabs[self.active].tree.split(id, new, beside);
            self.layout();
            self.focus(new);
        }
    }

    /// Fold panes of the active tab, or bring them back. A program alone in its tab leaves its place to a new shell.
    /// Returns false if there is nothing to fold.
    fn fold(&mut self, fill: bool) -> bool {
        let content = self.content();
        if let Some(session) = self.focused().filter(|s| !fill && s.busy())
            && self.tabs[self.active].tree.ids().len() == 1
        {
            let (id, shell, folder, size) = (session.id, session.shell, session.folder(), session.size);
            let Some(new) = self.spawn(shell, &folder, None, size) else { return true };
            self.tabs[self.active].tree.split(id, new, true);
        }
        let Some(tab) = self.tabs.get_mut(self.active) else { return false };
        let next = if fill { tab.tree.fill(tab.focus) } else { tab.tree.fold(content, tab.focus) };
        let Some(next) = next else { return false };
        self.layout();
        self.focus(next);
        true
    }

    fn select(&mut self, tab: usize) {
        self.finish_name();
        self.report_focus(false);
        self.together &= tab == self.active;
        self.active = tab;
        self.layout();
        self.focus_changed();
    }

    fn focus(&mut self, id: usize) {
        self.report_focus(false);
        self.tabs[self.active].focus = id;
        self.focus_changed();
    }

    fn focus_changed(&mut self) {
        self.report_focus(true);
        self.preedit.clear();
        self.search = None;
        self.recording = None;
        self.seen();
        self.follow_shell();
        self.repaint();
    }

    /// The user is looking at the active tab.
    fn seen(&mut self) {
        let Some(tab) = self.tabs.get(self.active).filter(|_| self.focused) else { return };
        let ids = tab.tree.shown();
        self.sessions.iter_mut().filter(|s| ids.contains(&s.id)).for_each(|s| s.unseen = None);
        self.repaint_bar();
    }

    /// Something happened in a pane. Mark its tab until the user looks at it.
    fn notice(&mut self, id: usize, state: State) {
        if self.focused && self.tabs.get(self.active).is_some_and(|tab| tab.tree.shown().contains(&id)) {
            return;
        }
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
            session.unseen = session.unseen.max(Some(state));
        }
        if let Some(gui) = self.gui.as_ref().filter(|_| !self.focused) {
            gui.window.request_user_attention(Some(UserAttentionType::Informational));
        }
        self.repaint_bar();
    }

    /// Give the active tab the name the user typed. An empty one brings its own title back.
    fn finish_name(&mut self) {
        if let Some(name) = self.name.take() {
            self.tabs[self.active].name = name.trim().into();
            self.preedit.clear();
            self.repaint_bar();
        }
    }

    fn report_focus(&self, focused: bool) {
        if let Some(session) = self.focused()
            && session.term.lock().mode().contains(TermMode::FOCUS_IN_OUT)
        {
            session.write(if focused { b"\x1b[I" } else { b"\x1b[O" }.as_slice());
        }
    }

    fn repaint_bar(&mut self) {
        if let Some(gui) = &mut self.gui {
            gui.bar.dirty = true;
        }
        self.dirty = true;
    }

    fn repaint(&mut self) {
        self.sessions.iter_mut().for_each(|s| s.view.reset());
        if let Some(gui) = &mut self.gui {
            gui.bar.stale = true;
        }
        self.repaint_bar();
    }

    /// Give every pane its place in the window. The other tabs get theirs when they are shown.
    fn layout(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let panes = tab.tree.areas(self.content());
        self.together &= panes.len() > 1;
        for &(id, frame) in &panes {
            let [inside, area, bar] = self.parts(frame, panes.len() == 1);
            let size = self.grid(area);
            if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
                (session.view.frame, session.view.inside) = (frame, inside);
                (session.view.area, session.view.bar) = (area, bar);
                // Rearranging a long scrollback takes too long to do at every step.
                if !matches!(self.dragging, Some(Drag::Divider(_) | Drag::Files)) {
                    session.resize(size);
                }
            }
        }
        self.repaint();
    }

    fn show_panel(&mut self, panel: Option<Panel>) {
        self.panel = panel;
        (self.recording, self.vms.typing) = (None, None);
        if panel.is_some() {
            self.read_vms();
            self.find_shells();
        }
        self.layout();
    }

    fn change(&mut self, mut settings: Settings) {
        if !self.has_vm(&mut settings) {
            return;
        }
        settings.hide_machines();
        if (settings.scrollback, settings.cursor) != (self.settings.scrollback, self.settings.cursor) {
            self.sessions.iter().for_each(|s| s.apply(&settings));
        }
        let updates = settings.update && !self.settings.update;
        let vms = (settings.vms, &settings.vm_program) != (self.settings.vms, &self.settings.vm_program);
        self.settings = settings;
        if vms {
            self.vms_changed();
        }
        if updates {
            self.update();
        }
        self.recording = None;
        let scale = self.scale();
        if let Some(gui) = &mut self.gui {
            gui.screen.apply(scale, &self.settings);
        }
        self.layout();
        if let Err(e) = self.settings.save() {
            alert(&format!("無法儲存設定：{e}"));
        }
    }

    /// Give the shortcut being changed the keys the user pressed.
    fn record(&mut self, row: usize, key: &Key, chord: Option<Chord>) {
        match key {
            Key::Named(NamedKey::Escape) => {
                self.recording = None;
                return self.repaint_bar();
            }
            Key::Named(NamedKey::Backspace) if chord.is_none() => {}
            _ if chord.is_none() => return,
            _ => {}
        }
        let mut settings = self.settings.clone();
        settings.bind(row, chord);
        self.change(settings);
    }

    fn resize(&mut self) {
        let Some(gui) = &mut self.gui else { return };
        let PhysicalSize { width, height } = gui.window.inner_size();
        self.size = (width as usize, height as usize);
        let (Some(width), Some(height)) = (NonZeroU32::new(width), NonZeroU32::new(height)) else {
            return;
        };
        if let Err(e) = gui.surface.resize(width, height) {
            fatal(&format!("無法調整視窗大小：{e}"));
        }
        self.layout();
    }

    fn draw(&mut self) -> Option<Action> {
        self.dirty = false;
        let ((width, height), scale) = (self.size, self.scale());
        if width == 0 || height <= Bar::height(scale) {
            return None;
        }
        self.link = self.find_link();
        self.point();
        let content = self.content();
        let busy = self.focused().is_some_and(Session::busy);
        let elsewhere = self.search.is_some() || self.field().is_some();
        let gui = self.gui.as_mut()?;
        let tab = self.tabs.get(self.active)?;
        let covered = gui.bar.over();
        let (mut damage, mut caret, mut action, mut changed) = (Vec::new(), self.caret, None, false);
        if gui.bar.dirty {
            let tabs = self.tabs.iter().filter_map(|tab| {
                let panes = tab.tree.ids();
                let states = self.sessions.iter().filter(|s| panes.contains(&s.id)).map(|session| {
                    let now = session.state.filter(|state| matches!(state, State::Working | State::Blocked));
                    now.max(session.unseen)
                });
                let state = states.max().flatten();
                let session = self.sessions.iter().find(|s| s.id == tab.focus)?;
                let title = if tab.name.is_empty() { session.title.as_str() } else { tab.name.as_str() };
                Some(Label { shell: session.shell, title, state })
            });
            let tabs: Vec<_> = tabs.collect();
            let name = self.name.as_ref().map(|name| match format!("{name}{}", self.preedit).as_str() {
                "" => "▏分頁名稱".into(),
                name => format!("{name}▏"),
            });
            let find = self.search.as_ref().map(|search| {
                let typed = match format!("{}{}", search.text, self.preedit).as_str() {
                    "" => "▏搜尋目前的窗格".into(),
                    text => format!("{text}▏"),
                };
                let count = match search.found {
                    Some((number, count)) => format!("{number}／{count}"),
                    None if search.text.is_empty() => String::new(),
                    None => "找不到".into(),
                };
                (typed, count)
            });
            let shown = Shown {
                tabs: &tabs,
                active: self.active,
                name: name.as_deref(),
                find: find.as_ref().map(|(text, count)| (text.as_str(), count.as_str())),
                question: self.asking.as_ref().map(|(question, _)| question),
                maximized: gui.window.is_maximized(),
                settings: &self.settings,
                font: &gui.screen.family,
                panel: self.panel,
                vms: &self.vms,
                shells: &self.shells,
                recording: self.recording,
                hosts: self.hosts.as_deref(),
                files: self.files.as_ref().map(|files| (files, content.x as f32 / scale as f32)),
                preedit: &self.preedit,
                busy,
                split: tab.tree.shown().len() > 1,
                folds: busy || tab.tree.ids().len() > 1,
                reopen: !self.closed.is_empty(),
                update: &self.update,
            };
            (action, changed) = gui.bar.update(&shown, scale, self.size);
        }
        let mut buffer = match gui.surface.buffer_mut() {
            Ok(buffer) => buffer,
            Err(e) => fatal(&format!("無法繪製畫面：{e}")),
        };
        // Menus and questions are see-through, so they are painted again if the terminal under them is.
        let over = covered || self.asking.is_some();
        loop {
            if over && changed {
                self.sessions.iter_mut().for_each(|s| s.view.reset());
            }
            for id in tab.tree.shown() {
                let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) else { continue };
                let focused = id == tab.focus;
                let preedit = if focused && !elsewhere { self.preedit.as_str() } else { "" };
                session.view.link = self.link.as_ref().filter(|link| link.pane == id).map(|link| link.range.clone());
                session.view.border = match focused {
                    _ if self.together => TOGETHER_BORDER,
                    true => FOCUSED_BORDER,
                    false => self.settings.theme.lighter(35),
                };
                let (term, history) = (session.term.lock(), session.history.lock().unwrap());
                let rows = Rows { term: &term, history: &history };
                let pattern = self.search.as_ref().filter(|_| focused).and_then(|search| search.pattern.as_ref());
                let top = session.view.top(&rows);
                let on_screen = top..top + rows.end() - rows.screen();
                session.view.matches = pattern.map_or(Vec::new(), |pattern| find::within(&rows, on_screen, pattern));
                let (cursor, painted) =
                    gui.screen.draw(&rows, &mut session.view, preedit, focused && self.focused, &mut buffer, width);
                damage.extend(painted);
                if focused {
                    caret = cursor;
                }
            }
            if !over || changed || damage.is_empty() {
                break;
            }
            changed = true;
        }
        if changed {
            gui.bar.paint(&mut buffer);
            damage.extend(screen::rect(Area { x: 0, y: 0, w: width, h: Bar::height(scale) }));
            if over {
                damage = screen::rect(Area { x: 0, y: 0, w: width, h: height }).into_iter().collect();
            } else {
                let right = content.x + content.w;
                damage.extend(screen::rect(Area { x: 0, w: content.x, ..content }));
                damage.extend(screen::rect(Area { x: right, w: width - right, ..content }));
            }
        }
        if elsewhere {
            let field = gui.bar.field * scale as f32;
            let (x, y, w, h) =
                (field.left() as usize, field.top() as usize, field.width() as usize, field.height() as usize);
            caret = Area { x, y, w, h };
        }
        if let Err(e) = buffer.present_with_damage(&damage) {
            fatal(&format!("無法顯示視窗：{e}"));
        }
        if caret != self.caret {
            self.caret = caret;
            let at = PhysicalPosition::new(caret.x as i32, caret.y as i32);
            gui.window.set_ime_cursor_area(at, PhysicalSize::new(caret.w as u32, caret.h as u32));
        }
        self.drawn = Instant::now();
        self.dirty |= gui.bar.dirty;
        if gui.bar.over() != covered {
            self.repaint();
        }
        action
    }

    fn paint(&mut self, event_loop: &ActiveEventLoop) {
        let menu = |app: &Self| app.gui.as_ref().is_some_and(|gui| gui.bar.popup == Some(Popup::Menu));
        let before = menu(self);
        let action = self.draw();
        if !before && menu(self) {
            self.read_vms();
            self.find_shells();
        }
        if let Some(gui) = self.gui.as_mut().filter(|gui| !gui.has_icon) {
            gui.has_icon = true;
            show_icon(&gui.window);
        }
        let window = self.gui.as_ref().map(|gui| gui.window.clone());
        match action {
            Some(Action::Select(tab)) => self.select(tab),
            Some(Action::Move(from, to)) => {
                let tab = self.tabs.remove(from);
                self.tabs.insert(to, tab);
                self.active = to;
                self.repaint_bar();
            }
            Some(Action::Rename(tab)) => {
                self.select(tab);
                self.name = Some(self.tabs[tab].name.clone());
                self.repaint_bar();
            }
            Some(Action::Answer(yes)) => self.answer(event_loop, yes),
            Some(Action::Other) => self.answer_other(),
            Some(Action::Quit) => self.quit(event_loop, false),
            Some(Action::Minimize) => window.into_iter().for_each(|window| window.set_minimized(true)),
            Some(Action::Maximize) => {
                window.into_iter().for_each(|window| window.set_maximized(!window.is_maximized()))
            }
            Some(Action::Drag) => window.into_iter().for_each(|window| drop(window.drag_window())),
            Some(Action::Close(tab)) => self.close_tab(event_loop, tab),
            Some(Action::Run(command)) => drop(self.run(event_loop, command)),
            Some(Action::Connect(host)) => self.connect(&host),
            Some(Action::File(what)) => self.on_files(what),
            Some(Action::Open(shell)) => drop(self.open(shell, "")),
            Some(Action::ChooseShell) => self.choose_shell(),
            Some(Action::Show(panel)) => self.show_panel(panel),
            Some(Action::Vm(order)) => self.on_vms(event_loop, order),
            Some(Action::Update) => self.update(),
            Some(Action::Restart) => self.quit(event_loop, true),
            Some(Action::Sponsor) => links::open("https://linzeyan.github.io/zh-tw/support/"),
            Some(Action::Change(settings)) => self.change(settings),
            Some(Action::Record(row)) => {
                self.recording = row;
                self.repaint_bar();
            }
            None => {}
        }
        self.remember();
    }

    fn search(&mut self, edit: impl FnOnce(&mut String), step: Step) {
        let Some(Search { mut text, .. }) = self.search.take() else { return };
        edit(&mut text);
        let pattern = find::pattern(&text);
        let found = self.focused_mut().and_then(|s| s.find(pattern.as_ref(), step));
        self.search = Some(Search { text, pattern, found });
        self.repaint_bar();
    }

    /// The panes that get what the user types.
    fn receivers(&mut self) -> impl Iterator<Item = &mut Session> {
        let panes = match self.tabs.get(self.active) {
            Some(tab) if self.together => tab.tree.shown(),
            Some(tab) => vec![tab.focus],
            None => Vec::new(),
        };
        self.sessions.iter_mut().filter(move |s| panes.contains(&s.id) && !s.exited)
    }

    fn send(&mut self, bytes: impl Fn(&Session) -> Vec<u8>) {
        for session in self.receivers() {
            let bytes = bytes(session);
            if !bytes.is_empty() {
                session.follow();
                session.write(bytes);
            }
        }
        self.dirty = true;
    }

    /// The line of text that the user is typing outside of the terminal, except for a search.
    fn field(&mut self) -> Option<&mut String> {
        let popup = self.gui.as_mut().and_then(|gui| gui.bar.popup.as_mut());
        if let Some(Popup::Hosts { filter, .. }) = popup {
            return Some(filter);
        }
        let files = self.files.as_mut().and_then(|files| files.typing.as_mut());
        self.name.as_mut().or(files).or_else(|| self.vms.field())
    }

    fn copy(&mut self) {
        let text = self.focused_mut().and_then(Session::selected_text);
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            set_clipboard(emoji::split(&text));
        }
    }

    fn paste(&mut self) {
        let Ok(mut clipboard) = arboard::Clipboard::new() else { return };
        match clipboard.get_text() {
            Ok(text) if !text.is_empty() => self.paste_text(text),
            _ => self.type_files(&clipboard.get().file_list().unwrap_or_default()),
        }
    }

    fn paste_text(&mut self, text: String) {
        let text = keys::clean(&text);
        let line = text.lines().next().unwrap_or_default();
        if let Some(field) = self.field() {
            field.push_str(line);
            return self.repaint_bar();
        } else if self.search.is_some() {
            return self.search(|find| find.push_str(line), Step::Stay);
        }
        let lines: Vec<_> = keys::to_run(&text).lines().collect();
        let asks =
            |s: &mut Session| keys::runs_lines(s.shell, s.mode()) && paths::pasted(&text, s.shell, &s.drive).is_none();
        if lines.len() < 2 || !self.receivers().any(asks) {
            return self.paste_now(&text);
        }
        const SHOWN: usize = 6;
        let more = if lines.len() > SHOWN { "\n…" } else { "" };
        let preview = lines[..lines.len().min(SHOWN)].join("\n").replace('\t', " ");
        let question = Question {
            title: format!("要貼上 {} 行嗎？", lines.len()),
            text: format!("這裡會把每一行當成按過 Enter，貼上就立刻執行。\n\n{preview}{more}"),
            yes: "貼上",
            ..Question::default()
        };
        self.ask(question, Then::Paste(text));
    }

    fn paste_now(&mut self, text: &str) {
        self.send(|s| {
            let text = paths::pasted(text, s.shell, &s.drive).unwrap_or(text.into());
            keys::paste(&text, s.shell, s.mode())
        });
    }

    /// Type the paths of files that Windows gave to the window.
    fn type_files(&mut self, files: &[PathBuf]) {
        self.send(|s| {
            let paths = files.iter().map(|path| paths::typed(&path.to_string_lossy(), s.shell, &s.drive) + " ");
            keys::paste(&paths.collect::<String>(), s.shell, s.mode())
        });
    }

    /// Files dropped on a pane go into that pane.
    fn drop_file(&mut self, path: PathBuf) {
        if self.asking.is_some() {
            return;
        }
        // The window hears nothing of the pointer while something is dragged over it.
        #[cfg(windows)]
        if let Some(corner) = self.gui.as_ref().and_then(|gui| gui.window.inner_position().ok()) {
            use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
            let mut at = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut at) };
            self.pointer = PhysicalPosition::new((at.x - corner.x) as f64, (at.y - corner.y) as f64);
        }
        self.pressed = None;
        let under = self.target().map(|s| s.id);
        if let Some(id) = under.filter(|id| self.tabs[self.active].focus != *id) {
            self.focus(id);
        }
        self.type_files(&[path]);
        self.gui.iter().for_each(|gui| gui.window.focus_window());
    }

    /// Keep all text of the focused pane in a file that the user chooses.
    fn save(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let name = tab.name.clone();
        let Some(session) = self.focused_mut() else { return };
        let name = if name.is_empty() { session.title.clone() } else { name };
        let text = emoji::split(&session.text());
        if let Some(gui) = &self.gui {
            save::ask(&gui.window, &name, text);
        }
    }

    fn key(&mut self, event_loop: &ActiveEventLoop, event: &KeyEvent) {
        if matches!(
            event.logical_key,
            Key::Named(NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super)
        ) {
            return;
        }
        if let Some((question, _)) = &self.asking {
            return match event.logical_key {
                Key::Named(NamedKey::Enter) if !question.destroys => self.answer(event_loop, true),
                Key::Named(NamedKey::Escape) => self.answer(event_loop, false),
                _ => {}
            };
        }
        let chord = Chord::pressed(&event.key_without_modifiers(), self.modifiers);
        let command = chord.and_then(|chord| self.settings.command(chord));
        if self.field().is_some() && (command == Some(Command::Paste) || chord == Chord::parse("Ctrl+V")) {
            return self.paste();
        }
        if let Some(gui) = &mut self.gui {
            match gui.bar.popup {
                Some(Popup::Hosts { .. }) => return self.hosts_key(&event.logical_key, command),
                Some(_) => {
                    gui.bar.popup = None;
                    self.repaint();
                    if event.logical_key == Key::Named(NamedKey::Escape) {
                        return;
                    }
                }
                None => {}
            }
        }
        if let Some(row) = self.recording {
            return self.record(row, &event.logical_key, chord);
        }
        let commanding = self.modifiers.control_key() || self.modifiers.alt_key();
        if let Some(name) = &mut self.name {
            match event.logical_key {
                Key::Named(NamedKey::Enter) => self.finish_name(),
                Key::Named(NamedKey::Escape) => self.name = None,
                ref key => type_into(name, key, commanding),
            }
            return self.repaint_bar();
        }
        if let Some(files) = self.files.as_mut().filter(|files| files.typing.is_some()) {
            files.key(&event.logical_key, commanding);
            return self.repaint_bar();
        }
        if let Some(field) = self.vms.typing {
            return self.vms_key(event_loop, field, &event.logical_key, commanding);
        }
        let escape = event.logical_key == Key::Named(NamedKey::Escape) && command.is_none();
        if escape && self.panel.is_some() && self.search.is_none() {
            return self.show_panel(None);
        }
        let Some((id, exited)) = self.focused().map(|s| (s.id, s.exited && !s.failed)) else { return };
        if exited && !self.vms.waits(id) {
            return self.close_all(event_loop, &[id]);
        }
        if command.is_some_and(|command| self.run(event_loop, command)) {
            return;
        }
        let (ctrl, shift, alt) = (self.modifiers.control_key(), self.modifiers.shift_key(), self.modifiers.alt_key());
        if self.search.is_some() {
            return self.search_key(&event.logical_key, ctrl || alt, shift);
        }
        let page = match event.logical_key {
            Key::Named(NamedKey::PageUp) => Some(1),
            Key::Named(NamedKey::PageDown) => Some(-1),
            _ => None,
        };
        let whole = self.focused().is_some_and(|s| s.mode().contains(TermMode::ALT_SCREEN));
        if let Some(page) = page.filter(|_| shift && !ctrl && !alt && !whole) {
            if let Some(session) = self.focused_mut() {
                session.scroll(page * session.size.num_lines as isize);
            }
            self.dirty = true;
            return;
        }
        let modifiers = self.modifiers;
        self.send(|s| keys::encode(&event.logical_key, modifiers, s.mode()).unwrap_or_default());
    }

    /// Returns false if the keys should go to the program instead.
    fn run(&mut self, event_loop: &ActiveEventLoop, command: Command) -> bool {
        let Some(id) = self.focused().map(|s| s.id) else { return false };
        match command {
            Command::NewTab => drop(self.open(self.settings.shell, "")),
            Command::Open(shell) => drop(self.open(SHELLS[shell], "")),
            Command::CloseTab => self.close_tab(event_loop, self.active),
            Command::ClosePane => self.act_asking(event_loop, &[id], Then::Close(vec![id]), "關閉窗格"),
            Command::Split { beside } => self.split(beside),
            Command::Fold | Command::Fill => return self.fold(command == Command::Fill),
            Command::NextTab => self.select((self.active + 1) % self.tabs.len()),
            Command::PreviousTab => self.select((self.active + self.tabs.len() - 1) % self.tabs.len()),
            Command::Tab(tab) if tab < self.tabs.len() => self.select(tab),
            Command::Tab(_) => {}
            Command::Focus(direction) => {
                let panes = self.tabs[self.active].tree.areas(self.content());
                if let Some(next) = panes::neighbour(&panes, id, direction) {
                    self.focus(next);
                }
                return panes.len() > 1;
            }
            Command::Find => {
                self.search = Some(Search { text: String::new(), pattern: None, found: None });
                self.repaint_bar();
            }
            Command::Copy => self.copy(),
            Command::Paste => self.paste(),
            Command::Clear => {
                self.focused_mut().into_iter().for_each(Session::clear);
                self.dirty = true;
            }
            Command::Settings => {
                self.show_panel((self.panel != Some(Panel::Settings)).then_some(Panel::Settings));
            }
            Command::Hosts => self.show_hosts(),
            Command::Files => self.show_files(self.files.is_none()),
            Command::Reopen => self.reopen(),
            Command::Together => {
                self.together = !self.together && self.tabs[self.active].tree.shown().len() > 1;
                self.repaint();
            }
            Command::Save => self.save(),
        }
        true
    }

    fn search_key(&mut self, key: &Key, command: bool, shift: bool) {
        match key {
            Key::Named(NamedKey::Escape) => {
                self.search(|text| text.clear(), Step::Stay);
                self.search = None;
            }
            Key::Named(NamedKey::Enter) => self.search(|_| {}, if shift { Step::Newer } else { Step::Older }),
            _ => self.search(|text| type_into(text, key, command), Step::Stay),
        }
    }

    fn on_bar(&self) -> bool {
        let over = self.covered() || !self.content().contains(self.pointer.x, self.pointer.y);
        self.pressed_on_bar || self.pressed.is_none() && self.dragging.is_none() && over
    }

    fn bar_event(&mut self, event: egui::Event) {
        if let Some(gui) = &mut self.gui {
            gui.bar.event(event);
            self.dirty = true;
        }
    }

    fn bar_pointer(&self) -> egui::Pos2 {
        let at = self.pointer.to_logical(self.scale());
        egui::pos2(at.x, at.y)
    }

    /// The pane the mouse works on: the one under the pointer, or while a button is down the one it was pressed in.
    fn target(&self) -> Option<&Session> {
        let panes = self.tabs.get(self.active)?.tree.areas(self.content());
        let under = panes.iter().find(|(_, area)| area.contains(self.pointer.x, self.pointer.y));
        under.filter(|_| self.pressed.is_none()).and_then(|(id, _)| self.session(*id)).or(self.focused())
    }

    /// The cell under the pointer, and which half of it.
    fn cell(&self, session: &Session) -> (Point<usize>, Side) {
        let (size, area) = (session.size, session.view.area);
        let col = ((self.pointer.x - area.x as f64) / size.cell_width as f64).max(0.0);
        let row = ((self.pointer.y - area.y as f64) / size.cell_height as f64).max(0.0) as usize;
        let side = if col.fract() < 0.5 { Side::Left } else { Side::Right };
        let col = (col as usize).min(size.num_cols as usize - 1);
        (Point::new(row.min(size.num_lines as usize - 1), Column(col)), side)
    }

    /// Whether the program asked for these mouse events. Shift keeps the mouse for selecting.
    fn wants_mouse(&self, session: &Session, events: TermMode) -> bool {
        let mode = *session.term.lock().mode();
        !self.modifiers.shift_key() && mode.intersects(events) && mode.contains(TermMode::SGR_MOUSE)
    }

    fn report_mouse(&self, session: &Session, button: u8, released: bool) {
        let at = self.cell(session).0;
        let end = if released { 'm' } else { 'M' };
        session.write(format!("\x1b[<{button};{};{}{end}", at.column.0 + 1, at.line + 1).into_bytes());
    }

    fn divider(&self) -> Option<(usize, bool)> {
        let at = (self.pointer.x, self.pointer.y);
        self.tabs.get(self.active)?.tree.divider(self.content(), at, 2 * self.border())
    }

    /// Whether the pointer is where the list of files can be made wider.
    fn on_files_edge(&self) -> bool {
        let (content, scale) = (self.content(), self.scale());
        let past = (self.pointer.x - content.x as f64) / scale;
        let below = self.pointer.y >= content.y as f64;
        self.files.is_some() && !self.covered() && below && (-3.0..4.0).contains(&past)
    }

    /// The edge of the window under the pointer. A maximized window cannot be resized.
    fn edge(&self) -> Option<ResizeDirection> {
        let reach = 5.0 * self.scale();
        let near = |at: f64, end: usize| (at < reach, at >= end as f64 - reach);
        let ((left, right), (top, bottom)) = (near(self.pointer.x, self.size.0), near(self.pointer.y, self.size.1));
        let edge = match (left, right, top, bottom) {
            (true, _, true, _) => ResizeDirection::NorthWest,
            (_, true, true, _) => ResizeDirection::NorthEast,
            (true, _, _, true) => ResizeDirection::SouthWest,
            (_, true, _, true) => ResizeDirection::SouthEast,
            (true, ..) => ResizeDirection::West,
            (_, true, ..) => ResizeDirection::East,
            (_, _, true, _) => ResizeDirection::North,
            (.., true) => ResizeDirection::South,
            _ => return None,
        };
        (!self.gui.as_ref()?.window.is_maximized()).then_some(edge)
    }

    fn find_link(&self) -> Option<Link> {
        if !self.modifiers.control_key() || self.on_bar() || self.pressed.is_some() || self.dragging.is_some() {
            return None;
        }
        let session = self.target()?;
        if !session.view.area.contains(self.pointer.x, self.pointer.y) {
            return None;
        }
        let (term, history) = (session.term.lock(), session.history.lock().unwrap());
        let rows = Rows { term: &term, history: &history };
        let mut link = links::at(&rows, session.view.place(&rows, self.cell(session).0))?;
        link.pane = session.id;
        Some(link)
    }

    /// Show with the mouse pointer what a click does here.
    fn point(&mut self) {
        if self.dragging.is_some() || self.pressed.is_some() {
            return;
        }
        let cursor = match (self.edge(), self.divider().filter(|_| !self.on_bar())) {
            (Some(edge), _) => edge.into(),
            _ if self.on_files_edge() => CursorIcon::ColResize,
            (_, Some((_, true))) => CursorIcon::ColResize,
            (_, Some((_, false))) => CursorIcon::RowResize,
            _ if self.link.is_some() => CursorIcon::Pointer,
            _ => CursorIcon::Default,
        };
        if let Some(gui) = self.gui.as_ref().filter(|_| cursor != self.cursor) {
            gui.window.set_cursor(cursor);
            self.cursor = cursor;
        }
    }

    /// Start dragging what is under the pointer, or open it. Returns false if a pane should get the click.
    fn grab(&mut self) -> bool {
        self.link = self.find_link();
        let on_bar = self.on_bar();
        if let Some((edge, gui)) = self.edge().zip(self.gui.as_ref()) {
            let _ = gui.window.drag_resize_window(edge);
            self.dragging = Some(Drag::Other);
        } else if self.on_files_edge() {
            self.dragging = Some(Drag::Files);
        } else if on_bar {
            return false;
        } else if let Some((pane, _)) = self.divider() {
            self.dragging = Some(Drag::Divider(pane));
        } else if let Some(link) = &self.link {
            links::open(&link.url);
            self.dragging = Some(Drag::Other);
        } else if let Some(session) = self.target().filter(|s| s.view.bar.contains(self.pointer.x, self.pointer.y)) {
            let strip = session.view.bar;
            let Some((top, height)) = session.view.thumb else { return false };
            let held = self.pointer.y - (strip.y + top) as f64;
            let on_thumb = (0.0..height as f64).contains(&held);
            let drag = Drag::ScrollBar(session.id, if on_thumb { held } else { height as f64 / 2.0 });
            self.dragging = Some(drag);
            self.drag(drag);
        } else {
            return false;
        }
        true
    }

    fn drag(&mut self, drag: Drag) {
        match drag {
            Drag::Divider(pane) => {
                let (content, at) = (self.content(), (self.pointer.x, self.pointer.y));
                let Some(gui) = &self.gui else { return };
                let around = 2 * (self.border() + self.padding());
                let smallest = |cells: u16, cell: usize| cells as usize * cell + around;
                let (w, h) =
                    (smallest(SMALLEST_PANE.0, gui.screen.cell_w), smallest(SMALLEST_PANE.1, gui.screen.cell_h));
                let smallest = (w + self.strip(), h);
                if self.tabs[self.active].tree.drag(content, pane, at, smallest) {
                    self.layout();
                }
            }
            Drag::Files => {
                let width = (self.pointer.x / self.scale()).max(0.0) as u32;
                self.settings.files_width = width.clamp(*FILES.start(), *FILES.end());
                self.layout();
            }
            Drag::ScrollBar(pane, held) => {
                let y = self.pointer.y - held;
                let Some(session) = self.sessions.iter_mut().find(|s| s.id == pane) else { return };
                session.with(|rows, view| {
                    let (screen, lines) = (rows.screen(), rows.end() - rows.screen());
                    let offset = screen::offset_at(view.bar, screen - rows.first(), lines, y - view.bar.y as f64);
                    view.scroll_to(rows, screen - offset);
                });
                self.dirty = true;
            }
            Drag::Selection => {
                let Some(session) = self.focused() else { return };
                let (at, side) = self.cell(session);
                self.focused_mut().into_iter().for_each(|s| s.extend_selection(at, side));
                self.dirty = true;
            }
            Drag::Other => {}
        }
    }

    /// How many lines to scroll at once while a selection is held above its pane, or below it if negative.
    fn past_edge(&self) -> Option<isize> {
        let session = self.focused().filter(|_| self.dragging == Some(Drag::Selection))?;
        let (area, size) = (session.view.area, session.size);
        let line = size.cell_height as usize;
        // The pointer cannot go below a window that ends with the screen.
        let bottom = (area.y + size.num_lines as usize * line).min(self.size.1.saturating_sub(1));
        let above = area.y as f64 - self.pointer.y;
        let below = self.pointer.y - bottom as f64;
        let lines = |past: f64| 1 + (past / line as f64) as isize;
        if above > 0.0 { Some(lines(above)) } else { (below >= 0.0).then(|| -lines(below)) }
    }

    fn mouse_button(&mut self, button: MouseButton, state: ElementState) {
        let code = match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        let down = state == ElementState::Pressed;
        if let Some(drag) = self.dragging {
            if button == MouseButton::Left && !down {
                self.dragging = None;
                match drag {
                    Drag::Divider(_) => self.layout(),
                    Drag::Files => self.change(self.settings.clone()),
                    Drag::Selection => self.copy(),
                    _ => {}
                }
                self.dirty = true;
            }
            return;
        }
        if down && !self.on_bar() {
            self.finish_name();
            self.files.iter_mut().for_each(|files| files.typing = None);
            self.vms.typing = None;
            self.repaint_bar();
        }
        if down && button == MouseButton::Left && self.asking.is_none() && self.grab() {
            return;
        }
        if self.on_bar() {
            let button = [egui::PointerButton::Primary, egui::PointerButton::Middle, egui::PointerButton::Secondary]
                [code as usize];
            let (pos, modifiers) = (self.bar_pointer(), egui::Modifiers::NONE);
            self.pressed_on_bar = down;
            return self.bar_event(egui::Event::PointerButton { pos, button, pressed: down, modifiers });
        }
        if self.recording.take().is_some() {
            self.repaint_bar();
        }
        if down
            && let Some(id) = self.target().map(|s| s.id)
            && id != self.tabs[self.active].focus
        {
            self.focus(id);
        }
        self.pressed = down.then_some(button);
        let Some(session) = self.focused() else { return };
        if self.wants_mouse(session, TermMode::MOUSE_MODE) {
            return self.report_mouse(session, code, !down);
        }
        match (button, down) {
            (MouseButton::Left, true) => {
                let (at, side) = self.cell(session);
                let (when, last, count) = self.click;
                let repeat = when.elapsed() < DOUBLE_CLICK && last == at;
                let count = if repeat { count % 3 + 1 } else { 1 };
                let kind = [Kind::Cells, Kind::Words, Kind::Lines][count as usize - 1];
                self.focused_mut().into_iter().for_each(|s| s.select(kind, at, side));
                self.click = (Instant::now(), at, count);
                self.pressed = None;
                self.dragging = Some(Drag::Selection);
                self.dirty = true;
            }
            (MouseButton::Right, true) => self.paste(),
            _ => {}
        }
    }

    fn mouse_move(&mut self, was_on_bar: bool) {
        if let Some(drag) = self.dragging {
            return self.drag(drag);
        }
        self.point();
        self.dirty |= self.modifiers.control_key();
        if self.on_bar() {
            return self.bar_event(egui::Event::PointerMoved(self.bar_pointer()));
        } else if was_on_bar {
            self.bar_event(egui::Event::PointerGone);
        }
        let (held, events) = match self.pressed {
            Some(MouseButton::Left) => (0, TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
            Some(MouseButton::Middle) => (1, TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
            Some(_) => (2, TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
            None => (3, TermMode::MOUSE_MOTION),
        };
        let Some(session) = self.target() else { return };
        let at = self.cell(session).0;
        if at != self.hovered && self.wants_mouse(session, events) {
            self.report_mouse(session, 32 + held, false);
        }
        self.hovered = at;
    }

    fn mouse_wheel(&mut self, delta: MouseScrollDelta) {
        if self.on_bar() {
            let up = match delta {
                MouseScrollDelta::LineDelta(_, y) => y * 100.0,
                MouseScrollDelta::PixelDelta(p) => (p.y / self.scale()) as f32,
            };
            let files = self.pointer.x < self.content().x as f64;
            let hosts = self.hosts.as_deref().unwrap_or_default();
            if let Some(gui) = &mut self.gui {
                if let Some(popup) = &mut gui.bar.popup {
                    popup.mark(-up.signum() as isize, bar::matches(hosts, popup));
                    gui.bar.dirty = true;
                } else if files || self.panel.is_some() {
                    gui.bar.scroll(-up, files);
                }
                self.dirty = true;
            }
            return;
        }
        let Some(session) = self.target() else { return };
        let wheel = self.wheel
            + match delta {
                MouseScrollDelta::LineDelta(_, y) => y as f64 * 3.0,
                MouseScrollDelta::PixelDelta(p) => p.y / session.size.cell_height as f64,
            };
        let lines = wheel.trunc() as i32;
        if self.modifiers.control_key() {
            self.zoom += lines.signum();
        } else if lines != 0 {
            let mode = *session.term.lock().mode();
            if self.wants_mouse(session, TermMode::MOUSE_MODE) {
                self.report_mouse(session, if lines > 0 { 64 } else { 65 }, false);
            } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                let arrow = Key::Named(if lines > 0 { NamedKey::ArrowUp } else { NamedKey::ArrowDown });
                let bytes = keys::encode(&arrow, ModifiersState::empty(), mode).unwrap_or_default();
                session.write(bytes.repeat(lines.unsigned_abs() as usize));
            } else {
                let id = session.id;
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
                    session.scroll(lines as isize);
                }
                self.dirty = true;
            }
        }
        self.wheel = wheel - lines as f64;
    }

    fn close_tab(&mut self, event_loop: &ActiveEventLoop, tab: usize) {
        let panes = self.tabs[tab].tree.ids();
        self.act_asking(event_loop, &panes, Then::Close(panes.clone()), "關閉分頁");
    }

    fn quit(&mut self, event_loop: &ActiveEventLoop, restart: bool) {
        let panes: Vec<_> = self.sessions.iter().map(|s| s.id).collect();
        let what = if restart { "重新啟動" } else { "關閉視窗" };
        self.act_asking(event_loop, &panes, Then::Quit { restart }, what);
    }

    /// Do something that ends these panes, or ask first if a program is running in one of them.
    fn act_asking(&mut self, event_loop: &ActiveEventLoop, panes: &[usize], then: Then, what: &str) {
        let running = panes.iter().filter(|&&id| self.session(id).is_some_and(Session::busy)).count();
        let (yes, later) = match then {
            Then::Quit { restart: true } => ("重新啟動", "會恢復分頁和窗格，但程式要重新執行。"),
            Then::Quit { .. } => ("關閉", "下次打開會恢復分頁和窗格，但程式要重新執行。"),
            Then::Stop(_) => ("關機", ""),
            _ => ("關閉", ""),
        };
        let text = format!("有 {running} 個程式還在執行，{yes}後會中斷。\n{later}");
        let question = Question { title: format!("要{what}嗎？"), text, yes, ..Question::default() };
        if running == 0 || !self.settings.ask {
            return self.act(event_loop, then);
        }
        self.ask(question, then);
    }

    fn ask(&mut self, question: Question, then: Then) {
        self.asking = Some((question, then));
        if let Some(gui) = &mut self.gui {
            gui.bar.popup = None;
            gui.window.set_minimized(false);
        }
        self.repaint();
    }

    fn answer(&mut self, event_loop: &ActiveEventLoop, yes: bool) {
        let Some((_, then)) = self.asking.take() else { return };
        self.repaint();
        if yes {
            self.act(event_loop, then);
        } else if matches!(then, Then::GetVm | Then::GetQemu) {
            self.vms.give_up();
        }
    }

    /// The user wants the other thing that the question offers.
    fn answer_other(&mut self) {
        match self.asking.take() {
            Some((_, Then::GetVm)) => self.choose_vm(),
            Some((_, Then::GetQemu)) => self.choose_qemu(),
            _ => {}
        }
        self.repaint();
    }

    fn act(&mut self, event_loop: &ActiveEventLoop, then: Then) {
        match then {
            Then::Quit { restart } => {
                self.remember();
                self.restart = restart;
                event_loop.exit();
            }
            Then::Close(panes) => self.close_all(event_loop, &panes),
            Then::Paste(text) => self.paste_now(&text),
            Then::Stop(name) => self.stop_machine(&name, false),
            Then::Cut(name) => self.stop_machine(&name, true),
            Then::Delete(name) => self.delete_machine(&name),
            Then::GetVm => self.get_vm(),
            Then::GetQemu => self.get_qemu(),
        }
    }

    /// Close these panes. If that is a whole tab, it can be opened again.
    fn close_all(&mut self, event_loop: &ActiveEventLoop, panes: &[usize]) {
        if let Some(at) = self.tabs.iter().position(|tab| tab.tree.ids().iter().all(|id| panes.contains(id))) {
            self.closed.push((at, layout::write(&self.tabs[at..=at], 0, |id| self.pane(id))));
            if self.closed.len() > CLOSED {
                self.closed.remove(0);
            }
        }
        panes.iter().for_each(|&id| self.close(event_loop, id));
    }

    /// Close one pane, its tab with the last pane, and the window with the last tab.
    fn close(&mut self, event_loop: &ActiveEventLoop, id: usize) {
        let Some(index) = self.tabs.iter().position(|tab| tab.tree.ids().contains(&id)) else { return };
        let before = self.focused().map(|s| s.id);
        let (x, y) = self.session(id).map_or((0.0, 0.0), |s| s.view.frame.center());
        self.sessions.retain(|s| s.id != id);
        if index == self.active {
            self.name = None;
        }
        let Tab { tree, mut focus, name } = self.tabs.remove(index);
        if let Some(mut tree) = tree.remove(id) {
            if focus == id {
                if tree.shown().is_empty() {
                    tree.show(|_| true);
                }
                focus = tree.at(self.content(), x, y).unwrap_or(focus);
            }
            self.tabs.insert(index, Tab { tree, focus, name });
        } else if self.tabs.is_empty() {
            self.remember();
            return event_loop.exit();
        } else {
            self.together &= index != self.active;
            self.active -= usize::from(index < self.active || self.active == self.tabs.len());
        }
        self.layout();
        if self.focused().map(|s| s.id) != before {
            self.pressed = None;
            self.focus_changed();
        }
    }

    /// Do what the terminal of a session says.
    fn hear(&mut self, event_loop: &ActiveEventLoop, id: usize, event: Event) {
        let visible = self.tabs.get(self.active).is_some_and(|tab| tab.tree.shown().contains(&id));
        let theme = self.settings.theme;
        let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) else { return };
        match event {
            Event::Wakeup => {
                self.dirty |= visible;
                if !session.started && session.has_output() {
                    session.started = true;
                    session.view.note = None;
                }
                let mut report = session.report.lock().unwrap();
                let (state, ended) = (report.state(), report.ended.take());
                let prompt = std::mem::take(&mut report.prompt);
                drop(report);
                if let Some(text) = session.first.take_if(|_| prompt) {
                    session.write(text.into_bytes());
                }
                let changed = state != session.state;
                if changed {
                    session.state = state;
                    if state == Some(State::Working) {
                        session.unseen = None;
                    }
                    self.repaint_bar();
                    if let Some(state) = state.filter(|state| *state > State::Working) {
                        self.notice(id, state);
                    }
                }
                if let Some(worked) = ended {
                    self.notice(id, if worked { State::Done } else { State::Failed });
                }
                if (prompt || changed) && self.focused().is_some_and(|s| s.id == id) {
                    self.follow_shell();
                }
            }
            Event::Bell => self.notice(id, State::Blocked),
            Event::PtyWrite(text) => session.write(text.into_bytes()),
            Event::Title(title) => {
                let title = emoji::split(session.shell.title(&title));
                if title != session.title {
                    session.title = title;
                    self.repaint_bar();
                }
            }
            Event::ClipboardStore(_, text) => set_clipboard(text),
            Event::ColorRequest(slot, reply) => {
                let rgb = theme.color(slot, session.term.lock().colors());
                session.write(reply(rgb).into_bytes());
            }
            Event::TextAreaSizeRequest(reply) => session.write(reply(session.size).into_bytes()),
            Event::ChildExit(status) if status.success() || session.prompted() => self.close_all(event_loop, &[id]),
            Event::ChildExit(status) => {
                (session.exited, session.started) = (true, true);
                session.code = status.code().map_or(status.to_string(), |code| code.to_string());
                if !self.vms.waits(id) {
                    session.show_end();
                    let what = if session.failed { "無法啟動" } else { "已結束" };
                    session.title = format!("{what}：{}", session.title);
                }
                self.dirty = true;
                self.repaint_bar();
            }
            _ => {}
        }
    }
}

impl ApplicationHandler<Message> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gui.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("VDITerm")
            .with_inner_size(LogicalSize::new(1200.0, 720.0))
            .with_min_inner_size(LogicalSize::new(480.0, 240.0))
            .with_decorations(false)
            .with_maximized(true);
        #[cfg(windows)]
        let attributes =
            winit::platform::windows::WindowAttributesExtWindows::with_undecorated_shadow(attributes, true);
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Rc::new(window),
            Err(e) => fatal(&format!("無法開啟視窗：{e}")),
        };
        window.set_ime_allowed(true);
        let surface = softbuffer::Context::new(window.clone())
            .and_then(|context| softbuffer::Surface::new(&context, window.clone()));
        let surface = match surface {
            Ok(surface) => surface,
            Err(e) => fatal(&format!("無法建立視窗畫面：{e}")),
        };
        let screen = Screen::new(window.scale_factor(), &self.settings).unwrap_or_else(|e| fatal(&e));
        // Always the same font, because the one the user chooses may not have Chinese for the titles.
        let family = fonts::default_family();
        let font = if screen.family == family { None } else { fonts::open(&family, false) };
        let bar = Bar::new(font.unwrap_or_else(|| screen.font()));
        self.gui = Some(Gui { window, surface, screen, bar, has_icon: false });
        self.resize();
        self.start_files();
        self.start_updates();
        vms::use_program(&self.settings);
        self.read_vms();
        self.find_shells();
        if !self.restore() {
            self.open(self.settings.shell, "");
        }
        if self.tabs.is_empty() {
            event_loop.exit();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, message: Message) {
        match message {
            Message::Terminal(id) => {
                for event in self.session(id).map(Session::said).unwrap_or_default() {
                    self.hear(event_loop, id, event);
                }
            }
            Message::Files(listing) => {
                if let Some(files) = &mut self.files {
                    files.answer(listing);
                }
                self.repaint_bar();
            }
            Message::Hosts(names) => {
                self.hosts = Some(names);
                self.repaint_bar();
            }
            Message::Notice(id, notice) => self.hear_notice(id, notice),
            Message::Vms(answer) => self.hear_vms(answer),
            Message::Shells(shells) if shells != self.shells => {
                self.shells = shells;
                self.repaint_bar();
            }
            Message::Shells(_) => {}
            Message::Chosen(shell) => self.use_shell(shell),
            Message::Due if self.settings.update => self.update(),
            Message::Due => {}
            Message::Update(state) => {
                self.update = state;
                self.repaint_bar();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if self.tabs.is_empty() {
            return;
        }
        match event {
            WindowEvent::CloseRequested => self.quit(event_loop, false),
            WindowEvent::Resized(_) => self.resize(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(gui) = &mut self.gui {
                    gui.screen.apply(scale_factor, &self.settings);
                }
                self.resize();
            }
            WindowEvent::RedrawRequested => {
                self.repaint();
                self.paint(event_loop);
            }
            WindowEvent::Focused(focused) => {
                self.focused = focused;
                self.dirty = true;
                self.seen();
                self.report_focus(focused);
                if focused {
                    self.follow_shell();
                    // The user may have copied a path of the drive that the machine is for Windows.
                    let drive = self.focused().is_some_and(|s| s.shell.is_machine() && s.drive.is_empty());
                    if drive || self.panel.is_some() {
                        self.read_vms();
                    }
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.dirty |= modifiers.state().control_key() != self.modifiers.control_key();
                self.modifiers = modifiers.state();
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                if event.logical_key == Key::Named(NamedKey::Enter) {
                    links::let_windows_come_to_front();
                }
                if event.state == ElementState::Pressed {
                    self.key(event_loop, &event);
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.preedit.clear();
                if self.recording.is_some() || self.asking.is_some() {
                    self.repaint_bar();
                } else if let Some(field) = self.field() {
                    field.push_str(&text);
                    self.repaint_bar();
                } else if self.search.is_some() {
                    self.search(|find| find.push_str(&text), Step::Stay);
                } else {
                    self.send(|_| text.clone().into_bytes());
                }
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                self.preedit = text;
                self.repaint_bar();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let was_on_bar = self.on_bar();
                self.pointer = position;
                self.mouse_move(was_on_bar);
            }
            // A tab being dragged is still held outside the window.
            WindowEvent::CursorLeft { .. } if self.on_bar() && !self.pressed_on_bar => {
                self.bar_event(egui::Event::PointerGone)
            }
            WindowEvent::MouseInput { button, state, .. } => self.mouse_button(button, state),
            WindowEvent::MouseWheel { delta, .. } => self.mouse_wheel(delta),
            WindowEvent::DroppedFile(path) => self.drop_file(path),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let cell = self.settings.cell.saturating_add_signed(std::mem::take(&mut self.zoom));
        let cell = cell.clamp(*CELL.start(), *CELL.end());
        if cell != self.settings.cell {
            self.change(Settings { cell, ..self.settings.clone() });
        }
        if let Some(lines) = self.past_edge().filter(|_| self.edge_step.elapsed() >= EDGE_STEP) {
            if self.focused_mut().is_some_and(|s| s.scroll(lines)) {
                self.drag(Drag::Selection);
            }
            self.edge_step = Instant::now();
        }
        for session in self.sessions.iter_mut().filter(|s| !s.started && s.view.note.is_none()) {
            if session.opened.elapsed() >= SLOW_START {
                session.view.note = Some(format!("正在啟動 {}…", session.shell.name));
                self.dirty = true;
            }
        }
        let hint = |app: &Self| app.gui.as_ref().and_then(|gui| gui.bar.wake());
        if hint(self).is_some_and(|at| at <= Instant::now()) {
            self.gui.iter_mut().for_each(|gui| gui.bar.turn_hint());
            self.repaint_bar();
        }
        if self.dirty && self.drawn.elapsed() >= FRAME {
            self.paint(event_loop);
        }
        let frame = self.dirty.then(|| self.drawn + FRAME);
        let step = self.past_edge().map(|_| self.edge_step + EDGE_STEP);
        let starting = self.sessions.iter().filter(|s| !s.started && s.view.note.is_none());
        let next = starting.map(|s| s.opened + SLOW_START).chain(frame).chain(step).chain(hint(self)).min();
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

/// Change a line of text the way a key does in a text field.
fn type_into(text: &mut String, key: &Key, command: bool) {
    match key {
        Key::Named(NamedKey::Backspace) if command => text.clear(),
        Key::Named(NamedKey::Backspace) => drop(text.pop()),
        Key::Named(NamedKey::Space) => text.push(' '),
        Key::Character(typed) if !command => text.push_str(typed),
        _ => {}
    }
}

fn set_clipboard(text: String) {
    if let Err(e) = arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
        alert(&format!("無法複製：{e}"));
    }
}

/// Only once the window answers: the taskbar asks for the icon soon, and does not ask again.
#[cfg(windows)]
fn show_icon(window: &Window) {
    use winit::platform::windows::{IconExtWindows, WindowExtWindows};
    let icon = |size: u32| winit::window::Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok();
    window.set_window_icon(icon(32));
    window.set_taskbar_icon(icon(256));
}

#[cfg(not(windows))]
fn show_icon(_: &Window) {}

/// Start another VDITerm, and wait for its window. This one has to be in front until then, or Windows puts another
/// program there.
fn start_again() -> std::io::Result<()> {
    let _next = std::process::Command::new(std::env::current_exe()?).spawn()?;
    #[cfg(windows)]
    unsafe {
        use std::os::windows::io::AsRawHandle;
        windows_sys::Win32::System::Threading::WaitForInputIdle(_next.as_raw_handle(), LONGEST_START)
    };
    Ok(())
}

fn alert(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let (text, title) = (wide(message), wide("VDITerm"));
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
    }
    #[cfg(not(windows))]
    eprintln!("{message}");
}

fn fatal(message: &str) -> ! {
    alert(message);
    std::process::exit(1)
}

fn main() {
    std::panic::set_hook(Box::new(|panic| alert(&panic.to_string())));
    let event_loop = EventLoop::with_user_event().build().unwrap_or_else(|e| fatal(&e.to_string()));
    let settings = Settings::load().unwrap_or_else(|e| {
        alert(&format!("無法讀取設定，先用預設值：{e}"));
        Settings::default()
    });
    let mut app = App::new(event_loop.create_proxy(), settings);
    if let Err(e) = event_loop.run_app(&mut app) {
        fatal(&e.to_string());
    }
    if app.restart {
        // Or the new window would not get the tabs.
        app.store = None;
        if let Err(e) = start_again() {
            alert(&format!("無法重新啟動：{e}"));
        }
    }
}
