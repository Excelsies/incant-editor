//! Finding text.

use crate::document::is_word;
use crate::text::Text;
use std::ops::Range;

/// Where `pattern` stands, in order and never overlapping, at most `limit` times.
pub fn find(text: &Text, pattern: &str, match_case: bool, whole_words: bool, limit: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if pattern.is_empty() {
        return found;
    }
    let lowered: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let mut search = |part: &str, offset: usize| {
        let mut at = 0;
        while found.len() < limit {
            let next = if match_case {
                part[at..].find(pattern).map(|i| at + i..at + i + pattern.len())
            } else {
                find_folded(part, at, &lowered)
            };
            let Some(range) = next else { return };
            let word = !part[..range.start].chars().next_back().is_some_and(is_word)
                && !part[range.end..].chars().next().is_some_and(is_word);
            if !whole_words || word {
                at = range.end;
                found.push(offset + range.start..offset + range.end);
            } else {
                at = range.start + part[range.start..].chars().next().map_or(1, char::len_utf8);
            }
        }
    };
    if pattern.contains(['\n', '\r']) {
        search(&text.slice(0..text.len()), 0);
        return found;
    }
    let (mut lines, mut line) = (text.lines_from(0), String::new());
    loop {
        let start = lines.offset();
        if !lines.next_into(&mut line) {
            return found;
        }
        search(&line, start);
    }
}

fn find_folded(part: &str, from: usize, lowered: &[char]) -> Option<Range<usize>> {
    let bytes = part.as_bytes();
    let first = lowered[0];
    for (i, _) in part[from..].char_indices() {
        let at = from + i;
        // Most places are ruled out by one byte.
        if bytes[at].is_ascii() && char::from(bytes[at].to_ascii_lowercase()) != first {
            continue;
        }
        if let Some(length) = folded_length(&part[at..], lowered) {
            return Some(at..at + length);
        }
    }
    None
}

/// Bytes at the start of `part` that read as `lowered` in lower case.
fn folded_length(part: &str, lowered: &[char]) -> Option<usize> {
    let mut wanted = lowered.iter();
    for (i, c) in part.char_indices() {
        for lower in c.to_lowercase() {
            if wanted.next() != Some(&lower) {
                return None;
            }
        }
        if wanted.as_slice().is_empty() {
            return Some(i + c.len_utf8());
        }
    }
    None
}
