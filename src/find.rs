use std::ops::Range;

pub use regex_automata::meta::Regex as Pattern;
use regex_automata::util::syntax;

use crate::emoji;
use crate::history::{Block, Line, Rows};

#[derive(Clone, Copy)]
pub enum Step {
    /// The text changed: keep the current match if it still fits, else look further back.
    Stay,
    Older,
    Newer,
}

/// One of the matches.
#[derive(Debug, PartialEq)]
pub struct Found {
    pub range: Range<usize>,
    /// Counted from the oldest one, which is 1.
    pub number: usize,
    pub count: usize,
}

/// None if there is nothing to look for. Upper case in `text` makes it match case.
pub fn pattern(text: &str) -> Option<Pattern> {
    let any_case = syntax::Config::new().case_insensitive(!text.contains(char::is_uppercase));
    let pattern = Pattern::builder().syntax(any_case).build(&literal(&emoji::join(text))).ok();
    pattern.filter(|_| !text.is_empty())
}

/// The matches in a line of text, by the places that `Rows` uses.
fn in_line<'a>(line: Line<'a>, pattern: &'a Pattern, columns: usize) -> impl Iterator<Item = Range<usize>> + 'a {
    // Matches come in order, so one walk through the line finds the places of all.
    let (mut places, mut read, mut last) = (line.places(columns), 0, (0, 0));
    let mut place_before = move |end: usize| {
        while read < end {
            let (at, width, c) = places.next().expect("the match is in the line");
            (read, last) = (read + c.len_utf8(), (line.first * columns + at, width));
        }
        last
    };
    pattern.find_iter(line.text).map(move |found| {
        let (start, _) = place_before(found.start() + 1);
        let (last, width) = place_before(found.end());
        start..last + width
    })
}

/// The lines that can have a match.
fn lines<'a>(block: &'a Block, pattern: &Pattern) -> impl Iterator<Item = Line<'a>> {
    // Most blocks have none, and one look at all of the text is faster than one at each line.
    let any = pattern.is_match(&block.text);
    block.lines().take_while(move |_| any)
}

/// All matches in some of the rows.
pub fn within<T>(rows: &Rows<T>, shown: Range<usize>, pattern: &Pattern) -> Vec<Range<usize>> {
    let (columns, recent) = (rows.columns(), rows.recent_block());
    let mut blocks: Vec<_> = rows.old_blocks().chain([&recent]).rev().collect();
    let first = blocks.iter().position(|block| block.first() <= shown.start).map_or(blocks.len(), |i| i + 1);
    blocks.truncate(first);
    let found = blocks.into_iter().rev().flat_map(|block| lines(block, pattern));
    let found = found.take_while(|line| line.first < shown.end).flat_map(|line| in_line(line, pattern, columns));
    let found = found.take_while(|found| found.start < shown.end * columns);
    found.filter(|found| found.end > shown.start * columns).collect()
}

/// The next match, going round at the end. `at` is the start of the current one, if there is one.
pub fn find<T>(rows: &Rows<T>, at: Option<usize>, pattern: &Pattern, step: Step) -> Option<Found> {
    let (columns, recent) = (rows.columns(), rows.recent_block());
    let blocks = || rows.old_blocks().chain([&recent]);
    let matches = |block: &Block| -> Vec<Range<usize>> {
        lines(block, pattern).flat_map(|line| in_line(line, pattern, columns)).collect()
    };
    let at = at.unwrap_or(usize::MAX);
    let range = match step {
        Step::Newer => {
            let later = blocks().rev().take_while(|block| block.first() * columns > at).count();
            let from = blocks().count().saturating_sub(later + 1);
            let next = blocks().skip(from).flat_map(matches).find(|found| found.start > at);
            next.or_else(|| blocks().flat_map(matches).next())
        }
        Step::Stay | Step::Older => {
            let end = at.saturating_add(usize::from(matches!(step, Step::Stay)));
            let up_to = blocks().rev().skip_while(|block| block.first() * columns >= end);
            let next = up_to.flat_map(|block| matches(block).into_iter().rev()).find(|found| found.start < end);
            next.or_else(|| blocks().rev().flat_map(|block| matches(block).into_iter().rev()).next())
        }
    }?;
    let (mut number, mut count) = (0, 0);
    let mut blocks = blocks().peekable();
    while let Some(block) = blocks.next() {
        let here = lines(block, pattern).map(|line| pattern.find_iter(line.text).count()).sum::<usize>();
        count += here;
        if blocks.peek().is_some_and(|next| next.first() * columns <= range.start) {
            number += here;
        } else if block.first() * columns <= range.start {
            number += matches(block).iter().filter(|found| found.start <= range.start).count();
        }
    }
    Some(Found { range, number, count })
}

fn literal(text: &str) -> String {
    let special = |c| if r"\.+*?()|[]{}^$".contains(c) { Some('\\') } else { None };
    text.chars().flat_map(|c| special(c).into_iter().chain([c])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::Rig;

    fn screen(text: &str) -> Rig {
        let mut rig = Rig::new(20, 3, 100_000);
        rig.run(text);
        rig
    }

    fn text(rig: &Rig, range: Range<usize>) -> String {
        range.map(|at| rig.rows().cells(at / 20)[at % 20].c).collect()
    }

    fn look(rig: &Rig, at: Option<usize>, text: &str, step: Step) -> Option<Range<usize>> {
        find(&rig.rows(), at, &pattern(text)?, step).map(|found| found.range)
    }

    #[test]
    fn enter_walks_back_through_the_scrollback_and_round_again() {
        for lines in ["\r\n", &"\r\n".repeat(3000)] {
            let rig = screen(&format!("err 1{lines}err err 4{lines}7"));
            let mut at = None;
            let mut next = |step| {
                at = look(&rig, at, "err", step).map(|found| found.start);
                (at.unwrap() / 20, at.unwrap() % 20)
            };
            let second = lines.matches('\n').count();
            assert_eq!(next(Step::Stay), (second, 4));
            assert_eq!(next(Step::Older), (second, 0));
            assert_eq!(next(Step::Older), (0, 0));
            assert_eq!(next(Step::Older), (second, 4));
            assert_eq!(next(Step::Newer), (0, 0));
            assert_eq!(next(Step::Newer), (second, 0));
        }
    }

    #[test]
    fn typing_more_keeps_the_same_match() {
        let rig = screen("foobar\r\nfox");
        let first = look(&rig, None, "fo", Step::Stay).unwrap();
        assert_eq!(first.start, 20);
        assert_eq!(look(&rig, Some(20), "fox", Step::Stay), Some(20..23));
        assert_eq!(look(&rig, Some(20), "foo", Step::Stay), Some(0..3));
    }

    #[test]
    fn text_is_not_a_pattern() {
        let rig = screen("a.b (中文) axb\r\nAxB");
        assert_eq!(look(&rig, None, "a.b", Step::Stay), Some(0..3));
        let found = look(&rig, None, "(中文)", Step::Stay).unwrap();
        assert_eq!(text(&rig, found), "(中 文 )");
        assert_eq!(look(&rig, None, "[", Step::Stay), None);
        assert_eq!(look(&rig, None, "axb", Step::Stay), Some(20..23), "any case");
        assert_eq!(look(&rig, None, "AXB", Step::Stay), None);
    }

    #[test]
    fn a_match_can_continue_on_the_next_row() {
        let rig = screen(&format!("{}needle{}", "x".repeat(17), "\r\ny".repeat(3000)));
        assert_eq!(look(&rig, None, "needle", Step::Stay), Some(17..23));
    }

    #[test]
    fn matches_are_counted_from_the_top() {
        let rig = screen(&format!("err 1{0}err err 4{0}err", "\r\n".repeat(3000)));
        let err = pattern("err").unwrap();
        let mut at = None;
        for number in [4, 3, 2, 1, 4] {
            let found = find(&rig.rows(), at, &err, Step::Older).unwrap();
            assert_eq!((found.number, found.count), (number, 4));
            at = Some(found.range.start);
        }
        assert!(pattern("").is_none());
        let rig = screen("2\r\n9");
        assert_eq!(look(&rig, None, "29", Step::Stay), None, "on two lines");
        let rig = screen("29\r\n2\r\n9");
        assert_eq!(find(&rig.rows(), None, &pattern("29").unwrap(), Step::Stay).unwrap().count, 1);
    }

    /// Two minutes for each letter typed into the search, after `curl` printed 1 MB of JSON on one line.
    #[test]
    fn regression_fb20261226a_searching_one_long_line_does_not_stop_the_window() {
        let mut rig = Rig::new(200, 5, 100_000);
        let item = r#"{"price":1,"名稱":"price"},"#;
        rig.run(&(item.repeat(30_000) + &"\r\n".repeat(2000)));
        let (rows, price, start) = (rig.rows(), pattern("price").unwrap(), std::time::Instant::now());
        let found = find(&rows, None, &price, Step::Stay).unwrap();
        assert_eq!((found.number, found.count), (60_000, 60_000));
        let last = found.range.clone().map(|at| rows.cells(at / 200)[at % 200].c).collect::<String>();
        assert_eq!(last, "price");
        assert_eq!(within(&rows, 0..1, &price).len(), 15);
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn only_matches_in_the_rows_that_are_shown_are_marked() {
        let rig = screen(&format!("{}err{}", "err\r\n".repeat(5000), "x".repeat(16) + "err"));
        let (rows, err) = (rig.rows(), pattern("err").unwrap());
        assert_eq!(within(&rows, 4000..4002, &err), [80_000..80_003, 80_020..80_023]);
        assert_eq!(within(&rows, 4999..5002, &err), [99_980..99_983, 100_000..100_003, 100_019..100_022]);
        // It starts in the row before.
        assert_eq!(within(&rows, 5001..5002, &err), vec![100_019..100_022]);
    }
}
