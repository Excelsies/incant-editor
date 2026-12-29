//! Finding text.

use crate::document::is_word;
use crate::regex::{Matcher, Outcome, Pattern, PatternError, TooLong};
use crate::text::{Text, floor_char_boundary};
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

/// Longer patterns are looked for in a way that takes more memory and never more time than the text is long.
const LONG: usize = 32;

/// A text to look for as it is written.
pub(crate) struct Literal {
    pattern: String,
    // In lower case; read only when case does not matter.
    lowered: Vec<char>,
    // For a long pattern: its characters, and `starts_again` of those that are compared.
    exact: Vec<char>,
    again: Vec<usize>,
    match_case: bool,
    whole_words: bool,
}

impl Literal {
    pub(crate) fn new(pattern: &str, match_case: bool, whole_words: bool) -> Self {
        let lowered: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
        let long = lowered.len() > LONG;
        let exact: Vec<char> = if long && match_case { pattern.chars().collect() } else { Vec::new() };
        let again = if long { starts_again(if match_case { &exact } else { &lowered }) } else { Vec::new() };
        Self { pattern: pattern.to_owned(), lowered, exact, again, match_case, whole_words }
    }

    /// The first place in `part` that starts at `at` or after it. The pattern must not be empty.
    pub(crate) fn next(&self, part: &str, mut at: usize) -> Option<Range<usize>> {
        if self.lowered.len() > LONG && (self.whole_words || !self.match_case) {
            return self.next_long(part, at);
        }
        loop {
            // A search looks at all of the pattern first, which a text of short lines would pay for on each.
            if self.match_case && part.len() - at < self.pattern.len() {
                return None;
            }
            let range = if self.match_case {
                part[at..].find(self.pattern.as_str()).map(|i| at + i..at + i + self.pattern.len())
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
    let mut finding = Finding::literal(pattern, match_case, whole_words, limit);
    while finding.advance(text, usize::MAX) == Ok(false) {}
    finding.finish()
}

/// A search that is done bit by bit. The text must not change meanwhile.
pub struct Finding {
    what: What,
    limit: usize,
    found: Vec<Range<usize>>,
    // The line to read next, or 1 when all of the text was read as one part.
    line: usize,
    // The part being searched, a line for most patterns, where it starts, and the place in it.
    part: Option<String>,
    start: usize,
    at: usize,
    // Where the last match in this part ends.
    last: Option<usize>,
    // Kept for the next part.
    spare: String,
}

enum What {
    Nothing,
    Literal(Literal),
    OverLines(OverLines),
    /// Whether it may go over line breaks, so that all of the text is one part.
    Regex(Box<Matcher>, bool),
}

/// Bytes of a part in which a literal is looked for at once.
const WINDOW: usize = 64 * 1024;
/// Bytes copied in the time of one step, and the steps a part costs besides those.
const COPIED_PER_STEP: usize = 32;
const PART_COST: usize = 10;

impl Finding {
    pub fn literal(pattern: &str, match_case: bool, whole_words: bool, limit: usize) -> Self {
        let what = if pattern.is_empty() {
            What::Nothing
        } else if pattern.contains('\n') {
            What::OverLines(OverLines::new(pattern, match_case, whole_words))
        } else {
            What::Literal(Literal::new(pattern, match_case, whole_words))
        };
        Self::new(what, limit)
    }

    /// Searches for a regular expression in a text of `length` bytes. An empty one matches nothing.
    pub fn pattern(
        pattern: &str,
        match_case: bool,
        whole_words: bool,
        limit: usize,
        length: usize,
    ) -> Result<Self, PatternError> {
        if pattern.is_empty() {
            return Ok(Self::new(What::Nothing, limit));
        }
        let pattern = Rc::new(Pattern::new(pattern, match_case, whole_words)?);
        let whole = pattern.crosses_lines();
        Ok(Self::new(What::Regex(Box::new(Matcher::new(pattern, 1, length)), whole), limit))
    }

    fn new(what: What, limit: usize) -> Self {
        let (found, spare) = (Vec::new(), String::new());
        Self { what, limit, found, line: 0, part: None, start: 0, at: 0, last: None, spare }
    }

    /// Goes on for about `work` steps, each a few nanoseconds; true when all was found.
    pub fn advance(&mut self, text: &Text, work: usize) -> Result<bool, TooLong> {
        let mut left = work;
        if matches!(self.what, What::Nothing) {
            return Ok(true);
        }
        let mut lines = text.lines_from(self.line);
        while self.found.len() < self.limit {
            if left == 0 {
                return Ok(false);
            }
            if self.part.is_none() {
                let mut part = std::mem::take(&mut self.spare);
                self.start = lines.offset();
                if let What::Regex(_, true) = self.what {
                    if self.line > 0 {
                        return Ok(true);
                    }
                    (self.start, part) = (0, text.slice(0..text.len()));
                } else if !lines.next_into(&mut part) {
                    return Ok(true);
                }
                self.line += 1;
                left = left.saturating_sub(PART_COST + part.len() / COPIED_PER_STEP);
                (self.part, self.at, self.last) = (Some(part), 0, None);
                if let What::Regex(matcher, _) = &mut self.what {
                    matcher.begin(0);
                }
            }
            if self.go_on(&mut left)? {
                self.spare = self.part.take().unwrap_or_default();
            }
        }
        Ok(true)
    }

    /// Searches on in the part at hand up to the next match, and says whether the part is done.
    fn go_on(&mut self, left: &mut usize) -> Result<bool, TooLong> {
        let Some(part) = &self.part else { return Ok(true) };
        match &mut self.what {
            What::Nothing => Ok(true),
            What::OverLines(over) => {
                *left = left.saturating_sub(part.len());
                let before = self.found.last().map_or(0, |found| found.end);
                self.found.extend(over.next(part, self.start, before));
                Ok(true)
            }
            What::Literal(literal) => {
                // Far enough past the window for a match that starts in it and the character after that.
                let reach = literal.lowered.len() * 4 + 4;
                let next = floor_char_boundary(part, self.at.saturating_add(WINDOW.max(reach)));
                let seen = &part[..floor_char_boundary(part, next + reach)];
                let found = literal.next(seen, self.at).filter(|found| found.start < next || next == part.len());
                let end = found.as_ref().map_or(next, |found| found.end);
                *left = left.saturating_sub(end - self.at + 1);
                self.at = end;
                let done = found.is_none() && end == part.len();
                self.found.extend(found.map(|found| self.start + found.start..self.start + found.end));
                Ok(done)
            }
            What::Regex(matcher, _) => {
                let steps = matcher.steps();
                let outcome = matcher.go_on(part, part.len(), *left)?;
                *left = left.saturating_sub(steps - matcher.steps() + 1);
                match outcome {
                    Outcome::Nothing => return Ok(true),
                    Outcome::Unfinished => {
                        *left = 0;
                        return Ok(false);
                    }
                    Outcome::Found(found) if found.is_empty() && self.last == Some(found.start) => {
                        self.at = after_character(part, found.start);
                    }
                    Outcome::Found(found) => {
                        (self.at, self.last) = (found.end, Some(found.end));
                        self.found.push(self.start + found.start..self.start + found.end);
                    }
                }
                if self.at > part.len() {
                    return Ok(true);
                }
                matcher.begin(self.at);
                Ok(false)
            }
        }
    }

    pub fn finish(self) -> Vec<Range<usize>> {
        self.found
    }
}

/// Where the character at `at` ends, a line break counting as one; past the end of `part` behind its last one.
pub(crate) fn after_character(part: &str, at: usize) -> usize {
    let rest = &part[at..];
    at + if rest.starts_with("\r\n") { 2 } else { rest.chars().next().map_or(1, char::len_utf8) }
}

/// A text over several lines to look for. It is given all lines in order.
struct OverLines {
    parts: Vec<String>,
    lowered: Vec<Vec<char>>,
    match_case: bool,
    whole_words: bool,
    // The parts between the first and the last are whole lines. For each, how many of them the lines before it, that
    // one included, start again with: what is left to compare when one of them does not fit.
    again: Vec<usize>,
    // Where a match may start in each of the last lines, and how many whole lines fit up to here.
    starts: VecDeque<Option<usize>>,
    fits: usize,
    open: Option<usize>,
}

impl OverLines {
    fn new(pattern: &str, match_case: bool, whole_words: bool) -> Self {
        let part = |part: &str| part.strip_suffix('\r').unwrap_or(part).to_owned();
        let parts: Vec<String> = pattern.split('\n').map(part).collect();
        let lowered: Vec<Vec<char>> = parts.iter().map(|p| p.chars().flat_map(char::to_lowercase).collect()).collect();
        let whole_lines = parts.len() - 2;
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
        let starts = VecDeque::from(vec![None; whole_lines]);
        Self { parts, lowered, match_case, whole_words, again, starts, fits: 0, open: None }
    }

    /// How many bytes of `line` part `i` takes at its start, or at its end for the first part.
    fn taken(&self, i: usize, line: &str) -> Option<usize> {
        let part = self.parts[i].as_str();
        if self.match_case {
            let there = if i == 0 { line.ends_with(part) } else { line.starts_with(part) };
            there.then_some(part.len())
        } else if i == 0 {
            folded_end(line, &self.lowered[0])
        } else if self.lowered[i].is_empty() {
            Some(0)
        } else {
            folded_length(line, &self.lowered[i])
        }
    }

    /// Reads the next line, which starts at `start`, and gives the match that ends in it, if it starts at `free` or
    /// behind it.
    fn next(&mut self, line: &str, start: usize, free: usize) -> Option<Range<usize>> {
        let mut found = None;
        if let Some(from) = self.open
            && let Some(length) = self.taken(self.parts.len() - 1, line)
            && from >= free
            && !(self.whole_words && line[length..].chars().next().is_some_and(is_word))
        {
            found = Some(from..start + length);
        }
        let first = self.taken(0, line).map(|length| line.len() - length);
        let first = first.filter(|&at| !(self.whole_words && line[..at].chars().next_back().is_some_and(is_word)));
        self.starts.push_back(first.map(|at| start + at));
        let before = self.starts.pop_front().flatten();
        let whole_lines = self.again.len();
        if whole_lines > 0 {
            let equal = |i: usize| self.taken(i, line) == Some(line.len());
            let mut fits = self.fits;
            if fits == whole_lines {
                fits = self.again[fits - 1];
            }
            while fits > 0 && !equal(fits + 1) {
                fits = self.again[fits - 1];
            }
            self.fits = fits + usize::from(equal(fits + 1));
        }
        self.open = before.filter(|_| self.fits == whole_lines);
        found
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
