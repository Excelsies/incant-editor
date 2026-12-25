//! Names of the document that start like the one at the cursor, and putting one of them there.

use crate::document::{Document, Kind as Step, LineEdit, is_word};
use crate::navigation::{is_name, tokens_of};
use crate::syntax::{Highlighter, Kind, Token};
use crate::text::Text;
use crate::typing::is_in_words;
use std::collections::HashMap;
use std::ops::Range;

/// Names given at most.
const MAX_NAMES: usize = 50;
/// Bytes looked at before the position, and as many behind it.
const REACH: usize = 1024 * 1024;
/// Bytes of a line that are read, as for the colors of the lines below it.
const MAX_LINE: usize = 100_000;
/// Steps of one search, about 10 ns each, so that nobody waits for it.
const MAX_STEPS: usize = 600_000;
/// Steps for a line, for a place where a name may be, and for each byte of a line whose tokens are read.
const LINE: usize = 10;
const PLACE: usize = 6;
const COLORED: usize = 2;
/// A longer name is not one that somebody types.
const MAX_NAME: usize = 1000;

/// What may take the place of the part of a name before a position.
pub struct Completion {
    pub part: Range<usize>,
    /// Nearest first, each with what it is there.
    pub names: Vec<(String, Kind)>,
}

/// A line with its tokens.
#[derive(Default)]
struct Line {
    number: Option<usize>,
    start: usize,
    text: String,
    tokens: Vec<Token>,
}

impl Line {
    fn go_to(&mut self, text: &Text, highlighter: &Highlighter, at: usize) {
        let number = text.line_of(at);
        if self.number != Some(number) {
            (self.number, self.start) = (Some(number), text.line_start(number));
            text.lines_from(number).next_start(&mut self.text, MAX_LINE);
            self.text.truncate(self.text.floor_char_boundary(MAX_LINE));
            tokens_of(highlighter, number, &self.text, &mut self.tokens);
        }
    }

    /// Where the part of a name before `at`, a place in this line, starts: `at` itself when there is none, and nothing
    /// in a number, where no name can be.
    fn part(&self, text: &Text, at: usize) -> Option<usize> {
        let local = at - self.start;
        if local <= self.text.len() {
            let next = self.tokens.partition_point(|t| (t.end as usize) < local);
            // A keyword may be the start of a name.
            let named = |t: &&Token| (t.start as usize) < local && (is_name(t.kind) || t.kind == Kind::Keyword);
            if let Some(token) = self.tokens.get(next).filter(named) {
                return Some(self.start + token.start as usize);
            }
        }
        let from = text.clamp(at.saturating_sub(MAX_NAME)).max(self.start);
        let before = text.slice(from..at);
        let part = &before[before.trim_end_matches(is_word).len()..];
        (!part.starts_with(char::is_numeric)).then_some(at - part.len())
    }
}

/// The nearest place of a name.
struct Found {
    // Bytes between it and the position.
    far: usize,
    kind: Kind,
    // The characters that ended the name where it was seen, as those do so everywhere. A name may have marks in it, so
    // the letters alone do not tell where it ends.
    ends: String,
}

/// Looks for names from a position outward.
struct Search<'a> {
    highlighter: &'a Highlighter,
    at: usize,
    part: String,
    // Whether words of comments, strings and running text count as well.
    words: bool,
    found: HashMap<String, Found>,
    // Names as far away as this are not among the nearest.
    limit: usize,
    tokens: Vec<Token>,
    steps: usize,
}

impl Search<'_> {
    fn distance(&self, start: usize, end: usize) -> usize {
        start.saturating_sub(self.at).max(self.at.saturating_sub(end))
    }

    /// Takes the name at `range` of a line that starts at `start`.
    fn take(&mut self, line: &str, range: Range<usize>, start: usize, kind: Kind) {
        let name = &line[range.clone()];
        if name.len() > MAX_NAME || !name.starts_with(self.part.as_str()) {
            return;
        }
        let (from, to) = (start + range.start, start + range.end);
        let far = self.distance(from, to);
        let itself = from <= self.at && self.at <= to;
        if itself || far >= self.limit {
            return;
        }
        let next = line[range.end..].chars().next().unwrap_or('\n');
        if let Some(known) = self.found.get_mut(name) {
            if !known.ends.contains(next) {
                known.ends.push(next);
            }
            if far < known.far {
                (known.far, known.kind) = (far, kind);
            }
        } else {
            self.found.insert(name.to_owned(), Found { far, kind, ends: next.to_string() });
        }
        // Not at every name, as a line may have many.
        if self.found.len() > 2 * MAX_NAMES {
            self.forget_far_ones();
        }
    }

    /// Keeps the nearest names only.
    fn forget_far_ones(&mut self) {
        if self.found.len() >= MAX_NAMES {
            let mut all: Vec<_> = self.found.values().map(|name| name.far).collect();
            self.limit = *all.select_nth_unstable(MAX_NAMES - 1).1 + 1;
            self.found.retain(|_, name| name.far < self.limit);
        }
    }

    /// Whether the letters at `at` of a line, which are not inside of a word, may be a name that is not known yet, or
    /// nearer than it was.
    fn is_news(&mut self, line: &str, at: usize, start: usize) -> bool {
        self.steps += PLACE;
        let rest = &line[at..];
        let end = rest[self.part.len()..].find(|c| !is_word(c)).map_or(rest.len(), |end| self.part.len() + end);
        let next = rest[end..].chars().next().unwrap_or('\n');
        let far = self.distance(start + at, start + at + end);
        far < self.limit
            && self.found.get(&rest[..end]).is_none_or(|known| known.far > far || !known.ends.contains(next))
    }

    /// Whether a line may hold a name to take. Finding that out costs less than reading tokens.
    fn is_worth_reading(&mut self, line: &str, start: usize) -> bool {
        self.steps += LINE;
        let part = self.part.clone();
        if part.is_empty() {
            let mut inside = false;
            return line.char_indices().any(|(at, c)| {
                let starts = is_word(c) && !inside;
                inside = is_word(c);
                starts && !c.is_numeric() && self.is_news(line, at, start)
            });
        }
        let inside = |at: usize| part.starts_with(is_word) && line[..at].chars().next_back().is_some_and(is_word);
        line.match_indices(&part).any(|(at, _)| !inside(at) && self.is_news(line, at, start))
    }

    /// Takes the names of a line, given its first `MAX_LINE` bytes at most.
    fn read(&mut self, number: usize, line: &str, start: usize) {
        if !self.is_worth_reading(line, start) {
            return;
        }
        self.steps += COLORED * line.len();
        let mut tokens = std::mem::take(&mut self.tokens);
        tokens_of(self.highlighter, number, line, &mut tokens);
        let mut end = 0;
        for token in &tokens {
            let range = token.start as usize..token.end as usize;
            if self.words {
                self.take_words(line, end..range.start, start, Kind::Name);
            }
            if is_name(token.kind) {
                self.take(line, range.clone(), start, token.kind);
            } else if self.words && matches!(token.kind, Kind::Comment | Kind::String) {
                self.take_words(line, range.clone(), start, token.kind);
            }
            end = range.end;
        }
        if self.words {
            self.take_words(line, end..line.len(), start, Kind::Name);
        }
        self.tokens = tokens;
        self.forget_far_ones();
    }

    /// Takes the words of a stretch of a line.
    fn take_words(&mut self, line: &str, range: Range<usize>, start: usize, kind: Kind) {
        let mut at = range.start;
        for part in line[range].split_inclusive(|c| !is_word(c)) {
            let word = part.trim_end_matches(|c| !is_word(c));
            if !word.is_empty() && !word.starts_with(char::is_numeric) {
                self.take(line, at..at + word.len(), start, kind);
            }
            at += part.len();
        }
    }
}

/// The part of a name before `at` and the names of the document that start with it.
pub fn complete(text: &Text, highlighter: &Highlighter, at: usize) -> Completion {
    let at = text.clamp(at);
    let mut line = Line::default();
    line.go_to(text, highlighter, at);
    let Some(from) = line.part(text, at) else { return Completion { part: at..at, names: Vec::new() } };
    let mut search = Search {
        highlighter,
        at,
        part: text.slice(from..at),
        words: is_in_words(text, highlighter, at),
        found: HashMap::new(),
        limit: usize::MAX,
        tokens: Vec::new(),
        steps: 0,
    };
    let own = text.line_of(at);
    search.read(own, &line.text, line.start);
    let first = text.clamp(at.saturating_sub(REACH)).min(line.start);
    let before = text.slice(first..line.start);
    let mut left = before.as_str();
    let mut lines = text.lines_from(own + 1);
    let (mut above, mut below) = (own, own + 1);
    let mut body = String::new();
    while search.steps < MAX_STEPS {
        // How far away the next line is on either side.
        let up = (!left.is_empty()).then(|| at - (first + left.len()));
        let down = (below < text.line_count()).then(|| lines.offset() - at).filter(|&far| far < REACH);
        let nearest = up.into_iter().chain(down).min();
        let Some(nearest) = nearest.filter(|&far| far < search.limit) else { break };
        if up == Some(nearest) {
            above -= 1;
            let own = left.strip_suffix('\n').unwrap_or(left);
            let start = own.rfind('\n').map_or(0, |at| at + 1);
            left = &left[..start];
            // The first one may lack its start.
            if start == 0 && first > 0 {
                continue;
            }
            let line = own[start..].strip_suffix('\r').unwrap_or(&own[start..]);
            search.read(above, &line[..line.floor_char_boundary(MAX_LINE)], first + start);
        } else {
            let start = lines.offset();
            lines.next_start(&mut body, MAX_LINE);
            search.read(below, &body[..body.floor_char_boundary(MAX_LINE)], start);
            below += 1;
        }
    }
    let mut names: Vec<_> = search.found.into_iter().map(|(name, at)| (at.far, name, at.kind)).collect();
    names.sort_unstable_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    names.truncate(MAX_NAMES);
    Completion { part: from..at, names: names.into_iter().map(|(_, name, kind)| (name, kind)).collect() }
}

impl Document {
    /// Puts `name` in place of the part of a name before every cursor, and of what is selected.
    pub fn put_name(&mut self, name: &str, highlighter: &Highlighter, now_ms: u64) -> Vec<LineEdit> {
        let name = self.with_line_breaks(name);
        let mut line = Line::default();
        let mut edits: Vec<(Range<usize>, String)> = Vec::with_capacity(self.selections().len());
        for range in self.selections().iter().map(|s| s.range()) {
            line.go_to(self.text(), highlighter, range.start);
            let start = line.part(self.text(), range.start).unwrap_or(range.start);
            // Two cursors may be in one name.
            let done = edits.last().map_or(0, |(last, _)| last.end);
            edits.push((start.max(done)..range.end, name.clone()));
        }
        self.apply(edits, Step::Other, now_ms)
    }
}
