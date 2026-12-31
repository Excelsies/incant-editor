//! Where ranges of a text belong after an edit that may put in again much of what it takes away, as one that moves
//! lines, a formatter or a file that changed on disk does.
//!
//! Lines are matched first: as they are, then without their blanks, then by their letters and digits only. What is left
//! is paired in order. The words of two lines are compared only when a range starts or ends in the old one. A range
//! whose text went away is then looked for on the lines the edit put in somewhere else.

use crate::changes::{Blocks, MAX_FAILED, Words, aligned, hashed, is_blank, words};
use crate::cluster;
use crate::document::Selection;
use crate::held::Held;
use crate::marks::{Mark, Moved, carry};
use crate::pairing::{Lines, paired};
use crate::reader::{Reader, Runs};
use crate::sort::by_key;
use crate::text::Text;
use crate::version::{Block, Search, compare};
use std::collections::HashMap;
use std::ops::Range;

/// Fewer letters than this may well be the same by chance.
const MIN_LETTERS: usize = 4;
/// In changes larger than this, only lines that differ in nothing but blanks are matched, and none are looked for in
/// other places.
pub(crate) const MAX_MATCHED: usize = 8 * 1024 * 1024;
/// Changes that take away and put in more than this together are not read. A range that starts or ends in one goes by its
/// place there. That is more than two texts that come in one request.
const MAX_READ: usize = if cfg!(test) { 1024 * 1024 } else { 512 * 1024 * 1024 };
/// Of a text larger than this no copy is kept to look up what is selected.
const MAX_KEPT: usize = if cfg!(test) { 1024 * 1024 } else { 256 * 1024 * 1024 };
/// Lines longer than this are not compared by words.
const MAX_LINE: usize = 64 * 1024;
/// Lines that became more or fewer are compared by words when they are small.
const MAX_BLOCK: usize = 4 * 1024;
/// Steps for finding the words that stayed, in all changes together.
const MAX_STEPS: usize = 64_000_000;

pub(crate) struct Journey {
    // Those that touch are one, and so are those without the end of a range at or between them. There are not many more
    // than ranges then, whatever the edit is.
    changes: Vec<Moved>,
    // The text taken away by those that put in other text, or lines, where a range starts or ends; with their numbers.
    old: Vec<(usize, String)>,
    // Whether the ranges are those of cursors, which care for the words more than for the blanks between them.
    cursors: bool,
}

/// Changes of which none starts where the one before it ends.
fn joined(changes: impl Iterator<Item = Moved>) -> impl Iterator<Item = Moved> {
    let mut changes = changes.peekable();
    std::iter::from_fn(move || {
        let mut change = changes.next()?;
        while let Some(next) = changes.next_if(|next| change.at + change.removed == next.at) {
            (change.removed, change.inserted) = (change.removed + next.removed, change.inserted + next.inserted);
        }
        Some(change)
    })
}

impl Journey {
    /// `text` is that before the edit, and `all` its changes.
    pub(crate) fn new(text: &Text, all: impl Iterator<Item = Moved>, marks: &[Mark]) -> Self {
        let edges = edges(marks);
        let (mut changes, mut old) = (Vec::<Moved>::new(), Vec::new());
        let (mut takes, mut puts) = (false, false);
        // Whether nothing starts or ends at the last change.
        let mut free = false;
        for c in joined(all) {
            (takes, puts) = (takes || c.removed > 0, puts || c.inserted > 0);
            let end = c.at + c.removed;
            if let Some(last) = changes.last_mut()
                && free
                && !touches(&edges, last.at..end)
            {
                let kept = c.at - (last.at + last.removed);
                (last.removed, last.inserted) = (end - last.at, last.inserted + kept + c.inserted);
                continue;
            }
            free = !touches(&edges, c.at..end);
            if !free && c.removed > 0 && c.removed + c.inserted <= MAX_READ {
                old.push((changes.len(), text.slice(c.at..end)));
            }
            changes.push(c);
        }
        if !(takes && puts) {
            // What only takes away or only puts in is exact as it is.
            old.clear();
        }
        Self { changes, old, cursors: false }
    }

    /// Moves the marks to where they belong in `text`, which is that after the edit. `all` are its changes again. Gives
    /// the changes the marks went by.
    pub(crate) fn end(self, text: &Text, all: impl Iterator<Item = Moved>, marks: &mut [Mark]) -> Vec<Moved> {
        if self.old.is_empty() {
            carry(marks, &self.changes);
            settle(text, marks, &self.changes);
            return self.changes;
        }
        let edges = edges(marks);
        let mut finder = Finder {
            edges: &edges,
            search: Search::with(MAX_STEPS),
            tries: MAX_FAILED,
            levels: 2,
            moves: Vec::with_capacity(self.changes.len()),
            kept: Vec::new(),
            unlike: None,
            cursors: self.cursors,
        };
        let mut touched = Vec::with_capacity(self.old.len());
        let mut old = self.old.into_iter().peekable();
        let mut longer = 0isize;
        for (i, change) in self.changes.iter().enumerate() {
            if let Some((_, old)) = old.next_if(|(number, _)| *number == i) {
                let part = Part::new(text, change, longer, old);
                if part.new.is_empty() {
                    finder.moves.push(*change);
                } else if part.old.contains('\n') || part.new.contains('\n') {
                    finder.lines(&part);
                } else {
                    finder.words(part.at, &part.old, &part.new, true);
                }
                touched.push(part);
            } else {
                finder.moves.push(*change);
            }
            longer += change.inserted as isize - change.removed as isize;
        }
        let Finder { moves, kept, .. } = finder;
        let grown = |changes: &[Moved]| changes.iter().map(|c| c.inserted as isize - c.removed as isize).sum::<isize>();
        debug_assert_eq!(grown(&moves), grown(&self.changes), "a change was lost");
        let before = marks.to_vec();
        carry(marks, &moves);
        let lost = |mark: &Mark, before: &Mark| {
            mark.changed && (!before.changed || mark.start == mark.end && before.start < before.end)
        };
        let mut reader = Reader::new(text);
        if marks.iter().zip(&before).any(|(mark, before)| lost(mark, before))
            && touched.iter().any(|part| part.has_line(&mut reader, &part.old))
            && self.changes.iter().all(|c| c.removed.max(c.inserted) <= MAX_MATCHED)
        {
            let others = others(text, &mut reader, all, &touched);
            let mut parts: Vec<&Part> = touched.iter().chain(&others).collect();
            by_key(&mut parts, |part| part.at as u64);
            if let Some(elsewhere) = Elsewhere::new(&mut reader, &parts, &kept) {
                for (mark, before) in marks.iter_mut().zip(&before) {
                    if lost(mark, before)
                        && let Some(found) = elsewhere.find(before)
                    {
                        *mark = found;
                    }
                }
            }
        }
        settle(text, marks, &moves);
        moves
    }
}

/// The lines put in by the changes that are not among `touched`.
fn others(text: &Text, reader: &mut Reader, all: impl Iterator<Item = Moved>, touched: &[Part]) -> Vec<Part> {
    let mut found = Vec::new();
    let mut touched = touched.iter().peekable();
    let mut longer = 0isize;
    for change in joined(all) {
        if touched.next_if(|part| part.at == change.at).is_none() && change.inserted > 0 {
            let part = Part::new(text, &change, longer, String::new());
            if part.has_line(reader, &part.new) {
                found.push(part);
            }
        }
        longer += change.inserted as isize - change.removed as isize;
    }
    found
}

/// Bytes beside a cursor looked over for text.
const MAX_REACH: usize = 1000;

/// Both ends of selections on their way through an edit. A cursor that the edit touches goes with the character beside
/// it, so that it stays at its word when only the blanks around it change. An end of what is selected goes with the
/// character on its inner side, as nothing that comes beside it was selected. When that character went away, the place
/// keeps its distance from the start of what was replaced.
pub(crate) struct Ends {
    journey: Journey,
    // Two for each selection, and then one for each of `glued` and those that `near` tells of.
    marks: Vec<Mark>,
    // The same for where they are before the edit.
    places: Vec<(usize, Side)>,
    // Cursors right between an operator and what it is for.
    glued: Vec<usize>,
    // Ends of what is selected that go with a blank or a line break.
    near: Vec<Near>,
    // Whether the head is before the anchor.
    backward: Vec<bool>,
    // The text before the edit, when lines from elsewhere may have come into a selection.
    before: Option<Text>,
}

/// Where the end of a selection is.
#[derive(Clone, Copy)]
enum Side {
    Before,
    Behind,
    /// On an empty last line, and that is where it stays.
    Last,
}

/// Any line that comes has a break and maybe such blanks. The letters around an end tell which are the right ones.
struct Near {
    // These two are the numbers of its mark, odd for one behind its character, and of that for a letter of its line.
    end: usize,
    letter: usize,
    // What it goes with.
    own: u8,
    what: Kind,
}

enum Kind {
    /// So far behind the letter.
    Blank(isize),
    /// With the number of the mark for the next letter behind the line.
    Break(Option<usize>),
}

impl Ends {
    /// `text` is that before the edit, and `all` its changes. `reorders` is whether lines may be in other places then.
    pub(crate) fn new<I: Iterator<Item = Moved>>(
        text: &Text,
        selections: &[Selection],
        reorders: bool,
        all: impl Fn() -> I,
    ) -> Self {
        let (mut marks, mut places) = (Vec::with_capacity(selections.len() * 2), Vec::new());
        let (mut glued, mut inner, mut near) = (Vec::new(), Vec::new(), Vec::new());
        let mut reader = Reader::new(text);
        let mut add = |at: usize, (range, side): (Range<usize>, Side)| {
            let (start, end) = (range.start as u32, range.end as u32);
            marks.push(Mark { start, end, id: marks.len() as u32, layer: 0, changed: false });
            places.push((at, side));
            marks.len() - 1
        };
        let (mut changes, mut last) = (all().peekable(), None);
        let mut touches_selected = false;
        for (i, s) in selections.iter().enumerate() {
            let range = s.range();
            for (at, starts) in [(range.start, true), (range.end, false)] {
                while let Some(change) = changes.next_if(|c| c.at <= at) {
                    last = Some(change);
                }
                // What comes at the end of a line may bring a break like the one that is selected.
                let is_blank = |b| matches!(b, b' ' | b'\t') || !s.is_empty() && matches!(b, b'\r' | b'\n');
                let only_blanks =
                    |from: usize, to: usize| to - from <= MAX_REACH && text.slice(from..to).bytes().all(is_blank);
                let touched = last.is_some_and(|c| at <= c.at + c.removed || only_blanks(c.at + c.removed, at))
                    || starts && !s.is_empty() && changes.peek().is_some_and(|c| only_blanks(at, c.at));
                touches_selected |= !s.is_empty() && last.is_some_and(|c| c.at + c.removed >= range.start);
                if !touched {
                    add(at, (at..at, Side::Before));
                } else if s.is_empty() {
                    add(at, beside(&mut reader, at, false));
                    if glued.last() != Some(&i) && is_behind_operator(&mut reader, at) {
                        glued.push(i);
                    }
                } else {
                    let own = within(&mut reader, at, starts);
                    if matches!(reader.byte(own.end - 1), b' ' | b'\t' | b'\n') {
                        inner.push((2 * i + usize::from(!starts), own.clone()));
                    }
                    add(at, (own, if starts { Side::Before } else { Side::Behind }));
                }
            }
        }
        for &i in &glued {
            let at = selections[i].head;
            add(at, beside(&mut reader, at, true));
        }
        for (end, own) in inner {
            let (letter, side) = beside(&mut reader, own.start, false);
            if letter.is_empty() || matches!(reader.byte(letter.start), b' ' | b'\t' | b'\r' | b'\n') {
                continue;
            }
            let ends = end % 2 == 1;
            let from = if matches!(side, Side::Behind) { letter.end } else { letter.start };
            let letter = add(from, (letter, side));
            let what = if reader.byte(own.end - 1) == b'\n' {
                let next = text.slice(own.end..text.clamp(own.end + MAX_REACH).max(own.end));
                let next = next.char_indices().find(|(_, c)| !c.is_ascii_whitespace());
                let next = next.map(|(i, c)| own.end + i..own.end + i + c.len_utf8());
                Kind::Break(next.map(|next| add(next.start, (next, Side::Before))))
            } else {
                Kind::Blank((if ends { own.end } else { own.start }) as isize - from as isize)
            };
            near.push(Near { end, letter, own: reader.byte(own.start), what });
        }
        let backward = selections.iter().map(|s| s.head < s.anchor).collect();
        let journey = Journey { cursors: true, ..Journey::new(text, all(), &marks) };
        let is_kept = reorders && touches_selected && text.len() <= MAX_KEPT;
        let before = (is_kept && all().any(|c| c.inserted > 0)).then(|| text.clone());
        Self { journey, marks, places, glued, near, backward, before }
    }

    /// The selections in `text`, which is that after the edit.
    pub(crate) fn end(mut self, text: &Text, all: impl Iterator<Item = Moved>) -> Vec<Selection> {
        let moves = self.journey.end(text, all, &mut self.marks);
        by_key(&mut self.marks, |mark| mark.id as u64);
        let count = self.backward.len() * 2;
        let (mut found, mut reader, mut runs) = (vec![0; self.marks.len()], Reader::new(text), Runs::of(MAX_REACH));
        let mut replaced = Replaced { moves: &moves, longer: 0, last: 0 };
        let mut order: Vec<usize> = (0..found.len()).collect();
        by_key(&mut order, |&i| self.places[i].0 as u64);
        for i in order {
            let (mark, (at, side)) = (self.marks[i], self.places[i]);
            found[i] = match side {
                Side::Last => text.len(),
                _ if mark.start == mark.end => cluster::edge(text, &mut reader, replaced.place(at), false),
                Side::Before => cluster::edge(text, &mut reader, mark.start as usize, false),
                // An accent may have come behind it.
                Side::Behind => cluster::edge(text, &mut reader, mark.end as usize, true),
            };
        }
        for near in &self.near {
            if let Some(at) = near.place(&mut reader, &mut runs, &self.marks, &found) {
                found[near.end] = cluster::edge(text, &mut reader, at, near.end % 2 == 1);
            }
        }
        if let Some(before) = &self.before {
            let ends = found[..count].as_chunks_mut::<2>().0.iter_mut();
            let own = self.places[..count].as_chunks::<2>().0.iter().map(|[start, end]| start.0..end.0);
            let places = self.places[..count].iter().map(|place| place.0);
            Held::new(before, text, &moves, places).keep(own.zip(ends));
        }
        let selection = |(i, &backward): (usize, &bool)| {
            let (one, other) = (found[2 * i], found[2 * i + 1]);
            let (start, end) = (one.min(other), one.max(other));
            if backward { Selection { anchor: end, head: start } } else { Selection { anchor: start, head: end } }
        };
        let mut selections: Vec<_> = self.backward.iter().enumerate().map(selection).collect();
        for (&i, &next) in self.glued.iter().zip(&found[count..]) {
            let at = selections[i].head;
            let blanks = |text: String| text.bytes().all(|b| matches!(b, b' ' | b'\t'));
            if at < next && next - at <= MAX_REACH && blanks(text.slice(at..next)) {
                selections[i] = Selection::cursor(next);
            }
        }
        set_apart(&mut selections);
        selections
    }
}

/// Selections that did not overlap before do not do so after. What two of them claim, as the blank that took the place of
/// a break and what was behind it, goes to the first one.
fn set_apart(selections: &mut [Selection]) {
    let mut order: Vec<usize> = (0..selections.len()).filter(|&i| !selections[i].is_empty()).collect();
    by_key(&mut order, |&i| selections[i].range().start as u64);
    let mut behind = 0;
    for i in order {
        let selection = &mut selections[i];
        let range = selection.range();
        let start = if selection.anchor < selection.head { &mut selection.anchor } else { &mut selection.head };
        *start = range.start.max(behind).min(range.end);
        behind = behind.max(range.end);
    }
}

impl Near {
    /// Where the end belongs when that is not where its mark is, going by the `found` places of all marks.
    fn place(&self, reader: &mut Reader, runs: &mut Runs, marks: &[Mark], found: &[usize]) -> Option<usize> {
        let letter = found[self.letter];
        let is_there = marks[self.letter].start < marks[self.letter].end;
        match self.what {
            Kind::Blank(behind) if is_there && !on_one_line(reader, runs, found[self.end], letter) => {
                let mut blanks = |place: &dyn Fn(usize) -> Option<usize>| {
                    let is_blank = |&i: &usize| place(i).is_some_and(|at| matches!(reader.byte(at), b' ' | b'\t'));
                    (0..behind.unsigned_abs()).take_while(is_blank).count()
                };
                Some(if behind > 0 {
                    letter + blanks(&|i| Some(letter + i))
                } else {
                    letter - blanks(&|i| letter.checked_sub(i + 1))
                })
            }
            Kind::Blank(_) => {
                // The mark holds all that came beside the blank, too, and maybe one like it at each end.
                let (start, end) = (marks[self.end].start as usize, marks[self.end].end as usize);
                let is_first = start < end && reader.byte(start) == self.own;
                let is_last = start < end && reader.byte(end - 1) == self.own;
                match self.end % 2 {
                    0 if is_last => Some(end - 1),
                    1 if is_first => Some(start + 1),
                    _ => None,
                }
            }
            Kind::Break(_) if !is_there => None,
            // The next line came to this one, and what is between them took the place of the break.
            Kind::Break(Some(next)) if on_one_line(reader, runs, found[next], letter) => {
                (self.end % 2 == 1).then_some(found[next])
            }
            Kind::Break(_) => {
                let end = line_end(reader, runs, letter, reader.len());
                let is_two = end > letter && reader.byte(end) == b'\n' && reader.byte(end - 1) == b'\r';
                Some(if self.end % 2 == 1 { (end + 1).min(reader.len()) } else { end - usize::from(is_two) })
            }
        }
    }
}

/// Whether an operator, a comma or an opening bracket stands right before `at`, and right behind it neither a blank nor
/// a closing bracket. Whoever types there goes on in front of that, also when blanks come between the two. The `++` or
/// `--` behind a value is a part of it.
fn is_behind_operator(text: &mut Reader, at: usize) -> bool {
    at > 0
        && at < text.len()
        && b"=+-*/%<>&|^~!?:,;({[".contains(&text.byte(at - 1))
        && !(at > 2
            && matches!(text.byte(at - 1), b'+' | b'-')
            && text.byte(at - 1) == text.byte(at - 2)
            && matches!(text.byte(at - 3), b')' | b']' | b'_' | b'$' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | 0x80..))
        && !matches!(text.byte(at), b' ' | b'\t' | b'\r' | b'\n' | b')' | b']' | b'}')
}

/// Finds places in what took the place of other text.
struct Replaced<'a> {
    // Those that end before the last place are gone, and this is how much longer they made the text.
    moves: &'a [Moved],
    longer: isize,
    last: usize,
}

impl Replaced<'_> {
    /// Where a place whose character went away is now, for ascending ones.
    fn place(&mut self, at: usize) -> usize {
        debug_assert!(self.last <= at, "places must ascend");
        self.last = at;
        while let Some((c, rest)) = self.moves.split_first().filter(|(c, _)| c.at + c.removed < at) {
            self.longer += c.inserted as isize - c.removed as isize;
            self.moves = rest;
        }
        let Some(c) = self.moves.first().filter(|c| c.at <= at) else { return at.wrapping_add_signed(self.longer) };
        let (start, off) = (c.at.wrapping_add_signed(self.longer), at - c.at);
        // At the end, or in the part there that is as it was, it stays there, and else as far from the start.
        if off >= c.removed - c.tail {
            start + c.inserted - (c.removed - off)
        } else {
            start + off.min(c.inserted - c.tail)
        }
    }
}

/// Where the character at `at` ends.
fn char_end(text: &mut Reader, at: usize) -> usize {
    let end = at + 1;
    (end..text.len()).find(|&end| text.byte(end) & 0xC0 != 0x80).unwrap_or(text.len())
}

/// Whether there is no line break between two places.
fn on_one_line(text: &mut Reader, runs: &mut Runs, a: usize, b: usize) -> bool {
    line_end(text, runs, a.min(b), a.max(b)) == a.max(b)
}

/// The next line break from `at` on, or `end`. The ends of many selections may be on one long line.
fn line_end(text: &mut Reader, runs: &mut Runs, at: usize, end: usize) -> usize {
    runs.end(at, end, |at| text.byte(at) != b'\n')
}

/// The character at an end of what is selected, on its inner side. A blank and a line break are characters, too.
fn within(text: &mut Reader, at: usize, starts: bool) -> Range<usize> {
    if starts { at..char_end(text, at) } else { text.boundary(at.saturating_sub(1))..at }
}

/// The character a cursor belongs to: the one it touches, else the one before it on its line, else the next one there,
/// else the break of the line.
fn beside(text: &mut Reader, at: usize, starts: bool) -> (Range<usize>, Side) {
    let (from, to) = (text.boundary(at.saturating_sub(MAX_REACH)), text.boundary((at + MAX_REACH).min(text.len())));
    let last = (from..at).rev().find(|&at| !is_blank(text.byte(at))).filter(|&at| text.byte(at) != b'\n');
    let last = last.map(|last| text.boundary(last)..last + 1);
    let next = (at..to).find(|&at| !is_blank(text.byte(at))).filter(|&at| text.byte(at) != b'\n');
    let next = next.map(|next| next..char_end(text, next));
    let touches_last = last.as_ref().is_some_and(|range| range.end == at);
    let touches_next = next.as_ref().is_some_and(|range| range.start == at);
    match (last, next) {
        (_, Some(next)) if touches_next && (starts || !touches_last) => (next, Side::Before),
        (Some(last), _) => (last, Side::Behind),
        (None, Some(next)) => (next, Side::Before),
        (None, None) => text.line(at).1.map_or((at..at, Side::Last), |next| (at..next, Side::Before)),
    }
}

/// Moves the marks along with changes that are known one by one, so that nothing has to be looked for. `text` is that
/// after them.
pub(crate) fn follow(text: &Text, changes: &[Moved], marks: &mut [Mark]) {
    carry(marks, changes);
    settle(text, marks, changes);
}

/// Where marks start and end, ascending.
fn edges(marks: &[Mark]) -> Vec<u32> {
    let mut edges: Vec<u32> = marks.iter().flat_map(|m| [m.start, m.end]).collect();
    by_key(&mut edges, |&edge| u64::from(edge));
    edges
}

fn touches(edges: &[u32], range: Range<usize>) -> bool {
    let next = edges.partition_point(|&edge| (edge as usize) < range.start);
    edges.get(next).is_some_and(|&edge| edge as usize <= range.end)
}

/// Puts moved marks in order, and none inside a line break.
fn settle(text: &Text, marks: &mut [Mark], moves: &[Moved]) {
    keep_breaks_whole(text, marks, moves);
    by_key(marks, |mark| u64::from(mark.start));
}

/// An edit may bring a `\r` and a `\n` together, or take one away; no mark starts or ends between the two.
fn keep_breaks_whole(text: &Text, marks: &mut [Mark], moves: &[Moved]) {
    // The places are looked at in order.
    let mut reader = Reader::new(text);
    let mut between = Vec::new();
    let mut longer = 0isize;
    for c in moves {
        let at = c.at.wrapping_add_signed(longer);
        longer += c.inserted as isize - c.removed as isize;
        let places = [at, at + c.head, at + c.inserted - c.tail, at + c.inserted];
        let mut splits = |at: usize| at > 0 && reader.byte(at) == b'\n' && reader.byte(at - 1) == b'\r';
        between.extend(places.into_iter().filter(|&place| splits(place)).map(|place| place as u32));
    }
    if between.is_empty() {
        return;
    }
    for mark in marks {
        let filled = mark.start < mark.end;
        for edge in [&mut mark.start, &mut mark.end] {
            if between.binary_search(edge).is_ok() {
                *edge -= 1;
                // It has a `\r` more now, or one less.
                mark.changed |= filled;
            }
        }
    }
}

/// One change with its texts.
struct Part {
    at: usize,
    // Empty when it is not known.
    old: String,
    new_at: usize,
    new: String,
}

impl Part {
    /// `longer` is how much longer the changes before it made the text.
    fn new(text: &Text, change: &Moved, longer: isize, old: String) -> Self {
        let new_at = change.at.wrapping_add_signed(longer);
        Self { at: change.at, old, new_at, new: text.slice(new_at..new_at + change.inserted) }
    }

    /// Whether it starts and ends where a line does. That is so before the edit when it is after it. `text` is read by
    /// its bytes, as there may be a change on each of very many lines.
    fn on_lines(&self, text: &mut Reader) -> (bool, bool) {
        let end = self.new_at + self.new.len();
        let starts = self.new_at == 0 || text.byte(self.new_at - 1) == b'\n';
        let ends = match text.byte(end) {
            b'\n' => end == 0 || text.byte(end - 1) != b'\r',
            b'\r' => text.byte(end + 1) == b'\n',
            _ => end == text.len(),
        };
        (starts, ends)
    }

    /// Whether `own`, one of its texts, may hold a whole line.
    fn has_line(&self, text: &mut Reader, own: &str) -> bool {
        own.contains('\n') || !own.is_empty() && self.on_lines(text) == (true, true)
    }
}

/// The lines of a text with their breaks, as ranges.
fn lines_of(text: &str) -> Vec<Range<usize>> {
    let mut at = 0;
    let line = |line: &str| {
        at += line.len();
        at - line.len()..at
    };
    text.split_inclusive('\n').map(line).collect()
}

fn without_break(line: &str) -> &str {
    line.strip_suffix('\n').map_or(line, |line| line.strip_suffix('\r').unwrap_or(line))
}

fn hash(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xCBF2_9CE4_8422_2325, hashed)
}

struct Finder<'a> {
    edges: &'a [u32],
    search: Search,
    // What is left of the time for large blocks of lines with little in common.
    tries: usize,
    // One for lines matched without blanks, and one more for those matched by letters.
    levels: usize,
    moves: Vec<Moved>,
    // Where lines that stayed are before the edit and after it.
    kept: Vec<(Range<usize>, Range<usize>)>,
    // The last block that had too little in common, before the edit and after it.
    unlike: Option<(Range<usize>, Range<usize>)>,
    cursors: bool,
}

/// A number for the letters and digits of a line, whatever their case.
fn letters(line: &str) -> u64 {
    hash(line.bytes().filter(|b| b.is_ascii_alphanumeric() || !b.is_ascii()).map(|b| b.to_ascii_lowercase()))
}

impl Finder<'_> {
    fn lines(&mut self, part: &Part) {
        let (mut a, mut b) = (lines_of(&part.old), lines_of(&part.new));
        self.levels = if part.old.len().max(part.new.len()) > MAX_MATCHED { 1 } else { 2 };
        // Blanks before the text that goes on behind the change are no line of it.
        let blanks = |text: &str, lines: &mut Vec<Range<usize>>| {
            let is_start = |line: &mut Range<usize>| text[line.clone()].bytes().all(|b| matches!(b, b' ' | b'\t'));
            lines.pop_if(is_start).unwrap_or(text.len()..text.len())
        };
        let ends_line = |text: &str, lines: &[Range<usize>]| {
            lines
                .last()
                .is_none_or(|last| text[last.clone()].trim_end_matches([' ', '\t']).is_empty() || text.ends_with('\n'))
        };
        let mut rest = None;
        if ends_line(&part.old, &a) && ends_line(&part.new, &b) {
            rest = Some((blanks(&part.old, &mut a), blanks(&part.new, &mut b)));
        }
        self.matched(part, 0, &a, &b, 0);
        if let Some((a, b)) = rest
            && part.old[a.clone()] != part.new[b.clone()]
        {
            self.moves.push(Moved::between(part.at + a.start, &part.old[a], &part.new[b]));
        }
    }

    /// `at` is where the lines `a` are in the old text, or would be.
    fn matched(&mut self, part: &Part, at: usize, a: &[Range<usize>], b: &[Range<usize>], level: usize) {
        if a.is_empty() || b.is_empty() || level == self.levels {
            return self.in_order(part, at, a, b);
        }
        // Lines that were split or joined have the same letters as only one of them.
        if level == 1 && a.len() != b.len() && self.as_one(part, a, b) {
            return;
        }
        let blocks = if level == 0 {
            let lines = |text: &str, lines: &[Range<usize>]| {
                let mut found = Lines::with_capacity(lines.len());
                lines.iter().for_each(|line| found.push(text[line.clone()].bytes()));
                found
            };
            paired(&lines(&part.old, a), &lines(&part.new, b), &mut self.tries)
        } else {
            let keys = |text: &str, lines: &[Range<usize>]| {
                lines.iter().map(|l| letters(&text[l.clone()])).collect::<Vec<_>>()
            };
            let mut blocks = Blocks(Vec::new());
            aligned(&keys(&part.old, a), &keys(&part.new, b), &mut blocks, &mut self.tries);
            blocks.0
        };
        let (mut i, mut j) = (0, 0);
        for block in blocks {
            self.same(part, &a[i..block.a.0], &b[j..block.b.0]);
            let at = a.get(block.a.0).map_or(a[a.len() - 1].end, |line| line.start);
            self.matched(part, at, &a[block.a.0..block.a.1], &b[block.b.0..block.b.1], level + 1);
            (i, j) = (block.a.1, block.b.1);
        }
        self.same(part, &a[i..], &b[j..]);
    }

    fn same(&mut self, part: &Part, a: &[Range<usize>], b: &[Range<usize>]) {
        for (a, b) in a.iter().zip(b) {
            if without_break(&part.old[a.clone()]) == without_break(&part.new[b.clone()]) {
                let (old, new) = (part.at + a.start..part.at + a.end, part.new_at + b.start..part.new_at + b.end);
                match self.kept.last_mut() {
                    Some(last) if last.0.end == old.start && last.1.end == new.start => {
                        (last.0.end, last.1.end) = (old.end, new.end);
                    }
                    _ => self.kept.push((old, new)),
                }
            }
            self.words(part.at + a.start, &part.old[a.clone()], &part.new[b.clone()], true);
        }
    }

    /// Compares lines by words across their breaks, unless they are too long or have little in common.
    fn as_one(&mut self, part: &Part, a: &[Range<usize>], b: &[Range<usize>]) -> bool {
        let most = if a.len().min(b.len()) == 1 { MAX_LINE } else { MAX_BLOCK };
        let (a, b) = (all(a), all(b));
        let places = (part.at + a.start..part.at + a.end, part.new_at + b.start..part.new_at + b.end);
        if a.len().max(b.len()) > most || self.unlike.as_ref() == Some(&places) {
            return false;
        }
        let alike = self.noted(places.0.start, &part.old[a], &part.new[b], false);
        self.unlike = (!alike).then_some(places);
        alike
    }

    /// Lines without a match.
    fn in_order(&mut self, part: &Part, at: usize, a: &[Range<usize>], b: &[Range<usize>]) {
        if a.is_empty() {
            return self.moves.push(Moved::new(part.at + at, 0, all(b).len()));
        }
        let (a_all, b_all) = (all(a), all(b));
        if a.len() != b.len() && !b.is_empty() && a_all.len().max(b_all.len()) <= MAX_BLOCK {
            if !self.as_one(part, a, b) {
                self.moves.push(Moved::new(part.at + a_all.start, a_all.len(), b_all.len()));
            }
            return;
        }
        let paired = a.len().min(b.len());
        for (a_line, b_line) in a.iter().zip(b) {
            let (old, new) = (&part.old[a_line.clone()], &part.new[b_line.clone()]);
            self.words(part.at + a_line.start, old, new, a.len() == b.len());
        }
        let (a_rest, b_rest) = (all(&a[paired..]), all(&b[paired..]));
        if !a_rest.is_empty() || !b_rest.is_empty() {
            let at = if a_rest.is_empty() { a_all.end } else { a_rest.start };
            self.moves.push(Moved::new(part.at + at, a_rest.len(), b_rest.len()));
        }
    }

    /// Notes what differs between a text at `at` and the one that took its place: all of it when they have little in
    /// common, unless `any` likeness will do.
    fn words(&mut self, at: usize, old: &str, new: &str, any: bool) {
        if !self.noted(at, old, new, any) {
            self.moves.push(Moved::new(at, old.len(), new.len()));
        }
    }

    /// The same, but notes nothing and says no when they have too little in common.
    #[must_use]
    fn noted(&mut self, at: usize, old: &str, new: &str, any: bool) -> bool {
        if old == new {
            return true;
        }
        let whole = Moved::between(at, old, new);
        let comparable = old.len() <= MAX_LINE && new.len() <= MAX_LINE;
        if !comparable || !touches(self.edges, at..at + old.len()) {
            self.moves.push(whole);
            return true;
        }
        let (a, b) = (words(old, 0, self.cursors, self.cursors), words(new, 0, self.cursors, self.cursors));
        let Some(blocks) = compare(&mut self.search, &a.hashes, &b.hashes) else {
            if any {
                self.moves.push(whole);
            }
            return any;
        };
        if !any && !is_likely((old, &a), (new, &b), &blocks) {
            return false;
        }
        if self.cursors {
            self.word_by_word(at, (old, &a), (new, &b), &blocks);
            return true;
        }
        for mut block in blocks {
            // Blanks at either end go with the blanks in their place, if there are any, and the rest with the rest.
            let count = |block: &Block| (block.a.1 - block.a.0, block.b.1 - block.b.0);
            let mut pieces = Vec::with_capacity(3);
            let (more_a, more_b) = count(&block);
            let first = (more_a > 1 && a.is_blank(block.a.0), more_b > 1 && b.is_blank(block.b.0));
            if (first.0 || first.1) && more_a > 0 && more_b > 0 {
                let split = (block.a.0 + usize::from(first.0), block.b.0 + usize::from(first.1));
                pieces.push(Block { a: (block.a.0, split.0), b: (block.b.0, split.1) });
                (block.a.0, block.b.0) = split;
            }
            let (more_a, more_b) = count(&block);
            let last = (more_a > 1 && a.is_blank(block.a.1 - 1), more_b > 1 && b.is_blank(block.b.1 - 1));
            let mut end = None;
            if (last.0 || last.1) && more_a > 0 && more_b > 0 {
                let split = (block.a.1 - usize::from(last.0), block.b.1 - usize::from(last.1));
                end = Some(Block { a: (split.0, block.a.1), b: (split.1, block.b.1) });
                (block.a.1, block.b.1) = split;
            }
            pieces.push(block);
            pieces.extend(end);
            for piece in pieces {
                let (a, b) = (a.range(piece.a, old.len()), b.range(piece.b, new.len()));
                if old[a.clone()] != new[b.clone()] {
                    self.moves.push(Moved::between(at + a.start, &old[a], &new[b]));
                }
            }
        }
        true
    }

    /// Notes what is not in common of words without the blanks between them, and those by themselves. As many words
    /// that took the place of others go one by one.
    fn word_by_word(&mut self, at: usize, (old, a): (&str, &Words), (new, b): (&str, &Words), blocks: &[Block]) {
        let mut pairs = Vec::new();
        let (mut i, mut j) = (0, 0);
        // The same but for the case of its letters, or another quote.
        let alike = |i: usize, j: usize| {
            let (one, other) = (&old[a.range((i, i + 1), old.len())], &new[b.range((j, j + 1), new.len())]);
            one.eq_ignore_ascii_case(other) || [one, other].iter().all(|word| matches!(*word, "'" | "\"" | "`"))
        };
        let end = Block { a: (a.hashes.len(), a.hashes.len()), b: (b.hashes.len(), b.hashes.len()) };
        for block in blocks.iter().chain([&end]) {
            pairs.extend((i..block.a.0).zip(j..block.b.0).map(|(i, j)| ((i, i + 1), (j, j + 1))));
            (i, j) = (block.a.0, block.b.0);
            // Where one side has more, what is alike at either end is not part of the rest.
            let is_same_count = |i: usize, j: usize| block.a.1 - i == block.b.1 - j;
            while i < block.a.1 && j < block.b.1 && (is_same_count(i, j) || alike(i, j)) {
                pairs.push(((i, i + 1), (j, j + 1)));
                (i, j) = (i + 1, j + 1);
            }
            let left = (block.a.1 - i).min(block.b.1 - j);
            let last = (0..left).take_while(|n| alike(block.a.1 - 1 - n, block.b.1 - 1 - n)).count();
            let (a_end, b_end) = (block.a.1 - last, block.b.1 - last);
            if i < a_end && j < b_end {
                pairs.push(((i, a_end), (j, b_end)));
            }
            pairs.extend((0..last).map(|n| ((a_end + n, a_end + n + 1), (b_end + n, b_end + n + 1))));
            (i, j) = (block.a.1, block.b.1);
        }
        let mut from = (0, 0);
        let mut note = |a: Range<usize>, b: Range<usize>| {
            if old[a.clone()] != new[b.clone()] {
                self.moves.push(Moved::between(at + a.start, &old[a], &new[b]));
            }
        };
        for (one, other) in pairs {
            let (one, other) = (a.range(one, old.len()), b.range(other, new.len()));
            note(from.0..one.start, from.1..other.start);
            from = (one.end, other.end);
            note(one, other);
        }
        note(from.0..old.len(), from.1..new.len());
    }
}

/// From the first of these lines to the last.
fn all(lines: &[Range<usize>]) -> Range<usize> {
    lines.first().map_or(0..0, |first| first.start..lines[lines.len() - 1].end)
}

/// Whether what is not in `blocks`, the changes from `a` to `b`, was once the same text: a good part of the
/// shorter one, and not strewn about.
fn is_likely((old, a): (&str, &Words), (new, b): (&str, &Words), blocks: &[Block]) -> bool {
    let letters = |text: &str| text.bytes().filter(|b| b.is_ascii_alphanumeric() || !b.is_ascii()).count();
    let (mut same, mut from, mut a_span, mut b_span) = (0, (0, 0), None, None);
    let end = Block { a: (a.hashes.len(), 0), b: (b.hashes.len(), 0) };
    for block in blocks.iter().chain([&end]) {
        let (a_range, b_range) = (a.range((from.0, block.a.0), old.len()), b.range((from.1, block.b.0), new.len()));
        let count = letters(&old[a_range.clone()]);
        if count > 0 {
            same += count;
            a_span = Some(a_span.map_or(a_range.start, |(start, _)| start)).map(|start| (start, a_range.end));
            b_span = Some(b_span.map_or(b_range.start, |(start, _)| start)).map(|start| (start, b_range.end));
        }
        from = (block.a.1, block.b.1);
    }
    let within = |text: &str, span: Option<(usize, usize)>| span.map_or(0, |(start, end)| letters(&text[start..end]));
    if same < MIN_LETTERS {
        return !a.has_little_in_common(b, blocks);
    }
    same * 3 >= letters(old).min(letters(new)) && same * 2 >= within(old, a_span).max(within(new, b_span))
}

/// A line one of the texts has and the other does not have at that place.
struct Line<'a> {
    // The change it is in.
    part: usize,
    at: usize,
    // With its break.
    text: &'a str,
}

/// Lines that went away in one place and came in another.
struct Elsewhere<'a> {
    old: Vec<Line<'a>>,
    new: Vec<Line<'a>>,
    // For each old line, the new one and the number of the block it moved with.
    to: Vec<Option<(usize, usize)>>,
}

impl<'a> Elsewhere<'a> {
    /// Nothing when no line can have moved.
    fn new(text: &mut Reader, parts: &[&'a Part], kept: &[(Range<usize>, Range<usize>)]) -> Option<Self> {
        let mut found = Self { old: Vec::new(), new: Vec::new(), to: Vec::new() };
        for part in parts {
            found.add(text, part, kept);
        }
        if found.old.is_empty() || found.new.is_empty() {
            return None;
        }
        found.to = vec![None; found.old.len()];
        found.pair();
        Some(found)
    }

    /// Adds the whole lines of a change that did not stay.
    fn add(&mut self, text: &mut Reader, part: &'a Part, kept: &[(Range<usize>, Range<usize>)]) {
        let (starts, ends) = part.on_lines(text);
        let is_whole = |all: &str, line: &Range<usize>| {
            (line.start > 0 || starts) && (line.end < all.len() || all.ends_with('\n') || ends)
        };
        let old = lines_of(&part.old).into_iter().filter(|line| {
            let at = part.at + line.start;
            is_whole(&part.old, line)
                && kept.get(kept.partition_point(|k| k.0.end <= at)).is_none_or(|k| k.0.start > at)
        });
        self.old.extend(old.map(|l| Line { part: part.at, at: part.at + l.start, text: &part.old[l] }));
        let new = lines_of(&part.new).into_iter().filter(|line| {
            let at = part.new_at + line.start;
            is_whole(&part.new, line)
                && kept.get(kept.partition_point(|k| k.1.end <= at)).is_none_or(|k| k.1.start > at)
        });
        self.new.extend(new.map(|l| Line { part: part.at, at: part.new_at + l.start, text: &part.new[l] }));
    }

    /// Finds the lines that are in each list once, and goes on from there while the lines beside them are the same.
    fn pair(&mut self) {
        let mut once: HashMap<&str, (usize, usize, usize, usize)> = HashMap::new();
        for (i, line) in self.old.iter().enumerate() {
            let seen = once.entry(without_break(line.text)).or_default();
            (seen.0, seen.1) = (seen.0 + 1, i);
        }
        for (j, line) in self.new.iter().enumerate() {
            if let Some(seen) = once.get_mut(without_break(line.text)) {
                (seen.2, seen.3) = (seen.2 + 1, j);
            }
        }
        let mut taken = vec![false; self.new.len()];
        for i in 0..self.old.len() {
            let own = without_break(self.old[i].text);
            let &(1, _, 1, j) = &once[own] else { continue };
            // A lone bracket is another one unless it is near.
            let telling = |c: char| c.is_alphanumeric() || !c.is_whitespace() && self.old[i].part == self.new[j].part;
            if self.to[i].is_some() || taken[j] || !own.contains(telling) {
                continue;
            }
            self.to[i] = Some((j, i));
            taken[j] = true;
            let (mut up, mut down) = (1, 1);
            while up <= i.min(j) && !taken[j - up] && self.to[i - up].is_none() && self.go_on(i - up, j - up) {
                self.to[i - up] = Some((j - up, i));
                taken[j - up] = true;
                up += 1;
            }
            while i + down < self.old.len()
                && j + down < self.new.len()
                && !taken[j + down]
                && self.to[i + down].is_none()
                && self.go_on(i + down - 1, j + down - 1)
                && without_break(self.old[i + down].text) == without_break(self.new[j + down].text)
            {
                self.to[i + down] = Some((j + down, i));
                taken[j + down] = true;
                down += 1;
            }
        }
    }

    /// Whether two lines are the same with their breaks, and the next ones in the lists follow on them in the texts.
    fn go_on(&self, i: usize, j: usize) -> bool {
        let follows = |lines: &[Line], i: usize| lines[i].at + lines[i].text.len() == lines[i + 1].at;
        self.old[i].text == self.new[j].text && follows(&self.old, i) && follows(&self.new, j)
    }

    /// The mark at its text, when all lines it is on moved together.
    fn find(&self, mark: &Mark) -> Option<Mark> {
        let (start, end) = (mark.start as usize, mark.end as usize);
        let first = self.old.partition_point(|line| line.at <= start).checked_sub(1)?;
        let last = self.old.partition_point(|line| line.at < end).checked_sub(1)?.max(first);
        let ((from, block), (to, other)) = (self.to[first]?, self.to[last]?);
        let (first, last, from, to) = (&self.old[first], &self.old[last], &self.new[from], &self.new[to]);
        if block != other || start > first.at + without_break(first.text).len() || end > last.at + last.text.len() {
            return None;
        }
        let with_break = end > last.at + without_break(last.text).len();
        let new_end = to.at + if with_break { to.text.len() } else { end - last.at };
        let changed = mark.changed || with_break && last.text != to.text;
        Some(Mark { start: (from.at + start - first.at) as u32, end: new_end as u32, changed, ..*mark })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    /// What lies between the ends of a selection that went to other places is not looked at in a large text, and a large
    /// change is not read for the ranges in it.
    #[test]
    fn ranges_in_a_large_text_go_by_their_place() {
        let selected = |old: &str, new: &str, anchor: usize, head: usize| {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            doc.select(&[Selection { anchor, head }]);
            doc.reload(new.as_bytes(), 0).unwrap();
            assert_eq!(doc.text().to_string(), new);
            let found = doc.selections()[0];
            doc.undo();
            assert_eq!((doc.text().to_string().as_str(), doc.selections()), (old, &[Selection { anchor, head }][..]));
            found
        };
        let filler = "a line that stays as it is\n".repeat(MAX_KEPT / 27 + 1);
        for start in ["", &filler] {
            let (old, new) = (format!("{start}a1\nb2\nc3\nd4\n"), format!("{start}b2\na1\nd4\nc3\n"));
            let at = old.len() - 9;
            let found = selected(&old, &new, at, at + 5);
            assert_eq!(&new[found.range()], if start.is_empty() { "b2\n" } else { "b2\na1\nd4\nc3" });
        }
        // The cursor goes with its line, whose letters are there once.
        for count in [1000, MAX_READ / 16] {
            let (old, new) = ("some old line ;\n".repeat(count), "other text, 1\n".repeat(count));
            let (old, new) = (format!("{old}The Word of it;\n{old}"), format!("{new}{new}the word of it\n"));
            let at = old.find("Word").unwrap() + 2;
            let found = selected(&old, &new, at, at).head;
            let there = new.find("word").unwrap() + 2;
            assert_eq!(found, if count > 1000 { at } else { there });
        }
    }

    #[test]
    fn a_part_is_on_lines_where_the_text_says_so() {
        for whole in ["", "a", "a\nb", "a\r\nb\r\n", "\r\r\n\n\r", "é\n\ré\r\n\n"] {
            let text = Text::new(whole);
            let places = || (0..=whole.len()).filter(|&at| whole.is_char_boundary(at));
            for (start, end) in places().flat_map(|start| places().map(move |end| (start, end))).filter(|(a, b)| a <= b)
            {
                let part = Part::new(&text, &Moved::new(start, 0, end - start), 0, String::new());
                let starts = text.line_start(text.line_of(start)) == start;
                let wanted = (starts, text.line_end(text.line_of(end)) == end);
                assert_eq!(part.on_lines(&mut Reader::new(&text)), wanted, "{whole:?} from {start} to {end}");
            }
        }
    }
}
