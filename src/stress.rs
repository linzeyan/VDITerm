//! What things cost at the largest sizes that make sense. `docs/scripts/stress.sh` runs these, `make check` does not.

use std::time::Instant;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::index::Side;
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

use crate::emoji;
use crate::files::Files;
use crate::find::{self, Step};
use crate::history::Rows;
use crate::history::tests::Rig;
use crate::panes::Area;
use crate::screen::{Screen, View};
use crate::selection::{Kind, Selection};
use crate::settings::Settings;
use crate::shell::{POWERSHELL, Report};

const COLUMNS: usize = 209;
const LINES: usize = 52;
const PIECE: usize = 4096;

fn memory() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    line.and_then(|line| line.trim().strip_suffix("kB")?.trim().parse().ok()).map_or(0.0, |kb: f64| kb / 1024.0)
}

/// Do something a few times, and print the middle and the longest time.
fn perf<R>(name: &str, times: usize, mut work: impl FnMut() -> R) {
    let once = |_| {
        let start = Instant::now();
        std::hint::black_box(work());
        start.elapsed().as_secs_f64() * 1000.0
    };
    let mut took: Vec<f64> = (0..times).map(once).collect();
    took.sort_by(f64::total_cmp);
    let (middle, most) = (took[times / 2], took[times - 1]);
    println!("PERF {{\"name\":\"{name}\",\"ms\":{middle:.3},\"max\":{most:.3},\"rss_mb\":{:.1}}}", memory());
}

/// Print how much memory is used since `before`.
fn grown(name: &str, before: f64) {
    println!("PERF {{\"name\":\"{name}: memory\",\"mb\":{:.1}}}", memory() - before);
}

/// A pane as large as the window of a VDI, with everything that program output goes through.
struct Pane {
    rig: Rig,
    parser: Processor<StdSyncHandler>,
    report: Report,
    screen: Screen,
    view: View,
    pixels: Vec<u32>,
    stride: usize,
}

impl Pane {
    fn new() -> Self {
        let screen = Screen::new(1.0, &Settings::default()).unwrap();
        let area = Area { x: 0, y: 0, w: COLUMNS * screen.cell_w, h: LINES * screen.cell_h };
        let bar = Area { x: area.w, w: 10, ..area };
        let stride = area.w + 10;
        let mut view = View::default();
        (view.frame, view.inside, view.area, view.bar) = (area, area, area, bar);
        Self {
            rig: Rig::new(COLUMNS, LINES, 100_000),
            parser: Processor::new(),
            report: Report::default(),
            view,
            pixels: vec![0; stride * area.h],
            screen,
            stride,
        }
    }

    fn output(&mut self, text: &str) {
        for read in text.as_bytes().chunks(64 * 1024) {
            let mut read = read.to_vec();
            self.report.read(&read);
            let used = emoji::join_output(&mut read);
            for piece in read[..used].chunks(PIECE) {
                self.rig.history.take(&mut self.rig.term);
                self.parser.advance(&mut self.rig.term, piece);
            }
        }
        self.rig.history.take(&mut self.rig.term);
    }

    fn draw(&mut self) {
        let rows = Rows { term: &self.rig.term, history: &self.rig.history };
        self.screen.draw(&rows, &mut self.view, "", true, &mut self.pixels, self.stride);
    }

    fn show(&mut self, top: Option<usize>) {
        self.view.top = top;
        self.draw();
    }

    fn rows(&self) -> Rows<'_, VoidListener> {
        self.rig.rows()
    }

    fn all_text(&self) -> usize {
        let rows = self.rows();
        let mut all = Selection::new(&rows, Kind::Lines, rows.first() * COLUMNS, Side::Left);
        all.extend(&rows, rows.end() * COLUMNS - 1, Side::Right);
        all.text(&rows).len()
    }
}

fn log(lines: usize) -> String {
    let line = |i| {
        let (minute, second, took) = (i / 60 % 60, i % 60, i % 977);
        format!(
            "\x1b[2m2026-12-26T10:{minute:02}:{second:02}\x1b[0m \x1b[32mINFO\x1b[0m \
             訂單服務 request id={i} path=/api/orders/{i} took {took} ms\r\n"
        )
    };
    (0..lines).map(line).collect()
}

/// Every character in a colour of its own, as `lolcat` prints and pictures in the terminal have.
fn rainbow(lines: usize) -> String {
    let mut text = String::new();
    for line in 0..lines {
        for i in 0..100 {
            let letter = (b'a' + (i % 26) as u8) as char;
            text += &format!("\x1b[38;2;{};{};{}m{letter}", (line + i) % 256, i * 2, line % 256);
        }
        text += "\x1b[0m\r\n";
    }
    text
}

#[test]
#[ignore = "load test"]
fn output() {
    let kinds = [
        ("numbers 200k lines", (0..200_000).map(|i| format!("{i}\r\n")).collect::<String>()),
        ("log 100k lines", log(100_000)),
        ("chinese 100k lines", format!("{}\r\n", "中文輸出的一行文字".repeat(8)).repeat(100_000)),
        ("emoji 100k lines", "👨‍👩‍👧 done ❤️ 👍🏽 ok\r\n".repeat(100_000)),
        ("empty 1M lines", "\r\n".repeat(1_000_000)),
    ];
    for (name, text) in kinds {
        let mut pane = Pane::new();
        let before = memory();
        perf(&format!("output: {name}, {:.1} MB", text.len() as f64 / 1e6), 1, || pane.output(&text));
        grown(&format!("output: {name}"), before);
        perf(&format!("draw after {name}"), 20, || {
            pane.view.reset();
            pane.draw()
        });
    }
}

#[test]
#[ignore = "load test"]
fn colours() {
    let mut pane = Pane::new();
    let before = memory();
    let text = rainbow(10_000);
    for part in 0..10 {
        perf(&format!("rainbow: 10k lines, part {part}"), 1, || pane.output(&text));
    }
    grown("rainbow: 100k lines", before);
    let first = pane.rows().first();
    perf("rainbow: draw in the history", 20, || {
        pane.view.reset();
        pane.show(Some(first + 500))
    });
}

fn long_line(name: &str, piece: &str, bytes: usize) {
    let mut pane = Pane::new();
    let before = memory();
    let text = piece.repeat(bytes / piece.len());
    perf(&format!("{name}: arrives"), 1, || pane.output(&text));
    grown(&format!("{name}: before it ends"), before);
    perf(&format!("{name}: 4 KB more"), 20, || pane.output(&piece.repeat(PIECE / piece.len())));
    perf(&format!("{name}: a frame"), 20, || pane.draw());
    perf(&format!("{name}: ends, 2000 lines more"), 1, || pane.output(&"\r\nnext".repeat(2000)));
    grown(&format!("{name}: after it ends"), before);
    let (first, screen) = (pane.rows().first(), pane.rows().screen());
    let middle = first + (screen - 2000 - first) / 2;
    let mut top = middle;
    perf(&format!("{name}: scroll in the middle"), 20, || {
        top += 3;
        pane.show(Some(top))
    });
    perf(&format!("{name}: two clicks in it"), 5, || {
        Selection::new(&pane.rows(), Kind::Words, middle * COLUMNS + 5, Side::Left).range
    });
    perf(&format!("{name}: other width and back"), 1, || {
        pane.rig.resize(150, Some(middle));
        pane.rig.resize(COLUMNS, Some(middle))
    });
    perf(&format!("{name}: all text"), 1, || pane.all_text());
    for text in ["zebra", "price", "e"] {
        let pattern = find::pattern(text).unwrap();
        perf(&format!("{name}: search {text}"), 1, || find::find(&pane.rows(), None, &pattern, Step::Stay));
        perf(&format!("{name}: frame while searching {text}"), 1, || {
            find::within(&pane.rows(), middle..middle + LINES, &pattern).len()
        });
    }
}

const JSON: &str = r#"{"id":12345,"name":"some thing","tags":["one","two","three"],"price":99.5},"#;
const CHINESE: &str = r#"{"id":12345,"name":"一個中文的商品名稱","tags":["一","two"],"price":99.5},"#;

#[test]
#[ignore = "load test"]
fn long_line_200k() {
    long_line("one line 200 KB", JSON, 200_000);
    long_line("one line 200 KB chinese", CHINESE, 200_000);
}

#[test]
#[ignore = "load test"]
fn long_line_1m() {
    long_line("one line 1 MB", JSON, 1_000_000);
}

#[test]
#[ignore = "load test"]
fn long_line_1m_chinese() {
    long_line("one line 1 MB chinese", CHINESE, 1_000_000);
}

#[test]
#[ignore = "load test"]
fn long_line_10m() {
    long_line("one line 10 MB", JSON, 10_000_000);
}

#[test]
#[ignore = "load test"]
fn full_history() {
    let mut pane = Pane::new();
    pane.output(&("{\r\n".to_string() + &log(99_000) + ")\r\n"));
    let mut top = pane.rows().first();
    perf("full history: scroll", 50, || {
        top += 3;
        pane.show(Some(top))
    });
    pane.show(None);
    perf("full history: nothing changed", 50, || pane.draw());
    perf("full history: type a letter", 50, || {
        pane.output("x");
        pane.draw()
    });
    for (name, text) in [("in every line", "訂單"), ("many in every line", "0"), ("nowhere", "zebra")] {
        let pattern = find::pattern(text).unwrap();
        let rows = pane.rows();
        let (first, screen) = (rows.first(), rows.screen());
        perf(&format!("full history: search {name}"), 5, || find::find(&rows, None, &pattern, Step::Stay));
        perf(&format!("full history: frame while searching {name}"), 10, || {
            find::within(&rows, screen..screen + LINES, &pattern)
        });
        perf(&format!("full history: frame at the top while searching {name}"), 10, || {
            find::within(&rows, first..first + LINES, &pattern)
        });
    }
    perf("full history: other width and back", 5, || {
        pane.rig.resize(120, None);
        pane.rig.resize(COLUMNS, None)
    });
    perf("full history: all text", 3, || pane.all_text());
    let rows = pane.rows();
    let last = (rows.screen()..rows.end()).rev().find(|&row| rows.cells(row)[0].c == ')').unwrap();
    for (name, row) in [("first", rows.first()), ("last", last)] {
        perf(&format!("full history: two clicks on the {name} bracket, that has no other"), 3, || {
            Selection::new(&rows, Kind::Words, row * COLUMNS, Side::Left).range
        });
    }
}

#[test]
#[ignore = "load test"]
fn letters() {
    let mut pane = Pane::new();
    pane.draw();
    let before = memory();
    let all = ('\u{3400}'..='\u{9fff}').chain('\u{ac00}'..='\u{d7a3}').chain('\u{20000}'..='\u{2ffff}');
    let all: Vec<char> = all.collect();
    for (i, page) in all.chunks(5000).enumerate() {
        let text: String = page.iter().collect();
        perf(&format!("letters: 5000 new, part {i}"), 1, || {
            for style in ["\x1b[H\x1b[0m", "\x1b[H\x1b[1m"] {
                pane.output(&format!("{style}{text}"));
                pane.draw();
            }
        });
    }
    grown(&format!("letters: {} characters, regular and bold", all.len()), before);
}

#[test]
#[ignore = "load test"]
fn emojis() {
    let mut joined = Vec::new();
    for who in 0x1f466..0x1f478 {
        for tone in 0x1f3fb..0x1f400 {
            for job in 0x1f300..0x1f364 {
                joined.push([who, tone, 0x200d, job].into_iter().filter_map(char::from_u32).collect::<String>());
            }
        }
    }
    let few = joined[..50].concat().repeat(200);
    let many = joined[..8000].concat();
    perf("emoji: 10k, 50 different", 5, || emoji::join(&few).len());
    perf("emoji: 8k, all different, the first time", 1, || emoji::join(&many).len());
    perf("emoji: 8k, all different, again", 3, || emoji::join(&many).len());
}

#[test]
#[ignore = "load test"]
fn files() {
    for count in [1000, 10_000, 100_000] {
        let folder = std::env::temp_dir().join(format!("vditerm-files-{count}"));
        std::fs::create_dir_all(&folder).unwrap();
        (0..count).for_each(|i| std::fs::write(folder.join(format!("File number {i}.txt")), "").unwrap());
        let (tell, told) = std::sync::mpsc::channel();
        let mut files = Files::open(move |listing| drop(tell.send(listing)));
        let start = Instant::now();
        files.follow(POWERSHELL, &folder.to_string_lossy());
        let mut listing = told.recv().ok();
        let took = start.elapsed().as_secs_f64() * 1000.0;
        println!("PERF {{\"name\":\"files: {count}, read by the thread\",\"ms\":{took:.1}}}");
        perf(&format!("files: {count} arrive in the window"), 1, || files.answer(listing.take().unwrap()));
        files.refresh();
        listing = told.recv().ok();
        perf(&format!("files: {count}, the same again"), 1, || files.answer(listing.take().unwrap()));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

#[test]
#[ignore = "load test"]
fn reports() {
    let text = "\x1b]0;a title\x07\x1b[32mok\x1b[0m \x1b]8;;https://a.b\x1b\\link\x1b]8;;\x1b\\\r\n".repeat(20_000);
    perf(&format!("reports: {:.1} MB of links and titles", text.len() as f64 / 1e6), 5, || {
        let mut report = Report::default();
        text.as_bytes().chunks(PIECE).for_each(|piece| drop(report.read(piece)));
    });
    let open = "\x1b]".repeat(1_000_000);
    perf("reports: 2 MB of starts without an end", 5, || Report::default().read(open.as_bytes()));
    let mut pane = Pane::new();
    let before = memory();
    let marks = "e".to_string() + &"\u{301}".repeat(5_000_000);
    perf("one cell with 5M accents", 1, || pane.output(&marks));
    grown("one cell with 5M accents", before);
    perf("one cell with 5M accents: a frame", 3, || pane.draw());
}
