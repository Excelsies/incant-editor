//! Finding by regular expression, and replacing.

use crate::document::{Document, Kind, LineEdit, Selection};
use crate::packed::Packed;
use crate::reader::Reader;
use crate::regex::{GROUPS, Matcher, Pattern, PatternError, TooLong, name};
use crate::search::{Finding, Literal, after_character, find};
use crate::sort::by_key;
use crate::text::Text;
use std::ops::Range;
use std::rc::Rc;

/// Places that are kept one by one, so that marks follow each of them. Of more than these only what shares an edit is.
const MAX_PLACES: usize = 500_000;
/// Matches closer than this share an edit, which takes less memory than one for each.
const NEAR: usize = 64;
/// Edits one replacement makes; past them, matches further apart share one.
const MAX_EDITS: usize = 2_000;
/// Bytes one replacement may put in.
const MAX_ADDED: usize = 64 * 1024 * 1024;
/// Bytes that edits which matches share may hold, those between the matches included.
const MAX_SHARED: usize = if cfg!(test) { 4 * 1024 * 1024 } else { 512 * 1024 * 1024 };
const EVERYTHING: Range<usize> = 0..usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceError {
    Pattern(PatternError),
    TooLong,
    /// The new text asks for more groups than [`GROUPS`], the match among them.
    TooManyGroups,
    /// The new text would be more than one step may put in.
    TooLarge,
    /// Many matches with so much text between them that one step does not hold it.
    TooFar,
    NothingSelected,
    /// There is no text to look for at the places given.
    NoText,
    /// The first place that does not hold the text it should.
    OtherText(usize),
    /// The first place that starts inside the one before it.
    Overlap(usize),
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

enum Finder {
    Literal(Literal),
    /// Text over several lines, found beforehand.
    Found(Vec<Range<usize>>),
    Regex(Box<Matcher>),
}

impl Finder {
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
                at = after_character(part, found.start);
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
    let (pattern, length) = (search.pattern, text.len());
    let finding = Finding::pattern(pattern, search.match_case, search.whole_words, limit, length);
    let mut finding = finding.map_err(ReplaceError::Pattern)?;
    while !finding.advance(text, usize::MAX)? {}
    Ok(finding.finish())
}

/// A piece of a replacement.
enum Piece<'a> {
    Text(&'a str),
    Group(usize),
}

/// `$1` to `$9` and `${name}` are groups, `$0` the match and `$$` a dollar. A number or name without a group stays as it
/// is.
fn pieces<'a>(text: &'a str, pattern: &Pattern) -> Vec<Piece<'a>> {
    let (mut pieces, mut from, mut at) = (Vec::new(), 0, 0);
    while let Some(dollar) = text[at..].find('$').map(|i| at + i) {
        let next = text.as_bytes().get(dollar + 1).copied().unwrap_or(0);
        let (piece, length) = match next {
            b'$' => (Some(Piece::Text("$")), 2),
            b'0'..=b'9' => (Some(usize::from(next - b'0')).filter(|&n| n <= pattern.groups()).map(Piece::Group), 2),
            b'{' => {
                let name = name(&text[dollar + 2..]);
                let closed = text[dollar + 2 + name.len()..].starts_with('}');
                let group = if closed { pattern.named(name) } else { None };
                (group.map(Piece::Group), name.len() + 3)
            }
            _ => (None, 1),
        };
        let Some(piece) = piece else {
            at = dollar + 1;
            continue;
        };
        pieces.extend([Piece::Text(&text[from..dollar]), piece]);
        at = dollar + length;
        from = at;
    }
    pieces.push(Piece::Text(&text[from..]));
    pieces
}

/// The groups that `pieces` ask for, the match first and never more than [`GROUPS`]. The pieces then count in these.
fn used_groups(pieces: &mut [Piece]) -> Option<Vec<usize>> {
    let mut used = vec![0];
    for piece in pieces {
        if let Piece::Group(group) = piece {
            let place = used.iter().position(|used| used == group).unwrap_or(used.len());
            if place == GROUPS {
                return None;
            }
            if place == used.len() {
                used.push(*group);
            }
            *group = place;
        }
    }
    Some(used)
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
            // A place inside replaced text keeps its distance from the start.
            let inside = at.min(range.start + added);
            self.new.push(inside + self.grown - self.gone);
        }
        self.grown += added;
        self.gone += range.len();
    }
}

/// Makes one edit of those that have at most `near` bytes between them.
fn joined(text: &Reader, edits: Edits, near: usize) -> Edits {
    let mut out: Edits = Vec::new();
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

/// Ranges in order, and the text for each.
type Edits = Vec<(Range<usize>, String)>;

/// What is to change, as one of the two, and the selections after it.
struct Made {
    packed: Packed,
    edits: Edits,
    after: Vec<Selection>,
}

/// Texts that take the place of others, gathered in order.
struct Exchange<'a> {
    text: Reader<'a>,
    selections: &'a [Selection],
    packed: Packed,
    // Used in place of those when there are many. Those near each other become one edit.
    edits: Edits,
    near: usize,
    // The bytes in them.
    shared: usize,
    places: Places,
}

impl<'a> Exchange<'a> {
    fn new(doc: &'a Document) -> Self {
        let selections = doc.selections();
        let old = selections.iter().flat_map(|s| [(s.range().start, !s.is_empty()), (s.range().end, false)]);
        let places = Places { old: old.collect(), new: Vec::new(), grown: 0, gone: 0 };
        let packed = Packed::default();
        Self { text: Reader::new(doc.text()), selections, packed, edits: Vec::new(), near: NEAR, shared: 0, places }
    }

    /// Puts what `write` adds to a text in place of `range`, which must be behind the ones before it. `part` is text
    /// at hand around it, with where that starts. Says no once more was put in than one step may.
    fn put(&mut self, range: Range<usize>, part: (&str, usize), write: impl FnOnce(&mut String)) -> bool {
        if self.edits.is_empty() && self.packed.size().0 < MAX_PLACES {
            let mut copied = String::new();
            let removed = match range.start.checked_sub(part.1) {
                Some(from) => &part.0[from..from + range.len()],
                None => {
                    self.text.copy(range.start, range.end, &mut copied);
                    &copied
                }
            };
            let added = self.packed.put(range.start, removed, write);
            self.places.pass(range, added);
            return self.places.grown <= MAX_ADDED;
        }
        self.share_edits();
        match self.edits.last_mut() {
            Some((last, new)) if range.start - last.end <= self.near => {
                self.shared += range.start - last.end;
                match last.end.checked_sub(part.1) {
                    Some(from) => new.push_str(&part.0[from..range.start - part.1]),
                    None => self.text.copy(last.end, range.start, new),
                }
                last.end = range.end;
            }
            _ => {
                while self.edits.len() >= MAX_EDITS {
                    if !self.share_more() {
                        return false;
                    }
                }
                self.edits.push((range.clone(), String::new()));
            }
        }
        let Some((_, new)) = self.edits.last_mut() else { return false };
        let before = new.len();
        write(new);
        let added = new.len() - before;
        self.shared += added;
        self.places.pass(range, added);
        self.places.grown <= MAX_ADDED && self.shared <= MAX_SHARED
    }

    /// Lets edits share one that are further apart; says no when that would be more than one step may put in.
    fn share_more(&mut self) -> bool {
        self.near *= 4;
        let between =
            |two: &[(Range<usize>, String)]| Some(two[1].0.start - two[0].0.end).filter(|&bytes| bytes <= self.near);
        self.shared += self.edits.windows(2).filter_map(between).sum::<usize>();
        if self.shared > MAX_SHARED {
            return false;
        }
        self.edits = joined(&self.text, std::mem::take(&mut self.edits), self.near);
        self.shared = self.edits.iter().map(|(_, new)| new.len()).sum();
        true
    }

    /// Goes on with edits in place of the changes so far.
    fn share_edits(&mut self) {
        let packed = std::mem::take(&mut self.packed);
        for (range, new) in packed.changes() {
            if self.shared > MAX_SHARED {
                break;
            }
            self.shared += new.len();
            match self.edits.last_mut() {
                Some((last, all)) if range.start - last.end <= self.near => {
                    self.shared += range.start - last.end;
                    self.text.copy(last.end, range.start, all);
                    all.push_str(new);
                    last.end = range.end;
                }
                _ => self.edits.push((range, new.to_owned())),
            }
            while self.edits.len() > MAX_EDITS && self.share_more() {}
        }
    }

    /// The changes, and where the selections are after them. The text may grow by `room` bytes.
    fn finish(mut self, room: usize) -> Result<Made, ReplaceError> {
        if self.places.grown > MAX_ADDED || self.places.grown > self.places.gone.saturating_add(room) {
            return Err(ReplaceError::TooLarge);
        }
        if self.shared > MAX_SHARED {
            return Err(ReplaceError::TooFar);
        }
        self.places.pass(usize::MAX..usize::MAX, 0);
        // Undo keeps these.
        self.edits.iter_mut().for_each(|(_, new)| new.shrink_to_fit());
        self.packed.finish();
        let after = self.selections.iter().zip(self.places.new.as_chunks::<2>().0).map(|(s, p)| {
            let backward = s.head < s.anchor;
            Selection { anchor: p[usize::from(backward)], head: p[usize::from(!backward)] }
        });
        Ok(Made { packed: self.packed, edits: self.edits, after: after.collect() })
    }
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
        let (mut finder, whole, pieces);
        if search.regex {
            let mut pattern =
                Pattern::new(search.pattern, search.match_case, search.whole_words).map_err(ReplaceError::Pattern)?;
            let mut wanted = self::pieces(&with, &pattern);
            let groups = used_groups(&mut wanted).ok_or(ReplaceError::TooManyGroups)?;
            pieces = wanted;
            pattern.keep(&groups);
            whole = pattern.crosses_lines();
            finder = Finder::Regex(Box::new(Matcher::new(Rc::new(pattern), groups.len(), self.text().len())));
        } else {
            pieces = vec![Piece::Text(&with)];
            whole = search.pattern.contains('\n');
            finder = if whole {
                let (case, words) = (search.match_case, search.whole_words);
                Finder::Found(find(self.text(), search.pattern, case, words, usize::MAX))
            } else {
                Finder::Literal(Literal::new(search.pattern, search.match_case, search.whole_words))
            };
        }

        let mut exchange = Exchange::new(self);
        finder.all(self.text(), &ranges, whole, |finder, part, start, found| {
            exchange.put(start + found.start..start + found.end, (part, start), |new| {
                for piece in &pieces {
                    match (piece, &finder) {
                        (Piece::Text(text), _) => new.push_str(text),
                        (Piece::Group(n), Finder::Regex(matcher)) => {
                            new.push_str(matcher.group(*n).map_or("", |group| &part[group]));
                        }
                        _ => {}
                    }
                }
            })
        })?;
        let made = exchange.finish(room)?;
        Ok(self.exchange(made, now_ms))
    }

    /// Puts `new` in place of `old` at each of `starts`, given in any order, as one undo step. Nothing changes unless
    /// all of them hold `old` and no two share text. ASCII letters may have another case where `any_case` says so of the
    /// text and a start. The selections stay on their text, which may grow by `room` bytes.
    pub fn change_places(
        &mut self,
        old: &str,
        new: &str,
        mut starts: Vec<usize>,
        mut any_case: impl FnMut(&Text, usize) -> bool,
        room: usize,
        now_ms: u64,
    ) -> Result<Vec<LineEdit>, ReplaceError> {
        if old.is_empty() {
            return Err(ReplaceError::NoText);
        }
        by_key(&mut starts, |&start| start as u64);
        if let Some(pair) = starts.windows(2).find(|pair| pair[1] - pair[0] < old.len()) {
            return Err(ReplaceError::Overlap(pair[1]));
        }
        let mut stored = Reader::new(self.text());
        let splits =
            |stored: &mut Reader, at: usize| at > 0 && stored.byte(at) == b'\n' && stored.byte(at - 1) == b'\r';
        for &at in &starts {
            let end = at.saturating_add(old.len());
            let there = end <= stored.len()
                && (stored.starts_with(at, old) || stored.starts_with_any_case(at, old) && any_case(self.text(), at));
            if !there || splits(&mut stored, at) || splits(&mut stored, end) {
                return Err(ReplaceError::OtherText(at));
            }
        }
        let new = self.with_line_breaks(new);
        let mut exchange = Exchange::new(self);
        for at in starts {
            if !exchange.put(at..at + old.len(), ("", usize::MAX), |text| text.push_str(&new)) {
                break;
            }
        }
        let made = exchange.finish(room)?;
        Ok(self.exchange(made, now_ms))
    }

    fn exchange(&mut self, made: Made, now_ms: u64) -> Vec<LineEdit> {
        let Made { packed, edits, after } = made;
        if edits.is_empty() {
            return self.change_exactly(packed, after, now_ms);
        }
        let primary = self.primary();
        let lines = self.apply(edits, Kind::Other, now_ms);
        self.land_on_characters(after, primary, !lines.is_empty());
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_matches_far_from_each_other_are_too_much_for_one_step() {
        let search = Search { pattern: "x", match_case: true, whole_words: false, regex: false };
        // One place more than are kept one by one, in as many bytes as edits may hold and in more: those between the
        // matches, or those of the new text.
        let cases = [("x234567\n", "y", true), ("x23456789 123456\n", "y", false), ("x", "new text ", false)];
        // What no edit goes over does not count.
        for (line, new, fits, far) in
            cases.map(|(line, new, fits)| (line, new, fits, if fits { MAX_SHARED + 1 } else { 0 }))
        {
            let text = "x".to_owned() + &"-".repeat(far) + &line.repeat(MAX_PLACES + 1);
            let mut doc = Document::open(text.as_bytes()).unwrap();
            let done = doc.replace_matches(search, new, false, usize::MAX, 0);
            if fits {
                assert!(done.is_ok());
                assert_eq!(doc.text().to_string(), text.replace('x', new));
            } else {
                assert_eq!(done, Err(ReplaceError::TooFar));
                assert_eq!((doc.text().to_string(), doc.is_modified()), (text, false));
            }
        }
    }
}
