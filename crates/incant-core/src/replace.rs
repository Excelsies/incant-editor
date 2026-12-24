//! Finding by regular expression, and replacing.

use crate::document::{Document, Kind, LineEdit, Selection};
use crate::reader::Reader;
use crate::regex::{GROUPS, Matcher, Pattern, PatternError, TooLong};
use crate::search::{Literal, find_over_lines};
use crate::text::Text;
use std::ops::Range;

/// Matches closer than this share an edit, which takes less memory than one for each.
const NEAR: usize = 64;
/// Edits one replacement makes; past them, matches further apart share one.
const MAX_EDITS: usize = 2_000;
/// Bytes one replacement may put in.
const MAX_ADDED: usize = 64 * 1024 * 1024;
const EVERYTHING: Range<usize> = 0..usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceError {
    Pattern(PatternError),
    TooLong,
    /// The new text would be more than one step may put in.
    TooLarge,
    NothingSelected,
}

impl From<TooLong> for ReplaceError {
    fn from(_: TooLong) -> Self {
        Self::TooLong
    }
}

/// What to look for.
#[derive(Clone, Copy)]
pub struct Search<'a> {
    pub pattern: &'a str,
    pub match_case: bool,
    pub whole_words: bool,
    pub regex: bool,
}

enum Finder<'a> {
    Literal(Literal<'a>),
    /// Text over several lines, found beforehand.
    Found(Vec<Range<usize>>),
    Regex(Box<Matcher<'a>>),
}

impl Finder<'_> {
    fn next(&mut self, part: &str, at: usize, end: usize) -> Result<Option<Range<usize>>, TooLong> {
        match self {
            Self::Literal(literal) => Ok(literal.next(part, at).filter(|found| found.end <= end)),
            Self::Found(places) => {
                let next = places.get(places.partition_point(|place| place.start < at));
                Ok(next.filter(|place| place.end <= end).cloned())
            }
            Self::Regex(matcher) => matcher.search(part, at, end),
        }
    }

    /// Gives every match between `from` and `end` to `take`, until it says no. No two touch the same character, and
    /// an empty one does not stand right after another.
    fn each(
        &mut self,
        part: &str,
        from: usize,
        end: usize,
        take: &mut impl FnMut(&Self, &str, Range<usize>) -> bool,
    ) -> Result<bool, TooLong> {
        let (mut at, mut last) = (from, None);
        while at <= end
            && let Some(found) = self.next(part, at, end)?
        {
            if found.is_empty() && last == Some(found.start) {
                let rest = &part[found.start..];
                let step = if rest.starts_with("\r\n") { 2 } else { rest.chars().next().map_or(1, char::len_utf8) };
                at = found.start + step;
                continue;
            }
            (at, last) = (found.end, Some(found.end));
            if !take(self, part, found) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Goes through the matches in `ranges`, line by line unless a match may go over a line break. `take` gets the
    /// text read, where it starts, and the match in it.
    fn all(
        &mut self,
        text: &Text,
        ranges: &[Range<usize>],
        whole: bool,
        mut take: impl FnMut(&Self, &str, usize, Range<usize>) -> bool,
    ) -> Result<(), TooLong> {
        let everything = if whole { text.slice(0..text.len()) } else { String::new() };
        let mut line = String::new();
        for range in ranges {
            if whole {
                let end = range.end.min(text.len());
                if !self.each(&everything, range.start, end, &mut |finder, part, found| take(finder, part, 0, found))? {
                    return Ok(());
                }
                continue;
            }
            let mut lines = text.lines_from(text.line_of(range.start));
            loop {
                let start = lines.offset();
                // A selection that ends at a line's start does not touch the line.
                if start > range.start && start >= range.end || !lines.next_into(&mut line) {
                    break;
                }
                let (from, end) = (range.start.saturating_sub(start), (range.end - start).min(line.len()));
                if !self.each(&line, from, end, &mut |finder, part, found| take(finder, part, start, found))? {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

/// Where a regular expression matches, in order and never overlapping, at most `limit` times. Nothing for an empty
/// one.
pub fn find_pattern(text: &Text, search: Search, limit: usize) -> Result<Vec<Range<usize>>, ReplaceError> {
    let mut found = Vec::new();
    if search.pattern.is_empty() || limit == 0 {
        return Ok(found);
    }
    let pattern = Pattern::new(search.pattern, search.match_case, search.whole_words).map_err(ReplaceError::Pattern)?;
    let mut finder = Finder::Regex(Box::new(Matcher::new(&pattern, 1, text.len())));
    finder.all(text, &[EVERYTHING], pattern.crosses_lines(), |_, _, start, range| {
        found.push(start + range.start..start + range.end);
        found.len() < limit
    })?;
    Ok(found)
}

/// A piece of a replacement.
enum Piece<'a> {
    Text(&'a str),
    Group(usize),
}

/// `$1` to `$9` are groups, `$0` the match and `$$` a dollar. A number without a group stays as it is.
fn pieces(text: &str, groups: usize) -> Vec<Piece<'_>> {
    let (mut pieces, mut from, mut at) = (Vec::new(), 0, 0);
    while let Some(dollar) = text[at..].find('$').map(|i| at + i) {
        let next = text.as_bytes().get(dollar + 1).copied().unwrap_or(0);
        let piece = match next {
            b'$' => Piece::Text("$"),
            b'0'..=b'9' if usize::from(next - b'0') <= groups => Piece::Group(usize::from(next - b'0')),
            _ => {
                at = dollar + 1;
                continue;
            }
        };
        pieces.extend([Piece::Text(&text[from..dollar]), piece]);
        at = dollar + 2;
        from = at;
    }
    pieces.push(Piece::Text(&text[from..]));
    pieces
}

/// Follows places of the text through the edits made in front of them.
struct Places {
    // Ascending, each with whether text put in right at it goes behind it.
    old: Vec<(usize, bool)>,
    new: Vec<usize>,
    grown: usize,
    gone: usize,
}

impl Places {
    fn pass(&mut self, range: Range<usize>, added: usize) {
        while let Some(&(at, stays)) = self.old.get(self.new.len())
            && (at < range.end || (at == range.end && range.is_empty() && stays))
        {
            // A place inside replaced text goes to the end of what replaces it.
            let inside = if at > range.start { range.start + added } else { at };
            self.new.push(inside + self.grown - self.gone);
        }
        self.grown += added;
        self.gone += range.len();
    }
}

/// Makes one edit of those that have at most `near` bytes between them.
fn joined(text: &Reader, edits: Vec<(Range<usize>, String)>, near: usize) -> Vec<(Range<usize>, String)> {
    let mut out: Vec<(Range<usize>, String)> = Vec::new();
    for (range, new) in edits {
        match out.last_mut() {
            Some((last, all)) if range.start - last.end <= near => {
                text.copy(last.end, range.start, all);
                all.push_str(&new);
                last.end = range.end;
            }
            _ => out.push((range, new)),
        }
    }
    out
}

impl Document {
    /// Puts `with` in place of every match, everywhere or `inside` the selections, as one undo step. The selections
    /// stay on their text. The text may grow by `room` bytes at most.
    pub fn replace_matches(
        &mut self,
        search: Search,
        with: &str,
        inside: bool,
        room: usize,
        now_ms: u64,
    ) -> Result<Vec<LineEdit>, ReplaceError> {
        let mut ranges = vec![EVERYTHING];
        if inside {
            ranges = self.selections().iter().filter(|s| !s.is_empty()).map(|s| s.range()).collect();
            if ranges.is_empty() {
                return Err(ReplaceError::NothingSelected);
            }
        }
        if search.pattern.is_empty() {
            return Ok(Vec::new());
        }
        let with = self.with_line_breaks(with);
        let (pattern, mut finder, whole, pieces);
        if search.regex {
            pattern =
                Pattern::new(search.pattern, search.match_case, search.whole_words).map_err(ReplaceError::Pattern)?;
            pieces = self::pieces(&with, pattern.groups());
            let groups = pieces.iter().map(|p| if let Piece::Group(n) = p { n + 1 } else { 1 }).max().unwrap_or(1);
            debug_assert!(groups <= GROUPS);
            finder = Finder::Regex(Box::new(Matcher::new(&pattern, groups, self.text().len())));
            whole = pattern.crosses_lines();
        } else {
            pieces = vec![Piece::Text(&with)];
            whole = search.pattern.contains('\n');
            finder = if whole {
                let (case, words) = (search.match_case, search.whole_words);
                Finder::Found(find_over_lines(self.text(), search.pattern, case, words, usize::MAX))
            } else {
                Finder::Literal(Literal::new(search.pattern, search.match_case, search.whole_words))
            };
        }

        let selections = self.selections().to_vec();
        let old = selections.iter().flat_map(|s| [(s.range().start, !s.is_empty()), (s.range().end, false)]);
        let mut places = Places { old: old.collect(), new: Vec::new(), grown: 0, gone: 0 };

        let text = self.text();
        let stored = Reader::new(text);
        let (mut edits, mut added, mut near): (Vec<(Range<usize>, String)>, _, _) = (Vec::new(), 0, NEAR);
        finder.all(text, &ranges, whole, |finder, part, start, found| {
            let range = start + found.start..start + found.end;
            match edits.last_mut() {
                Some((last, new)) if range.start - last.end <= near => {
                    match last.end.checked_sub(start) {
                        Some(from) => new.push_str(&part[from..found.start]),
                        None => stored.copy(last.end, range.start, new),
                    }
                    last.end = range.end;
                }
                _ => {
                    while edits.len() >= MAX_EDITS {
                        near *= 4;
                        edits = joined(&stored, std::mem::take(&mut edits), near);
                    }
                    edits.push((range.clone(), String::new()));
                }
            }
            let Some((_, new)) = edits.last_mut() else { return false };
            let before = new.len();
            for piece in &pieces {
                match (piece, &finder) {
                    (Piece::Text(text), _) => new.push_str(text),
                    (Piece::Group(n), Finder::Regex(matcher)) => {
                        new.push_str(matcher.group(*n).map_or("", |group| &part[group]));
                    }
                    _ => {}
                }
            }
            places.pass(range, new.len() - before);
            added += new.len() - before;
            added <= MAX_ADDED
        })?;
        if added > MAX_ADDED || places.grown > places.gone.saturating_add(room) {
            return Err(ReplaceError::TooLarge);
        }
        if edits.is_empty() {
            return Ok(Vec::new());
        }
        places.pass(usize::MAX..usize::MAX, 0);
        // Undo keeps these.
        edits.iter_mut().for_each(|(_, new)| new.shrink_to_fit());
        let after = selections.iter().zip(places.new.chunks_exact(2)).map(|(s, p)| {
            let backward = s.head < s.anchor;
            Selection { anchor: p[usize::from(backward)], head: p[usize::from(!backward)] }
        });
        let after = after.collect();
        let primary = self.primary();
        let lines = self.apply(edits, Kind::Other, now_ms);
        self.land(after, primary, !lines.is_empty());
        Ok(lines)
    }
}
