//! Moving the cursors by the rows of a layout instead of by lines.

use crate::document::{Document, Selection};
use crate::layout::{Layout, Rows};
use crate::motion::{FirstOfLine, Goals, Motion};

impl Document {
    /// Moves every head as `move_heads` does, but by rows where that goes by lines. The layout has to be of this text
    /// and counted. In one with places at row ends, the last place of a row is behind its last character.
    pub fn move_by_rows(&mut self, layout: &mut Layout, forward: bool, motion: Motion, count: usize, extend: bool) {
        if !matches!(motion, Motion::Line | Motion::LineEdge) {
            return self.move_heads(forward, motion, count, extend);
        }
        let wrap = layout.wrap();
        let known = self.goals.are_for(self, Some(wrap));
        let count = count.min(layout.len());
        // The heads ascend, so the rows of all of them, and those they go to, are each read once.
        let first = layout.row_of_head(self.text(), self.selections()[0].head, self.is_at_row_end(0));
        let layout = &*layout;
        let mut here = Rows::new(layout, self.text(), first);
        let mut there = Rows::new(layout, self.text(), if forward { first } else { first.saturating_sub(count) });
        let (mut columns, mut moved) = (Vec::new(), Vec::with_capacity(self.selections().len()));
        let mut at_ends = Vec::new();
        // The last line of which it is known that the row at hand is the one above it.
        let mut below = None;
        let mut start_of_line = None;
        for (i, s) in self.selections().iter().enumerate() {
            let (line, start) = self.text().line_at(s.head);
            let is_shown = !layout.is_hidden(line);
            if is_shown {
                here.go_to_head(line, s.head - start, self.is_at_row_end(i));
                below = None;
            } else {
                // It counts as at the end of the row above the hidden lines.
                if below.is_none_or(|below| below > line || !layout.are_hidden(below..line)) {
                    here.go_to_row_above(line);
                }
                below = Some(line);
            }
            let (head, is_at_end) = if motion == Motion::LineEdge {
                if is_shown {
                    self.row_edge(&here, &mut start_of_line, s.head, forward)
                } else {
                    (self.line_edge(&mut start_of_line, s.head, forward), false)
                }
            } else {
                let at = if is_shown { s.head - here.position() } else { here.text().len() };
                let column = if known { self.goals.columns[i] } else { wrap.column(here.text(), here.indent(), at) };
                columns.push(column);
                let row = here.number();
                if !forward && row < count {
                    (0, false)
                } else {
                    let to = if forward { row + count } else { row - count };
                    there.go_to_row(to.min(layout.len() - 1));
                    let (text, indent) = (there.text(), there.indent());
                    let is_past = to >= layout.len();
                    let stops_before = there.goes_on() && !there.has_place_at_end();
                    let at = if is_past { text.len() } else { wrap.byte(text, indent, column, stops_before) };
                    (there.position() + at, at == text.len() && there.has_place_at_end())
                }
            };
            let to = Selection { anchor: if extend { s.anchor } else { head }, head };
            if is_at_end {
                at_ends.push(i);
            }
            moved.push(to);
        }
        self.place_at_row_ends(moved, &at_ends, self.primary());
        self.goals = Goals::new(self, columns, Some(wrap));
    }

    /// The edge of the row at hand, or of the line for a head that is there, and whether that is the end of a row that
    /// goes on.
    fn row_edge(&self, row: &Rows, first: &mut FirstOfLine, at: usize, forward: bool) -> (usize, bool) {
        if !forward {
            let is_start = row.column() == 0 || at == row.position();
            return (if is_start { self.line_edge(first, at, false) } else { row.position() }, false);
        }
        let has_place = row.has_place_at_end();
        // Without a place there, what is behind the last character is in the row below.
        let end = row.position() + if has_place { row.text().len() } else { row.last() };
        if row.goes_on() && at != end { (end, has_place) } else { (self.line_edge(first, at, true), false) }
    }
}
