//! What must hold while a document is laid out, and after.

use super::*;
use crate::session::laid_out::Shown;
use crate::session::laid_out::{MAX_BELOW, MAX_HIDDEN};
use incant_core::layout::{LONG, Layout, Purpose};

/// A row as the layout has it.
struct Row {
    line: usize,
    start: usize,
    text: String,
    indent: usize,
    goes_on: bool,
}

/// Rows of a reply, of either kind: line, text, whether colors are known, and the kind of each byte's token.
struct Colored {
    line: usize,
    text: String,
    known: bool,
    kinds: Vec<u8>,
}

/// A reply with rows: what is before them and behind them, and of each its position, its text, whether its colors are
/// known, whether the line goes on, and its colors.
struct Rows<'r> {
    before: &'r [u8],
    behind: &'r [u8],
    rows: Vec<(usize, &'r str, bool, bool, Vec<u8>)>,
}

impl<'r> Rows<'r> {
    fn read(reply: &'r [u8]) -> Result<Self, String> {
        let mut fields = Fields(reply);
        (0..2).try_for_each(|_| fields.number().map(drop))?;
        fields.byte()?;
        for _ in 0..fields.number()? {
            (0..2).try_for_each(|_| fields.number().map(drop))?;
        }
        (0..3).try_for_each(|_| fields.number().map(drop))?;
        let before = &reply[..reply.len() - fields.0.len()];
        let mut rows = Vec::new();
        for _ in 0..fields.number()? {
            let (position, text, bits) = (fields.number()?, fields.text()?, fields.byte()?);
            rows.push((position, text, bits & 1 != 0, bits & 2 != 0, read_colors(&mut fields, text)?));
        }
        Ok(Self { before, behind: fields.0, rows })
    }

    /// Whether another one says the same, but for the colors of rows where one of them is a guess.
    fn is_like(&self, other: &Self) -> bool {
        let rows = self.rows.iter().zip(&other.rows);
        (self.before, self.behind, self.rows.len()) == (other.before, other.behind, other.rows.len())
            && rows.into_iter().all(|(one, other)| {
                (one.0, one.1, one.3) == (other.0, other.1, other.3) && (!(one.2 && other.2) || one.4 == other.4)
            })
    }
}

/// Any number of a request.
const REQUEST: usize = 7;
/// No token.
pub(super) const PLAIN: u8 = 255;

fn body(frame: Frame) -> Vec<u8> {
    let mut bytes = Vec::new();
    frame.send(&mut bytes).unwrap();
    bytes.split_off(9)
}

pub(super) fn read_colors(fields: &mut Fields, text: &str) -> Result<Vec<u8>, String> {
    let mut kinds = vec![PLAIN; text.len()];
    for _ in 0..fields.number()? {
        let (start, end) = (fields.number()?, fields.number()?);
        let kind = fields.byte()?;
        if start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            return Err(format!("a token from {start} to {end} in {text:?}"));
        }
        kinds[start..end].fill(kind);
    }
    Ok(kinds)
}

/// Layer, start, end and id of each mark.
pub(super) fn read_marks(fields: &mut Fields) -> Result<Vec<[usize; 4]>, String> {
    let mark = |fields: &mut Fields| {
        let mark = [fields.number()?, fields.number()?, fields.number()?, fields.number()?];
        fields.byte().map(|_| mark)
    };
    (0..fields.number()?).map(|_| mark(fields)).collect()
}

impl Round {
    fn laid_out(&mut self) -> Option<(&Document, &mut Shown)> {
        let open = self.session.documents.get_mut(&EDITED[self.own])?;
        Some((&open.doc, open.laid_out.as_mut()?.shown.as_mut()?))
    }

    /// The rows that are shown and those a request may not change when it is refused.
    pub(super) fn view(&mut self) -> Option<(usize, usize, usize)> {
        self.laid_out().map(|(_, shown)| (shown.layout.len(), shown.first, shown.count))
    }

    fn rows(&mut self) -> Vec<Row> {
        let Some((doc, shown)) = self.laid_out() else { return Vec::new() };
        let mut rows = shown.layout.rows_from(doc.text(), 0, Purpose::View);
        let mut all = Vec::new();
        loop {
            let (line, start, text) = (rows.line(), rows.position(), rows.text().to_owned());
            all.push(Row { line, start, text, indent: rows.indent(), goes_on: rows.goes_on() });
            if !rows.go_on() {
                return all;
            }
        }
    }

    /// Where rows end that go on.
    pub(super) fn row_ends(&mut self) -> Vec<usize> {
        self.rows().iter().filter(|row| row.goes_on).map(|row| row.start + row.text.len()).collect()
    }

    /// With `colors` also that a reply holds what `read` gives, and where moves by rows go.
    pub(super) fn check_laid_out(&mut self, colors: bool) -> Result<(), String> {
        let rows = self.rows();
        let Some((doc, shown)) = self.laid_out() else { return Ok(()) };
        let (text, layout) = (doc.text(), &mut shown.layout);
        let (wrap, lines) = (layout.wrap(), text.line_count());
        let hidden: Vec<_> = (0..lines).filter(|&line| layout.is_hidden(line)).map(|line| (line, line)).collect();
        let mut anew = Layout::new(wrap, lines, &hidden, &[], None);
        anew.advance(text, usize::MAX);
        // Lines in several parts have a few rows more after edits, until they are laid out again.
        let long: Vec<_> = (0..lines).map(|line| text.line_end(line) - text.line_start(line) > LONG).collect();
        let counts = |layout: &Layout| {
            let count =
                |line: usize| if long[line] { usize::from(layout.is_hidden(line)) } else { layout.rows_of(line) };
            (0..lines).map(count).collect::<Vec<_>>()
        };
        if counts(layout) != counts(&anew) || rows.len() != layout.len() || layout.len() < anew.len() {
            return Err(format!("{:?} rows and not {:?}, {} in all", counts(layout), counts(&anew), layout.len()));
        }
        if long.contains(&true) {
            let mut again = Layout::new(wrap, lines, &hidden, &[], Some(layout));
            again.advance(text, usize::MAX);
            if again.len() != anew.len() {
                return Err(format!("{} rows once laid out again, and not {}", again.len(), anew.len()));
            }
        }
        if layout.rows_below().iter().any(|&row| row == 0 || row > rows.len()) {
            return Err(format!("rows below lines at {:?} of {}", layout.rows_below(), rows.len()));
        }
        // Rows joined are the lines that are shown, in order.
        let mut joined = vec![String::new(); lines];
        let mut whole = (usize::MAX, String::new());
        // Each row of a long line would be looked for from the start of its part.
        let every = if rows.len() > 2000 { 97 } else { 1 };
        for (number, row) in rows.iter().enumerate() {
            let wrong = |what: &str| Err(format!("row {number} {what}: {:?} at {}", row.text, row.start));
            if layout.is_hidden(row.line) {
                return wrong("is of a hidden line");
            }
            if row.start != text.line_start(row.line) + joined[row.line].len() || text.clamp(row.start) != row.start {
                return wrong("starts elsewhere");
            }
            let column = joined[row.line].len();
            joined[row.line].push_str(&row.text);
            if long[row.line] {
                // It ends where the text says, or before that at the edge of a character.
                if whole.0 != row.line {
                    whole = (row.line, text.line(row.line));
                }
                let end = wrap.end(&whole.1, column, row.indent);
                let mut edges = wrap.characters(&whole.1[column..end], row.indent).map(|(range, ..)| range.end);
                if row.text.len() != end - column && !edges.any(|edge| edge == row.text.len()) {
                    return wrong("cuts a character or is too long");
                }
            }
            let characters: Vec<_> = wrap.characters(&row.text, row.indent).collect();
            let cells = characters.last().map_or(row.indent, |(_, before, cells)| before + cells);
            let blank = row.text.ends_with([' ', '\t']);
            if cells > wrap.width() + usize::from(blank) {
                return wrong("is too wide");
            }
            // What follows a blank or fills the row is a word that had no room.
            let letters = |c: &char| c.is_ascii_alphanumeric();
            if row.goes_on && !long[row.line] {
                let next = &rows[number + 1];
                let word = next.text.chars().take_while(letters).count();
                // Joined letters are one character of two cells, and a row may end beside those.
                let narrow = characters.last().is_some_and(|(.., cells)| *cells == 1);
                let split =
                    narrow && row.text.ends_with(|c| letters(&c)) && !row.text.trim_start().contains([' ', '\t']);
                let fits = cells + if split { word.min(1) } else { word } <= wrap.width();
                // A blank with a mark on it does not end a word.
                let rest = &next.text.as_bytes()[word..];
                let whole = rest.first().is_none_or(|b| b" \t".contains(b)) && rest.get(1).is_none_or(u8::is_ascii);
                if word > 0 && whole && (blank || split) && fits {
                    return wrong(&format!("has room for {:?} in {} cells", next.text, wrap.width()));
                }
            }
            let last = characters.last().map_or(0, |(range, ..)| range.start);
            if number % every > 0 {
                continue;
            }
            for at in [row.start, row.start + last] {
                if layout.row_of(text, at, Purpose::Caret) != number {
                    return wrong(&format!("does not hold its place {at}"));
                }
            }
            if layout.rows_from(text, number, Purpose::View).position() != row.start {
                return wrong("is not found by its number");
            }
        }
        for (line, joined) in joined.iter().enumerate() {
            if !layout.is_hidden(line) && *joined != text.line(line) {
                return Err(format!("the rows of line {line} are {joined:?}"));
            }
        }
        if !colors {
            return Ok(());
        }
        self.compare_with_read(&rows)?;
        if self.random.one_in(3) { self.check_moves(&rows) } else { Ok(()) }
    }

    /// A reply with all rows holds the text and the colors that `read` gives for the lines.
    fn compare_with_read(&mut self, rows: &[Row]) -> Result<(), String> {
        let open = self.session.documents.get_mut(&EDITED[self.own]).unwrap();
        let lines = open.doc.text().line_count();
        if lines > MAX_ROWS {
            return Ok(());
        }
        let whole_lines = Columns { count: MAX_PART, ..Columns::START };
        let read = body(open.read(REQUEST, &[(0, lines)], whole_lines)?);
        let mut fields = Fields(&read);
        (0..4).try_for_each(|_| fields.number().map(drop))?;
        let mut whole = Vec::new();
        for line in 0..lines {
            fields.number()?;
            let text = fields.text()?.to_owned();
            let bits = fields.byte()?;
            whole.push(Colored { line, known: bits & 1 != 0, kinds: read_colors(&mut fields, &text)?, text });
        }
        let guessed = open.guessed;
        let shown = open.laid_out.as_mut().unwrap().shown.as_mut().unwrap();
        let view = (shown.first, shown.count);
        (shown.first, shown.count) = (0, usize::MAX);
        let reply = body(open.laid_out_rows(REQUEST, EDITED[self.own]).unwrap());
        let shown = open.laid_out.as_mut().unwrap().shown.as_mut().unwrap();
        (shown.first, shown.count) = view;
        open.guessed = guessed;
        let mut fields = Fields(&reply);
        (0..2).try_for_each(|_| fields.number().map(drop))?;
        fields.byte()?;
        for _ in 0..fields.number()? {
            (0..2).try_for_each(|_| fields.number().map(drop))?;
        }
        let caret = fields.number()?;
        (0..4).try_for_each(|_| fields.number().map(drop))?;
        // Heads at the end of a row that goes on, which only those rows have a place for that end inside a word.
        let has_row_ends = open.laid_out.as_ref().unwrap().shown.as_ref().unwrap().layout.has_row_ends();
        let ends = |row: &Row| row.goes_on && !row.text.ends_with([' ', '\t']);
        let is_at_end = |i: usize, head: usize| {
            let has_place = || rows.iter().any(|row| ends(row) && row.start + row.text.len() == head);
            has_row_ends && open.doc.is_at_row_end(i) && has_place()
        };
        // The last row that starts at or before it, which is the one above when its line is hidden.
        let above = 1 + usize::from(is_at_end(open.doc.primary(), caret));
        let (number, wanted) = (fields.number()?, rows.partition_point(|row| row.start <= caret) - above);
        if (caret, number) != (open.doc.caret(), wanted) {
            return Err(format!("the caret at {caret} is in row {number} and not {wanted}"));
        }
        for _ in 0..fields.number()? {
            fields.number()?;
        }
        if (fields.number()?, fields.number()?) != (0, rows.len()) {
            return Err("a reply does not hold all rows".to_owned());
        }
        let mut column = 0;
        for row in rows {
            let (line, start, indent) = (fields.number()?, fields.number()?, fields.number()?);
            let text = fields.text()?.to_owned();
            let bits = fields.byte()?;
            let colors = Colored { line, known: bits & 1 != 0, kinds: read_colors(&mut fields, &text)?, text };
            column = if bits & 4 != 0 { column } else { 0 };
            let end = column + colors.text.len();
            let line = &whole[line];
            let there = |at: usize| at.min(line.text.len());
            let same = colors.text[..there(end) - there(column)] == line.text[there(column)..there(end)]
                && colors.kinds[..there(end) - there(column)] == line.kinds[there(column)..there(end)]
                && (colors.known, colors.line) == (line.known, line.line);
            if !same
                || (start, indent, bits & 2 != 0) != (row.start, row.indent, row.goes_on)
                || colors.text != row.text
            {
                return Err(format!("a reply holds {:?} at {start} and not {:?}", colors.text, row.text));
            }
            column = end;
            let characters = (0..fields.number()?).map(|_| Ok((fields.byte()? as usize, fields.byte()? as usize)));
            let characters = characters.collect::<Result<Vec<_>, String>>()?;
            if !characters.is_empty() && characters.iter().map(|c| c.0).sum::<usize>() != row.text.len()
                || characters.is_empty() && !row.text.bytes().all(|b| b.is_ascii())
            {
                return Err(format!("the characters of {:?} are {characters:?}", row.text));
            }
        }
        // The end of a row that goes on is in the next one.
        let touches = |mark: &[usize; 4], row: &Row| {
            mark[1] <= row.start + row.text.len() - usize::from(row.goes_on) && mark[2] >= row.start
        };
        let all = open.doc.marks().iter().map(|m| [m.layer, m.start, m.end, m.id].map(|n| n as usize));
        let wanted: Vec<_> = all.filter(|mark| rows.iter().any(|row| touches(mark, row))).collect();
        let marks = read_marks(&mut fields)?;
        if has_row_ends {
            let at_ends = (0..fields.number()?).map(|_| fields.number()).collect::<Result<Vec<_>, _>>()?;
            let selections = open.doc.selections().iter().enumerate();
            let wanted: Vec<_> = selections.filter(|(i, s)| is_at_end(*i, s.head)).map(|(i, _)| i).collect();
            if at_ends != wanted {
                return Err(format!("the selections {at_ends:?} are at the ends of rows, and not {wanted:?}"));
            }
        }
        if marks != wanted || !fields.0.is_empty() {
            return Err(format!("a reply holds the marks {marks:?} and not {wanted:?}"));
        }
        Ok(())
    }

    /// Down so many rows is down that often, up again leads back, and neither ends in a hidden line.
    fn check_moves(&mut self, rows: &[Row]) -> Result<(), String> {
        let selections = self.document().selections().to_vec();
        let number = self.random.below(rows.len());
        let row = &rows[number];
        let Some((_, shown)) = self.laid_out() else { return Ok(()) };
        let wrap = shown.layout.wrap();
        let edges: Vec<_> = wrap.characters(&row.text, row.indent).map(|(range, ..)| range.start).collect();
        let from = row.start + if edges.is_empty() { 0 } else { *self.random.of(&edges) };
        let (count, forward) = (1 + self.random.below(3), self.random.one_in(2));
        let open = self.session.documents.get_mut(&EDITED[self.own]).unwrap();
        let mut go = |steps: &[(usize, bool)]| {
            // Without a column from before.
            open.doc.move_heads(true, Motion::Document, 1, false);
            open.doc.select(&[Selection::cursor(from)]);
            steps.iter().for_each(|&(count, forward)| open.move_heads(forward, Motion::Line, count, false));
            open.doc.caret()
        };
        let (at_once, one_by_one) = (go(&[(count, forward)]), go(&vec![(1, forward); count]));
        let back = go(&[(count, forward), (count, !forward)]);
        open.doc.select(&selections);
        let is_away = if forward { number + count < rows.len() } else { number >= count };
        let Some((doc, shown)) = self.laid_out() else { return Ok(()) };
        let text = doc.text();
        if at_once != one_by_one && is_away || shown.layout.is_hidden(text.line_of(at_once)) {
            return Err(format!("{count} rows from {from} are at {at_once}, one by one at {one_by_one}"));
        }
        let cell = |at: usize| wrap.column(&row.text, row.indent, at - row.start);
        let is_back = shown.layout.row_of(text, back, Purpose::Caret) == number && cell(back) == cell(from);
        if is_away && !is_back {
            return Err(format!("{count} rows from {from} and back is {back}"));
        }
        Ok(())
    }

    /// Whether `lay out` with these fields has to be refused for the length of a list.
    pub(super) fn has_too_many(fields: &[u8]) -> bool {
        let count =
            |at: usize| fields.get(at..at + 4).map_or(0, |n| u32::from_le_bytes(n.try_into().unwrap()) as usize);
        let (width, hidden) = (count(4), count(24));
        // A width of 0 ends the layout, whatever comes after it.
        width > 0 && (hidden > MAX_HIDDEN || count(28 + hidden * 8) > MAX_BELOW)
    }

    /// What `lay out` and `look` take. Now and then it is not allowed, or lies past the end.
    pub(super) fn laid_out_fields(&mut self, operation: u8) -> Vec<u8> {
        let (bytes, lines) = (self.document().text().len(), self.document().text().line_count());
        let random = &mut self.random;
        let mut out = Vec::new();
        if operation == 47 {
            let most = if random.one_in(9) { 5 } else { 3 };
            out.push(random.below(most) as u8);
            [bytes + 9, 5, 60].iter().for_each(|&most| out.extend(number(random.below(most))));
            return out;
        }
        let width = *random.of(&[0, 5, 10, 11, 12, 15, 20, 30, 60, 1000]);
        out.extend([number(random.below(20)), number(width), number(random.below(20))].concat());
        out.extend([number(random.below(bytes + 9)), number(random.below(5)), number(random.below(60))].concat());
        // Lists at their limits and just over them.
        let count = match random.below(300) {
            0 => MAX_HIDDEN + random.below(2),
            1..150 => 0,
            _ => random.below(5),
        };
        out.extend(number(count));
        for _ in 0..count {
            let (first, more) = (random.below(lines + 3), random.below(5));
            let last = if random.one_in(20) { first.saturating_sub(more) } else { first + more };
            out.extend([number(first), number(last)].concat());
        }
        let count = if random.one_in(100) { MAX_BELOW + random.below(2) } else { random.below(4) };
        out.extend(number(count));
        (0..count).for_each(|_| out.extend(number(random.below(lines + 3))));
        // Whether heads can be at the ends of rows, which a host may leave out.
        out.extend((0..random.below(3)).take(1).map(|_| random.below(4) as u8));
        out
    }
}

/// The same requests go to an engine that also lays out, and to one that is never asked to. Once the layout ended, every
/// answer is the same to the byte.
#[test]
fn nothing_is_left_of_a_layout_that_ended() {
    let sources = Sources::read();
    let (mut compared, mut in_layout) = (0, 0);
    for seed in 0..300 {
        let mut rounds = [Round::new(seed, &sources), Round::new(seed, &sources)];
        let fields = [text(&rounds[0].name), text(&rounds[0].edited[0].first)].concat();
        for round in &mut rounds {
            round.ask(1, EDITED[0], &fields).unwrap();
            round.ask(1, OLDER, &fields).unwrap();
        }
        let steps = 30;
        for step in 0..steps {
            let ends = step >= steps / 2;
            let [laid_out, plain] = &mut rounds;
            if !ends && step % 2 == 0 {
                let operation = 46 + u8::from(laid_out.random.one_in(3));
                let fields = laid_out.laid_out_fields(operation);
                laid_out.ask(operation, EDITED[0], &fields).unwrap();
            }
            if step == steps / 2 {
                laid_out.ask(46, EDITED[0], &[&number(1)[..], &[0; 28]].concat()).unwrap();
            }
            let operation = *plain.random.of(ASKED);
            let fields = plain.fields(operation, &sources);
            // Moves by rows and by lines go elsewhere.
            if matches!(operation, 46 | 47) || !ends && operation == 15 && matches!(fields[0..2], [_, 2 | 3]) {
                continue;
            }
            // How far colors are known goes by the rows that were on the screen, and so do the rows and the names told.
            if ends || operation == 39 {
                for round in [&mut *laid_out, &mut *plain] {
                    let open = round.session.documents.get_mut(&EDITED[0]).unwrap();
                    open.highlighter.advance(open.doc.text(), usize::MAX);
                }
            }
            let [one, other] = [laid_out, plain].map(|round| round.ask(operation, EDITED[0], &fields).unwrap());
            // Until then, rows may be sent with a guess where the other engine knows their colors.
            if !ends && one.kind == 2 {
                let [one, other] = [&one, &other].map(|reply| Rows::read(&reply.fields).unwrap());
                assert!(one.is_like(&other), "seed {seed}: {operation} {fields:?}");
                in_layout += 1;
            } else if one.kind != 17 {
                assert!(one.kind == other.kind && one.fields == other.fields, "seed {seed}: {operation} {fields:?}");
                compared += usize::from(ends);
            }
            assert!(!ends || one.kind != 17);
        }
    }
    assert!(compared > 3000 && in_layout > 400, "{compared} and {in_layout} answers were compared");
}

/// Getting ready takes time for each line, also when next to none is left to count.
#[test]
fn a_layout_of_many_lines_is_counted_after_the_request() {
    for (lines, waits) in [(100, false), (2000, true)] {
        let mut session = Session::new();
        let mut ask = |operation: u8, fields: &[u8]| {
            session.answer(&[&number(1)[..], &[operation], &number(1), fields].concat()).unwrap();
            session.documents[&1].is_counting()
        };
        ask(1, &[text("a.txt"), text(&"x\n".repeat(lines))].concat());
        // All but the first line are hidden.
        assert_eq!(ask(46, &[1, 20, 4, 0, 0, 5, 1, 1, lines, 0].map(number).concat()), waits, "{lines} lines");
    }
}
