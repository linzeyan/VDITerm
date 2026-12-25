//! The rows above the screen. The terminal keeps the newest of them itself. Older ones are kept here as text, which
//! takes a fraction of the memory, and is wrapped to the width of the pane only when it is shown.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::Range;

use alacritty_terminal::grid::{Dimensions, GridCell};
use alacritty_terminal::index::{Column, Line as TermLine};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use unicode_width::UnicodeWidthChar;

/// How many rows above the screen stay in the terminal, which wraps them again when its width changes.
const RECENT: usize = 1000;

/// A line with more rows than this above the recent ones is cut, because the terminal takes 24 bytes for each cell.
const LONGEST: i32 = 5000;

/// On the first cell of the oldest row in the terminal, where the history ends. Gone when a program clears the
/// scrollback.
const MARK: Flags = Flags::from_bits_retain(1 << 15);

const SPACER: Flags = Flags::WIDE_CHAR_SPACER.union(Flags::LEADING_WIDE_CHAR_SPACER);
/// Not part of the text: these depend on the width of the pane.
const LAYOUT: Flags = SPACER.union(Flags::WIDE_CHAR).union(Flags::WRAPLINE).union(MARK);

static PLAIN: Cell = Cell {
    c: ' ',
    fg: Color::Named(NamedColor::Foreground),
    bg: Color::Named(NamedColor::Background),
    flags: Flags::empty(),
    extra: None,
};

/// How much text goes in one block.
const BLOCK: usize = 64 * 1024;

/// How many characters of a long line are between two marks.
const STEP: usize = 4096;

/// Many lines one after another in memory: that is fast to search, to wrap again and to add to.
#[derive(Default)]
pub struct Block {
    pub text: String,
    /// How many characters have each style, by its place in `palette`.
    styles: Vec<(u32, u32)>,
    palette: Vec<Cell>,
    lines: Vec<Place>,
    /// Places in the long lines, to find a row without looking at all that is before it.
    marks: Vec<Mark>,
    /// How many of the lines are thrown away.
    gone: usize,
}

/// Where a line is in its block.
struct Place {
    /// Number of its first row.
    first: usize,
    text: u32,
    styles: u32,
    cells: u32,
    /// Whether some characters take two cells.
    wide: bool,
    /// Whether the rest of the line comes after it, because it was cut.
    cut: bool,
}

/// What is before a character in its line. The number of cells depends on the width of the pane.
#[derive(Clone, Copy, Default)]
struct Mark {
    line: u32,
    text: u32,
    characters: u32,
    cells: u32,
}

/// Text up to where the program started a new line, however many rows that takes.
#[derive(Clone, Copy)]
pub struct Line<'a> {
    /// Number of its first row.
    pub first: usize,
    pub text: &'a str,
    /// Empty if all of it is plain.
    styles: &'a [(u32, u32)],
    palette: &'a [Cell],
    marks: &'a [Mark],
    cells: usize,
    wide: bool,
    cut: bool,
}

impl Block {
    fn push<'a>(&mut self, first: usize, rows: impl Iterator<Item = &'a [Cell]>) {
        let (text, styles) = (self.text.len(), self.styles.len());
        let (mut cells, mut wide, mut cut) = (0, false, false);
        for row in rows {
            cut = wraps(row);
            let used = if cut { row.len() } else { row.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1) };
            for cell in row[..used].iter().filter(|cell| !cell.flags.intersects(SPACER)) {
                self.text.push(cell.c);
                let width = width(cell.c);
                cells += width as u32;
                wide |= width > 1;
                let flags = cell.flags - LAYOUT;
                let same = |style: &Cell| {
                    (style.fg, style.bg, style.flags) == (cell.fg, cell.bg, flags) && style.extra == cell.extra
                };
                match self.styles[styles..].last_mut() {
                    Some((count, style)) if same(&self.palette[*style as usize]) => *count += 1,
                    _ => {
                        // Programs use a few styles again and again. Looking further back would take longer.
                        let recent = self.palette.len().saturating_sub(16);
                        let known = self.palette[recent..].iter().rposition(same).map(|i| recent + i);
                        let style = known.unwrap_or_else(|| {
                            self.palette.push(Cell { c: ' ', flags, ..cell.clone() });
                            self.palette.len() - 1
                        });
                        self.styles.push((1, style as u32));
                    }
                }
            }
        }
        if self.styles[styles..].iter().all(|(_, style)| self.palette[*style as usize] == PLAIN) {
            self.styles.truncate(styles);
        }
        self.lines.push(Place { first, text: text as u32, styles: styles as u32, cells, wide, cut });
    }

    fn line(&self, index: usize) -> Line<'_> {
        let Place { first, text, styles, cells, wide, cut } = self.lines[index];
        let next = self.lines.get(index + 1);
        let text = text as usize..next.map_or(self.text.len(), |next| next.text as usize);
        let styles = styles as usize..next.map_or(self.styles.len(), |next| next.styles as usize);
        let (text, styles) = (&self.text[text], &self.styles[styles]);
        let marks = |line: usize| self.marks.partition_point(|mark| (mark.line as usize) < line);
        let marks = &self.marks[marks(index)..marks(index + 1)];
        Line { first, text, styles, palette: &self.palette, marks, cells: cells as usize, wide, cut }
    }

    /// How many rows a line takes at this width. Marks it too, so it has to come after the lines that have marks.
    fn wrap(&mut self, index: usize, columns: usize) -> usize {
        let line = self.line(index);
        if line.text.len() <= STEP || line.text.len() == line.cells {
            return line.rows(columns);
        }
        let mut mark = Mark { line: index as u32, ..Mark::default() };
        let mut marks = Vec::with_capacity(line.text.len() / STEP);
        for (at, width, c) in line.places(columns) {
            mark.text += c.len_utf8() as u32;
            mark.characters += 1;
            mark.cells = (at + width) as u32;
            if (mark.characters as usize).is_multiple_of(STEP) {
                marks.push(mark);
            }
        }
        self.marks.extend(marks);
        (mark.cells as usize).div_ceil(columns).max(1)
    }

    pub fn first(&self) -> usize {
        self.lines[self.gone].first
    }

    pub fn lines(&self) -> impl Iterator<Item = Line<'_>> {
        (self.gone..self.lines.len()).map(|index| self.line(index))
    }
}

impl<'a> Line<'a> {
    /// Where each character goes: the cell, counted from the start of the line, and how many it takes.
    pub fn places(self, columns: usize) -> impl Iterator<Item = (usize, usize, char)> + 'a {
        self.places_from(Mark::default(), columns)
    }

    fn places_from(self, mark: Mark, columns: usize) -> impl Iterator<Item = (usize, usize, char)> + 'a {
        let mut next = mark.cells as usize;
        self.text[mark.text as usize..].chars().map(move |c| {
            let width = width(c);
            // A wide character does not fit in the last cell of a row.
            next += usize::from(width > 1 && next % columns == columns - 1);
            let at = next;
            next += width;
            (at, width, c)
        })
    }

    fn rows(&self, columns: usize) -> usize {
        // What fits in one row cannot have moved a wide character to the next one.
        let cells = match self.wide && self.cells > columns {
            true => self.places(columns).last().map_or(0, |(at, width, _)| at + width),
            false => self.cells,
        };
        cells.div_ceil(columns).max(1)
    }

    /// The styles of the characters after the first `skip`.
    fn styles_from(&self, mut skip: usize) -> impl Iterator<Item = &'a Cell> {
        let palette = self.palette;
        let runs = self.styles.iter().flat_map(move |&(count, style)| {
            let skipped = skip.min(count as usize);
            skip -= skipped;
            std::iter::repeat_n(&palette[style as usize], count as usize - skipped)
        });
        runs.chain(std::iter::repeat(&PLAIN))
    }

    /// One of its rows, as the terminal had it.
    fn row(&self, row: usize, columns: usize) -> Vec<Cell> {
        let (start, end) = (row * columns, (row + 1) * columns);
        let skip = if self.text.len() == self.cells {
            // One byte for each cell.
            let start = start.min(self.cells) as u32;
            Mark { line: 0, text: start, characters: start, cells: start }
        } else {
            let before = self.marks.partition_point(|mark| mark.cells as usize <= start);
            before.checked_sub(1).map_or(Mark::default(), |last| self.marks[last])
        };
        let mut cells = vec![PLAIN.clone(); columns];
        let (mut filled, mut more) = (start, false);
        let styles = self.styles_from(skip.characters as usize);
        for ((at, width, c), style) in self.places_from(skip, columns).zip(styles) {
            if at >= end {
                more = true;
                break;
            }
            if at >= start {
                let cell = &mut cells[at - start];
                *cell = Cell { c, ..style.clone() };
                if width > 1 {
                    cell.flags |= Flags::WIDE_CHAR;
                    cells[at - start + 1] = Cell { flags: style.flags | Flags::WIDE_CHAR_SPACER, ..style.clone() };
                }
                filled = at + width;
            }
        }
        if more {
            let last = &mut cells[columns - 1].flags;
            *last |= Flags::WRAPLINE;
            last.set(Flags::LEADING_WIDE_CHAR_SPACER, filled < end);
        } else if self.cut {
            // What stays empty is not part of the text.
            cells[filled - start..].iter_mut().for_each(|cell| cell.flags |= Flags::LEADING_WIDE_CHAR_SPACER);
            cells[columns - 1].flags |= Flags::WRAPLINE;
        }
        cells
    }
}

fn width(c: char) -> usize {
    c.width().unwrap_or(1).max(1)
}

/// Whether the text goes on in the next row.
pub fn wraps(row: &[Cell]) -> bool {
    row.last().is_some_and(|cell| cell.flags.contains(Flags::WRAPLINE))
}

pub struct History {
    blocks: VecDeque<Block>,
    /// Number of the row after the last one. A row keeps its number until the width changes.
    end: usize,
    columns: usize,
    /// The most rows to keep, with the recent ones in the terminal.
    limit: usize,
}

impl History {
    pub fn new(columns: usize, limit: usize) -> Self {
        Self { blocks: VecDeque::new(), end: 0, columns, limit }
    }

    fn first(&self) -> usize {
        self.blocks.front().map_or(self.end, Block::first)
    }

    pub fn clear(&mut self) {
        self.blocks = VecDeque::new();
    }

    pub fn keep(&mut self, limit: usize) {
        self.limit = limit;
        while self.end - self.first() + RECENT > limit
            && let Some(block) = self.blocks.front_mut()
        {
            block.gone += 1;
            if block.gone == block.lines.len() {
                self.blocks.pop_front();
            }
        }
    }

    /// Take what the terminal does not need to have. It has to be called often, because the terminal throws away what
    /// is over its own limit.
    pub fn take<T>(&mut self, term: &mut Term<T>) {
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let grid = term.grid_mut();
        let top = grid.topmost_line();
        if !self.blocks.is_empty() && !grid[top][Column(0)].flags.contains(MARK) {
            self.clear();
        }
        // A line that continues on the screen stays whole, so that it can be wrapped again.
        let recent = TermLine(-(RECENT as i32)).max(top);
        let mut rest = recent;
        while rest > top && wraps(&grid[rest - 1i32][..]) {
            rest -= 1i32;
            if recent - rest == LONGEST {
                rest = recent;
                break;
            }
        }
        if rest == top {
            return;
        }
        let mut start = top;
        while start < rest {
            let mut end = start + 1i32;
            while end < rest && wraps(&grid[end - 1i32][..]) {
                end += 1i32;
            }
            if self.blocks.back().is_none_or(|block| block.text.len() > BLOCK || block.lines.len() == 1000) {
                if let Some(full) = self.blocks.back_mut() {
                    full.text.shrink_to_fit();
                    full.styles.shrink_to_fit();
                    full.palette.shrink_to_fit();
                }
                self.blocks.push_back(Block::default());
            }
            let block = self.blocks.back_mut().expect("there is a block");
            block.push(self.end, (start.0..end.0).map(|row| &grid[TermLine(row)][..]));
            self.end += block.wrap(block.lines.len() - 1, self.columns);
            start = end;
        }
        grid.update_history(-rest.0 as usize);
        grid.update_history(self.limit);
        grid[rest][Column(0)].flags |= MARK;
        self.keep(self.limit);
    }

    /// Wrap everything to another width. Returns where the line went that `row` is in.
    pub fn resize(&mut self, columns: usize, row: Option<usize>) -> Option<usize> {
        let place = row.and_then(|row| {
            let (block, line) = self.find(row)?;
            Some((block, line, (row - self.blocks[block].lines[line].first) * self.columns))
        });
        self.columns = columns;
        let mut end = self.first();
        for block in &mut self.blocks {
            block.marks.clear();
            for line in block.gone..block.lines.len() {
                block.lines[line].first = end;
                end += block.wrap(line, columns);
            }
        }
        self.end = end;
        place.map(|(block, line, cell)| {
            let rows = self.rows(block, line);
            (rows.start + cell / columns).min(rows.end - 1)
        })
    }

    /// The block and the line in it that have this row.
    fn find(&self, row: usize) -> Option<(usize, usize)> {
        if row >= self.end {
            return None;
        }
        let block = self.blocks.partition_point(|block| block.first() <= row).checked_sub(1)?;
        let Block { lines, gone, .. } = &self.blocks[block];
        Some((block, gone + lines[*gone..].partition_point(|line| line.first <= row) - 1))
    }

    fn rows(&self, block: usize, line: usize) -> Range<usize> {
        let lines = &self.blocks[block].lines;
        let next = lines.get(line + 1).or(self.blocks.get(block + 1).map(|block| &block.lines[0]));
        lines[line].first..next.map_or(self.end, |next| next.first)
    }
}

/// Everything a pane can show, by the number of the row. A place in it is `row * columns + column`.
pub struct Rows<'a, T> {
    pub term: &'a Term<T>,
    pub history: &'a History,
}

impl<'a, T> Rows<'a, T> {
    pub fn columns(&self) -> usize {
        self.term.columns()
    }

    pub fn first(&self) -> usize {
        // A full-screen program has nothing above the screen.
        if self.term.mode().contains(TermMode::ALT_SCREEN) { self.screen() } else { self.history.first() }
    }

    /// The first row of the screen.
    pub fn screen(&self) -> usize {
        self.history.end + self.term.history_size()
    }

    pub fn end(&self) -> usize {
        self.history.end + self.term.total_lines()
    }

    pub fn cells(&self, row: usize) -> Cow<'a, [Cell]> {
        match self.history.find(row) {
            Some((block, line)) => {
                let line = self.history.blocks[block].line(line);
                line.row(row - line.first, self.history.columns).into()
            }
            None => self.recent(row).into(),
        }
    }

    fn recent(&self, row: usize) -> &'a [Cell] {
        &self.term.grid()[TermLine(row as i32 - self.screen() as i32)][..]
    }

    /// The rows of the line of text that this row is in.
    pub fn line(&self, row: usize) -> Range<usize> {
        if let Some((block, line)) = self.history.find(row) {
            return self.history.rows(block, line);
        }
        let (mut start, mut end) = (row, row + 1);
        while start > self.history.end && wraps(self.recent(start - 1)) {
            start -= 1;
        }
        while end < self.end() && wraps(self.recent(end - 1)) {
            end += 1;
        }
        start..end
    }

    /// The text around a place, and the place where it starts: its whole line, unless that is very long.
    pub fn around(&self, at: usize) -> (usize, Vec<Cell>) {
        const REACH: usize = 4096;
        let (columns, line) = (self.columns(), self.line(at / self.columns()));
        let start = line.start.max(at.saturating_sub(REACH) / columns);
        let end = line.end.min((at + REACH) / columns + 1);
        (start * columns, (start..end).flat_map(|row| self.cells(row).into_owned()).collect())
    }

    /// The recent rows as text, to search them like the history.
    pub fn recent_block(&self) -> Block {
        let mut block = Block::default();
        let mut row = self.screen() - self.term.history_size();
        while row < self.end() {
            let line = self.line(row);
            row = line.end;
            block.push(line.start, line.map(|row| self.recent(row)));
        }
        block
    }

    pub fn old_blocks(&self) -> impl DoubleEndedIterator<Item = &'a Block> {
        let shown = if self.term.mode().contains(TermMode::ALT_SCREEN) { 0 } else { self.history.blocks.len() };
        self.history.blocks.iter().take(shown)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::selection::{Kind, Selection};
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::Side;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    pub struct Rig {
        pub term: Term<VoidListener>,
        pub history: History,
        parser: Processor<StdSyncHandler>,
    }

    impl Rig {
        pub fn new(columns: usize, lines: usize, limit: usize) -> Self {
            let config = Config { scrolling_history: limit, ..Config::default() };
            let term = Term::new(config, &TermSize::new(columns, lines), VoidListener);
            Self { term, history: History::new(columns, limit), parser: Processor::new() }
        }

        pub fn feed(&mut self, text: &str) {
            self.parser.advance(&mut self.term, text.as_bytes());
        }

        /// Program output that comes in pieces, like it does from a real program.
        pub fn run(&mut self, text: &str) {
            for piece in text.split_inclusive('\n') {
                self.feed(piece);
                self.history.take(&mut self.term);
            }
        }

        pub fn rows(&self) -> Rows<'_, VoidListener> {
            Rows { term: &self.term, history: &self.history }
        }

        pub fn resize(&mut self, columns: usize, row: Option<usize>) -> Option<usize> {
            self.term.resize(TermSize::new(columns, self.term.screen_lines()));
            self.history.resize(columns, row)
        }

        fn all(&self) -> Vec<Vec<Cell>> {
            let rows = self.rows();
            let clean = |mut cells: Vec<Cell>| {
                cells.iter_mut().for_each(|cell| cell.flags -= MARK);
                cells
            };
            (rows.first()..rows.end()).map(|row| clean(rows.cells(row).into_owned())).collect()
        }

        fn text(&self, row: usize) -> String {
            self.rows().cells(row).iter().map(|cell| cell.c).collect::<String>().trim_end().into()
        }
    }

    const STYLED: &str = "plain\r\n\x1b[31mred\x1b[0m and \x1b[1;44mbold on blue   \x1b[0m\r\n\r\n中文字很多很多很多\r\n\
        a中文字很多很多很多\r\nabcdefghijklmnopqrstuvwxyz0123456789\r\ne\u{301}te\u{301} \x1b[4mline\x1b[0m\r\n\
        \x1b]8;id=1;https://a.b\x1b\\link\x1b]8;;\x1b\\ x\r\n\tafter a tab\r\n";

    fn same(kept: &Rig, moved: &Rig) {
        let (kept, moved) = (kept.all(), moved.all());
        for (row, (kept, moved)) in kept.iter().zip(&moved).enumerate() {
            assert_eq!(kept, moved, "row {row} of {} columns", kept.len());
        }
        assert_eq!(kept.len(), moved.len());
    }

    #[test]
    fn what_is_read_back_is_what_the_terminal_had() {
        for columns in [7, 10, 80] {
            let (mut kept, mut moved) = (Rig::new(columns, 5, 100_000), Rig::new(columns, 5, 100_000));
            let text = STYLED.repeat(300);
            kept.feed(&text);
            moved.run(&text);
            assert!(moved.term.history_size() < RECENT + 10, "the terminal keeps only the recent rows");
            assert!(moved.history.blocks.len() > 1);
            same(&kept, &moved);
        }
    }

    #[test]
    fn another_width_wraps_old_and_recent_rows_alike() {
        let (mut kept, mut moved) = (Rig::new(40, 5, 100_000), Rig::new(40, 5, 100_000));
        let text = STYLED.repeat(300);
        kept.feed(&text);
        moved.run(&text);
        for columns in [13, 90, 40] {
            kept.resize(columns, None);
            moved.resize(columns, None);
            same(&kept, &moved);
        }
    }

    #[test]
    fn the_same_text_stays_in_view_when_the_width_changes() {
        let mut rig = Rig::new(40, 5, 100_000);
        rig.run(&(0..5000).map(|i| format!("{i} {}\r\n", "x".repeat(i % 90))).collect::<String>());
        let row = rig.history.blocks[1].lines[234].first;
        let text = rig.text(row);
        let row = rig.resize(17, Some(row)).unwrap();
        assert_eq!(rig.text(row), text[..17.min(text.len())]);
        assert!(rig.text(row).starts_with("1234"));
    }

    #[test]
    fn the_oldest_rows_go_when_there_are_too_many() {
        let mut rig = Rig::new(20, 5, 3000);
        rig.run(&(0..10_000).map(|i| format!("{i}\r\n")).collect::<String>());
        let rows = rig.rows();
        assert_eq!(rows.screen() - rows.first(), 3000);
        assert_eq!(rig.text(rows.first()), (10_000 - 3000 - 4).to_string());
        // The same text takes more rows in a narrow pane.
        rig.run(&format!("{}\r\n", "y".repeat(20)).repeat(3000));
        rig.resize(10, None);
        rig.run("one more\r\n");
        let rows = rig.rows();
        assert!((2990..=3010).contains(&(rows.screen() - rows.first())), "{}", rows.screen() - rows.first());
        rig.history.keep(1500);
        let rows = rig.rows();
        assert!((1490..=1510).contains(&(rows.screen() - rows.first())));
    }

    #[test]
    fn a_program_that_clears_the_scrollback_clears_the_history() {
        let lines = "line\r\n".repeat(3000);
        for clear in ["\x1b[H\x1b[2J\x1b[3J", "\x1bc", "\x1b[3J"] {
            let mut rig = Rig::new(20, 5, 100_000);
            rig.run(&lines);
            // Output that comes with it hides that the terminal was empty in between.
            rig.feed(&format!("{clear}{}", "new\r\n".repeat(2000)));
            rig.history.take(&mut rig.term);
            let rows = rig.rows();
            assert!(rows.screen() - rows.first() <= 2005, "{clear:?} {}", rows.screen() - rows.first());
        }
    }

    #[test]
    fn a_full_screen_program_has_no_history_and_gives_it_back() {
        let mut rig = Rig::new(20, 5, 100_000);
        rig.run(&"line\r\n".repeat(3000));
        let before = rig.all();
        rig.run("\x1b[?1049hfull screen\r\n");
        assert_eq!(rig.all().len(), 5);
        assert_eq!(rig.rows().old_blocks().count(), 0);
        rig.resize(30, None);
        rig.resize(20, None);
        rig.run("\x1b[?1049l");
        assert!(rig.all() == before);
    }

    #[test]
    fn a_line_without_an_end_leaves_the_terminal_and_keeps_its_text() {
        for piece in ["0123456789abcdef", "{\"name\":\"中文 ok\"},"] {
            let (mut rig, text) = (Rig::new(10, 5, 100_000), piece.repeat(120_000 / piece.len()));
            for piece in text.as_bytes().chunks(4096) {
                rig.parser.advance(&mut rig.term, piece);
                rig.history.take(&mut rig.term);
                assert!(rig.term.history_size() <= RECENT + LONGEST as usize + 410, "{}", rig.term.history_size());
            }
            for columns in [10, 7, 33] {
                rig.resize(columns, None);
                let rows = rig.rows();
                let mut all = Selection::new(&rows, Kind::Cells, rows.first() * columns, Side::Left);
                all.extend(&rows, rows.end() * columns - 1, Side::Right);
                assert!(all.text(&rows).trim_end() == text, "{columns} columns");
            }
        }
    }

    #[test]
    fn a_row_in_the_middle_of_a_long_line_is_found() {
        let (mut kept, mut moved) = (Rig::new(10, 5, 100_000), Rig::new(10, 5, 100_000));
        // Not a multiple of anything, with a wide character that does not fit at the end of some rows.
        let text = "一a二\x1b[31mbc é\x1b[0m三d".repeat(3001) + &"\r\nnext".repeat(2000);
        kept.feed(&text);
        moved.run(&text);
        assert!(moved.history.blocks[0].marks.len() > 3);
        for columns in [10, 7, 33] {
            kept.resize(columns, None);
            moved.resize(columns, None);
            same(&kept, &moved);
        }
    }

    #[test]
    fn a_very_long_line_stays_whole() {
        let mut rig = Rig::new(10, 5, 100_000);
        (0..500).for_each(|_| rig.run("0123456789abcdef"));
        rig.run(&"0123456789abcdef".repeat(1000));
        assert_eq!(rig.history.blocks.len(), 0);
        rig.run(&"\r\nnext".repeat(2000));
        assert_eq!(rig.history.blocks[0].line(0).text.len(), 16 * 1500);
        let row = rig.history.first() + 16;
        assert_eq!(rig.text(row), "0123456789");
        assert_eq!(rig.text(row + 1), "abcdef0123");
    }
}
