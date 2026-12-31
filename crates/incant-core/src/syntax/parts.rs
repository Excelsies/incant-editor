//! Long lines are read in parts. At places in them everything is kept that the lexer goes by there, so that it can read
//! on from the nearest one instead of the start of the line, and gives the same tokens.

use super::documents::{blanks, is_blank_byte};
use super::lexer::{Lexer, Sink, State};
use super::literals::is_word;
use super::{COLORED, Kind, ORDINARY_LINE, PLAIN, Token};
use std::ops::Range;

/// About how far places lie apart, in bytes. A line that is no longer has none, and is read at once. In the tests of this
/// crate they lie close, so that they are in the middle of all kinds of things.
pub const LONG_LINE: usize = if cfg!(test) { 64 } else { 8 * 1024 };

/// Bytes looked at behind a token, or in front of one, to tell what it is. What needs more is not taken for what it
/// would be.
pub(super) const LOOK: usize = 2000;
/// Bytes from an edit within which it may change how a line is read. One look may begin where another one ends.
const TOUCHED: usize = 2 * LOOK + 100;

/// Bytes that are searched in vain at most in the first [`FIRST`] of a line, and how many more for each of the others.
/// Slashes behind them divide.
const MAX_LOOKED: usize = 16 * LOOK;
const FIRST: usize = 20_000;
const LOOKED_FOR_EACH: usize = 4;

/// A place where reading can go on: between two tokens, or in one that holds many marks.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    at: u32,
    // Where the token starts that the place is in, and what it is.
    token: Option<(u32, Kind)>,
    // As it would be at the start of the line.
    looked: u32,
    is_deep: bool,
    items: Items,
    state: State,
    around: Option<State>,
    after: State,
    previous: Option<(Kind, u8)>,
}

/// What a line of YAML goes by. A batch file notes here what it is in the middle of.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Items {
    /// Brackets that are open on the line.
    pub(super) depth: u32,
    /// Where the innermost list item or key of the line stands, or the greatest number when that is farther.
    pub(super) indent: u8,
    /// Whether a value may start.
    pub(super) value: bool,
    /// The last token is a text without quotes; the least indent of a line that it goes on in. At a line's start, the
    /// same of the text above.
    pub(super) goes_on: Option<u8>,
}

/// Those at the start of a line.
pub(super) const NO_ITEMS: Items = Items { depth: 0, indent: 0, value: true, goes_on: None };

/// What a [`Sink`] knows of the parts of a line.
pub(super) struct Parts<'a> {
    // Where a place is due next, or the part ends.
    due: usize,
    stop: usize,
    // Places are kept.
    keeps: bool,
    paused: bool,
    // What is known of a long line; nothing is kept of another one.
    kept: Option<&'a mut Kept>,
    /// The token that is read on, with what it is.
    pub(super) token: Option<(usize, Kind)>,
    /// The first character of the line that is no blank, once somebody asked.
    pub(super) first: Option<usize>,
    /// Where the line starts, or the code on it that is of another language than the document.
    pub(super) start: usize,
    /// The state of a document while code of another language in it is read.
    pub(super) around: Option<State>,
    /// How that code starts in the middle of a line.
    pub(super) inner: Option<State>,
    /// Bytes that were searched for marks far away.
    searched: usize,
    pub(super) items: Items,
}

/// What reading a long line leaves for the next time.
#[derive(Default)]
struct Kept {
    places: Vec<Place>,
    searches: Vec<Search>,
}

/// Where the mark stands that ends what a frame of a state stands for: the first one behind `from`, or none up to `to`.
#[derive(Clone)]
struct Search {
    depth: usize,
    frame: (u8, u8),
    from: usize,
    to: usize,
    place: Option<Range<usize>>,
}

impl Default for Parts<'_> {
    fn default() -> Self {
        Self {
            due: usize::MAX,
            stop: usize::MAX,
            keeps: false,
            paused: false,
            kept: None,
            token: None,
            first: None,
            start: 0,
            around: None,
            inner: None,
            searched: 0,
            items: NO_ITEMS,
        }
    }
}

impl Parts<'_> {
    /// Whether reading stopped before the end of the line, so that nothing that ends with it has ended.
    pub(super) fn is_paused(&self) -> bool {
        self.paused
    }
}

/// Up to where searches in vain cost nothing at `at`.
fn rested(at: usize) -> usize {
    LOOKED_FOR_EACH * at.max(FIRST)
}

impl Sink<'_> {
    /// The first mark behind `at` in `line` that ends the frame at `depth`, as `find` gives it. Far searches are kept, as
    /// a long line goes by the same mark at each of its places.
    pub(super) fn search(
        &mut self,
        line: &[u8],
        at: usize,
        (depth, frame): (usize, (u8, u8)),
        find: impl FnOnce() -> Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        let Some(Kept { searches, .. }) = self.parts.kept.as_deref_mut() else { return find() };
        let known = searches.iter().position(|search| search.depth == depth);
        if let Some(search) = known.map(|known| &searches[known])
            && search.frame == frame
            && search.from <= at
            && search.place.as_ref().map_or(search.to >= line.len(), |place| place.start >= at)
        {
            return search.place.clone().filter(|place| place.end <= line.len());
        }
        let place = find();
        let to = place.as_ref().map_or(line.len(), |place| place.end);
        self.parts.searched += to - at;
        if to - at > LOOK {
            let search = Search { depth, frame, from: at, to, place: place.clone() };
            match known {
                Some(known) => searches[known] = search,
                None => searches.push(search),
            }
        }
        place
    }

    /// Whether there is more to read at `at`, which is between two tokens.
    #[inline]
    pub(super) fn goes_on(&mut self, line: &[u8], at: usize, state: &State) -> bool {
        at < line.len() && (at < self.parts.due || !self.parts.paused && self.keep(line, at, state))
    }

    /// Whether to go back to the loop that keeps places, from the token that starts at `from`, whose state is set.
    /// It does not in what is nested too deep, where names are looked for in whole strings.
    #[inline]
    pub(super) fn leaves(&mut self, from: usize, at: usize, kind: Kind) -> bool {
        let leaves = at >= self.parts.due && self.deep.is_none();
        if leaves {
            self.parts.token = (at > from).then_some((from, kind));
        }
        leaves
    }

    /// Where a token goes on to be looked at from `at` on: at a byte that `is_mark` holds for, where it is left, or at the
    /// end of the line.
    #[inline(always)]
    pub(super) fn next_mark(&self, line: &[u8], at: usize, is_mark: impl Fn(u8) -> bool) -> usize {
        let end = self.parts.due.clamp(at, line.len());
        line[at..end].iter().position(|&byte| is_mark(byte)).map_or(end, |length| at + length)
    }

    /// Where the token starts that is read on at `at`.
    pub(super) fn token_start(&mut self, at: usize) -> usize {
        self.parts.token.take().map_or(at, |token| token.0)
    }

    #[cold]
    fn keep(&mut self, line: &[u8], at: usize, state: &State) -> bool {
        self.parts.paused = at >= self.parts.stop;
        if self.parts.keeps
            && let Some(kept) = self.parts.kept.as_deref_mut()
        {
            kept.places.push(Place {
                at: at as u32,
                token: self.parts.token.map(|(from, kind)| (from as u32, kind)),
                looked: self.looked.saturating_sub(rested(at)) as u32,
                is_deep: self.deep.is_some(),
                items: self.parts.items,
                state: *state,
                around: self.parts.around,
                after: self.after,
                previous: self.previous,
            });
            self.parts.due = self.parts.stop.min(at + LONG_LINE);
        }
        if self.parts.paused
            && let Some((from, kind)) = self.parts.token
        {
            self.add(line, from, at, kind);
        }
        !self.parts.paused
    }

    /// Whether more may be looked for at `at` in vain.
    pub(super) fn may_look(&self, at: usize) -> bool {
        self.looked < rested(at) + MAX_LOOKED
    }

    pub(super) fn looks_in_vain(&mut self, at: usize, bytes: usize) {
        self.looked = self.looked.max(rested(at)) + bytes;
    }
}

/// The bytes of a line that are looked at to tell what a mark is, and whether that leaves some out. No character is cut,
/// and nothing is said to end where only the looking does.
pub(super) struct Look<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) is_cut: bool,
}

impl<'a> Look<'a> {
    /// The bytes at its start that `is` holds for; nothing when it may hold for more.
    pub(super) fn run(&self, is: impl Fn(u8) -> bool) -> Option<usize> {
        let end = self.bytes.iter().position(|&byte| !is(byte));
        end.or_else(|| (!self.is_cut).then_some(self.bytes.len()))
    }

    /// The same at its end.
    pub(super) fn last_run(&self, is: impl Fn(u8) -> bool) -> Option<usize> {
        let start = self.bytes.iter().rposition(|&byte| !is(byte));
        start.map(|start| self.bytes.len() - start - 1).or_else(|| (!self.is_cut).then_some(self.bytes.len()))
    }

    pub(super) fn all(&self, is: impl Fn(u8) -> bool) -> bool {
        self.run(is) == Some(self.bytes.len())
    }

    /// Without the blanks at its end; nothing when there may be more of them.
    pub(super) fn trimmed(self) -> Option<Self> {
        let blanks = self.last_run(|byte| byte.is_ascii_whitespace())?;
        Some(Self { bytes: &self.bytes[..self.bytes.len() - blanks], ..self })
    }

    /// The word at its end; nothing when that may be longer.
    pub(super) fn word(&self) -> Option<&'a [u8]> {
        self.last_run(is_word).map(|length| &self.bytes[self.bytes.len() - length..])
    }
}

/// A line up to `end`.
#[inline]
pub(super) fn up_to(line: &[u8], end: usize) -> Look<'_> {
    if end >= line.len() { Look { bytes: line, is_cut: false } } else { cut(line, end) }
}

/// Most lines are looked at to their end.
#[cold]
fn cut(line: &[u8], end: usize) -> Look<'_> {
    let cut = (0..=end).rev().find(|&at| line[at] & 0xC0 != 0x80).unwrap_or(0);
    Look { bytes: &line[..cut], is_cut: true }
}

/// `most` bytes behind `at`.
#[inline]
pub(super) fn near(line: &[u8], at: usize, most: usize) -> Look<'_> {
    let Look { bytes, is_cut } = up_to(line, at + most);
    Look { bytes: &bytes[at..], is_cut }
}

/// `most` bytes in front of `at`.
#[inline]
pub(super) fn back(line: &[u8], at: usize, most: usize) -> Look<'_> {
    let start = at.saturating_sub(most);
    let start = (start..at).find(|&at| line[at] & 0xC0 != 0x80).unwrap_or(at);
    Look { bytes: &line[start..at], is_cut: start > 0 }
}

#[inline]
pub(super) fn ahead(line: &[u8], at: usize) -> Look<'_> {
    near(line, at, LOOK)
}

#[inline]
pub(super) fn before(line: &[u8], at: usize) -> Look<'_> {
    back(line, at, LOOK)
}

/// Where the blanks behind `at` end; nothing when there are too many.
pub(super) fn gap_end(line: &[u8], at: usize) -> Option<usize> {
    ahead(line, at).run(is_blank_byte).map(|length| at + length)
}

/// Where the next ones stand of what is looked for in front of many tokens.
#[derive(Default)]
pub(super) struct Near {
    pub(super) semicolon: Next,
    pub(super) brace: Next,
    pub(super) end_tag: Next,
    pub(super) quote: Next,
    pub(super) tick: Next,
}

/// Up to where none was found. Every range that is searched starts behind the one before it, and whether one is at a
/// place must not depend on the range.
#[derive(Default)]
pub(super) struct Next(usize);

impl Next {
    /// The first place in `range` where one is, or its end.
    pub(super) fn find(&mut self, range: Range<usize>, is_there: impl Fn(usize) -> bool) -> usize {
        self.0 = self.0.max(range.start);
        while self.0 < range.end && !is_there(self.0) {
            self.0 += 1;
        }
        self.0.min(range.end)
    }
}

/// A long line as far as it was read.
pub(super) struct Long {
    pub(super) line: usize,
    /// How it starts.
    pub(super) start: State,
    kept: Kept,
    /// How the next line starts, once all of this one was read.
    pub(super) next: Option<State>,
    // The same of what is behind the last edits. It holds if the line is read as before at the first of these places.
    behind: Vec<Place>,
    behind_next: Option<State>,
    // Bytes of it that were given, and of the blanks it starts with.
    length: usize,
    blanks: usize,
}

impl Long {
    pub(super) fn new(line: usize, start: State) -> Self {
        let (kept, behind) = (Kept::default(), Vec::new());
        Self { line, start, kept, next: None, behind, behind_next: None, length: 0, blanks: 0 }
    }

    /// The bytes that were read.
    pub(super) fn known(&self) -> usize {
        if self.next.is_some() { usize::MAX } else { self.kept.places.last().map_or(0, |place| place.at as usize) }
    }

    /// Whether tokens can be had while the line is read on, as it is read without a gap.
    pub(super) fn is_new(&self) -> bool {
        self.behind.is_empty()
    }

    /// Reads on up to about `to`, or to the end of the line, but about `most` bytes at most. Gives how many it read. The
    /// tokens go into `out`.
    pub(super) fn read_to(
        &mut self,
        lexer: &Lexer,
        body: &str,
        to: usize,
        most: usize,
        mut out: Option<&mut Vec<Token>>,
    ) -> usize {
        debug_assert!(!body.contains('\n') && body.len() <= COLORED, "the text of one line");
        if self.kept.places.is_empty() {
            self.blanks = blanks(body.as_bytes());
        }
        self.length = body.len();
        let mut read = 0;
        while self.known() < to.min(body.len()) && read < most {
            let from = self.known();
            self.behind.drain(..self.behind.partition_point(|place| place.at as usize <= from));
            // Places do not lie closer to each other when little is read at once.
            let stop = to.min(from.saturating_add(most - read)).min(body.len()).next_multiple_of(LONG_LINE);
            let mut sink = Sink::new(out.as_deref_mut());
            sink.parts.keeps = true;
            sink.parts.stop = self.behind.first().map_or(stop, |place| stop.min(place.at as usize));
            sink.parts.first = Some(self.blanks);
            let place = self.kept.places.last().copied();
            sink.parts.kept = Some(&mut self.kept);
            let state = read_from(lexer, body, self.start, place.as_ref(), &mut sink);
            let (paused, searched) = (sink.parts.paused, sink.parts.searched);
            if !paused {
                self.next = Some(state);
                self.behind = Vec::new();
            }
            read += self.known().min(body.len()) - from + searched / PLAIN;
            if paused && self.behind.first() == self.kept.places.last() {
                self.kept.places.extend(self.behind.drain(..).skip(1));
                self.next = self.behind_next.take();
            }
        }
        if self.next.is_some() {
            // Files may have many such lines.
            self.kept.places.shrink_to_fit();
        }
        read
    }

    /// Reads on for as long as `lines` of ordinary length take at least, or to the end. Gives how many it read.
    pub(super) fn go_on(&mut self, lexer: &Lexer, body: &str, lines: usize) -> usize {
        self.read_to(lexer, body, body.len(), lines.saturating_mul(ORDINARY_LINE), None).div_ceil(ORDINARY_LINE)
    }

    /// Follows an edit that took the bytes from `start` to `old_end` out of the line and put in those up to `new_end`.
    /// What is far enough in front of it is read as before, and what is far behind it most often is.
    pub(super) fn edited(&mut self, start: usize, old_end: usize, new_end: usize) {
        if start >= COLORED {
            return;
        }
        self.kept.searches.clear();
        let new_length = (self.length + new_end).saturating_sub(old_end);
        // Another end of what has colors, which may be a few bytes before the limit.
        let is_cut = self.length.max(new_length) + 4 > COLORED;
        let next = std::mem::take(&mut self.next);
        if self.behind.is_empty() {
            let first = self.kept.places.partition_point(|place| (place.at as usize) < old_end);
            (self.behind, self.behind_next) = (self.kept.places.split_off(first), next);
        }
        let (old_last, new_last) =
            if is_cut { (self.length.saturating_sub(TOUCHED), COLORED - TOUCHED) } else { (usize::MAX, usize::MAX) };
        let moved = |at: usize| at - old_end + new_end;
        self.behind.retain_mut(|place| {
            let at = place.at as usize;
            let is_near = at < old_end + TOUCHED || at.min((at + new_end).saturating_sub(old_end)) < FIRST;
            if is_near || at > old_last || moved(at) > new_last {
                return false;
            }
            place.at = moved(at) as u32;
            if let Some((from, _)) = &mut place.token
                && *from as usize >= old_end
            {
                *from = moved(*from as usize) as u32;
            }
            true
        });
        if is_cut {
            self.behind_next = None;
        }
        self.kept.places.truncate(self.kept.places.partition_point(|place| place.at as usize + TOUCHED <= start));
        self.length = if is_cut { COLORED } else { new_length };
        if start <= self.blanks {
            // What the line starts with may say how all of it is read.
            *self = Self::new(self.line, self.start);
        }
    }

    /// The last place up to `at`, and how the document is read there.
    pub(super) fn place_before(&self, at: usize) -> Option<(usize, State)> {
        let next = self.kept.places.partition_point(|place| place.at as usize <= at);
        let place = &self.kept.places[next.checked_sub(1)?];
        Some((place.at as usize, place.around.unwrap_or(place.state)))
    }

    /// Puts the tokens from the last place before `range` to its end in `out`. Unless the text `is_own`, what is known of
    /// it behind the place does not hold.
    pub(super) fn tokens(&self, lexer: &Lexer, body: &str, range: Range<usize>, is_own: bool, out: &mut Vec<Token>) {
        let next = self.kept.places.partition_point(|place| place.at as usize <= range.start);
        let mut sink = Sink::new(Some(out));
        sink.parts.stop = range.end;
        let mut kept =
            Kept { places: Vec::new(), searches: if is_own { self.kept.searches.clone() } else { Vec::new() } };
        sink.parts.kept = Some(&mut kept);
        sink.parts.first = (!self.kept.places.is_empty()).then_some(self.blanks);
        read_from(lexer, body, self.start, next.checked_sub(1).map(|at| &self.kept.places[at]), &mut sink);
    }
}

fn read_from(lexer: &Lexer, body: &str, start: State, place: Option<&Place>, sink: &mut Sink) -> State {
    let from = place.map_or(0, |place| place.at as usize);
    sink.parts.due = sink.parts.stop.min(if sink.parts.keeps { from + LONG_LINE } else { usize::MAX });
    let Some(place) = place else { return lexer.read_document(body, start.as_read(), sink) };
    sink.parts.items = place.items;
    sink.parts.token = place.token.map(|(from, kind)| (from as usize, kind));
    sink.looked = place.looked as usize + rested(from);
    sink.deep = place.is_deep.then_some(from);
    sink.after = place.after;
    sink.previous = place.previous;
    lexer.resume(body, from, place.state, place.around, sink)
}

#[cfg(test)]
mod random;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::for_file;

    /// What is looked at ends with a character, and says nothing of what goes on behind it.
    #[test]
    fn a_look_that_met_its_limit_tells_no_end() {
        let line = "aé日😀 b";
        let is_letter = |byte: u8| byte != b' ';
        for most in 0..14 {
            for (at, _) in line.char_indices() {
                let (behind, front) = (near(line.as_bytes(), at, most), back(line.as_bytes(), at, most));
                assert!(line[at..].starts_with(std::str::from_utf8(behind.bytes).unwrap()));
                assert!(line[..at].ends_with(std::str::from_utf8(front.bytes).unwrap()));
                assert!(behind.bytes.len() <= most && behind.is_cut == (at + most < line.len()));
                assert!(front.bytes.len() <= most && (front.is_cut || front.bytes.len() == at));
                let (end, start) = (line[at..].find(' '), line[..at].rfind(' ').map_or(0, |blank| blank + 1));
                let end = end.unwrap_or(line.len() - at);
                assert!(behind.run(is_letter).map_or(behind.is_cut, |length| length == end));
                assert!(front.last_run(is_letter).map_or(front.is_cut, |length| length == at - start));
            }
        }
    }

    /// What was found, or not, is not looked for again where it says the same.
    #[test]
    fn a_far_search_is_done_once() {
        let line = [b' '; 9_000];
        let (mut kept, mut sink) = (Kept::default(), Sink::new(None));
        sink.parts.kept = Some(&mut kept);
        let mut search = |length: usize, at: usize, frame: (usize, (u8, u8)), found: Option<Range<usize>>| {
            let mut searched = false;
            let answer = sink.search(&line[..length], at, frame, || {
                searched = true;
                found.clone()
            });
            assert!(!searched || answer == found);
            (searched, answer)
        };
        let (a, b, inner, mark) = ((0, (1, 1)), (0, (1, 2)), (1, (1, 1)), Some(5_000..5_003));
        assert!(search(9_000, 10, a, mark.clone()).0);
        assert_eq!(search(9_000, 4_000, a, None), (false, mark.clone()));
        // The code around it ends first.
        assert_eq!(search(5_002, 4_000, a, None), (false, None));
        assert!(search(9_000, 5_001, a, Some(5_004..5_007)).0, "behind the mark");
        assert!(search(9_000, 5, a, mark.clone()).0, "in front of where it began");
        assert!(search(9_000, 4_000, inner, None).0, "another depth");
        assert_eq!(search(9_000, 4_000, a, None), (false, mark));
        assert!(search(9_000, 4_000, b, None).0, "another mark");
        assert_eq!(search(9_000, 8_000, b, None), (false, None));
        assert!(search(6_000, 3_000, b, None).0);
        assert!(search(9_000, 3_000, b, None).0, "further than it went");
        let searched = sink.parts.searched;
        sink.search(&line, 8_000, (2, (1, 1)), || None);
        assert_eq!(sink.parts.searched, searched + 1_000);
        assert!(kept.searches.iter().all(|search| search.depth < 2), "one that is short is not kept");
    }

    /// What is searched counts as well when no more than so much may be read at once.
    #[test]
    fn a_part_costs_what_is_searched_for_it() {
        let line = "do $a$ do $b$ do $c$ ".to_owned() + &"$d$ ".repeat(100_000);
        let read = |most: usize| {
            let mut long = Long::new(0, State::default());
            long.read_to(&Lexer::new(for_file("a.sql")), &line, line.len(), most, None)
        };
        assert!((150_000..160_000).contains(&read(1_000)), "{}", read(1_000));
    }

    /// A row far along a line is read on from a place nearby, whatever it is in.
    #[test]
    fn places_lie_close_to_each_other() {
        let shapes = [
            ("a.js", "", "a = \"b\"; "),
            ("a.js", "\"", "a b "),
            ("a.js", "\"", "é"),
            ("a.js", "\"", "\\n"),
            ("a.js", "`", "${a} "),
            ("a.js", "/*", "a b "),
            ("a.html", "<a b='", "&amp; "),
            ("a.html", "<script>", "a = 1; "),
            ("a.php", "<?php \"", "$a "),
            ("a.php", "<?php \"", "{$a->b} "),
            ("a.cpp", "R\"(", "a ) "),
            ("a.hs", "{-", "{- a -} "),
            ("a.sh", "\"", "$a "),
            ("a.rs", "r#\"", "a \" "),
            ("a.nix", "''", "${a} "),
            ("a.lua", "[[", "a ] "),
            ("a.rb", "x = %q(", "(a) "),
            ("a.pl", "q(", "(a) "),
            ("a.ex", "~s(", "#{a} "),
            ("a.sql", "do $a$ ", "a + "),
            ("a.php", "<?php \"", "$a $a "),
            ("a.bat", "set /a a=", "1 + b*"),
            ("a.bat", "set /a a=\"(", "1 + b*"),
            ("a.bat", "echo \"", "a %b% "),
            ("a.bat", "echo \"", "a b "),
            ("a.bat", "a \"", "%b%"),
            ("a.bat", "if \"", "a %b% "),
            ("a.bat", "if ", "a%b%"),
            ("a.bat", "if exist ", "\"a\"%b%"),
            ("a.bat", "set \"", "%b%"),
            ("a.bat", "if a==(", "%b%"),
            ("a.bat", "echo ", "a \"b\" "),
            ("a.xml", "<a b='", "&amp; "),
            ("a.yaml", "", "- "),
            ("a.yaml", "\"", "\\n "),
            ("a.html", "<title>", "a "),
            ("a.html", "<title>", "&amp; < "),
            ("a.cs", "$$\"\"\"", "a \" {b} "),
            ("a.cs", "$\"\"\"", "{a} "),
            ("a.groovy", "x = /", "\\/ "),
            ("a.groovy", "x = $/", "$a "),
            ("a.groovy", "\"$a", ".b"),
            ("a.sh", "\"", "`a` "),
            ("a.py", "r\"", "\\\" "),
            ("a.sql", "e'", "\\' "),
            ("a.sql", "", "\"a b\" "),
            ("a.properties", "a=", "b "),
        ];
        for (file, start, piece) in shapes {
            let line = format!("{start}{}", piece.repeat(80_000 / piece.len()));
            let mut long = Long::new(0, State::default());
            long.read_to(&Lexer::new(for_file(file)), &line, line.len(), usize::MAX, None);
            // The names behind the dots of one are read at once, as far as a look goes.
            let most = LONG_LINE + if piece == ".b" { LOOK } else { 20 };
            let mut from = 0;
            for at in long.kept.places.iter().map(|place| place.at as usize).chain([line.len()]) {
                assert!(at - from <= most, "{file} {start}{piece}: {from} to {at}");
                from = at;
            }
        }
    }
}
