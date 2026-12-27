//! Keeps text from elsewhere out of what is selected. An edit may move lines out of a selection or into it, and with
//! an end that went along everything in between would be selected.
//!
//! Text that an edit left alone is known by its place, and the lines it put in are looked up in the text before it.

use crate::changes::{hashed, is_blank};
use crate::cluster;
use crate::journey::MAX_MATCHED;
use crate::marks::Moved;
use crate::reader::{Reader, Runs};
use crate::text::Text;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// Longer lines are not looked up.
const MAX_LINE: usize = 4096;

/// How many selections that lost some of their text are looked for as a whole.
const MAX_LOST: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// It was selected.
    Own,
    /// It was there and not selected.
    Foreign,
    /// Blanks that were there and not selected, of which one is like another.
    Blank,
    New,
}

/// A line that the edit put text in.
struct Line {
    at: usize,
    // Which of `Known::places` it has.
    places: usize,
    has_letters: bool,
}

/// A line that the text before the edit has once, and one like it that the edit put text in.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Same {
    old: u32,
    old_end: u32,
    new: u32,
}

/// What the edit put in that the text before it had in other places.
#[derive(Default)]
struct Known {
    lines: Vec<Line>,
    // Where the text before the edit has lines with the same letters and signs.
    places: Vec<Vec<u32>>,
    // Words on other lines that each text has once, with where the one before the edit has them.
    words: Vec<(Range<usize>, usize)>,
    // By where they were.
    same: Vec<Same>,
}

/// A change with its place in the text after the edit.
#[derive(Clone, Copy)]
struct Put {
    at: usize,
    removed: usize,
    // Whether there was a line break in what it took away.
    breaks: bool,
    new_at: usize,
    inserted: usize,
}

impl Put {
    fn without(self, head: usize, tail: usize) -> Self {
        let (at, new_at) = (self.at + head, self.new_at + head);
        Self { at, new_at, removed: self.removed - head - tail, inserted: self.inserted - head - tail, ..self }
    }
}

pub(crate) struct Held<'a> {
    old: Reader<'a>,
    new: Reader<'a>,
    before: &'a Text,
    text: &'a Text,
    // Which of its lines have nothing from before.
    nobodys: Runs,
    // Where its lines start.
    starts: Vec<u32>,
    puts: Vec<Put>,
    // Whether a line may be in another place.
    moves: bool,
    // How many more may be looked for as a whole.
    lost: usize,
    // Only looked up when it is needed.
    known: Option<Rc<Known>>,
}

fn is_letter(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || !byte.is_ascii()
}

/// A number for what is on a line but for its blanks, and whether there are letters or digits in it. None for a blank
/// one.
fn solid(line: impl Iterator<Item = u8>) -> Option<(u64, bool)> {
    let (mut number, mut has_letters, mut is_empty) = (0xCBF2_9CE4_8422_2325, false, true);
    for byte in line.filter(|&b| !is_blank(b) && b != b'\n') {
        number = hashed(number, byte);
        has_letters |= is_letter(byte);
        is_empty = false;
    }
    (!is_empty).then_some((number, has_letters))
}

/// Calls `take` with the place and the text of every line. The place is with its break.
fn each_line(text: &Text, mut take: impl FnMut(Range<usize>, &str)) {
    let (mut lines, mut line) = (text.lines_from(0), String::new());
    loop {
        let at = lines.offset();
        if !lines.next_into(&mut line) {
            break;
        }
        take(at..lines.offset(), &line);
    }
}

/// Calls `take` with the place and the number of every word of a line at `at`, if it has a letter.
fn each_word(line: impl Iterator<Item = u8>, at: usize, mut take: impl FnMut(Range<usize>, u64)) {
    let mut word: Option<(usize, u64, bool)> = None;
    for (at, byte) in (at..).zip(line.chain([b'\n'])) {
        if is_letter(byte) || byte == b'_' {
            let (_, number, has_letter) = word.get_or_insert((at, 0xCBF2_9CE4_8422_2325, false));
            *number = hashed(*number, byte);
            *has_letter |= !byte.is_ascii_digit();
        } else if let Some((start, number, true)) = word.take() {
            take(start..at, number);
        }
    }
}

impl<'a> Held<'a> {
    /// `moves` lead from the text `before` the edit to `text`. `ends` are where selections started and ended, in order.
    pub(crate) fn new(before: &'a Text, text: &'a Text, moves: &[Moved], ends: impl Iterator<Item = usize>) -> Self {
        let (mut old, mut new) = (Reader::new(before), Reader::new(text));
        let (mut puts, mut ends, mut longer) = (Vec::with_capacity(moves.len()), ends.peekable(), 0isize);
        for c in moves {
            let new_at = c.at.wrapping_add_signed(longer);
            longer += c.inserted as isize - c.removed as isize;
            while ends.next_if(|&at| at <= c.at).is_some() {}
            let all = Put { at: c.at, removed: c.removed, new_at, inserted: c.inserted, breaks: false };
            let is_split = ends.peek().is_some_and(|&at| at < c.at + c.removed);
            compared(&mut old, &mut new, all, is_split, &mut puts);
        }
        puts.retain(|c| c.removed + c.inserted > 0);
        for c in &mut puts {
            c.breaks = (c.at..c.at + c.removed).any(|at| old.byte(at) == b'\n');
        }
        let moves = puts.len() > 1
            || puts.iter().any(|c| c.breaks || (c.new_at..c.new_at + c.inserted).any(|at| new.byte(at) == b'\n'));
        let mut starts = vec![0];
        let mut at = 0;
        for piece in text.chunks() {
            starts.extend(piece.match_indices('\n').map(|(i, _)| (at + i + 1) as u32));
            at += piece.len();
        }
        Self { old, new, before, text, nobodys: Runs::of(16), starts, puts, moves, lost: MAX_LOST, known: None }
    }

    /// The line at a place in the text after the edit, with its break.
    fn line_at(&self, at: usize) -> Range<usize> {
        let next = self.starts.partition_point(|&start| start as usize <= at);
        self.starts[next - 1] as usize..self.starts.get(next).map_or(self.text.len(), |&start| start as usize)
    }

    /// Takes what was selected, with where it starts and ends now. Those places become the ends of the part at its
    /// start that stayed together, or of the one at its end when nothing of it is at the start.
    pub(crate) fn keep<'b>(&mut self, selections: impl Iterator<Item = (Range<usize>, &'b mut [usize; 2])>) {
        for (own, ends) in selections.filter(|(own, _)| !own.is_empty()) {
            let mut is_mixed = self.is_mixed(&own, *ends);
            if let Some(moved) = self.followed(&own, *ends, is_mixed) {
                *ends = moved;
                is_mixed = self.is_mixed(&own, *ends);
            }
            let [start, end] = *ends;
            let part = if is_mixed {
                Some(self.part(&own, start, end).unwrap_or(start..start))
            } else if has_text(&mut self.new, start..end) {
                None
            } else {
                self.left(&own)
            };
            if let Some(part) = part {
                let from = cluster::edge(self.text, &mut self.new, part.start, true);
                *ends = [from, cluster::edge(self.text, &mut self.new, part.end, true).max(from)];
            }
            if let Some([start, end]) = self.whole(&own, *ends) {
                let at_edge = |(at, ends)| cluster::edge(self.text, &mut self.new, at, ends);
                *ends = [(start, false), (end, true)].map(at_edge);
            }
        }
    }

    /// Where all of what was selected is, when some of it is not between its ends though it stayed together about where
    /// it was. A line that was split may have parts that look like other lines.
    fn whole(&mut self, own: &Range<usize>, [start, end]: [usize; 2]) -> Option<[usize; 2]> {
        let (from, to) = trimmed(&mut self.old, own.clone());
        if to - from > MAX_LINE || self.lost == 0 {
            return None;
        }
        let solid =
            |text: &str| String::from_utf8(text.bytes().filter(|&byte| !is_out(byte)).collect()).unwrap_or_default();
        let text = solid(&self.before.slice(from..to));
        // New text may have come in between.
        let mut there = (start..end).map(|at| self.new.byte(at));
        if text.len() < 8 || text.bytes().all(|byte| there.any(|now| now == byte)) {
            return None;
        }
        self.lost -= 1;
        // Another one like it may have been there, or have come.
        let once = |all: &Text, at: usize| {
            let first = all.clamp(at.saturating_sub(MAX_LINE));
            let near = all.slice(first..all.clamp(at + 2 * MAX_LINE));
            let all = solid(&near);
            let found = all.find(&text).filter(|&found| all.rfind(&text) == Some(found))?;
            let mut places = near.bytes().enumerate().filter(|&(_, byte)| !is_out(byte)).map(|(at, _)| first + at);
            Some([places.nth(found)?, places.nth(text.len() - 2)? + 1])
        };
        let [start, end] = once(self.text, self.place(from, false)).filter(|_| once(self.before, from).is_some())?;
        // With the blanks at its start, all when it had the start of the line, and its break.
        let has_start = own.start == 0 || (own.start - 1..from).any(|at| self.old.byte(at) == b'\n');
        let blanks = if has_start { MAX_LINE } else { from - own.start };
        let is_there = |i: &usize| start > *i && is_blank(self.new.byte(start - i - 1));
        let start = start - (0..blanks).take_while(is_there).count();
        let has_break = (to..own.end).any(|at| self.old.byte(at) == b'\n');
        let next = (end..end + MAX_LINE).find(|&at| !is_blank(self.new.byte(at))).filter(|_| has_break);
        Some([start, next.filter(|&next| self.new.byte(next) == b'\n').map_or(end, |next| next + 1)])
    }

    /// Where a place in the text before the edit is now, or the start or the end of what took its place.
    fn place(&self, old: usize, ends: bool) -> usize {
        let next = self.puts.partition_point(|c| c.at + c.removed < old || ends && c.at + c.removed == old);
        let last = next.checked_sub(1).map(|last| &self.puts[last]);
        let longer = last.map_or(0, |c| (c.new_at + c.inserted) as isize - (c.at + c.removed) as isize);
        match self.puts.get(next).filter(|c| c.at <= old) {
            Some(c) => c.new_at + if ends { c.inserted } else { 0 },
            None => old.wrapping_add_signed(longer),
        }
    }

    /// Whether there is text from elsewhere between two places. They pass each other when lines change places.
    fn is_mixed(&mut self, own: &Range<usize>, [start, end]: [usize; 2]) -> bool {
        let mut is_mixed = start >= end;
        if !is_mixed {
            self.forward(start..end, own, |_, kind| {
                is_mixed = kind == Kind::Foreign;
                !is_mixed
            });
        }
        is_mixed
    }

    /// Where the ends of what was selected are when they go with their lines, if those are in other places. Some words
    /// may have been found in a line that only looks like the one they were in.
    fn followed(&mut self, own: &Range<usize>, ends: [usize; 2], is_mixed: bool) -> Option<[usize; 2]> {
        if !self.moves || !self.is_touched(own.start) && !self.is_touched(own.end - 1) {
            return None;
        }
        let known = self.known();
        let (first, last) = (self.moved(&known, own.start), self.moved(&known, own.end - 1));
        // Lines that changed places among themselves are all there still.
        let is_one = first.is_some() && first == last;
        if !is_one && !is_mixed || first.is_none() && last.is_none() {
            return None;
        }
        let start = first.map_or(ends[0], |line| self.place_in(line, own.start, true));
        let end = last.map_or(ends[1], |line| self.place_in(line, own.end, false));
        Some([(start, false), (end, true)].map(|(at, end)| cluster::edge(self.text, &mut self.new, at, end)))
    }

    /// The line at a place in the text before the edit and the same one now, when there is one and it is no copy.
    fn moved(&mut self, known: &Known, at: usize) -> Option<(Range<usize>, Range<usize>)> {
        let next = known.same.partition_point(|same| same.old as usize <= at);
        let same = &known.same[next.checked_sub(1)?];
        let old = same.old as usize..same.old_end as usize;
        let is_copied = next > 1 && known.same[next - 2].old == same.old;
        if is_copied || old.end <= at || self.stayed(old.clone(), same.new as usize) {
            return None;
        }
        Some((old, self.line_at(same.new as usize)))
    }

    /// Whether the line at a place in the text before the edit is another one now.
    fn is_touched(&self, at: usize) -> bool {
        let change = self.puts.get(self.puts.partition_point(|c| c.at + c.removed <= at));
        let (old_end, new_end) = change.map_or((self.before.len(), self.text.len()), |c| (c.at, c.new_at));
        at >= old_end || self.is_changed(self.line_at(new_end - (old_end - at)))
    }

    /// Whether the edit made a line what it is. Whole lines may have come or gone in front of it.
    fn is_changed(&self, line: Range<usize>) -> bool {
        let next = self.puts.partition_point(|c| c.new_at + c.inserted <= line.start);
        self.puts.get(next).is_some_and(|c| c.new_at < line.end)
    }

    /// Whether a line of the text before the edit is still where it was, and not at `new`.
    fn stayed(&mut self, old: Range<usize>, new: usize) -> bool {
        let there = self.first_kept(old.clone()).map(|kept| self.line_at(kept.text));
        there
            .filter(|there| there.start != new && there.len() <= MAX_LINE)
            .is_some_and(|there| solid(there.map(|at| self.new.byte(at))) == solid(old.map(|at| self.old.byte(at))))
    }

    /// Where a place in a line is in the same line now, which may have other blanks.
    fn place_in(&mut self, (old, new): (Range<usize>, Range<usize>), at: usize, starts: bool) -> usize {
        let (from, to) = trimmed(&mut self.old, old.clone());
        let (new_from, new_to) = trimmed(&mut self.new, new.clone());
        if at <= from {
            return new_from.saturating_sub(from - at).max(new.start);
        }
        if at >= to {
            let has_break = new.end > new_to && self.new.byte(new.end - 1) == b'\n';
            return match self.old.byte(at - 1) {
                b'\n' => new.end,
                _ => (new_to + at - to).min(new.end - usize::from(has_break)),
            };
        }
        // Behind as many letters and signs, and the blanks that come next.
        let mut count = (from..at).filter(|&at| !is_blank(self.old.byte(at))).count();
        let mut blanks = (from..at).rev().take_while(|&at| is_blank(self.old.byte(at))).count();
        if starts && !is_blank(self.old.byte(at)) {
            blanks = usize::MAX;
        }
        let mut now = new_from;
        while now < new_to && (count > 0 || blanks > 0 && is_blank(self.new.byte(now))) {
            match is_blank(self.new.byte(now)) {
                true if count == 0 => blanks -= 1,
                true => {}
                false => count -= 1,
            }
            now += 1;
        }
        now
    }

    fn known(&mut self) -> Rc<Known> {
        if self.known.is_none() {
            self.known = Some(Rc::new(self.look_up()));
        }
        self.known.clone().unwrap_or_default()
    }

    /// The part to be selected, of what is between two places or beside one of them when they changed sides. One that
    /// has nothing but blanks is the last choice.
    fn part(&mut self, own: &Range<usize>, start: usize, end: usize) -> Option<Range<usize>> {
        let at_start = self.at_start(own, start, end);
        if at_start.clone().is_some_and(|part| has_text(&mut self.new, part)) {
            return at_start;
        }
        let mut first = end;
        self.backward(end, own, |range, kind| {
            if kind == Kind::Own {
                first = range.start;
            }
            // There may be blank lines all the way.
            !matches!(kind, Kind::Foreign | Kind::Blank)
        });
        if has_text(&mut self.new, first..end) {
            return Some(first..end);
        }
        self.left(own).or(at_start).or(Some(first..end).filter(|part| !part.is_empty()))
    }

    /// The part with the first text that is left, wherever that is now.
    fn left(&mut self, own: &Range<usize>) -> Option<Range<usize>> {
        if !has_text(&mut self.old, own.clone()) {
            return None;
        }
        let mut at = own.start;
        while let Some(kept) = self.first_kept(at..own.end) {
            // It may be a sign in a line that is another one now.
            let part = kept.new..self.last_own(own, kept.new..self.text.len()).unwrap_or(kept.new);
            if has_text(&mut self.new, part.clone()) {
                return Some(part);
            }
            let Range { start, end } = kept.old;
            at = (start..end).find(|&at| self.old.byte(at) == b'\n').map_or(end, |at| at + 1);
        }
        let from = self.first_moved(own)?;
        Some(from..self.last_own(own, from..self.text.len())?)
    }

    /// The part at its start.
    fn at_start(&mut self, own: &Range<usize>, start: usize, end: usize) -> Option<Range<usize>> {
        let ahead = if start < end { end } else { self.text.len() };
        // Replaced text at the start stays, as it does when nothing else came. When nothing is left, there may be very
        // much new text behind it.
        let mut is_there = start < end;
        if !is_there {
            self.forward(start..ahead, own, |_, kind| {
                is_there = kind == Kind::Own;
                false
            });
        }
        let last = if is_there { self.last_own(own, start..ahead) } else { None };
        last.map(|last| start..last)
    }

    /// Where the last text that was selected ends in a range, before the first that was not.
    fn last_own(&mut self, own: &Range<usize>, range: Range<usize>) -> Option<usize> {
        let mut last = None;
        self.forward(range, own, |range, kind| {
            if kind == Kind::Own {
                last = Some(range.end);
            }
            kind != Kind::Foreign
        });
        last
    }

    /// Where the first line that is somewhere else starts now.
    fn first_moved(&mut self, own: &Range<usize>) -> Option<usize> {
        let known = self.known();
        let next = known.same.partition_point(|same| (same.old as usize) < own.start);
        let same = known.same.get(next).filter(|same| (same.old as usize) < own.end)?;
        // Of the last line, it may be only the indentation.
        has_text(&mut self.old, same.old as usize..own.end.min(same.old_end as usize)).then_some(same.new as usize)
    }

    /// The first part of a range of the text before the edit that has text and was left alone.
    fn first_kept(&mut self, range: Range<usize>) -> Option<Kept> {
        let mut at = range.start;
        for next in self.puts.partition_point(|c| c.at + c.removed <= at)..=self.puts.len() {
            let change = self.puts.get(next);
            let (old_end, new_end) = change.map_or((self.before.len(), self.text.len()), |c| (c.at, c.new_at));
            let end = old_end.min(range.end);
            let first = (at..end).find(|&at| !is_out(self.old.byte(at))).unwrap_or(end);
            if first < end {
                let is_now = |at: usize| new_end - (old_end - at);
                return Some(Kept { new: is_now(at), text: is_now(first), old: first..end });
            }
            at = at.max(change.map_or(old_end, |c| c.at + c.removed));
            if at >= range.end {
                break;
            }
        }
        None
    }

    /// Tells `take` the pieces of `range` in order, until it says no.
    fn forward(&mut self, range: Range<usize>, own: &Range<usize>, mut take: impl FnMut(Range<usize>, Kind) -> bool) {
        let (mut at, mut steps) = (range.start, 0);
        while at < range.end {
            let line = self.line_at(at);
            steps += 1;
            if steps > 16 && at == line.start {
                let next = self.past_new(at, own).min(range.end);
                if next > line.end {
                    if !take(at..next, Kind::New) {
                        return;
                    }
                    at = next;
                    continue;
                }
            }
            // The lines before the next one that changed are as they were.
            let next = self.puts.partition_point(|c| c.new_at + c.inserted <= at);
            let changed = self.puts.get(next).map_or(self.text.len(), |c| self.line_at(c.new_at).start);
            // The edit may have taken away the start of this one.
            let is_cut = next.checked_sub(1).map(|last| self.puts[last]).is_some_and(|c| {
                c.new_at + c.inserted == at && c.removed > 0 && self.old.byte(c.at + c.removed - 1) != b'\n'
            });
            let (pieces, end) = if at == line.start && changed > at && !is_cut {
                (self.aligned(at..changed, own), changed)
            } else {
                (self.line(line.clone(), at..range.end.min(line.end), own), line.end)
            };
            for (piece, kind) in pieces {
                let piece = piece.start.max(at)..piece.end.min(range.end);
                if piece.is_empty() {
                    continue;
                }
                let is_blank = kind == Kind::Foreign && !has_text(&mut self.new, piece.clone());
                if !take(piece, if is_blank { Kind::Blank } else { kind }) {
                    return;
                }
            }
            at = end;
        }
    }

    /// The same from `end` back to the start of the text.
    fn backward(&mut self, end: usize, own: &Range<usize>, mut take: impl FnMut(Range<usize>, Kind) -> bool) {
        let mut at = end;
        while at > 0 {
            let start = self.line_at(at - 1).start.max(at.saturating_sub(MAX_LINE));
            let mut pieces = Vec::new();
            self.forward(start..at, own, |range, kind| {
                pieces.push((range, kind));
                true
            });
            if pieces.into_iter().rev().any(|(range, kind)| !take(range, kind)) {
                return;
            }
            at = start;
        }
    }

    /// The next line from the one at `at` on that may be of interest to someone who selected `own`, by going past those
    /// that nobody had: blank ones, and new ones not known from before. The ends of many selections may have them in
    /// between.
    fn past_new(&mut self, at: usize, own: &Range<usize>) -> usize {
        let line = |starts: &[u32], at: usize| starts.partition_point(|&start| start as usize <= at) - 1;
        let first = line(&self.starts, at);
        let mut runs = std::mem::take(&mut self.nobodys);
        let next = runs.end(first, self.starts.len(), |line| self.is_nobodys(line));
        self.nobodys = runs;
        // Some of the blanks may be among what was selected.
        let (from, to) = (line(&self.starts, self.place(own.start, false)), self.place(own.end, true));
        let next = if first < from { next.min(from) } else { next };
        if first >= from && at < to {
            return at;
        }
        self.starts.get(next).map_or(self.text.len(), |&start| start as usize)
    }

    /// Whether a line has no text that was there before the edit, wherever that was.
    fn is_nobodys(&mut self, line: usize) -> bool {
        let line = self.line_at(self.starts[line] as usize);
        if !has_text(&mut self.new, line.clone()) {
            return true;
        }
        let pieces = self.aligned(line.clone(), &(0..0));
        if pieces.into_iter().any(|(piece, kind)| kind == Kind::Foreign && has_text(&mut self.new, piece)) {
            return false;
        }
        let known = self.known();
        let next = known.words.partition_point(|(word, _)| word.start < line.start);
        known.lines.binary_search_by_key(&line.start, |line| line.at).is_err()
            && known.words.get(next).is_none_or(|(word, _)| word.start >= line.end)
    }

    /// The pieces of a whole line, of which `asked` is of interest.
    fn line(&mut self, range: Range<usize>, asked: Range<usize>, own: &Range<usize>) -> Vec<(Range<usize>, Kind)> {
        if range.len() > MAX_LINE {
            return self.aligned(asked, own);
        }
        let aligned = self.aligned(range.clone(), own);
        let has_new = aligned.iter().any(|(piece, kind)| {
            let piece = piece.start.max(asked.start)..piece.end.min(asked.end);
            *kind != Kind::Own && has_text(&mut self.new, piece)
        });
        // One that kept some of its letters is no other line, though it may look like one now.
        let is_kept = !has_new
            || aligned
                .iter()
                .any(|(piece, kind)| *kind == Kind::Own && piece.clone().any(|at| is_letter(self.new.byte(at))));
        if is_kept && !(self.moves && self.is_changed(range.clone())) {
            return aligned;
        }
        let known = self.known();
        let line = known.lines.binary_search_by_key(&range.start, |line| line.at).ok().map(|i| &known.lines[i]);
        let places = line.map_or(&[][..], |line| &known.places[line.places]);
        let is_moved = match *places {
            [at] => {
                let end = self.old.line(at as usize).0;
                !self.stayed(at as usize..end, range.start)
            }
            _ => false,
        };
        if is_kept && !is_moved {
            return aligned;
        }
        let has_letters = line.is_some_and(|line| line.has_letters);
        self.as_known(places, has_letters, range, own).unwrap_or_else(|| by_words(&known.words, own, aligned))
    }

    /// The pieces of a part of the text by the places where the edit put text in.
    fn aligned(&self, range: Range<usize>, own: &Range<usize>) -> Vec<(Range<usize>, Kind)> {
        let mut pieces = Vec::new();
        let mut at = range.start;
        let mut next = self.puts.partition_point(|c| c.new_at + c.inserted <= at);
        while at < range.end {
            let change = self.puts.get(next);
            if let Some(c) = change
                && c.new_at <= at
            {
                next += 1;
                let end = (c.new_at + c.inserted).min(range.end);
                if at < end {
                    // What took the place of one word is in it as far as before.
                    let is_outside = c.breaks && (c.at < own.start || own.end < c.at + c.removed);
                    pieces.push((at..end, if is_outside { Kind::Foreign } else { Kind::New }));
                    at = end;
                }
                continue;
            }
            // How far it is to the next change is the same on both sides.
            let (old_end, new_end) = change.map_or((self.before.len(), self.text.len()), |c| (c.at, c.new_at));
            let end = new_end.min(range.end);
            let was = |at: usize| old_end - (new_end - at);
            let is_now = |old: usize| (at + old.max(was(at)) - was(at)).min(end);
            let (from, to) = (is_now(own.start), is_now(own.end));
            pieces.extend([(at..from, Kind::Foreign), (from..to, Kind::Own), (to..end, Kind::Foreign)]);
            at = end;
        }
        pieces.retain(|(piece, _)| !piece.is_empty());
        pieces
    }

    /// The pieces of a line that the edit put text in, when the text before it had one like it.
    fn as_known(
        &mut self,
        places: &[u32],
        has_letters: bool,
        range: Range<usize>,
        own: &Range<usize>,
    ) -> Option<Vec<(Range<usize>, Kind)>> {
        let next = places.partition_point(|&at| (at as usize) < own.start);
        let near = [places.get(next), next.checked_sub(1).map(|i| &places[i])];
        let near = near.into_iter().flatten().map(|&at| at as usize);
        let (from, to) = trimmed(&mut self.new, range.clone());
        let mut part = None;
        for at in near {
            let whole = at..self.old.line(at).1.unwrap_or(self.before.len());
            let held = own.start.max(whole.start)..own.end.min(whole.end);
            if !has_text(&mut self.old, held.clone()) {
                continue;
            }
            let start = self.place_in((whole.clone(), range.clone()), held.start, true);
            let end = self.place_in((whole, range.clone()), held.end, false);
            if part.is_none() || start <= from && to <= end {
                part = Some(vec![
                    (range.start..start.min(from), Kind::New),
                    (from..start, Kind::Foreign),
                    (start..end, Kind::Own),
                    (end..to, Kind::Foreign),
                    (end.max(to)..range.end, Kind::New),
                ]);
            }
        }
        // Signs alone are the same in many places.
        let is_foreign = places.len() == 1 && has_letters;
        part.or(is_foreign.then(|| vec![(range, Kind::Foreign)]))
    }

    /// Finds the lines that text was put in, and the words in that text, in the text before the edit.
    fn look_up(&mut self) -> Known {
        let mut known = Known::default();
        if self.puts.iter().map(|c| c.inserted).sum::<usize>() > MAX_MATCHED {
            return known;
        }
        let (mut numbers, mut words) = (HashMap::new(), Vec::new());
        let mut last = 0;
        for i in 0..self.puts.len() {
            let put = self.puts[i].new_at..self.puts[i].new_at + self.puts[i].inserted;
            // One that only took text away may have made a line the same as another one.
            let taken = self.puts[i].at..self.puts[i].at + self.puts[i].removed;
            if !has_text(&mut self.new, put.clone()) && !has_text(&mut self.old, taken) {
                continue;
            }
            let first = self.line_at(put.start).start;
            // With what is behind it, which may belong to the same word.
            each_word((put.start..put.end + 1).map(|at| self.new.byte(at)), put.start, |word, number| {
                if word.end <= put.end {
                    words.push((word, number));
                }
            });
            let mut at = first.max(last);
            while (at <= put.start || at < put.end) && at < self.text.len() {
                last = self.line_at(at).end;
                if last - at <= MAX_LINE
                    && let Some((number, has_letters)) = solid((at..last).map(|at| self.new.byte(at)))
                {
                    let next = numbers.len();
                    known.lines.push(Line { at, places: *numbers.entry(number).or_insert(next), has_letters });
                }
                at = last;
            }
        }
        // How often each text has a word, and where.
        let mut found: HashMap<u64, [usize; 3]> = words.iter().map(|&(_, number)| (number, [0; 3])).collect();
        known.places = vec![Vec::new(); numbers.len()];
        let mut ends = vec![0; numbers.len()];
        // Most lines and words of a large text are none of these, and that is known sooner this way.
        let mut some = vec![false; 1 << 16];
        numbers.keys().chain(found.keys()).for_each(|&number| some[number as usize % (1 << 16)] = true);
        let is_none = |number: u64| !some[number as usize % (1 << 16)];
        each_line(self.before, |range, line| {
            let number = solid(line.bytes()).filter(|&(number, _)| !is_none(number));
            if range.len() <= MAX_LINE
                && let Some(&i) = number.and_then(|(number, _)| numbers.get(&number))
            {
                known.places[i].push(range.start as u32);
                ends[i] = range.end as u32;
            }
            each_word(line.bytes(), range.start, |place, number| {
                if is_none(number) {
                    return;
                }
                if let Some([_, before, at]) = found.get_mut(&number) {
                    (*before, *at) = (*before + 1, place.start);
                }
            });
        });
        found.retain(|_, [_, before, _]| *before == 1);
        if !found.is_empty() {
            each_line(self.text, |range, line| {
                each_word(line.bytes(), range.start, |_, number| {
                    if is_none(number) {
                        return;
                    }
                    if let Some([now, ..]) = found.get_mut(&number) {
                        *now += 1;
                    }
                });
            });
        }
        known.lines.retain(|line| !known.places[line.places].is_empty());
        for line in &known.lines {
            if let &[old] = &known.places[line.places][..] {
                known.same.push(Same { old, old_end: ends[line.places], new: line.at as u32 });
            }
        }
        known.same.sort_unstable();
        let once = |(word, number)| found.get(&number).filter(|[now, ..]| *now == 1).map(|&[.., at]| (word, at));
        known.words = words.into_iter().filter_map(once).collect();
        known
    }
}

/// Text that an edit left alone: where it is now, and the first of it that is not blank, now and before with the rest.
struct Kept {
    new: usize,
    text: usize,
    old: Range<usize>,
}

/// The pieces of a line that is a new one, but where `words` are that were somewhere else and are no longer there.
fn by_words(
    words: &[(Range<usize>, usize)],
    own: &Range<usize>,
    aligned: Vec<(Range<usize>, Kind)>,
) -> Vec<(Range<usize>, Kind)> {
    let mut pieces = Vec::new();
    for (piece, kind) in aligned {
        let mut at = piece.start;
        let first = words.partition_point(|(word, _)| word.start < at);
        for (word, old) in words[first..].iter().take_while(|(word, _)| word.end <= piece.end) {
            let is_now = |at: usize| word.start + at.clamp(*old, old + word.len()) - old;
            let (from, to) = (is_now(own.start), is_now(own.end));
            pieces.extend([(at..word.start, Kind::New), (word.start..from, Kind::Foreign)]);
            pieces.extend([(from..to, Kind::Own), (to..word.end, Kind::Foreign)]);
            at = word.end;
        }
        pieces.push((at..piece.end, kind));
    }
    pieces.retain(|(piece, _)| !piece.is_empty());
    pieces
}

/// Splits a change into the parts that differ, as far as it has the same text but for blanks and breaks at its start and
/// its end. With `is_split` not, what is different there is one part.
fn compared(old: &mut Reader, new: &mut Reader, all: Put, is_split: bool, puts: &mut Vec<Put>) {
    let mut rest = all;
    for from_end in [false, true] {
        let first = puts.len();
        loop {
            let place = |start: usize, len: usize, i: usize| start + if from_end { len - 1 - i } else { i };
            let (at, removed, new_at, inserted) = (rest.at, rest.removed, rest.new_at, rest.inserted);
            let mut old_byte = |i: usize| (i < removed).then(|| old.byte(place(at, removed, i)));
            let mut new_byte = |i: usize| (i < inserted).then(|| new.byte(place(new_at, inserted, i)));
            let mut same = (0..).take_while(|&i| old_byte(i).is_some_and(|b| Some(b) == new_byte(i))).count();
            // Only whole characters.
            let is_inside = |byte: Option<u8>| byte.is_some_and(|b| b & 0xC0 == 0x80);
            while same > 0
                && if from_end {
                    is_inside(old_byte(same - 1))
                } else {
                    is_inside(old_byte(same)) || is_inside(new_byte(same))
                }
            {
                same -= 1;
            }
            let is_out = |byte: Option<u8>| byte.is_some_and(is_out);
            let gone = (same..).take_while(|&i| is_out(old_byte(i))).count();
            let came = (same..).take_while(|&i| is_out(new_byte(i))).count();
            let goes_on =
                is_split && gone + came > 0 && old_byte(same + gone).is_some_and(|b| Some(b) == new_byte(same + came));
            rest = if from_end { rest.without(0, same) } else { rest.without(same, 0) };
            if !goes_on {
                break;
            }
            let (old_len, new_len) = (rest.removed - gone, rest.inserted - came);
            let (skip, new_skip) = if from_end { (old_len, new_len) } else { (0, 0) };
            puts.push(Put {
                at: rest.at + skip,
                removed: gone,
                new_at: rest.new_at + new_skip,
                inserted: came,
                breaks: false,
            });
            let (at, new_at) = if from_end { (rest.at, rest.new_at) } else { (rest.at + gone, rest.new_at + came) };
            rest = Put { at, removed: old_len, new_at, inserted: new_len, breaks: false };
        }
        if from_end {
            puts[first..].reverse();
            puts.insert(first, rest);
            return;
        }
    }
}

/// Whether it does not count as text.
fn is_out(byte: u8) -> bool {
    is_blank(byte) || byte == b'\n'
}

/// Whether there is more than blanks and line breaks.
fn has_text(text: &mut Reader, mut range: Range<usize>) -> bool {
    range.any(|at| !is_out(text.byte(at)))
}

/// Where a line starts and ends without the blanks at its ends and its break.
fn trimmed(text: &mut Reader, line: Range<usize>) -> (usize, usize) {
    let (mut start, mut end) = (line.start, line.end);
    while start < end && is_out(text.byte(start)) {
        start += 1;
    }
    while start < end && is_out(text.byte(end - 1)) {
        end -= 1;
    }
    (start, end)
}
