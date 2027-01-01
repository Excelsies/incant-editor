//! Documents laid out in rows of a set width: what `lay out` and `look` do, and the replies that follow.

use super::{FOR_ROWS, MAX_ROWS, Open, SLICE, write_marks, write_state, write_tokens};
use crate::wire::{Fields, Frame};
use incant_core::document::LineEdit;
use incant_core::layout::{Layout, Purpose};
use incant_core::marks::Mark;
use incant_core::motion::Motion;
use incant_core::syntax::COLORED;
use incant_core::text::Text;
use incant_core::wrap::Wrap;

/// Lines whose first row below a reply gives, and ranges of hidden lines.
pub(super) const MAX_BELOW: usize = 1_000;
pub(super) const MAX_HIDDEN: usize = 100_000;
/// Steps of counting in the request itself, about 8 ms, which is enough for most files, and at once after that. A new
/// layout of many lines takes some of it. Tests also see what comes in between on small texts.
const FIRST_COUNT: usize = if cfg!(test) { 60 } else { 600_000 };
const LINES_IN_A_STEP: usize = 32;
const COUNT_SLICE: usize = if cfg!(test) { 30 } else { 300_000 };
/// Bytes of a long line whose tokens are read at once, those of some rows.
const COLORED_ROWS: usize = 8 * 1024;

/// The layouts of a document: the one replies show, and the one that is counted to take its place.
#[derive(Default)]
pub(super) struct LaidOut {
    pub(super) shown: Option<Shown>,
    pub(super) coming: Option<Coming>,
}

pub(super) struct Shown {
    number: usize,
    pub(super) layout: Layout,
    // The rows replies hold.
    pub(super) first: usize,
    pub(super) count: usize,
}

pub(super) struct Coming {
    number: usize,
    layout: Layout,
    // Replies begin so many rows above this place, a line and a byte in it, which follows edits.
    place: (usize, usize),
    above: usize,
    count: usize,
}

impl Coming {
    fn show(mut self, text: &Text) -> Shown {
        let line = self.place.0.min(text.line_count() - 1);
        let at = text.clamp((text.line_start(line) + self.place.1).min(text.line_end(line)));
        let first = self.layout.row_of(text, at, Purpose::View).saturating_sub(self.above);
        Shown { number: self.number, layout: self.layout, first, count: self.count }
    }
}

impl Shown {
    /// The rows that replies hold, which are fewer than asked for at the end.
    fn rows(&self) -> std::ops::Range<usize> {
        let first = self.first.min(self.layout.len() - 1);
        first..first.saturating_add(self.count).min(self.layout.len())
    }
}

/// A list of numbers, or of as many more than `most` as show that there are too many.
fn read_list<T>(
    fields: &mut Fields,
    most: usize,
    read: impl Fn(&mut Fields) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let mut list = Vec::new();
    for _ in 0..fields.number()? {
        let value = read(fields)?;
        if list.len() <= most {
            list.push(value);
        }
    }
    Ok(list)
}

impl Open {
    /// Takes a new layout, or ends the one there is. What takes longer to count is left to `count_on`.
    pub(super) fn lay_out(&mut self, fields: &mut Fields) -> Result<(), String> {
        let (number, width, tab) = (fields.number()?, fields.number()?, fields.number()?);
        let (at, above, count) = (fields.number()?, fields.number()?, fields.number()?);
        let hidden = read_list(fields, MAX_HIDDEN, |fields| Ok((fields.number()?, fields.number()?)))?;
        let below = read_list(fields, MAX_BELOW, |fields| fields.number())?;
        let options = if fields.is_empty() { 0 } else { fields.byte()? };
        if number == 0 {
            return Err("a layout needs a number".to_owned());
        }
        if width == 0 {
            self.laid_out = None;
            return Ok(());
        }
        let wrap = Wrap::new(width, tab).ok_or("a width is 10 to 1000 cells and a tab 1 to 16")?;
        if hidden.len() > MAX_HIDDEN || below.len() > MAX_BELOW {
            return Err("too many lines in a list".to_owned());
        }
        if hidden.iter().any(|(first, last)| last < first) {
            return Err("a hidden range ends before it starts".to_owned());
        }
        let text = self.doc.text();
        let (line, start) = text.line_at(text.clamp(at));
        let laid_out = self.laid_out.get_or_insert_default();
        let last = laid_out.shown.as_ref().map(|shown| &shown.layout);
        let mut layout = Layout::new(wrap, text.line_count(), &hidden, &below, last);
        layout.set_row_ends(options & 1 != 0);
        let place = (line, text.clamp(at) - start);
        laid_out.coming = Some(Coming { number, layout, place, above, count: count.min(MAX_ROWS) });
        self.count_on(FIRST_COUNT.saturating_sub(self.doc.text().line_count() / LINES_IN_A_STEP));
        Ok(())
    }

    /// Whether a layout is not counted yet.
    pub(super) fn is_counting(&self) -> bool {
        self.laid_out.as_ref().is_some_and(|laid_out| laid_out.coming.is_some())
    }

    /// Counts a part of the layout to come. Says whether that ended it, and it is shown now.
    pub(super) fn count_part(&mut self) -> bool {
        self.count_on(COUNT_SLICE)
    }

    fn count_on(&mut self, work: usize) -> bool {
        let Some(laid_out) = &mut self.laid_out else { return false };
        let Some(coming) = laid_out.coming.take_if(|coming| coming.layout.advance(self.doc.text(), work)) else {
            return false;
        };
        laid_out.shown = Some(coming.show(self.doc.text()));
        true
    }

    /// Shows other rows.
    pub(super) fn look(&mut self, fields: &mut Fields) -> Result<(), String> {
        let (from, which) = (fields.byte()?, fields.number()?);
        let (above, count) = (fields.number()?, fields.number()?);
        let text = self.doc.text();
        let shown = self.laid_out.as_mut().and_then(|laid_out| laid_out.shown.as_mut());
        let shown = shown.ok_or("the document is not laid out")?;
        let row = match from {
            0 => which.min(shown.layout.len() - 1),
            1 => shown.layout.row_of(text, text.clamp(which), Purpose::View),
            2 => shown.layout.row_of_line(which, Purpose::View),
            _ => return Err("no such place to look from".to_owned()),
        };
        (shown.first, shown.count) = (row.saturating_sub(above), count.min(MAX_ROWS));
        let rows = shown.layout.rows_from(text, shown.first, Purpose::View);
        let place = (rows.line(), rows.column());
        self.come_from(place, count);
        Ok(())
    }

    /// Shows the rows from the first of the lines that `view` asked for.
    pub(super) fn view_laid_out(&mut self) {
        let (line, count) = (self.first.min(self.doc.text().line_count() - 1), self.count);
        if let Some(shown) = self.laid_out.as_mut().and_then(|laid_out| laid_out.shown.as_mut()) {
            (shown.first, shown.count) = (shown.layout.row_of_line(line, Purpose::View), count);
        }
        self.come_from((line, 0), count);
    }

    /// Makes the layout to come begin at the row of a place that was asked for since.
    fn come_from(&mut self, place: (usize, usize), count: usize) {
        if let Some(coming) = self.laid_out.as_mut().and_then(|laid_out| laid_out.coming.as_mut()) {
            (coming.place, coming.above, coming.count) = (place, 0, count.min(MAX_ROWS));
        }
    }

    /// Keeps the layouts those of the text after some edits.
    pub(super) fn lay_out_edits(&mut self, edits: &[LineEdit]) {
        let text = self.doc.text();
        let Some(laid_out) = &mut self.laid_out else { return };
        if let Some(shown) = &mut laid_out.shown {
            shown.layout.edited(edits);
            shown.layout.advance(text, usize::MAX);
        }
        if let Some(coming) = &mut laid_out.coming {
            coming.layout.edited(edits);
            coming.place = edits.iter().fold(coming.place, |place, edit| edit.moved(place));
        }
    }

    /// Moves the heads by rows when there are any, else by lines.
    pub(super) fn move_heads(&mut self, forward: bool, motion: Motion, count: usize, extend: bool) {
        match self.laid_out.as_mut().and_then(|laid_out| laid_out.shown.as_mut()) {
            Some(shown) => self.doc.move_by_rows(&mut shown.layout, forward, motion, count, extend),
            None => self.doc.move_heads(forward, motion, count, extend),
        }
    }

    /// The line of the last row that replies hold.
    pub(super) fn last_laid_out_line(&self) -> Option<usize> {
        let shown = self.laid_out.as_ref()?.shown.as_ref()?;
        let last = shown.rows().end.saturating_sub(1);
        Some(shown.layout.line_of_row(last))
    }

    /// Writes the rows of the layout; nothing when there is none.
    pub(super) fn laid_out_rows(&mut self, request: usize, number: usize) -> Option<Frame> {
        let last = self.last_laid_out_line()?;
        if !self.highlighter.is_known(last) {
            self.highlighter.advance(self.doc.text(), SLICE);
        }
        let shown = self.laid_out.as_mut()?.shown.as_mut()?;
        let text = self.doc.text();
        let mut frame = Frame::new(request, 17);
        write_state(&mut frame, &self.doc, number);
        let caret = self.doc.caret();
        let (line, start) = text.line_at(caret);
        [caret, line, caret - start, shown.number, shown.layout.len()].into_iter().for_each(|n| frame.number(n));
        frame.number(shown.layout.row_of_head(text, caret, self.doc.is_at_row_end(self.doc.primary())));
        let below = shown.layout.rows_below();
        frame.number(below.len());
        below.into_iter().for_each(|row| frame.number(row));
        let shows = shown.rows();
        frame.number(shows.start);
        frame.number(shows.len());
        let (wrap, has_row_ends) = (shown.layout.wrap(), shown.layout.has_row_ends());
        let mut rows = shown.layout.rows_from(text, shows.start, Purpose::View);
        // Where a head can be at the end of a row, that of the row above the first one with them.
        let mut ends = Vec::new();
        if !shows.is_empty() && rows.has_place_above() {
            ends.push(rows.position());
        }
        // The line whose text is at hand, and how far the tokens go that were read of it.
        let (mut body, mut colored, mut tokens) = (String::new(), None, Vec::new());
        let (mut left, mut reads_on) = (FOR_ROWS, true);
        let mut places = Vec::with_capacity(shows.len());
        self.guessed = false;
        for row in shows.clone() {
            if row > shows.start {
                rows.go_on();
            }
            let (line, column) = (rows.line(), rows.column());
            let row = rows.text();
            let end = column + row.len();
            if colored.is_none_or(|(number, to, _)| number != line || to < end) {
                if colored.is_none_or(|(number, _, _)| number != line) {
                    if reads_on && !self.highlighter.is_known(line) {
                        reads_on = self.highlighter.finish_line(text, line, &mut left);
                    }
                    body.clear();
                    body.push_str(&rows.line_up_to(COLORED));
                }
                let to = if body.len() <= COLORED_ROWS { usize::MAX } else { end.max(column + COLORED_ROWS) };
                let known = self.highlighter.read_in(line, &body, column..to, &mut left, &mut tokens);
                colored = Some((line, to, known));
            }
            let known = colored.is_some_and(|(_, _, known)| known);
            self.guessed |= !known;
            if rows.has_place_at_end() {
                ends.push(rows.position() + row.len());
            }
            // The end of a row that goes on is a place in the next one.
            places.push((rows.position(), rows.position() + row.len() - usize::from(rows.goes_on())));
            [line, rows.position(), rows.indent()].into_iter().for_each(|n| frame.number(n));
            frame.text(row);
            frame.byte(u8::from(known) | u8::from(rows.goes_on()) << 1 | u8::from(column > 0) << 2);
            let first = tokens.partition_point(|t| t.end as usize <= column);
            let count = tokens[first..].partition_point(|t| (t.start as usize) < end);
            write_tokens(&mut frame, &tokens[first..first + count], &(column..end));
            let characters = || wrap.characters(row, rows.indent()).map(|(range, _, cells)| (range.len(), cells));
            if characters().all(|character| character == (1, 1)) {
                frame.number(0);
            } else {
                frame.number(characters().count());
                characters().for_each(|(bytes, cells)| [bytes, cells].into_iter().for_each(|n| frame.byte(n as u8)));
            }
        }
        // Rows next to each other may have hidden lines between them.
        let touches = |mark: &&Mark| {
            let next = places.partition_point(|&(_, end)| end < mark.start as usize);
            places.get(next).is_some_and(|&(start, _)| start <= mark.end as usize)
        };
        write_marks(&mut frame, self.doc.marks().iter().filter(touches));
        if has_row_ends {
            let selections = self.doc.selections();
            let is_shown = |&i: &usize| ends.binary_search(&selections[i].head).is_ok() && self.doc.is_at_row_end(i);
            let at_ends: Vec<_> = (0..selections.len()).filter(is_shown).collect();
            frame.number(at_ends.len());
            at_ends.into_iter().for_each(|i| frame.number(i));
        }
        Some(frame)
    }
}
