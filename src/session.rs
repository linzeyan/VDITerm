use std::borrow::Cow;
use std::io;
use std::mem::discriminant;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection as Watch, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::CursorStyle;
use winit::event_loop::EventLoopProxy;

use crate::files::Listing;
use crate::find::{Pattern, Step, find};
use crate::history::{History, Rows};
use crate::pty::{Inner, Pty};
use crate::screen::View;
use crate::selection::{Kind, Selection};
use crate::settings::Settings;
use crate::shell::{Report, Shell, State, new_mark};
use crate::update;
use crate::vms::{self, Notice, Task};

/// What the window hears from other threads.
pub enum Message {
    /// The terminal of a session said something.
    Terminal(usize),
    Files(Listing),
    Hosts(Vec<String>),
    /// It is time to look for a newer version.
    Due,
    Update(update::State),
    /// What vm.exe says about the machine of a session.
    Notice(usize, Notice),
    Vms(vms::Answer),
    /// The shells of `shell::OTHERS` that are there.
    Shells(Vec<Shell>),
    /// The one that the user chose in a window of Windows.
    Chosen(Shell),
}

pub struct Proxy {
    id: usize,
    app: EventLoopProxy<Message>,
    said: Arc<Mutex<Vec<Event>>>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        if add(&mut self.said.lock().unwrap(), event) {
            let _ = self.app.send_event(Message::Terminal(self.id));
        }
    }
}

/// Add to what the window has not heard yet. Returns whether it has to be told.
fn add(said: &mut Vec<Event>, event: Event) -> bool {
    let told = !said.is_empty();
    let same = |other: &Event| discriminant(other) == discriminant(&event);
    match event {
        Event::MouseCursorDirty | Event::CursorBlinkingChange => return false,
        Event::Wakeup | Event::Bell if said.iter().any(same) => {}
        Event::Title(_) => {
            said.retain(|event| !matches!(event, Event::Title(_)));
            said.push(event);
        }
        _ => said.push(event),
    }
    !told
}

pub struct Session {
    pub id: usize,
    pub shell: Shell,
    pub size: WindowSize,
    pub view: View,
    pub title: String,
    pub exited: bool,
    /// How its program ended.
    pub code: String,
    pub opened: Instant,
    /// Whether it has shown anything yet.
    pub started: bool,
    pub report: Arc<Mutex<Report>>,
    /// What its program says it is doing.
    pub state: Option<State>,
    /// What happened in it since the user last saw it.
    pub unseen: Option<State>,
    /// Typed for the user at the first prompt.
    pub first: Option<String>,
    /// Why it cannot be used.
    pub problem: Option<String>,
    /// Whether its program could not even be started.
    pub failed: bool,
    /// What its virtual machine needs first.
    pub task: Option<Task>,
    /// The drive that its virtual machine is for Windows, or nothing.
    pub drive: String,
    /// Lock this before `history`.
    pub term: Arc<FairMutex<Term<Proxy>>>,
    pub history: Arc<Mutex<History>>,
    said: Arc<Mutex<Vec<Event>>>,
    pty: EventLoopSender,
}

impl Session {
    pub fn spawn(
        id: usize,
        shell: Shell,
        folder: &str,
        task: Option<&Task>,
        size: WindowSize,
        settings: &Settings,
        app: EventLoopProxy<Message>,
    ) -> io::Result<Self> {
        let mut report = Report::new(folder);
        report.titles = shell.is_cmd();
        report.mark = new_mark();
        let mark = report.mark.clone();
        let report = Arc::new(Mutex::new(report));
        let said = Arc::new(Mutex::new(Vec::new()));
        let proxy = || Proxy { id, app: app.clone(), said: said.clone() };
        let term = Arc::new(FairMutex::new(Term::new(config(settings), &grid(size), proxy())));
        let history = Arc::new(Mutex::new(History::new(size.num_cols as usize, settings.scrollback)));
        // The pane stays, or the window would not open while the program is away.
        let (mut pty, problem) = match Inner::open(shell, folder, task, size, &mark) {
            Ok(pty) => (pty, None),
            Err(e) => (Inner::stand_in(size)?, Some(format!("無法啟動 {}：{e}，可以從「∨」開別的 shell", shell.name))),
        };
        if let Some(from) = pty.notices() {
            let app = app.clone();
            vms::listen(from, move |notice| drop(app.send_event(Message::Notice(id, notice))));
        }
        let pty = Pty::new(pty, report.clone(), term.clone(), history.clone());
        let events = EventLoop::new(term.clone(), proxy(), pty, true, false)?;
        let pty = events.channel();
        events.spawn();
        Ok(Self {
            said,
            id,
            shell,
            size,
            view: View::default(),
            title: shell.name.into(),
            exited: false,
            code: String::new(),
            opened: Instant::now(),
            started: false,
            report,
            state: None,
            unseen: None,
            first: None,
            failed: problem.is_some(),
            problem,
            task: task.cloned(),
            drive: String::new(),
            term,
            history,
            pty,
        })
    }

    /// What its terminal said since the last time.
    pub fn said(&self) -> Vec<Event> {
        std::mem::take(&mut self.said.lock().unwrap())
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.pty.send(Msg::Input(bytes));
        }
    }

    /// Say in the pane why it has ended.
    pub fn show_end(&mut self) {
        if self.exited {
            let code = format!("程式已結束（結束碼 {}）", self.code);
            let next = if self.failed { "" } else { "，按任意鍵關閉這個窗格" };
            self.view.note = Some(self.problem.clone().unwrap_or(code) + next);
        }
    }

    pub fn folder(&self) -> String {
        let folder = self.report.lock().unwrap().folder.clone();
        // Git Bash tells a path of Windows the way Linux writes one.
        if self.shell.is_linux() { folder } else { folder.replace('/', "\\") }
    }

    pub fn busy(&self) -> bool {
        !self.exited && self.report.lock().unwrap().busy
    }

    /// Whether it could be used.
    pub fn prompted(&self) -> bool {
        self.report.lock().unwrap().prompted
    }

    /// Use other settings. Fewer lines above the screen throws the oldest away.
    pub fn apply(&self, settings: &Settings) {
        self.term.lock().set_options(config(settings));
        self.history.lock().unwrap().keep(settings.scrollback);
    }

    pub fn mode(&self) -> TermMode {
        let mut mode = *self.term.lock().mode();
        mode.set(TermMode::DISAMBIGUATE_ESC_CODES, self.report.lock().unwrap().keys);
        mode
    }

    /// All of the scrollback and the screen.
    pub fn text(&mut self) -> String {
        self.with(|rows, _| {
            let mut all = Selection::new(rows, Kind::Lines, rows.first() * rows.columns(), Side::Left);
            all.extend(rows, rows.end() * rows.columns() - 1, Side::Right);
            all.text(rows).trim_end().to_string() + "\n"
        })
    }

    /// Do something with the rows and with what the window shows of them.
    pub fn with<R>(&mut self, work: impl FnOnce(&Rows<Proxy>, &mut View) -> R) -> R {
        let (term, history) = (self.term.lock(), self.history.lock().unwrap());
        work(&Rows { term: &term, history: &history }, &mut self.view)
    }

    /// Show older rows, or newer ones if negative. Returns whether there were any.
    pub fn scroll(&mut self, up: isize) -> bool {
        self.with(|rows, view| {
            let before = view.top(rows);
            view.scroll_to(rows, before.saturating_add_signed(-up));
            view.top(rows) != before
        })
    }

    /// Start to select at a cell of the pane.
    pub fn select(&mut self, kind: Kind, at: Point<usize>, side: Side) {
        self.with(|rows, view| view.selection = Some(Selection::new(rows, kind, view.place(rows, at), side)));
        self.watch();
    }

    pub fn extend_selection(&mut self, at: Point<usize>, side: Side) {
        self.with(|rows, view| {
            let at = view.place(rows, at);
            view.selection.iter_mut().for_each(|selection| selection.extend(rows, at, side));
        });
        self.watch();
    }

    /// The terminal drops its own selection when a program changes that text. Give it the part that is on the screen,
    /// to know when to drop ours.
    fn watch(&mut self) {
        let watch = self.with(|rows, view| {
            let (range, columns) = (view.selection.as_ref()?.range.clone(), rows.columns());
            let place = |at: usize| Point::new(Line((at / columns - rows.screen()) as i32), Column(at % columns));
            let start = range.start.max(rows.screen() * columns);
            let mut watch = (start < range.end).then(|| Watch::new(SelectionType::Simple, place(start), Side::Left))?;
            watch.update(place(range.end - 1), Side::Right);
            Some(watch)
        });
        self.term.lock().selection = watch;
    }

    pub fn selected_text(&mut self) -> Option<String> {
        self.with(|rows, view| view.selection.as_ref().map(|selection| selection.text(rows)))
    }

    /// Select a match and show it. Returns its number and how many there are.
    pub fn find(&mut self, pattern: Option<&Pattern>, step: Step) -> Option<(usize, usize)> {
        let found = self.with(|rows, view| {
            let at = view.selection.take().map(|selection| selection.range.start);
            let found = find(rows, at, pattern?, step)?;
            let (columns, top) = (rows.columns(), view.top(rows));
            let mut selection = Selection::new(rows, Kind::Cells, found.range.start, Side::Left);
            selection.extend(rows, found.range.end - 1, Side::Right);
            view.selection = Some(selection);
            let row = found.range.start / columns;
            let lines = rows.end() - rows.screen();
            view.scroll_to(rows, top.min(row).max((row + 1).saturating_sub(lines)));
            Some((found.number, found.count))
        });
        self.watch();
        found
    }

    /// Go back to where the program writes.
    pub fn follow(&mut self) {
        (self.view.top, self.view.selection) = (None, None);
    }

    /// Whether the program has written something since it was started.
    pub fn has_output(&self) -> bool {
        let term = self.term.lock();
        term.history_size() > 0 || term.grid().cursor.point != Point::default()
    }

    /// Empty the screen and the scrollback, and ask the program to draw its prompt again at the top.
    pub fn clear(&mut self) {
        let mut term = self.term.lock();
        if !term.mode().contains(TermMode::ALT_SCREEN) {
            term.grid_mut().reset_region(..);
            term.grid_mut().clear_history();
            self.history.lock().unwrap().clear();
        }
        drop(term);
        self.follow();
        if self.shell.is_cmd() {
            // It does not know Ctrl+L. Ctrl+Home and Ctrl+End remove what the user has typed.
            if !self.busy() {
                self.write(b"\x1b[1;5H\x1b[1;5Fcls\r".as_slice());
            }
        } else {
            self.write(b"\x0c".as_slice());
        }
    }

    pub fn resize(&mut self, size: WindowSize) {
        let before = std::mem::replace(&mut self.size, size);
        if (size.num_cols, size.num_lines) != (before.num_cols, before.num_lines) {
            let (mut term, mut history) = (self.term.lock(), self.history.lock().unwrap());
            // Only what stays in the terminal has to be wrapped again now.
            history.take(&mut term);
            let end = |term: &Term<Proxy>, history: &History| Rows { term, history }.end();
            let below = self.view.top.map(|top| end(&term, &history).saturating_sub(top));
            term.resize(grid(size));
            if size.num_cols != before.num_cols {
                self.view.selection = None;
                let old = history.resize(size.num_cols as usize, self.view.top);
                self.view.top = old.or(below.map(|below| end(&term, &history).saturating_sub(below)));
            }
            drop((term, history));
            let _ = self.pty.send(Msg::Resize(size));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.pty.send(Msg::Shutdown);
    }
}

fn config(settings: &Settings) -> Config {
    let default_cursor_style = CursorStyle { shape: settings.cursor, blinking: false };
    Config { scrolling_history: settings.scrollback, default_cursor_style, ..Config::default() }
}

fn grid(size: WindowSize) -> TermSize {
    TermSize::new(size.num_cols as usize, size.num_lines as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Printing a binary file rings the bell for every 256th byte. Windows drops the messages after the first 10,000
    /// that wait, and then the window showed everything too late, until it was closed.
    #[test]
    fn regression_fb20261226b_a_flood_of_bells_and_titles_is_one_message() {
        let mut said = Vec::new();
        let mut messages = 0;
        for i in 0..20_000 {
            for event in [Event::Bell, Event::Wakeup, Event::MouseCursorDirty, Event::Title(i.to_string())] {
                messages += usize::from(add(&mut said, event));
            }
        }
        messages += usize::from(add(&mut said, Event::PtyWrite("a".into())));
        messages += usize::from(add(&mut said, Event::PtyWrite("b".into())));
        assert_eq!(
            (messages, format!("{said:?}")),
            (1, "[Bell, Wakeup, Title(19999), PtyWrite(a), PtyWrite(b)]".into())
        );
        said.clear();
        assert!(add(&mut said, Event::Wakeup), "the window has heard the others");
    }
}
