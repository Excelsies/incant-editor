//! Keeps text from elsewhere out of what is selected. An edit may move lines out of a selection or into it, and with
//! an end that went along everything in between would be selected.
//!
//! Text that an edit left alone is known by its place, and the lines it put in are looked up in the text before it.

use crate::changes::{hashed, is_blank};
use crate::cluster;
use crate::journey::MAX_MATCHED;
use crate::marks::Moved;
use crate::reader::Reader;
use crate::text::Text;
use std::collections::HashMap;
use std::ops::Range;

/// Longer lines are not looked up.
const MAX_LINE: usize = 4096;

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

/// What the edit put in that the text before it had in other places.
#[derive(Default)]
struct Known {
    lines: Vec<Line>,
    // Where the text before the edit has lines with the same letters and signs.
    places: Vec<Vec<u32>>,
    // Words on other lines that each text has once, with where the one before the edit has them.
    words: Vec<(Range<usize>, usize)>,
    // Where lines that it has once were and are, by the former.
    moved: Vec<(u32, u32)>,
}

/// A change with its place in the text after the edit.
struct Put {
    at: usize,
    removed: usize,
    // Whether there was a line break in what it took away.
    breaks: bool,
    new_at: usize,
    inserted: usize,
}

pub(crate) struct Held<'a> {
    old: Reader<'a>,
    new: Reader<'a>,
    before: &'a Text,
    text: &'a Text,
    // Where the lines of `text` start.
    starts: Vec<u32>,
    puts: Vec<Put>,
    // Only looked up when it is needed.
    known: Option<Known>,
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

/// Calls `take` with the start and the text of every line.
fn each_line(text: &Text, mut take: impl FnMut(usize, &str)) {
    let (mut lines, mut line) = (text.lines_from(0), String::new());
    loop {
        let at = lines.offset();
        if !lines.next_into(&mut line) {
            break;
        }
        take(at, &line);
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
    /// `moves` lead from the text `before` the edit to `text`.
    pub(crate) fn new(before: &'a Text, text: &'a Text, moves: &[Moved]) -> Self {
        let (mut old, mut longer) = (Reader::new(before), 0isize);
        let put = |c: &Moved| {
            let new_at = (c.at + c.head).wrapping_add_signed(longer);
            longer += c.inserted as isize - c.removed as isize;
            let kept = c.head + c.tail;
            let (at, removed) = (c.at + c.head, c.removed - kept);
            let breaks = (at..at + removed).any(|at| old.byte(at) == b'\n');
            Put { at, removed, breaks, new_at, inserted: c.inserted - kept }
        };
        let puts = moves.iter().map(put).filter(|c| c.removed + c.inserted > 0).collect();
        let mut starts = vec![0];
        let mut at = 0;
        for piece in text.chunks() {
            starts.extend(piece.match_indices('\n').map(|(i, _)| (at + i + 1) as u32));
            at += piece.len();
        }
        Self { old, new: Reader::new(text), before, text, starts, puts, known: None }
    }

    /// The line at a place in the text after the edit, with its break.
    fn line_at(&self, at: usize) -> Range<usize> {
        let next = self.starts.partition_point(|&start| start as usize <= at);
        self.starts[next - 1] as usize..self.starts.get(next).map_or(self.text.len(), |&start| start as usize)
    }

    /// Takes what was selected, with where it starts and ends now. Those places become the ends of the part at its
    /// start that stayed together, or of the one at its end when nothing of it is at the start.
    pub(crate) fn keep<'b>(&mut self, selections: impl Iterator<Item = (Range<usize>, &'b mut [usize; 2])>) {
        let all = 0..self.before.len();
        for (own, ends) in selections.filter(|(own, _)| !own.is_empty()) {
            let [start, end] = *ends;
            // The ends pass each other when lines change places.
            let mut is_mixed = start >= end;
            if !is_mixed && own != all {
                self.forward(start..end, &own, |_, kind| {
                    is_mixed = kind == Kind::Foreign;
                    !is_mixed
                });
            }
            let part = if is_mixed {
                Some(self.part(&own, start, end).unwrap_or(start..start))
            } else if has_text(&mut self.new, start..end) {
                None
            } else {
                self.left(&own)
            };
            if let Some(part) = part {
                let from = cluster::edge(self.text, &mut self.new, part.start, true);
                *ends = [from, cluster::edge(self.text, &mut self.new, part.end, false).max(from)];
            }
        }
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
        let from = self.first_left(own)?;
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

    /// Where the first text that is left starts now, or else the first line that is somewhere else. Blanks do not count.
    fn first_left(&mut self, own: &Range<usize>) -> Option<usize> {
        if !has_text(&mut self.old, own.clone()) {
            return None;
        }
        let next = self.puts.partition_point(|c| c.at + c.removed <= own.start);
        let mut at = own.start;
        let changes = self.puts[next..].iter().map(|c| (c.at, c.new_at, c.at + c.removed));
        for (change, new_change, behind) in changes.chain([(self.before.len(), self.text.len(), self.before.len())]) {
            if has_text(&mut self.old, at..change.min(own.end)) {
                return Some(new_change - (change - at));
            }
            at = at.max(behind);
            if at >= own.end {
                break;
            }
        }
        let known = self.known.take().unwrap_or_else(|| self.look_up());
        let next = known.moved.partition_point(|&(old, _)| (old as usize) < own.start);
        let found = known.moved.get(next).filter(|&&(old, _)| (old as usize) < own.end).map(|&(_, new)| new as usize);
        self.known = Some(known);
        found
    }

    /// Tells `take` the pieces of `range` in order, until it says no.
    fn forward(&mut self, range: Range<usize>, own: &Range<usize>, mut take: impl FnMut(Range<usize>, Kind) -> bool) {
        let mut at = range.start;
        while at < range.end {
            let line = self.line_at(at);
            // The lines before the next one that changed are as they were.
            let next = self.puts.partition_point(|c| c.new_at + c.inserted <= at);
            let changed = self.puts.get(next).map_or(self.text.len(), |c| self.line_at(c.new_at).start);
            let (pieces, end) = if at == line.start && changed > at {
                (self.aligned(at..changed, own), changed)
            } else {
                let end = line.end.min(at + MAX_LINE);
                (self.line(line, at..range.end.min(end), own), end)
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
        let mut is_kept = |(piece, kind): &(Range<usize>, Kind)| {
            *kind == Kind::Own && piece.clone().any(|at| is_letter(self.new.byte(at)))
        };
        if !has_new || aligned.iter().any(&mut is_kept) {
            return aligned;
        }
        let known = self.known.take().unwrap_or_else(|| self.look_up());
        let pieces = self.as_known(&known, range, own).unwrap_or_else(|| by_words(&known.words, own, aligned));
        self.known = Some(known);
        pieces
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
        known: &Known,
        range: Range<usize>,
        own: &Range<usize>,
    ) -> Option<Vec<(Range<usize>, Kind)>> {
        let line = &known.lines[known.lines.binary_search_by_key(&range.start, |line| line.at).ok()?];
        let places = &known.places[line.places];
        let next = places.partition_point(|&at| (at as usize) < own.start);
        let near = [places.get(next), next.checked_sub(1).map(|i| &places[i])];
        let near = near.into_iter().flatten().map(|&at| at as usize);
        let (start, end) = trimmed(&mut self.new, range.clone());
        let mut part = None;
        for at in near {
            let whole = at..self.old.line(at).1.unwrap_or(self.before.len());
            let (from, to) = trimmed(&mut self.old, whole.clone());
            if own.start <= from && to <= own.end {
                let start = if own.start <= whole.start { range.start } else { start };
                let end = if whole.end <= own.end { range.end } else { end };
                return Some(vec![
                    (range.start..start, Kind::New),
                    (start..end, Kind::Own),
                    (end..range.end, Kind::New),
                ]);
            }
            if from < own.end && own.start < to && to - from == end - start {
                let (own_start, own_end) = (start + own.start.max(from) - from, start + own.end.min(to) - from);
                part = part.or(Some(vec![
                    (range.start..start, Kind::New),
                    (start..own_start, Kind::Foreign),
                    (own_start..own_end, Kind::Own),
                    (own_end..end, Kind::Foreign),
                    (end..range.end, Kind::New),
                ]));
            }
        }
        // Signs alone are the same in many places.
        let is_foreign = places.len() == 1 && line.has_letters;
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
            if !has_text(&mut self.new, put.clone()) {
                continue;
            }
            let first = self.line_at(put.start).start;
            // With what is beside it, which may belong to the same word.
            let from = first.max(put.start.saturating_sub(1));
            each_word((from..put.end + 1).map(|at| self.new.byte(at)), from, |word, number| {
                if put.start <= word.start && word.end <= put.end {
                    words.push((word, number));
                }
            });
            let mut at = first.max(last);
            while at < put.end {
                last = self.line_at(at).end;
                if let Some((number, has_letters)) = solid((at..last).map(|at| self.new.byte(at))) {
                    let next = numbers.len();
                    known.lines.push(Line { at, places: *numbers.entry(number).or_insert(next), has_letters });
                }
                at = last;
            }
        }
        // How often each text has a word, and where.
        let mut found: HashMap<u64, [usize; 3]> = words.iter().map(|&(_, number)| (number, [0; 3])).collect();
        known.places = vec![Vec::new(); numbers.len()];
        each_line(self.before, |at, line| {
            if let Some(&i) = solid(line.bytes()).and_then(|(number, _)| numbers.get(&number)) {
                known.places[i].push(at as u32);
            }
            each_word(line.bytes(), at, |place, number| {
                if let Some([_, before, at]) = found.get_mut(&number) {
                    (*before, *at) = (*before + 1, place.start);
                }
            });
        });
        found.retain(|_, [_, before, _]| *before == 1);
        if !found.is_empty() {
            each_line(self.text, |at, line| {
                each_word(line.bytes(), at, |_, number| {
                    if let Some([now, ..]) = found.get_mut(&number) {
                        *now += 1;
                    }
                });
            });
        }
        known.lines.retain(|line| !known.places[line.places].is_empty());
        let mut moved: Vec<_> = known
            .lines
            .iter()
            .filter(|line| line.has_letters && known.places[line.places].len() == 1)
            .map(|line| (known.places[line.places][0], line.at as u32))
            .collect();
        moved.sort_unstable();
        known.moved = moved;
        let once = |(word, number)| found.get(&number).filter(|[now, ..]| *now == 1).map(|&[.., at]| (word, at));
        known.words = words.into_iter().filter_map(once).collect();
        known
    }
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

/// Whether there is more than blanks and line breaks.
fn has_text(text: &mut Reader, mut range: Range<usize>) -> bool {
    range.any(|at| !is_blank(text.byte(at)) && text.byte(at) != b'\n')
}

/// Where a line starts and ends without the blanks at its ends and its break.
fn trimmed(text: &mut Reader, line: Range<usize>) -> (usize, usize) {
    let (mut start, mut end) = (line.start, line.end);
    let mut is_out = |at: usize| is_blank(text.byte(at)) || text.byte(at) == b'\n';
    while start < end && is_out(start) {
        start += 1;
    }
    while start < end && is_out(end - 1) {
        end -= 1;
    }
    (start, end)
}
