//! Moving the cursors, picking words and lines, and what copying takes.

use crate::cluster;
use crate::document::{Document, Selection, Stretch, Unit, run_after, run_before};
use crate::text::Text;
use crate::wrap::Wrap;

/// Moving by characters and words goes no further than this at once.
const MAX_STEPS: usize = 1000;
/// The same for all cursors together, though each goes one step at least.
const MAX_ALL_STEPS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Character,
    Word,
    LineEdge,
    Line,
    Document,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Cursor,
    Word,
    Line,
    Document,
}

/// Where up and down aim: a column for each of these selections. It counts only while they stay as they are.
#[derive(Default)]
pub(crate) struct Goals {
    selections: Vec<Selection>,
    row_ends: Vec<usize>,
    pub(crate) columns: Vec<usize>,
    // The layout the columns are cells of; characters of a line without one.
    wrap: Option<Wrap>,
}

impl Goals {
    /// None when there is not a column for each selection.
    pub(crate) fn new(doc: &Document, columns: Vec<usize>, wrap: Option<Wrap>) -> Self {
        if columns.len() != doc.selections().len() {
            return Self::default();
        }
        Self { selections: doc.selections().to_vec(), row_ends: doc.row_ends().to_vec(), columns, wrap }
    }

    pub(crate) fn are_for(&self, doc: &Document, wrap: Option<Wrap>) -> bool {
        self.selections == doc.selections() && self.row_ends == doc.row_ends() && self.wrap == wrap
    }
}

/// Counts the characters of a line from one cursor on it to the next.
#[derive(Default)]
struct Columns {
    line: Option<usize>,
    start: usize,
    text: String,
    // A place in the line, the characters in front of it, and where the last one of these starts.
    at: usize,
    column: usize,
    last: usize,
}

impl Columns {
    fn go_to(&mut self, text: &Text, line: usize) {
        if self.line != Some(line) {
            let (start, text) = (text.line_start(line), text.line(line));
            *self = Self { line: Some(line), start, text, ..Self::default() };
        }
    }

    fn step(&mut self) {
        self.last = self.at;
        self.at = cluster::next(&self.text, self.at);
        self.column += 1;
    }

    fn start_over(&mut self) {
        (self.at, self.column, self.last) = (0, 0, 0);
    }

    /// Characters in front of `at`, a place in the text, with the one it is inside of.
    fn column_of(&mut self, at: usize) -> usize {
        let at = (at - self.start).min(self.text.len());
        if at <= self.last {
            self.start_over();
        }
        while self.at < at {
            self.step();
        }
        self.column
    }

    /// Where character `column` starts, or the end of the line.
    fn place_of(&mut self, column: usize) -> usize {
        if column < self.column {
            self.start_over();
        }
        while self.column < column && self.at < self.text.len() {
            self.step();
        }
        self.start + self.at
    }
}

/// A line and where its first character that is not a blank is, as many cursors may ask for that.
pub(crate) type FirstOfLine = Option<(usize, usize)>;

impl Document {
    /// Moves every head by `count` units; the anchors follow unless `extend`.
    pub fn move_heads(&mut self, forward: bool, motion: Motion, count: usize, extend: bool) {
        let (mut columns, mut near) = (Vec::new(), Stretch::default());
        let (mut here, mut there, mut first) = (Columns::default(), Columns::default(), None);
        let known = self.goals.are_for(self, None);
        let mut moved = Vec::with_capacity(self.selections().len());
        let steps = count.min(MAX_STEPS).min((MAX_ALL_STEPS / self.selections().len()).max(1));
        for (i, s) in self.selections().iter().enumerate() {
            let head = match motion {
                // The arrow keys leave a selection at the side they point to.
                Motion::Character if !extend && !s.is_empty() => {
                    if forward {
                        s.range().end
                    } else {
                        s.range().start
                    }
                }
                Motion::Character => self.steps(&mut near, s.head, forward, Unit::Character, steps),
                Motion::Word => self.steps(&mut near, s.head, forward, Unit::Word, steps),
                Motion::LineEdge => self.line_edge(&mut first, s.head, forward),
                Motion::Line => {
                    let line = self.text().line_of(s.head);
                    let column = if known {
                        self.goals.columns[i]
                    } else {
                        here.go_to(self.text(), line);
                        here.column_of(s.head)
                    };
                    columns.push(column);
                    self.line_away(&mut there, line, forward, count, column)
                }
                Motion::Document => {
                    if forward {
                        self.text().len()
                    } else {
                        0
                    }
                }
            };
            moved.push(Selection { anchor: if extend { s.anchor } else { head }, head });
        }
        self.place(moved, self.primary());
        self.goals = Goals::new(self, columns, None);
    }

    /// Leaves one cursor, before character `column` of `line`. What is past the end of the line or the text is its end.
    pub fn go_to(&mut self, line: usize, column: usize) {
        let mut columns = Columns::default();
        columns.go_to(self.text(), line);
        self.place(vec![Selection::cursor(columns.place_of(column))], 0);
    }

    pub(crate) fn line_edge(&self, known: &mut FirstOfLine, at: usize, forward: bool) -> usize {
        let line = self.text().line_of(at);
        if forward {
            return self.text().line_end(line);
        }
        let start = self.text().line_start(line);
        let first = known.filter(|known| known.0 == line).map(|known| known.1).unwrap_or_else(|| {
            let mut text = String::new();
            self.text().lines_from(line).next_start(&mut text, 1024);
            if text.trim_start().is_empty() {
                text = self.text().line(line);
            }
            start + text.len() - text.trim_start().len()
        });
        *known = Some((line, first));
        if at == first { start } else { first }
    }

    fn line_away(&self, there: &mut Columns, line: usize, forward: bool, count: usize, column: usize) -> usize {
        let last = self.text().line_count() - 1;
        if !forward && line < count {
            return 0;
        }
        if forward && last - line < count {
            return self.text().len();
        }
        let to = if forward { line + count } else { line - count };
        there.go_to(self.text(), to);
        there.place_of(column)
    }

    /// Selects what is at `at`; with `add`, next to the selections there are. A cursor may be at the end of the row there.
    pub fn pick(&mut self, at: usize, what: Pick, add: bool, is_at_row_end: bool) {
        let at = self.text().clamp(at);
        let line = self.text().line_of(at);
        let picked = match what {
            Pick::Cursor => Selection::cursor(at),
            Pick::Word => {
                let mut near = Stretch::default();
                let word = self.look_near(&mut near, at, |near, local| near.whole(local, word_at));
                let word = word.unwrap_or_else(|| near.long.word_at(self.text(), at));
                Selection { anchor: word.start, head: word.end }
            }
            Pick::Line => Selection { anchor: self.text().line_start(line), head: self.line_after(line) },
            Pick::Document => Selection { anchor: 0, head: self.text().len() },
        };
        let mut all = if add { self.selections().to_vec() } else { Vec::new() };
        let mut at_ends: Vec<_> = (0..all.len()).filter(|&i| self.is_at_row_end(i)).collect();
        let last = all.len();
        if is_at_row_end && what == Pick::Cursor {
            at_ends.push(last);
        }
        all.push(picked);
        self.place_at_row_ends(all, &at_ends, last);
    }

    /// Where the line after `line` starts, or the end of the text.
    pub(crate) fn line_after(&self, line: usize) -> usize {
        if line + 1 < self.text().line_count() { self.text().line_start(line + 1) } else { self.text().len() }
    }

    /// The selected texts, one to a line; with nothing selected the lines of the cursors, and true.
    pub fn copied(&self) -> (bool, String) {
        let whole = self.selections().iter().all(|s| s.is_empty());
        if whole {
            let mut lines: Vec<_> = self.selections().iter().map(|s| self.text().line_of(s.head)).collect();
            lines.dedup();
            return (true, lines.into_iter().map(|l| self.text().line(l) + self.line_break()).collect());
        }
        let texts = self.selections().iter().filter(|s| !s.is_empty()).map(|s| self.text().slice(s.range()));
        (false, texts.collect::<Vec<_>>().join(self.line_break()))
    }
}

/// The word, the blanks or the marks around byte `at`; at a line's end, what stands before it.
fn word_at(line: &str, at: usize) -> (usize, usize) {
    let next = line[at..].chars().next().map_or(at, |c| at + c.len_utf8());
    let (start, kind) = run_before(line, next);
    (start, run_after(line, next, kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_are_counted_in_any_order() {
        let text = Text::new("above\ne\u{301}xé日\nbelow");
        let mut columns = Columns::default();
        columns.go_to(&text, 1);
        let places = [6, 9, 10, 12, 15];
        for i in [3, 1, 4, 0, 2, 2] {
            assert_eq!(columns.place_of(i), places[i]);
            let i = 4 - i;
            assert_eq!(columns.column_of(places[i]), i);
        }
        assert_eq!((columns.place_of(9), columns.column_of(100)), (15, 4));
        // A place inside a character is behind it, whatever was asked before.
        for places in [[7, 8, 6], [8, 7, 9], [9, 8, 7], [15, 7, 7], [6, 7, 6]] {
            assert_eq!(places.map(|at| columns.column_of(at)), places.map(|at| [0, 1, 1, 1, 4][(at - 6).min(4)]));
        }
    }
}
