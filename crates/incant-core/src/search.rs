//! Finding text.

use crate::document::is_word;
use crate::text::Text;
use std::collections::VecDeque;
use std::ops::Range;

/// Longer patterns are looked for in a way that takes more memory and never more time than the text is long.
const LONG: usize = 32;

/// A text to look for as it is written.
pub(crate) struct Literal<'a> {
    pattern: &'a str,
    // In lower case; read only when case does not matter.
    lowered: Vec<char>,
    // For a long pattern: its characters, and `starts_again` of those that are compared.
    exact: Vec<char>,
    again: Vec<usize>,
    match_case: bool,
    whole_words: bool,
}

impl<'a> Literal<'a> {
    pub(crate) fn new(pattern: &'a str, match_case: bool, whole_words: bool) -> Self {
        let lowered: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
        let long = lowered.len() > LONG;
        let exact: Vec<char> = if long && match_case { pattern.chars().collect() } else { Vec::new() };
        let again = if long { starts_again(if match_case { &exact } else { &lowered }) } else { Vec::new() };
        Self { pattern, lowered, exact, again, match_case, whole_words }
    }

    /// The first place in `part` that starts at `at` or after it. The pattern must not be empty.
    pub(crate) fn next(&self, part: &str, mut at: usize) -> Option<Range<usize>> {
        if self.lowered.len() > LONG && (self.whole_words || !self.match_case) {
            return self.next_long(part, at);
        }
        loop {
            let range = if self.match_case {
                part[at..].find(self.pattern).map(|i| at + i..at + i + self.pattern.len())
            } else {
                find_folded(part, at, &self.lowered)
            }?;
            if !self.whole_words || is_whole(part, &range) {
                return Some(range);
            }
            at = range.start + part[range.start..].chars().next().map_or(1, char::len_utf8);
        }
    }

    /// Looks at every character once, however much of the pattern fits before one that does not.
    fn next_long(&self, part: &str, at: usize) -> Option<Range<usize>> {
        let wanted = if self.match_case { &self.exact } else { &self.lowered };
        // Where each of the last characters starts; nothing for one that is not the first a letter becomes.
        let mut starts = VecDeque::with_capacity(wanted.len() + 1);
        let mut fits = 0;
        for (i, c) in part[at..].char_indices() {
            let (from, to) = (at + i, at + i + c.len_utf8());
            let mut take = |c: char, start: Option<usize>, ends: bool| {
                starts.push_back(start);
                if starts.len() > wanted.len() {
                    starts.pop_front();
                }
                if fits == wanted.len() {
                    fits = self.again[fits - 1];
                }
                while fits > 0 && wanted[fits] != c {
                    fits = self.again[fits - 1];
                }
                fits += usize::from(wanted[fits] == c);
                let range = starts.front().copied().flatten().filter(|_| ends && fits == wanted.len())?..to;
                (!self.whole_words || is_whole(part, &range)).then_some(range)
            };
            if self.match_case {
                if let Some(found) = take(c, Some(from), true) {
                    return Some(found);
                }
                continue;
            }
            let mut lower = c.to_lowercase();
            let mut start = Some(from);
            while let Some(c) = lower.next() {
                if let Some(found) = take(c, start.take(), lower.len() == 0) {
                    return Some(found);
                }
            }
        }
        None
    }
}

fn is_whole(part: &str, range: &Range<usize>) -> bool {
    !part[..range.start].chars().next_back().is_some_and(is_word)
        && !part[range.end..].chars().next().is_some_and(is_word)
}

/// For each character of a pattern, how many characters up to it the pattern also starts with.
fn starts_again(pattern: &[char]) -> Vec<usize> {
    let mut again = vec![0; pattern.len()];
    let mut length = 0;
    for i in 1..pattern.len() {
        while length > 0 && pattern[i] != pattern[length] {
            length = again[length - 1];
        }
        length += usize::from(pattern[i] == pattern[length]);
        again[i] = length;
    }
    again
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
    let equal = |i: usize, line: &str| taken(i, line) == Some(line.len());
    // The parts between the first and the last are whole lines. For each, how many of them the lines before it, that one
    // included, start again with: what is left to compare when one of them does not fit.
    let whole_lines = last - 1;
    let mut again = vec![0; whole_lines];
    let mut length = 0;
    for i in 1..whole_lines {
        let same = |a: usize, b: usize| if match_case { parts[a] == parts[b] } else { lowered[a] == lowered[b] };
        while length > 0 && !same(i + 1, length + 1) {
            length = again[length - 1];
        }
        length += usize::from(same(i + 1, length + 1));
        again[i] = length;
    }
    let (mut found, mut lines, mut line) = (Vec::<Range<usize>>::new(), text.lines_from(0), String::new());
    // Where a match may start in each of the last lines, and how many whole lines fit up to here.
    let mut starts = VecDeque::from(vec![None; whole_lines]);
    let mut fits = 0;
    let mut open: Option<usize> = None;
    loop {
        let start = lines.offset();
        if found.len() == limit || !lines.next_into(&mut line) {
            return found;
        }
        if let Some(from) = open
            && let Some(length) = taken(last, &line)
            && found.last().is_none_or(|before| before.end <= from)
            && !(whole && line[length..].chars().next().is_some_and(is_word))
        {
            found.push(from..start + length);
        }
        let first = taken(0, &line).map(|length| line.len() - length);
        let first = first.filter(|&from| !(whole && line[..from].chars().next_back().is_some_and(is_word)));
        starts.push_back(first.map(|from| start + from));
        let before = starts.pop_front().flatten();
        if whole_lines > 0 {
            if fits == whole_lines {
                fits = again[fits - 1];
            }
            while fits > 0 && !equal(fits + 1, &line) {
                fits = again[fits - 1];
            }
            fits += usize::from(equal(fits + 1, &line));
        }
        open = before.filter(|_| fits == whole_lines);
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
