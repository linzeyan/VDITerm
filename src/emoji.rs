use std::sync::Mutex;

use swash::text::Codepoint;
use unicode_segmentation::UnicodeSegmentation;

/// The terminal keeps one character per cell, so an emoji made of several becomes one from here on.
/// Unicode does not use this range, and counts it as two cells wide.
const FIRST: usize = 0x38000;
const MOST: usize = 8192;

static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

const KEYCAP: char = '\u{20e3}';

fn joins(c: char) -> bool {
    matches!(c, '\u{200d}' | '\u{fe0f}' | KEYCAP | '\u{1f3fb}'..='\u{1f3ff}' | '\u{1f1e6}'..='\u{1f1ff}')
}

fn combined(cluster: &str) -> bool {
    let mut chars = cluster.chars();
    chars.next().is_some_and(|c| c.is_emoji() && (!c.is_ascii() || cluster.contains(KEYCAP))) && chars.any(joins)
}

fn stand_in(cluster: &str) -> Option<char> {
    let mut seen = SEEN.lock().unwrap();
    let index = seen.iter().position(|known| known == cluster).unwrap_or(seen.len());
    if index == MOST {
        return None;
    }
    if index == seen.len() {
        seen.push(cluster.into());
    }
    char::from_u32((FIRST + index) as u32)
}

/// Replace each combined emoji by the character that stands for it.
pub fn join(text: &str) -> String {
    let mut joined = String::with_capacity(text.len());
    for cluster in text.graphemes(true) {
        match combined(cluster).then(|| stand_in(cluster)).flatten() {
            Some(c) => joined.push(c),
            None => joined.push_str(cluster),
        }
    }
    joined
}

/// `join` for program output, in place. Returns the new length, which is never longer.
// shortcut: an emoji cut in two by the end of a read stays in pieces, keep the tail for the next read if that is seen.
pub fn join_output(bytes: &mut [u8]) -> usize {
    if bytes.is_ascii() || !bytes.utf8_chunks().any(|chunk| chunk.valid().contains(joins)) {
        return bytes.len();
    }
    let mut joined = Vec::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        joined.extend(join(chunk.valid()).into_bytes());
        joined.extend(chunk.invalid());
    }
    bytes[..joined.len()].copy_from_slice(&joined);
    joined.len()
}

/// Put the original emoji back.
pub fn split(text: &str) -> String {
    let seen = SEEN.lock().unwrap();
    let mut split = String::with_capacity(text.len());
    for c in text.chars() {
        match (c as usize).checked_sub(FIRST).and_then(|index| seen.get(index)) {
            Some(cluster) => split.push_str(cluster),
            None => split.push(c),
        }
    }
    split
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn a_combined_emoji_is_one_character_two_cells_wide_and_comes_back_whole() {
        for emoji in ["👍🏽", "✌🏽", "👨‍👩‍👧", "🏳️‍🌈", "❤️", "⚠️", "1️⃣", "🇹🇼"]
        {
            let joined = join(emoji);
            assert_eq!((joined.chars().count(), joined.width()), (1, 2), "{emoji}");
            assert!(joined.len() <= emoji.len(), "{emoji}");
            assert_eq!(join(emoji), joined, "{emoji}");
            assert_eq!(split(&format!("a{joined}中")), format!("a{emoji}中"));
        }
        assert_ne!(join("👍🏽"), join("👍🏿"));
        assert_eq!(join("👍🏽👍🏿").chars().count(), 2);
    }

    #[test]
    fn other_text_is_left_alone() {
        for text in
            ["😀🚀", "中文 한국어 e\u{301}", "می\u{200d}خواهم", "क्\u{200d}ष", "1\u{fe0f}", "\r\n\x1b[1m#", "⚠\u{fe0e}"]
        {
            assert_eq!(join(text), text);
        }
    }

    #[test]
    fn output_cut_inside_a_character_keeps_every_byte() {
        let mut bytes = [&"中".as_bytes()[1..], "❤️ok".as_bytes(), &"中".as_bytes()[..2]].concat();
        let length = join_output(&mut bytes);
        let expected = [&"中".as_bytes()[1..], join("❤️ok").as_bytes(), &"中".as_bytes()[..2]].concat();
        assert_eq!(bytes[..length], expected);
    }
}
