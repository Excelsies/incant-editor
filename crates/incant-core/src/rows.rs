//! Moving the cursors by the rows of a layout instead of by lines.

use crate::document::{Document, Selection};
use crate::layout::{Layout, Purpose, Rows};
use crate::motion::{Goals, Motion};

impl Document {
    /// Moves every head as `move_heads` does, but by rows where that goes by lines. The layout has to be of this text
    /// and counted.
    pub fn move_by_rows(&mut self, layout: &mut Layout, forward: bool, motion: Motion, count: usize, extend: bool) {
        if !matches!(motion, Motion::Line | Motion::LineEdge) {
            return self.move_heads(forward, motion, count, extend);
        }
        let wrap = layout.wrap();
        let known = self.goals.are_for(self.selections(), Some(wrap));
        let count = count.min(layout.len());
        // The heads ascend, so the rows of all of them, and those they go to, are each read once.
        let first = layout.row_of(self.text(), self.selections()[0].head, Purpose::Caret);
        let layout = &*layout;
        let mut here = Rows::new(layout, self.text(), first);
        let mut there = Rows::new(layout, self.text(), if forward { first } else { first.saturating_sub(count) });
        let (mut columns, mut moved) = (Vec::new(), Vec::with_capacity(self.selections().len()));
        // The last line of which it is known that the row at hand is the one above it.
        let mut below = None;
        for (i, s) in self.selections().iter().enumerate() {
            let (line, start) = self.text().line_at(s.head);
            let is_shown = !layout.is_hidden(line);
            if is_shown {
                here.go_to(line, s.head - start);
                below = None;
            } else {
                // It counts as at the end of the row above the hidden lines.
                if below.is_none_or(|below| below > line || !layout.are_hidden(below..line)) {
                    here.go_to_row_above(line);
                }
                below = Some(line);
            }
            let head = if motion == Motion::LineEdge {
                if is_shown { self.row_edge(&here, s.head, forward) } else { self.line_edge(s.head, forward) }
            } else {
                let at = if is_shown { s.head - here.position() } else { here.text().len() };
                let column = if known { self.goals.columns[i] } else { wrap.column(here.text(), here.indent(), at) };
                columns.push(column);
                let row = here.number();
                if !forward && row < count {
                    0
                } else {
                    let to = if forward { row + count } else { row - count };
                    there.go_to_row(to.min(layout.len() - 1));
                    let (text, indent) = (there.text(), there.indent());
                    let is_past = to >= layout.len();
                    there.position()
                        + if is_past { text.len() } else { wrap.byte(text, indent, column, there.goes_on()) }
                }
            };
            moved.push(Selection { anchor: if extend { s.anchor } else { head }, head });
        }
        self.place(moved, self.primary());
        self.goals = Goals::new(self.selections(), columns, Some(wrap));
    }

    /// The edge of the row at hand, or of the line for a head that is there.
    fn row_edge(&self, row: &Rows, at: usize, forward: bool) -> usize {
        if forward {
            // Behind the last character is the row below.
            let last = row.position() + row.last();
            if row.goes_on() && at != last { last } else { self.line_edge(at, true) }
        } else if row.column() > 0 && at != row.position() {
            row.position()
        } else {
            self.line_edge(at, false)
        }
    }
}
