//! Which rows the lines of a text take in a set width. Only the number of rows of each line is kept, in one byte; where
//! a row ends is read again when it is asked for. Edits are followed by counting the lines they touch.

use crate::document::LineEdit;
use crate::text::{Lines, Text, floor_char_boundary};
use crate::wrap::{AHEAD, Count, Wrap};
use std::borrow::Cow;
use std::ops::{Range, RangeInclusive};

/// A line of more bytes than this is counted in parts, so that a key in it does not count all of it.
pub const LONG: usize = 64 * 1024;
/// A part that edits made longer than this is split, and what they put between two parts joins one when it is shorter
/// than the other.
const MAX_PART: usize = 2 * LONG;
const MIN_PART: usize = LONG / 4;
/// Stands for the rows of a line that is in the list of long ones. 0 is a hidden line.
const LISTED: u8 = 255;
/// Lines added up at once on the way to a row.
const BLOCK: usize = 1024;

/// Part of a line, which starts a row.
#[derive(Clone, Copy)]
struct Part {
    bytes: u32,
    // 0 until they are counted.
    rows: u32,
    // The bytes of its last row, and whether that ends where the next part starts though there is room for more.
    last: u32,
    is_early: bool,
    // The indent it was counted with, which is that of its line.
    indent: u16,
}

impl Part {
    fn to_count(bytes: usize) -> Self {
        Self { bytes: bytes as u32, rows: 0, last: 0, is_early: false, indent: 0 }
    }

    fn waits(&self) -> bool {
        self.rows == 0
    }
}

/// A line of many rows.
#[derive(Clone)]
struct Long {
    line: usize,
    rows: usize,
    // Only of a line over `LONG`.
    parts: Vec<Part>,
}

/// A line below which the host shows something, and the number of the first row there.
#[derive(Clone, Copy)]
struct Below {
    line: usize,
    // Where the start of the line got to while the edits of one change are followed.
    column: usize,
    // Nothing when an edit touched the line, until it is looked for again.
    row: Option<usize>,
    // Its number in the list the host gave.
    order: usize,
}

/// A line and the number of rows above it.
#[derive(Clone, Copy, Default)]
struct Place {
    line: usize,
    row: usize,
}

/// A row that was looked for.
#[derive(Clone, Copy, Default)]
struct Spot {
    place: Place,
    // Where the row starts in its line, and which of the line's rows it is.
    column: usize,
    own: usize,
}

/// What edits changed since places were last right.
#[derive(Clone, Copy)]
enum Stale {
    No,
    /// Those behind this line, when there were so many rows in all.
    Behind(usize, usize),
    All,
}

/// Lines that one or more edits touch, before them and after them.
struct Touched {
    old: Range<usize>,
    new: Range<usize>,
    // The numbers of the edits.
    edits: Range<usize>,
}

pub struct Layout {
    wrap: Wrap,
    // One for each line.
    rows: Vec<u8>,
    // Ascending.
    long: Vec<Long>,
    // All rows. A line that is not counted yet is one.
    total: usize,
    // Lines to count, ascending and apart; those before `next` are done.
    todo: Vec<Range<usize>>,
    next: usize,
    // Ascending when they come.
    below: Vec<Below>,
    // What was looked for last for each purpose. The rows of a long line are many, and those near are asked for next.
    near: [Spot; 2],
    stale: Stale,
    // Whether a head can be at the end of a row that goes on.
    has_row_ends: bool,
}

/// What a place is looked for: rows on the screen are close to each other, and so are places of the caret.
#[derive(Clone, Copy)]
pub enum Purpose {
    View,
    Caret,
}

fn sum(rows: &[u8]) -> usize {
    // Small sums, of which the compiler makes many at once.
    rows.chunks(128).map(|chunk| chunk.iter().map(|&r| r as u16).sum::<u16>() as usize).sum()
}

/// Ranges in order, those that touch joined.
fn joined(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    if !ranges.is_sorted_by_key(|r| r.start) {
        ranges.sort_unstable_by_key(|r| r.start);
    }
    let mut joined: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match joined.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => joined.push(range),
        }
    }
    joined
}

impl Layout {
    /// Lays out a text of `lines` lines without counting yet. `hidden` holds first and last lines in any order, and
    /// `below` the lines whose first row below is wanted. What `last` counted in the same width is taken over.
    pub fn new(wrap: Wrap, lines: usize, hidden: &[(usize, usize)], below: &[usize], last: Option<&Layout>) -> Self {
        // The first line is always shown, so that there is a row to be in.
        let within = |&(first, last): &(usize, usize)| first.max(1)..last.saturating_add(1).min(lines);
        let hidden = joined(hidden.iter().map(within).filter(|range| !range.is_empty()).collect());
        let mut below: Vec<Below> = below
            .iter()
            .enumerate()
            .map(|(order, &line)| Below { line: line.min(lines - 1), column: 0, row: None, order })
            .collect();
        below.sort_by_key(|b| b.line);
        let mut shown = Vec::with_capacity(hidden.len() + 1);
        let mut from = 0;
        for range in &hidden {
            shown.push(from..range.start);
            from = range.end;
        }
        shown.push(from..lines);
        let mut new = Self {
            wrap,
            rows: Vec::new(),
            long: Vec::new(),
            total: 0,
            todo: shown,
            next: 0,
            below,
            near: Default::default(),
            stale: Stale::All,
            has_row_ends: false,
        };
        if let Some(last) = last.filter(|last| last.wrap == wrap && last.is_done() && last.rows.len() == lines) {
            new.rows.clone_from(&last.rows);
            new.long.clone_from(&last.long);
            new.total = last.total;
            new.show_only(&hidden);
            new.join_early();
            return new;
        }
        new.rows = vec![1; lines];
        hidden.iter().for_each(|range| new.rows[range.clone()].fill(0));
        new.total = lines - hidden.iter().map(Range::len).sum::<usize>();
        new
    }

    /// Hides these lines and leaves those to count that were hidden and are not any more.
    fn show_only(&mut self, hidden: &[Range<usize>]) {
        let mut todo = Vec::new();
        for shown in std::mem::take(&mut self.todo) {
            let mut from = shown.start;
            while let Some(at) = self.rows[from..shown.end].iter().position(|&r| r == 0) {
                let start = from + at;
                from = self.run_end(start).min(shown.end);
                self.rows[start..from].fill(1);
                self.total += from - start;
                todo.push(start..from);
            }
        }
        for range in hidden {
            self.total -= self.sum(range.clone());
            self.rows[range.clone()].fill(0);
        }
        self.todo = todo;
        let rows = &self.rows;
        self.long.retain(|long| rows[long.line] == LISTED);
    }

    /// Leaves long lines to count again from the first row on that ends early, as rows do where edits left parts.
    fn join_early(&mut self) {
        for long in &mut self.long {
            let Some(early) = long.parts.iter().position(|part| part.is_early) else { continue };
            let rest = long.parts.drain(early + 1..).map(|part| part.bytes as usize).sum();
            long.parts.push(Part::to_count(rest));
            self.todo.push(long.line..long.line + 1);
        }
        self.todo = joined(std::mem::take(&mut self.todo));
    }

    /// Where the run of hidden lines ends that holds `line`.
    fn run_end(&self, line: usize) -> usize {
        self.rows[line..].iter().position(|&r| r != 0).map_or(self.rows.len(), |at| line + at)
    }

    pub fn wrap(&self) -> Wrap {
        self.wrap
    }

    /// Whether every line is counted.
    pub fn is_done(&self) -> bool {
        self.next == self.todo.len() && matches!(self.stale, Stale::No)
    }

    /// The number of rows. It counts, as all that follows, once every line is counted.
    pub fn len(&self) -> usize {
        self.total
    }

    /// Never, as the first line has a row.
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.rows[line] == 0
    }

    /// The memory it takes, about.
    pub fn bytes(&self) -> usize {
        self.rows.capacity()
            + self.long.iter().map(|long| size_of::<Long>() + long.parts.capacity() * size_of::<Part>()).sum::<usize>()
            + self.below.capacity() * size_of::<Below>()
            + self.todo.capacity() * size_of::<Range<usize>>()
            + size_of::<Self>()
    }

    /// The number of the first row below each line the host asked for, in its order.
    pub fn rows_below(&self) -> Vec<usize> {
        let mut rows = vec![0; self.below.len()];
        self.below.iter().for_each(|below| rows[below.order] = below.row.unwrap_or(0));
        rows
    }

    fn long_at(&self, line: usize) -> Result<usize, usize> {
        self.long.binary_search_by_key(&line, |long| long.line)
    }

    /// The parts of a line over `LONG`, else none.
    fn parts(&self, line: usize) -> &[Part] {
        if self.rows[line] != LISTED {
            return &[];
        }
        self.long_at(line).map_or(&[], |at| &self.long[at].parts)
    }

    /// The number of rows of `line`, 0 when it is hidden.
    pub fn rows_of(&self, line: usize) -> usize {
        match self.rows[line] {
            LISTED => self.long_at(line).map_or(LISTED as usize, |at| self.long[at].rows),
            rows => rows as usize,
        }
    }

    fn sum(&self, lines: Range<usize>) -> usize {
        let mut rows = sum(&self.rows[lines.clone()]);
        let first = self.long.partition_point(|long| long.line < lines.start);
        for long in self.long[first..].iter().take_while(|long| long.line < lines.end) {
            rows = rows + long.rows - LISTED as usize;
        }
        rows
    }

    /// The rows above `line`, counted from a place that is known.
    fn above(&self, line: usize, from: Place) -> usize {
        if line >= from.line { from.row + self.sum(from.line..line) } else { from.row - self.sum(line..from.line) }
    }

    /// The known place that is nearest by `distance`.
    fn nearest(&self, distance: impl Fn(Place) -> usize) -> Place {
        let ends = [Place::default(), Place { line: self.rows.len(), row: self.total }];
        self.near
            .into_iter()
            .map(|spot| spot.place)
            .chain(ends)
            .min_by_key(|&place| distance(place))
            .unwrap_or_default()
    }

    /// The line that holds `row`, of which there has to be one, with the rows above it.
    fn line_at(&self, row: usize, from: Place) -> Place {
        let mut place = from;
        while place.row > row {
            let line = place.line.saturating_sub(BLOCK);
            place = Place { line, row: place.row - self.sum(line..place.line) };
        }
        while place.line + BLOCK < self.rows.len() {
            let next = Place { line: place.line + BLOCK, row: place.row + self.sum(place.line..place.line + BLOCK) };
            if next.row > row {
                break;
            }
            place = next;
        }
        while place.line + 1 < self.rows.len() {
            let rows = self.rows_of(place.line);
            if place.row + rows > row {
                break;
            }
            place = Place { line: place.line + 1, row: place.row + rows };
        }
        place
    }

    /// Counts lines for about as long as `work` steps of 10 to 20 ns take; true when all are counted.
    pub fn advance(&mut self, text: &Text, work: usize) -> bool {
        debug_assert_eq!(self.rows.len(), text.line_count());
        let mut left = work;
        let mut buffer = String::new();
        let mut reader: Option<(usize, Lines)> = None;
        // Lines of many rows, found in order.
        let mut found: Vec<Long> = Vec::new();
        while self.next < self.todo.len() && left > 0 {
            let Range { start: line, end } = self.todo[self.next];
            if line >= end {
                self.next += 1;
                continue;
            }
            if self.rows[line] == LISTED {
                let (done, cost) = self.count_part(text, line);
                self.todo[self.next].start += usize::from(done);
                left = left.saturating_sub(cost);
                reader = None;
                continue;
            }
            let lines = match &mut reader {
                Some((at, lines)) if *at <= line => {
                    lines.skip(line - *at);
                    *at = line;
                    lines
                }
                _ => &mut reader.insert((line, text.lines_from(line))).1,
            };
            let mut line = line;
            // One that kept parts is counted by them.
            while line < end && left > 0 && self.rows[line] != LISTED {
                let Some((body, bytes)) = lines.next_piece(&mut buffer, LONG) else { break };
                let rows = if bytes > LONG {
                    let parts = vec![Part::to_count(bytes)];
                    let long = Long { line, rows: 1, parts };
                    let at = self.long.partition_point(|long| long.line < line);
                    self.long.insert(at, long);
                    self.rows[line] = LISTED;
                    left = left.saturating_sub(1 + bytes / 1024);
                    break;
                } else if self.wrap.is_short(body) {
                    left = left.saturating_sub(2 + body.len() / 16);
                    1
                } else {
                    let count = self.wrap.count(body, true, self.wrap.indent(body));
                    left = left.saturating_sub(count.steps);
                    count.rows
                };
                if rows < LISTED as usize {
                    self.rows[line] = rows as u8;
                } else {
                    self.rows[line] = LISTED;
                    found.push(Long { line, rows, parts: Vec::new() });
                }
                self.total += rows - 1;
                line += 1;
            }
            self.todo[self.next].start = line;
            if self.rows.get(line).is_some_and(|&rows| rows == LISTED) && line < end {
                reader = None;
            } else if let Some((at, _)) = &mut reader {
                *at = line;
            }
        }
        if !found.is_empty() {
            self.long.append(&mut found);
            self.long.sort_by_key(|long| long.line);
        }
        if self.next < self.todo.len() {
            return false;
        }
        if !self.is_done() {
            self.todo = Vec::new();
            self.next = 0;
            self.renew();
        }
        true
    }

    /// Counts one part of a line over `LONG`, or all of one that is not that long any more. Gives whether the line is
    /// done and what that cost.
    fn count_part(&mut self, text: &Text, line: usize) -> (bool, usize) {
        let Ok(at) = self.long_at(line) else { return (true, 1) };
        let start = text.line_start(line);
        let bytes = text.line_end(line) - start;
        let long = &mut self.long[at];
        if bytes <= LONG {
            let body = text.slice(start..start + bytes);
            let Count { rows, steps, .. } = self.wrap.count(&body, true, self.wrap.indent(&body));
            self.total = self.total + rows - long.rows;
            if rows < LISTED as usize {
                self.rows[line] = rows as u8;
                self.long.remove(at);
            } else {
                (long.rows, long.parts) = (rows, Vec::new());
            }
            return (true, steps);
        }
        // As many blanks as could matter are at hand, each a byte.
        let indent = self.wrap.indent(&text.slice(start..text.clamp(start + 1000)));
        let other = |part: &&mut Part| part.indent as usize != indent;
        long.parts.iter_mut().filter(other).for_each(|part| *part = Part::to_count(part.bytes as usize));
        long.fit(bytes);
        let mut spent = 1 + bytes / LONG;
        let line_text = start..start + bytes;
        if let Some(i) = long.parts.iter().position(Part::waits).filter(|&i| i > 0) {
            let end = long.whole_row(self.wrap, text, &line_text, i - 1).0;
            long.end_row(i - 1, end);
        }
        if let Some(i) = long.parts.iter().position(Part::waits) {
            let from = start + long.parts[..i].iter().map(|part| part.bytes as usize).sum::<usize>();
            let own = long.parts[i].bytes as usize;
            // The last row may go on in the next part, and is made whole before that is counted.
            let to = if own > MAX_PART { text.clamp(from + LONG) } else { from + own };
            let body = text.slice(from..to);
            let Count { rows, last, steps } = self.wrap.count(&body, i == 0, indent);
            let (bytes, rows, last) = (body.len() as u32, rows as u32, last as u32);
            long.parts[i] = Part { bytes, rows, last, is_early: false, indent: indent as u16 };
            if body.len() < own {
                long.parts.insert(i + 1, Part::to_count(own - body.len()));
            }
            spent += steps;
            if long.parts.get(i + 1).is_some_and(|next| !next.waits()) {
                // The next part stays as it is when the row can end here, if early, so that a key does not count all
                // that follows.
                let (end, can_end) = long.whole_row(self.wrap, text, &line_text, i);
                long.parts[i].is_early = end != last as usize;
                if !can_end {
                    long.parts[i + 1].rows = 0;
                }
            }
        }
        if long.parts.iter().any(Part::waits) {
            return (false, spent);
        }
        let rows = long.parts.iter().map(|part| part.rows as usize).sum();
        self.total = self.total + rows - long.rows;
        long.rows = rows;
        (true, spent)
    }

    /// Follows the edits of a change, in the order it returned them. Then `advance` has to count what they touched.
    pub fn edited(&mut self, edits: &[LineEdit]) {
        // Those that lie apart, from the last to the first, hold in the lines as they are before all of them.
        let apart = |below: &LineEdit, above: &LineEdit| {
            (above.first + above.removed, above.old_end) <= (below.first, below.column)
        };
        edits.chunk_by(apart).for_each(|run| self.follow(run));
        self.below.iter_mut().for_each(|below| below.column = 0);
    }

    fn follow(&mut self, edits: &[LineEdit]) {
        let before = self.total;
        let all = touched(edits);
        let (Some(first), Some(last)) = (all.first(), all.last()) else { return };
        let (mut first_old, mut last_old) = (first.old.start, last.old.end - 1);
        // An edit in hidden lines shows all of them.
        let mut shown = Vec::new();
        for lines in &all {
            let mut from = lines.old.start;
            while from < lines.old.end
                && let Some(at) = self.rows[from..lines.old.end].iter().position(|&r| r == 0)
            {
                let start = self.rows[..from + at].iter().rposition(|&r| r != 0).map_or(0, |line| line + 1);
                from = self.run_end(from + at);
                self.rows[start..from].fill(1);
                self.total += from - start;
                shown.push(start..from);
                (first_old, last_old) = (first_old.min(start), last_old.max(from - 1));
            }
        }
        for lines in &all {
            self.total = self.total - self.sum(lines.old.clone()) + lines.new.len();
        }
        let long = self.moved_long(edits, &all);
        self.move_rows(&all);
        if let Some(long) = long {
            self.long = long;
            // Those that keep some parts.
            for lines in &all {
                let first = self.long.partition_point(|long| long.line < lines.new.start);
                for long in self.long[first..].iter().take_while(|long| long.line < lines.new.end) {
                    self.rows[long.line] = LISTED;
                }
            }
        }
        let start = |line: usize| moved(&all, line).start;
        let whole = |range: &Range<usize>| start(range.start)..moved(&all, range.end - 1).end;
        self.stale = match self.stale {
            Stale::No => Stale::Behind(moved(&all, last_old).end - 1, before),
            _ => Stale::All,
        };
        for spot in &mut self.near {
            if spot.place.line > last_old {
                spot.place.line = start(spot.place.line);
            } else if spot.place.line > first_old {
                *spot = Spot::default();
            } else if spot.place.line == first_old {
                (spot.column, spot.own) = (0, 0);
            }
        }
        self.move_below(edits, first_old..=last_old);
        let waiting = self.todo[self.next..].iter().filter(|range| !range.is_empty());
        let todo = waiting.chain(&shown).map(whole).chain(all.iter().map(|lines| lines.new.clone())).collect();
        (self.todo, self.next) = (joined(todo), 0);
    }

    /// Moves the lines below which something is shown; the rows below the `touched` ones are looked for again.
    fn move_below(&mut self, edits: &[LineEdit], touched: RangeInclusive<usize>) {
        // Both go from the start of the text to its end. Of the edits passed, the breaks they remove and insert.
        let (mut passed, mut removed, mut inserted) = (0, 0, 0);
        // Where the line before it got to with the edit next to it, and where with all of them.
        let mut last = None;
        for below in &mut self.below {
            if touched.contains(&below.line) {
                below.row = None;
            }
            let place = (below.line, below.column);
            while let Some(edit) = edits.iter().nth_back(passed).filter(|edit| (edit.first, edit.column) <= place) {
                (passed, removed, inserted) = (passed + 1, removed + edit.removed, inserted + edit.inserted);
            }
            let mut before = edits[edits.len() - passed..].iter();
            let Some(edit) = before.next() else { continue };
            let near = (passed, edit.moved(place));
            let end = last.filter(|last: &(_, _)| last.0 == near).map(|last| last.1).unwrap_or_else(|| {
                let (mut line, mut column) = near.1;
                let (mut removed, mut inserted) = (removed - edit.removed, inserted - edit.inserted);
                for edit in before {
                    // This and those before it only move the line up or down.
                    if edit.first + edit.removed < line {
                        break;
                    }
                    (line, column) = edit.moved((line, column));
                    (removed, inserted) = (removed - edit.removed, inserted - edit.inserted);
                }
                (line + inserted - removed, column)
            });
            (below.line, below.column) = end;
            last = Some((near, end));
        }
    }

    /// Gives every touched line one row, to be counted, and the others their new numbers.
    fn move_rows(&mut self, all: &[Touched]) {
        if all.iter().all(|lines| lines.old.len() == lines.new.len()) {
            return all.iter().for_each(|lines| self.rows[lines.old.clone()].fill(1));
        }
        if let [lines] = all {
            self.rows.splice(lines.old.clone(), std::iter::repeat_n(1, lines.new.len()));
            return;
        }
        // Many cursors would move the lines below each of them, so one pass makes a new list.
        let added: usize = all.iter().map(|lines| lines.new.len()).sum();
        let mut rows = Vec::with_capacity(self.rows.len() + added);
        let mut from = 0;
        for lines in all {
            rows.extend_from_slice(&self.rows[from..lines.old.start]);
            rows.extend(std::iter::repeat_n(1, lines.new.len()));
            from = lines.old.end;
        }
        rows.extend_from_slice(&self.rows[from..]);
        rows.shrink_to_fit();
        self.rows = rows;
    }

    /// The list of long lines after an edit; nothing when it stays as it is. Lines that were touched are only in it when
    /// some of their parts stayed.
    fn moved_long(&self, edits: &[LineEdit], all: &[Touched]) -> Option<Vec<Long>> {
        let from = |line: usize| self.long.partition_point(|long| long.line < line);
        let touches = |lines: &Touched| from(lines.old.start) < from(lines.old.end);
        if self.long.is_empty() || all.iter().all(|lines| lines.old.len() == lines.new.len() && !touches(lines)) {
            return None;
        }
        let mut new = Vec::with_capacity(self.long.len());
        let mut next = 0;
        let pass = |new: &mut Vec<Long>, range: Range<usize>, line: &dyn Fn(usize) -> usize| {
            new.extend(self.long[range].iter().map(|long| Long { line: line(long.line), ..long.clone() }));
        };
        let mut shift = (0, 0);
        for lines in all {
            let (first, last) = (from(lines.old.start), from(lines.old.end));
            pass(&mut new, next..first, &|line| line - shift.0 + shift.1);
            next = last;
            shift = (lines.old.end, lines.new.end);
            if self.long[first..last].iter().any(|long| !long.parts.is_empty()) {
                let own = edits[edits.len() - lines.edits.end..edits.len() - lines.edits.start].iter().rev();
                self.rebuild(own, lines, &mut new);
            }
        }
        pass(&mut new, next..self.long.len(), &|line| line - shift.0 + shift.1);
        Some(new)
    }

    /// Puts the parts of touched lines together again from those the edits, ascending, left alone.
    fn rebuild<'a>(&self, edits: impl Iterator<Item = &'a LineEdit>, lines: &Touched, new: &mut Vec<Long>) {
        let mut parts = Vec::new();
        let (mut line, mut column, mut number) = (lines.old.start, 0, lines.new.start);
        // Whether text went between the last part and the next one.
        let mut cut = false;
        let mut finish = |number: usize, parts: Vec<Part>| {
            if parts.iter().any(|part| part.rows > 0) {
                new.push(Long { line: number, rows: 1, parts });
            }
        };
        for edit in edits {
            self.copy_parts(line, column..edit.column, &mut cut, &mut parts);
            cut = true;
            if edit.inserted > 0 {
                finish(number, std::mem::take(&mut parts));
                number += edit.inserted;
            }
            let put = if edit.inserted > 0 { edit.new_end } else { edit.new_end - edit.column };
            if put > 0 {
                parts.push(Part::to_count(put));
            }
            (line, column) = (edit.first + edit.removed, edit.old_end);
        }
        self.copy_parts(line, column..usize::MAX, &mut cut, &mut parts);
        finish(number, parts);
    }

    /// Adds what a line had in this range of its bytes. A part that is cut has to be counted. So has the first
    /// one behind a cut: its first character may belong to the one before it, and it may start a line now or do no more.
    fn copy_parts(&self, line: usize, range: Range<usize>, cut: &mut bool, parts: &mut Vec<Part>) {
        let own = self.parts(line);
        if own.is_empty() && range.end < usize::MAX && !range.is_empty() {
            parts.push(Part::to_count(range.len()));
        }
        let mut at = 0;
        for part in own {
            let end = at + part.bytes as usize;
            let (from, to) = (at.max(range.start), end.min(range.end));
            if from < to {
                let behind_cut = std::mem::take(cut);
                let is_whole = from == at && to == end;
                parts.push(if is_whole && !behind_cut { *part } else { Part::to_count(to - from) });
            }
            at = end;
        }
    }

    /// Brings what is known of places up to date once every line is counted.
    fn renew(&mut self) {
        match self.stale {
            Stale::No => return,
            Stale::All => {
                self.near = Default::default();
                self.below.iter_mut().for_each(|below| below.row = None);
            }
            Stale::Behind(last, before) => {
                let longer = self.total.wrapping_sub(before);
                for place in self.near.iter_mut().map(|spot| &mut spot.place).filter(|place| place.line > last) {
                    place.row = place.row.wrapping_add(longer);
                }
                for row in self.below.iter_mut().filter(|below| below.line > last).filter_map(|b| b.row.as_mut()) {
                    *row = row.wrapping_add(longer);
                }
            }
        }
        let mut from = None;
        for i in 0..self.below.len() {
            let Below { line, row: None, .. } = self.below[i] else { continue };
            let near = from.unwrap_or_else(|| self.nearest(|place| place.line.abs_diff(line)));
            let row = self.above(line + 1, near);
            (self.below[i].row, from) = (Some(row), Some(Place { line: line + 1, row }));
        }
        self.stale = Stale::No;
    }

    /// The first row of `line`; of a hidden one the last row above it.
    pub fn row_of_line(&mut self, line: usize, purpose: Purpose) -> usize {
        let line = line.min(self.rows.len() - 1);
        let row = self.above(line, self.nearest(|place| place.line.abs_diff(line)));
        self.near[purpose as usize] = Spot { place: Place { line, row }, column: 0, own: 0 };
        if self.is_hidden(line) { row - 1 } else { row }
    }

    /// Whether a head can be at the end of a row that goes on, where that is inside a word. Else it is always at the start
    /// of the next one.
    pub fn set_row_ends(&mut self, has_row_ends: bool) {
        self.has_row_ends = has_row_ends;
    }

    pub fn has_row_ends(&self) -> bool {
        self.has_row_ends
    }

    /// The row that holds the position `at`; of a hidden one the last row above it.
    pub fn row_of(&mut self, text: &Text, at: usize, purpose: Purpose) -> usize {
        self.find_row(text, at, false, purpose)
    }

    /// The same for the head of a selection, which may have been put at the end of a row.
    pub fn row_of_head(&mut self, text: &Text, at: usize, is_at_row_end: bool) -> usize {
        self.find_row(text, at, is_at_row_end, Purpose::Caret)
    }

    fn find_row(&mut self, text: &Text, at: usize, is_at_row_end: bool, purpose: Purpose) -> usize {
        let (line, start) = text.line_at(at);
        if self.is_hidden(line) {
            return self.row_of_line(line, purpose);
        }
        let row = self.above(line, self.nearest(|place| place.line.abs_diff(line)));
        let mut rows = Rows::at_line(self, text, Place { line, row });
        rows.start_near(|spot| spot.column <= at - start);
        rows.go_to_head(line, at - start, is_at_row_end);
        let (number, spot) = (rows.number(), rows.spot());
        self.near[purpose as usize] = spot;
        number
    }

    /// Reads rows from `row` on, which there has to be, one after another.
    pub fn rows_from<'a>(&'a mut self, text: &'a Text, row: usize, purpose: Purpose) -> Rows<'a> {
        self.near[purpose as usize] = Rows::new(self, text, row).spot();
        Rows::new(self, text, row)
    }

    /// The line that holds `row`, which there has to be.
    pub fn line_of_row(&self, row: usize) -> usize {
        self.line_at(row, self.nearest(|place| place.row.abs_diff(row))).line
    }

    /// Whether none of these lines is shown.
    pub(crate) fn are_hidden(&self, lines: Range<usize>) -> bool {
        self.sum(lines) == 0
    }
}

impl Long {
    /// Where the last row of a part ends that has another behind it, counted from the row's start, when the text goes on
    /// there. Also whether it can end where the part does: at the edge of a character, and not past where it would.
    fn whole_row(&self, wrap: Wrap, text: &Text, line: &Range<usize>, part: usize) -> (usize, bool) {
        let end = line.start + self.parts[..=part].iter().map(|part| part.bytes as usize).sum::<usize>();
        let last = self.parts[part].last as usize;
        let start = end - last;
        let body = text.slice(start..text.clamp(start + AHEAD).min(line.end));
        let indent = if start == line.start { 0 } else { self.parts[part].indent as usize };
        let whole = wrap.end(&body, 0, indent);
        let mut edges = wrap.characters(&body[..whole], indent).map(|(range, ..)| range.end);
        (whole, edges.any(|edge| edge == last))
    }

    /// Makes the last row of a part `bytes` long. The parts behind it give or take what that needs.
    fn end_row(&mut self, part: usize, bytes: usize) {
        let own = &mut self.parts[part];
        let (before, bytes) = (own.last, bytes as u32);
        own.bytes = own.bytes - before + bytes;
        (own.last, own.is_early) = (bytes, false);
        let next = part + 1;
        self.parts[next].bytes += before.saturating_sub(bytes);
        let mut takes = bytes.saturating_sub(before);
        while takes > 0 && next < self.parts.len() {
            if self.parts[next].bytes > takes {
                self.parts[next] = Part::to_count((self.parts[next].bytes - takes) as usize);
                break;
            }
            takes -= self.parts.remove(next).bytes;
        }
    }

    /// Makes the parts add up to `bytes`, and leaves none to count that is small.
    fn fit(&mut self, bytes: usize) {
        let sum: usize = self.parts.iter().map(|part| part.bytes as usize).sum();
        if sum != bytes {
            // What an edit put before a line break it put in, or a `\r` that belongs to a break now or no more: it is at
            // the end.
            match self.parts.last_mut() {
                Some(last) if last.waits() && last.bytes as usize + bytes >= sum => {
                    last.bytes = (last.bytes as usize + bytes - sum) as u32;
                }
                _ if bytes > sum => self.parts.push(Part::to_count(bytes - sum)),
                _ => self.parts = vec![Part::to_count(bytes)],
            }
        }
        if self.parts.iter().filter(|part| part.waits()).all(|part| part.bytes as usize >= MIN_PART)
            && !self.parts.windows(2).any(|two| two.iter().all(Part::waits))
        {
            return;
        }
        // Those next to each other first, as what an edit cut is mostly small on one side only.
        let mut parts: Vec<Part> = Vec::with_capacity(self.parts.len());
        for part in self.parts.drain(..).filter(|part| part.bytes > 0) {
            match parts.last_mut() {
                Some(last) if last.waits() && part.waits() => {
                    *last = Part::to_count((last.bytes + part.bytes) as usize)
                }
                _ => parts.push(part),
            }
        }
        // From the last to the first: what is small goes with what follows it, as a caret between two rows does.
        let mut joined: Vec<Part> = Vec::with_capacity(parts.len());
        for part in parts.into_iter().rev() {
            match joined.last_mut() {
                Some(next) if part.waits() && (part.bytes as usize) < MIN_PART => {
                    *next = Part::to_count((next.bytes + part.bytes) as usize);
                }
                _ => joined.push(part),
            }
        }
        let mut parts = joined;
        if let [last, before, ..] = parts[..]
            && last.waits()
            && (last.bytes as usize) < MIN_PART
        {
            parts[1] = Part::to_count((before.bytes + last.bytes) as usize);
            parts.remove(0);
        }
        parts.reverse();
        self.parts = parts;
    }
}

/// The lines that edits touch, ascending. The edits are apart from each other and come from the last to the first.
fn touched(edits: &[LineEdit]) -> Vec<Touched> {
    let mut all: Vec<Touched> = Vec::with_capacity(edits.len());
    for (number, edit) in edits.iter().rev().enumerate() {
        let end = edit.first + edit.removed + 1;
        match all.last_mut() {
            Some(last) if last.old.end == edit.first + 1 => {
                last.old.end = end;
                last.new.end += edit.inserted;
                last.edits.end = number + 1;
            }
            last => {
                let first = last.map_or(edit.first, |last| edit.first - last.old.end + last.new.end);
                let new = first..first + edit.inserted + 1;
                all.push(Touched { old: edit.first..end, new, edits: number..number + 1 });
            }
        }
    }
    all
}

/// Where a line is after an edit; all the lines it was touched with when it was.
fn moved(all: &[Touched], line: usize) -> Range<usize> {
    let after = all.partition_point(|lines| lines.old.start <= line);
    let Some(lines) = after.checked_sub(1).map(|at| &all[at]) else { return line..line + 1 };
    if line < lines.old.end {
        return lines.new.clone();
    }
    let line = line - lines.old.end + lines.new.end;
    line..line + 1
}

/// Goes from row to row. Rows further on are found quickly from where it is, so what lies in order is read once.
pub struct Rows<'a> {
    layout: &'a Layout,
    text: &'a Text,
    // The line at hand, where it starts, and the indent of the rows that go on in it.
    place: Place,
    start: usize,
    indent: usize,
    // Reads from the line at hand on when that is over `LONG`, else from the one behind it.
    lines: Lines<'a>,
    // What is read of the line: all of it, or the part that starts at `from`, whether that is the last one, and its
    // first row, counted in the line.
    body: String,
    from: usize,
    is_last: bool,
    first_row: usize,
    // The row at hand, in `body` and counted from there.
    at: usize,
    end: usize,
    row: usize,
}

/// What a part of a line is looked for by.
#[derive(Clone, Copy)]
enum By {
    Row(usize),
    Column(usize),
}

impl<'a> Rows<'a> {
    /// At a row, which there has to be. It looks for it from the start or the end on.
    pub(crate) fn new(layout: &'a Layout, text: &'a Text, row: usize) -> Self {
        let place = layout.line_at(row, layout.nearest(|place| place.row.abs_diff(row)));
        let mut rows = Self::at_line(layout, text, place);
        rows.start_near(|spot| place.row + spot.own <= row);
        rows.go_to_row(row);
        rows
    }

    /// At the first row of a line that is not hidden.
    fn at_line(layout: &'a Layout, text: &'a Text, place: Place) -> Self {
        let lines = text.lines_from(place.line);
        let (body, is_last) = (String::new(), true);
        let mut new = Self {
            layout,
            text,
            place,
            start: 0,
            indent: 0,
            lines,
            body,
            from: 0,
            is_last,
            first_row: 0,
            at: 0,
            end: 0,
            row: 0,
        };
        new.read_line();
        new
    }

    /// Goes to the last row in this line that is remembered and that `is_before` what is looked for.
    fn start_near(&mut self, is_before: impl Fn(&Spot) -> bool) {
        let here = self.layout.near.iter().filter(|spot| spot.place.line == self.place.line && is_before(spot));
        let Some(spot) = here.max_by_key(|spot| spot.own).filter(|spot| spot.own > 0) else { return };
        if !self.is_last && spot.column >= self.from + self.body.len() {
            self.read_part(By::Column(spot.column));
        }
        (self.at, self.row) = (spot.column - self.from, spot.own - self.first_row);
        self.end = self.layout.wrap.end(&self.body, self.at, self.indent);
    }

    fn spot(&self) -> Spot {
        Spot { place: self.place, column: self.column(), own: self.first_row + self.row }
    }

    /// Reads the line `lines` is at, which `place` holds.
    fn read_line(&mut self) {
        self.start = self.lines.offset();
        if self.layout.parts(self.place.line).is_empty() {
            self.lines.next_into(&mut self.body);
            self.indent = self.layout.wrap.indent(&self.body);
            (self.from, self.first_row, self.is_last) = (0, 0, true);
            self.begin();
        } else {
            let start = self.text.slice(self.start..self.text.clamp(self.start + 1000));
            self.indent = self.layout.wrap.indent(&start);
            self.read_part(By::Row(0));
        }
    }

    fn read_part(&mut self, by: By) {
        let parts = self.layout.parts(self.place.line);
        let (mut from, mut row) = (0, 0);
        for (i, part) in parts.iter().enumerate() {
            let (end, next) = (from + part.bytes as usize, row + part.rows as usize);
            let is_last = i + 1 == parts.len();
            let holds = match by {
                By::Row(row) => row < next,
                By::Column(column) => column < end,
            };
            if holds || is_last {
                self.body = self.text.slice(self.start + from..self.start + end);
                (self.from, self.first_row, self.is_last) = (from, row, is_last);
                return self.begin();
            }
            (from, row) = (end, next);
        }
    }

    fn begin(&mut self) {
        (self.at, self.row) = (0, 0);
        self.end = self.layout.wrap.end(&self.body, 0, self.indent());
    }

    /// Goes on in what is read of the line; there is more.
    fn step(&mut self) {
        self.at = self.end;
        self.row += 1;
        self.end = self.layout.wrap.end(&self.body, self.at, self.indent);
    }

    /// Goes to the next row; false when there is none.
    pub fn go_on(&mut self) -> bool {
        if self.end < self.body.len() {
            self.step();
        } else if !self.is_last {
            self.read_part(By::Column(self.from + self.body.len()));
        } else {
            let next = self.place.line + 1;
            let shown = self.layout.rows.get(next..).and_then(|rows| rows.iter().position(|&r| r != 0));
            let Some(passed) = shown else { return false };
            self.go_to_line(Place { line: next + passed, row: self.place.row + self.layout.rows_of(self.place.line) });
        }
        true
    }

    /// Goes to the start of another line.
    fn go_to_line(&mut self, place: Place) {
        // The line `lines` is at.
        let at = self.place.line + usize::from(self.layout.parts(self.place.line).is_empty());
        let is_far = self.layout.parts(self.place.line).len() > 1;
        self.place = place;
        if place.line >= at && !is_far {
            self.lines.skip(place.line - at);
        } else {
            self.lines = self.text.lines_from(place.line);
        }
        self.read_line();
    }

    /// Goes to a row by its number, which there has to be.
    pub fn go_to_row(&mut self, row: usize) {
        let place = self.layout.line_at(row, self.place);
        if place.line != self.place.line || row < self.number() {
            self.go_to_line(place);
        }
        let own = row - self.place.row;
        if !self.is_last && own >= self.first_row + self.part_rows() {
            self.read_part(By::Row(own));
        }
        while self.number() < row && self.end < self.body.len() {
            self.step();
        }
    }

    /// The rows of the part at hand.
    fn part_rows(&self) -> usize {
        let mut first = 0;
        for part in self.layout.parts(self.place.line) {
            if first == self.first_row {
                return part.rows as usize;
            }
            first += part.rows as usize;
        }
        usize::MAX
    }

    /// Goes to the row that holds a byte of a line that is not hidden.
    pub fn go_to(&mut self, line: usize, column: usize) {
        if line != self.place.line {
            self.go_to_line(Place { line, row: self.layout.above(line, self.place) });
        } else if column < self.from + self.at {
            self.go_to_line(self.place);
        }
        if !self.is_last && column >= self.from + self.body.len() {
            self.read_part(By::Column(column));
        }
        while self.end < self.body.len() && column >= self.from + self.end {
            self.step();
        }
    }

    /// Goes to the row that holds a head at a byte of a line that is not hidden. One at the end of a row is in that row if
    /// it has a place there.
    pub(crate) fn go_to_head(&mut self, line: usize, column: usize, is_at_row_end: bool) {
        // At the start of the row at hand, a look at the row above would read the line again for each such head.
        let is_here = line == self.place.line && column == self.column() && !self.has_place_above();
        if is_at_row_end && column > 0 && !is_here {
            self.go_to(line, column - 1);
            // It may also be anywhere in the row, when that ended elsewhere before.
            if self.has_place_at_end() {
                return;
            }
        }
        self.go_to(line, column);
    }

    /// Whether a head can be behind the last character of the row at hand though the line goes on. Behind a blank there
    /// is no need for that, as one is before it at the end of the word.
    pub fn has_place_at_end(&self) -> bool {
        self.layout.has_row_ends && self.goes_on() && !self.text().ends_with([' ', '\t'])
    }

    /// The same for the row above, whose end is the start of the one at hand.
    pub fn has_place_above(&self) -> bool {
        let at = self.position();
        self.layout.has_row_ends
            && self.column() > 0
            && !self.text.slice(self.text.clamp(at - 1)..at).ends_with([' ', '\t'])
    }

    /// Goes to the last row above a line.
    pub(crate) fn go_to_row_above(&mut self, line: usize) {
        self.go_to_row(self.layout.above(line, self.place).saturating_sub(1));
    }

    pub fn number(&self) -> usize {
        self.place.row + self.first_row + self.row
    }

    pub fn line(&self) -> usize {
        self.place.line
    }

    /// Where the line starts.
    pub fn line_start(&self) -> usize {
        self.start
    }

    /// Where the row starts in its line.
    pub fn column(&self) -> usize {
        self.from + self.at
    }

    /// Where the row starts in the text.
    pub fn position(&self) -> usize {
        self.start + self.column()
    }

    pub fn text(&self) -> &str {
        &self.body[self.at..self.end]
    }

    /// The line's text up to `most` bytes.
    pub fn line_up_to(&self, most: usize) -> Cow<'_, str> {
        if self.layout.parts(self.place.line).is_empty() {
            return Cow::from(&self.body[..floor_char_boundary(&self.body, most)]);
        }
        let end = self.text.line_end(self.place.line).min(self.start + most);
        Cow::from(self.text.slice(self.start..self.text.clamp(end)))
    }

    /// Where the row's last character starts in its text.
    pub(crate) fn last(&self) -> usize {
        self.layout.wrap.characters(self.text(), self.indent()).last().map_or(0, |(range, _, _)| range.start)
    }

    /// The cells in front of the row's text.
    pub fn indent(&self) -> usize {
        if self.column() == 0 { 0 } else { self.indent }
    }

    /// Whether the line goes on in the next row.
    pub fn goes_on(&self) -> bool {
        self.end < self.body.len() || !self.is_last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(parts: &[(u32, u32)]) -> Long {
        let part = |&(bytes, last)| Part { bytes, rows: 1, last, is_early: true, indent: 4 };
        Long { line: 0, rows: 1, parts: parts.iter().map(part).collect() }
    }

    /// Parts are long enough that neither happens in a layout. The rules hold all the same.
    #[test]
    fn a_row_is_made_whole_in_parts_of_any_size() {
        let line = format!("    {}", "x".repeat(96));
        let (text, wrap) = (Text::new(&line), Wrap::new(20, 4).unwrap());
        // The first row of a line has no indent beside its own blanks, the others have.
        assert_eq!(long(&[(20, 20), (80, 0)]).whole_row(wrap, &text, &(0..100), 0), (20, true));
        assert_eq!(long(&[(40, 20), (60, 0)]).whole_row(wrap, &text, &(0..100), 0), (16, false));
        // It takes a part that has just what it needs, and leaves nothing of it.
        for (bytes, wanted) in [(29, &[119, 1, 30][..]), (30, &[120, 30]), (31, &[121, 29])] {
            let mut long = long(&[(100, 10), (20, 5), (30, 5)]);
            long.end_row(0, bytes);
            assert_eq!(long.parts.iter().map(|part| part.bytes).collect::<Vec<_>>(), wanted);
        }
    }
}
