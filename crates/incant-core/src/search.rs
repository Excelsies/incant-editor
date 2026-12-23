//! Finding text.

use crate::document::is_word;
use crate::text::Text;
use std::ops::Range;

/// A text to look for as it is written.
pub(crate) struct Literal<'a> {
    pattern: &'a str,
    // In lower case; read only when case does not matter.
    lowered: Vec<char>,
    match_case: bool,
    whole_words: bool,
}

impl<'a> Literal<'a> {
    pub(crate) fn new(pattern: &'a str, match_case: bool, whole_words: bool) -> Self {
        Self { pattern, lowered: pattern.chars().flat_map(char::to_lowercase).collect(), match_case, whole_words }
    }

    /// The first place in `part` that starts at `at` or after it. The pattern must not be empty.
    pub(crate) fn next(&self, part: &str, mut at: usize) -> Option<Range<usize>> {
        loop {
            let range = if self.match_case {
                part[at..].find(self.pattern).map(|i| at + i..at + i + self.pattern.len())
            } else {
                find_folded(part, at, &self.lowered)
            }?;
            let word = !part[..range.start].chars().next_back().is_some_and(is_word)
                && !part[range.end..].chars().next().is_some_and(is_word);
            if !self.whole_words || word {
                return Some(range);
            }
            at = range.start + part[range.start..].chars().next().map_or(1, char::len_utf8);
        }
    }
}

/// Where `pattern` stands, in order and never overlapping, at most `limit` times. A line break in it matches `\n` and
/// `\r\n`.
pub fn find(text: &Text, pattern: &str, match_case: bool, whole_words: bool, limit: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if pattern.is_empty() {
        return found;
    }
    let literal = Literal::new(pattern, match_case, whole_words);
    let mut search = |part: &str, offset: usize| {
        let mut at = 0;
        while found.len() < limit
            && let Some(range) = literal.next(part, at)
        {
            at = range.end;
            found.push(offset + range.start..offset + range.end);
        }
    };
    if pattern.contains('\n') {
        return find_over_lines(text, pattern, match_case, whole_words, limit);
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

/// [`find`] for a pattern with line breaks.
pub(crate) fn find_over_lines(
    text: &Text,
    pattern: &str,
    match_case: bool,
    whole: bool,
    limit: usize,
) -> Vec<Range<usize>> {
    let parts: Vec<&str> = pattern.split('\n').map(|part| part.strip_suffix('\r').unwrap_or(part)).collect();
    let lowered: Vec<Vec<char>> = parts.iter().map(|p| p.chars().flat_map(char::to_lowercase).collect()).collect();
    let last = parts.len() - 1;
    // How many bytes of `line` part `i` takes at its start, or at its end for the first part.
    let taken = |i: usize, line: &str| {
        if match_case {
            let there = if i == 0 { line.ends_with(parts[0]) } else { line.starts_with(parts[i]) };
            there.then_some(parts[i].len())
        } else if i == 0 {
            folded_end(line, &lowered[0])
        } else if lowered[i].is_empty() {
            Some(0)
        } else {
            folded_length(line, &lowered[i])
        }
    };
    let (mut found, mut lines, mut line) = (Vec::<Range<usize>>::new(), text.lines_from(0), String::new());
    // Starts of the matches that hold so far, with the part each one needs next.
    let mut open: Vec<(usize, usize)> = Vec::new();
    loop {
        let start = lines.offset();
        if !lines.next_into(&mut line) || found.len() == limit {
            return found;
        }
        open.retain_mut(|(from, part)| {
            let Some(length) = taken(*part, &line) else { return false };
            if *part < last {
                *part += 1;
                return length == line.len();
            }
            let free = found.last().is_none_or(|before| before.end <= *from) && found.len() < limit;
            if free && !(whole && line[length..].chars().next().is_some_and(is_word)) {
                found.push(*from..start + length);
            }
            false
        });
        if let Some(length) = taken(0, &line) {
            let from = line.len() - length;
            if !(whole && line[..from].chars().next_back().is_some_and(is_word)) {
                open.push((start + from, 1));
            }
        }
    }
}

/// Bytes at the end of `part` that read as `lowered` in lower case.
fn folded_end(part: &str, lowered: &[char]) -> Option<usize> {
    let mut wanted = lowered.iter().rev();
    for (i, c) in part.char_indices().rev() {
        if wanted.len() == 0 {
            return Some(part.len() - i - c.len_utf8());
        }
        for lower in c.to_lowercase().rev() {
            if wanted.next() != Some(&lower) {
                return None;
            }
        }
    }
    (wanted.len() == 0).then_some(part.len())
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
