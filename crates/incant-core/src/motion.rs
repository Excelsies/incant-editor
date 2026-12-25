//! Moving the cursors, picking words and lines, and what copying takes.

use crate::cluster;
use crate::document::{Document, Selection, Stretch, Unit, class};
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
    pub(crate) columns: Vec<usize>,
    // The layout the columns are cells of; characters of a line without one.
    wrap: Option<Wrap>,
}

impl Goals {
    /// None when there is not a column for each selection.
    pub(crate) fn new(selections: &[Selection], columns: Vec<usize>, wrap: Option<Wrap>) -> Self {
        if columns.len() != selections.len() {
            return Self::default();
        }
        Self { selections: selections.to_vec(), columns, wrap }
    }

    pub(crate) fn are_for(&self, selections: &[Selection], wrap: Option<Wrap>) -> bool {
        self.selections == selections && self.wrap == wrap
    }
}

/// Characters in front of byte `at` of `line`.
fn column_of(line: &str, at: usize) -> usize {
    let (mut column, mut from) = (0, 0);
    while from < at {
        from = cluster::next(line, from);
        column += 1;
    }
    column
}

/// The byte where character `column` of `line` starts, or the line's end.
fn byte_of(line: &str, column: usize) -> usize {
    (0..column)
        .try_fold(0, |at, _| if at < line.len() { Ok(cluster::next(line, at)) } else { Err(at) })
        .unwrap_or(line.len())
}

impl Document {
    /// Moves every head by `count` units; the anchors follow unless `extend`.
    pub fn move_heads(&mut self, forward: bool, motion: Motion, count: usize, extend: bool) {
        let (mut columns, mut near) = (Vec::new(), Stretch::default());
        let known = self.goals.are_for(self.selections(), None);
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
                Motion::LineEdge => self.line_edge(s.head, forward),
                Motion::Line => {
                    let line = self.text().line_of(s.head);
                    let column = if known {
                        self.goals.columns[i]
                    } else {
                        let text = self.text().line(line);
                        column_of(&text, (s.head - self.text().line_start(line)).min(text.len()))
                    };
                    columns.push(column);
                    self.line_away(line, forward, count, column)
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
        self.goals = Goals::new(self.selections(), columns, None);
    }

    /// Leaves one cursor, before character `column` of `line`. What is past the end of the line or the text is its end.
    pub fn go_to(&mut self, line: usize, column: usize) {
        let at = self.text().line_start(line) + byte_of(&self.text().line(line), column);
        self.place(vec![Selection::cursor(at)], 0);
    }

    pub(crate) fn line_edge(&self, at: usize, forward: bool) -> usize {
        let line = self.text().line_of(at);
        if forward {
            return self.text().line_end(line);
        }
        let (start, mut text) = (self.text().line_start(line), String::new());
        self.text().lines_from(line).next_start(&mut text, 1024);
        if text.trim_start().is_empty() {
            text = self.text().line(line);
        }
        let first = start + text.len() - text.trim_start().len();
        if at == first { start } else { first }
    }

    fn line_away(&self, line: usize, forward: bool, count: usize, column: usize) -> usize {
        let last = self.text().line_count() - 1;
        if !forward && line < count {
            return 0;
        }
        if forward && last - line < count {
            return self.text().len();
        }
        let to = if forward { line + count } else { line - count };
        self.text().line_start(to) + byte_of(&self.text().line(to), column)
    }

    /// Selects what is at `at`; with `add`, next to the selections there are.
    pub fn pick(&mut self, at: usize, what: Pick, add: bool) {
        let at = self.text().clamp(at);
        let line = self.text().line_of(at);
        let picked = match what {
            Pick::Cursor => Selection::cursor(at),
            Pick::Word => {
                let (anchor, head) =
                    self.look_near(&mut Stretch::default(), at, |near, local| near.whole(local, word_at));
                Selection { anchor, head }
            }
            Pick::Line => Selection { anchor: self.text().line_start(line), head: self.line_after(line) },
            Pick::Document => Selection { anchor: 0, head: self.text().len() },
        };
        let mut all = if add { self.selections().to_vec() } else { Vec::new() };
        all.push(picked);
        let last = all.len() - 1;
        self.place(all, last);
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
    let Some(c) = line[at..].chars().next().or_else(|| line[..at].chars().next_back()) else { return (0, 0) };
    let kind = class(c);
    let start = line[..at].char_indices().rev().take_while(|(_, c)| class(*c) == kind).last().map_or(at, |(i, _)| i);
    let end = line[at..].find(|c| class(c) != kind).map_or(line.len(), |i| at + i);
    (start, end)
}
