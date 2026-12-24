//! Selected text, by the places that `Rows` uses.

use std::ops::Range;

use alacritty_terminal::index::Side;
use alacritty_terminal::term::SEMANTIC_ESCAPE_CHARS;
use alacritty_terminal::term::cell::{Cell, Flags};

use crate::history::{Rows, wraps};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Cells,
    Words,
    Lines,
}

pub struct Selection {
    kind: Kind,
    from: (usize, Side),
    pub range: Range<usize>,
}

const SPACER: Flags = Flags::WIDE_CHAR_SPACER.union(Flags::LEADING_WIDE_CHAR_SPACER);

impl Selection {
    pub fn new<T>(rows: &Rows<T>, kind: Kind, at: usize, side: Side) -> Self {
        let mut selection = Self { kind, from: (at, side), range: at..at };
        selection.extend(rows, at, side);
        selection
    }

    /// Move the end that is not where it started.
    pub fn extend<T>(&mut self, rows: &Rows<T>, at: usize, side: Side) {
        let after = |(at, side): (usize, Side)| at + usize::from(side == Side::Right);
        let (a, b) = (self.from, (at, side));
        let (a, b) = if after(b) < after(a) { (b, a) } else { (a, b) };
        self.range = match self.kind {
            Kind::Cells => after(a)..after(b),
            Kind::Words if a.0 == b.0 => bracket(rows, at).unwrap_or_else(|| word(rows, at)),
            Kind::Words => word(rows, a.0).start..word(rows, b.0).end,
            Kind::Lines => {
                let columns = rows.columns();
                rows.line(a.0 / columns).start * columns..rows.line(b.0 / columns).end * columns
            }
        };
    }

    pub fn text<T>(&self, rows: &Rows<T>) -> String {
        let (columns, Range { start, end }) = (rows.columns(), self.range.clone());
        let mut text = String::new();
        for row in start / columns..end.div_ceil(columns) {
            let cells = rows.cells(row);
            let mut from = start.saturating_sub(row * columns);
            // The second half of a wide character stands for all of it.
            from -= usize::from(from > 0 && cells[from].flags.contains(Flags::WIDE_CHAR_SPACER));
            let used = if wraps(&cells) { columns } else { cells.iter().rposition(written).map_or(0, |i| i + 1) };
            let mut tab = false;
            for (i, cell) in cells.iter().enumerate().take(used.min(end - row * columns)).skip(from) {
                // The terminal fills up with spaces after a tab.
                tab &= cell.c == ' ' && i % 8 != 0;
                if tab || cell.flags.intersects(SPACER) {
                    continue;
                }
                tab = cell.c == '\t';
                text.push(cell.c);
                text.extend(cell.zerowidth().into_iter().flatten());
            }
            if !wraps(&cells) && (end > (row + 1) * columns || self.kind == Kind::Lines) {
                text.push('\n');
            }
        }
        text
    }
}

fn written(cell: &Cell) -> bool {
    cell.c != ' ' || cell.zerowidth().is_some_and(|marks| !marks.is_empty())
}

fn word<T>(rows: &Rows<T>, at: usize) -> Range<usize> {
    let (first, cells) = rows.around(at);
    let edge = |cell: &Cell| !cell.flags.intersects(SPACER) && SEMANTIC_ESCAPE_CHARS.contains(cell.c);
    let at = at - first;
    if edge(&cells[at]) {
        return first + at..first + at + 1;
    }
    let start = cells[..at].iter().rposition(edge).map_or(0, |i| i + 1);
    let end = cells[at..].iter().position(edge).map_or(cells.len(), |i| at + i);
    first + start..first + end
}

/// From a bracket to the one it belongs to.
fn bracket<T>(rows: &Rows<T>, at: usize) -> Option<Range<usize>> {
    let columns = rows.columns();
    let clicked = rows.cells(at / columns)[at % columns].c;
    let (open, close) = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')]
        .into_iter()
        .find(|&(open, close)| clicked == open || clicked == close)?;
    let mut depth = 0;
    let mut closes = |c: char| {
        depth += i32::from(c == open) - i32::from(c == close);
        (c == open || c == close) && depth == 0
    };
    if clicked == open {
        for row in at / columns..rows.end() {
            let from = at.saturating_sub(row * columns);
            if let Some(i) = rows.cells(row)[from..].iter().position(|cell| closes(cell.c)) {
                return Some(at..row * columns + from + i + 1);
            }
        }
    } else {
        for row in (rows.first()..=at / columns).rev() {
            let to = columns.min(at + 1 - row * columns);
            if let Some(i) = rows.cells(row)[..to].iter().rposition(|cell| closes(cell.c)) {
                return Some(row * columns + i..at + 1);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::Rig;

    /// The text from one cell to another, given as row on the screen and column.
    fn select(rig: &Rig, kind: Kind, from: (usize, usize, Side), to: (usize, usize, Side)) -> String {
        let rows = rig.rows();
        let place = |(row, column, _)| (rows.screen() + row) * rows.columns() + column;
        let mut selection = Selection::new(&rows, kind, place(from), from.2);
        selection.extend(&rows, place(to), to.2);
        selection.text(&rows)
    }

    #[test]
    fn half_a_cell_decides_whether_it_is_selected() {
        let (left, right) = (Side::Left, Side::Right);
        let mut rig = Rig::new(10, 5, 1000);
        rig.feed("abcdef\r\n中文字 x");
        assert_eq!(select(&rig, Kind::Cells, (0, 1, left), (0, 1, left)), "");
        assert_eq!(select(&rig, Kind::Cells, (0, 1, left), (0, 1, right)), "b");
        assert_eq!(select(&rig, Kind::Cells, (0, 1, right), (0, 3, left)), "c");
        assert_eq!(select(&rig, Kind::Cells, (0, 3, left), (0, 1, right)), "c", "backwards");
        assert_eq!(select(&rig, Kind::Cells, (1, 0, left), (0, 4, left)), "ef");
        assert_eq!(select(&rig, Kind::Cells, (0, 4, left), (1, 3, right)), "ef\n中文");
        assert_eq!(select(&rig, Kind::Cells, (1, 0, right), (1, 2, left)), "中");
    }

    #[test]
    fn two_clicks_take_a_word_and_three_a_line() {
        let one =
            |rig: &Rig, kind, row, column| select(rig, kind, (row, column, Side::Left), (row, column, Side::Left));
        let mut rig = Rig::new(10, 6, 1000);
        rig.feed("ab cdefghijklm no\r\n中文，(x [y] z)\r\n)");
        for (row, column, word) in
            [(0, 0, "ab"), (0, 5, "cdefghijklm"), (1, 1, "cdefghijklm"), (0, 2, " "), (2, 1, "中文，"), (2, 7, "x")]
        {
            assert_eq!(one(&rig, Kind::Words, row, column), word);
        }
        assert_eq!(one(&rig, Kind::Words, 2, 6), "(x [y] z)", "to the other bracket");
        assert_eq!(one(&rig, Kind::Words, 3, 4), "(x [y] z)");
        assert_eq!(one(&rig, Kind::Words, 4, 0), ")", "there is no other");
        assert_eq!(one(&rig, Kind::Lines, 1, 0), "ab cdefghijklm no\n");
    }

    #[test]
    fn text_can_be_selected_from_the_history_to_the_screen() {
        let mut rig = Rig::new(10, 5, 100_000);
        let text: String = (0..5000).map(|i| format!("{i}\n")).collect();
        rig.run(&text.replace('\n', "\r\n"));
        let rows = rig.rows();
        let mut selection = Selection::new(&rows, Kind::Cells, rows.first() * 10, Side::Left);
        selection.extend(&rows, rows.end() * 10 - 1, Side::Right);
        assert_eq!(selection.text(&rows).trim_end(), text.trim_end());
    }
}
