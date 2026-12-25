//! Moving by the rows of a layout, compared with a plain list of its rows.

use incant_core::document::{Document, Selection};
use incant_core::layout::{Layout, Purpose};
use incant_core::motion::Motion;
use incant_core::wrap::Wrap;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

struct Row {
    line: usize,
    start: usize,
    text: String,
    indent: usize,
    goes_on: bool,
}

fn rows(layout: &mut Layout, doc: &Document) -> Vec<Row> {
    let mut rows = layout.rows_from(doc.text(), 0, Purpose::View);
    let mut all = Vec::new();
    loop {
        let (line, start, text) = (rows.line(), rows.position(), rows.text().to_owned());
        all.push(Row { line, start, text, indent: rows.indent(), goes_on: rows.goes_on() });
        if !rows.go_on() {
            return all;
        }
    }
}

fn laid_out(doc: &Document, width: usize, hidden: &[(usize, usize)]) -> Layout {
    let mut layout = Layout::new(Wrap::new(width, 4).unwrap(), doc.text().line_count(), hidden, &[], None);
    layout.advance(doc.text(), usize::MAX);
    layout
}

fn heads(doc: &Document) -> Vec<usize> {
    doc.selections().iter().map(|s| s.head).collect()
}

/// Puts the cursors there, without the columns that up and down aimed at before.
fn place(doc: &mut Document, cursors: &[Selection]) {
    doc.move_heads(true, Motion::Document, 1, false);
    doc.select(cursors);
}

const PIECES: [&str; 12] =
    ["a", "word ", "\n", "\n\n", "\r\n", "é", "日本", "👩‍💻", "\t", "  ", "a longer run of words, ", "\u{301}"];

#[test]
fn moves_go_from_row_to_row() {
    let mut random = Random(3);
    for _ in 0..2000 {
        let source: String = (0..1 + random.below(80)).map(|_| PIECES[random.below(PIECES.len())]).collect();
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let hidden: Vec<_> = (0..random.below(3))
            .map(|_| {
                let first = random.below(doc.text().line_count());
                (first, first + random.below(3))
            })
            .collect();
        let mut layout = laid_out(&doc, 10 + random.below(25), &hidden);
        let wrap = layout.wrap();
        let all = rows(&mut layout, &doc);
        let count = 1 + random.below(5);
        let at = |random: &mut Random| Selection::cursor(random.below(source.len() + 1));
        // One cursor first, to compare it with the list of rows.
        doc.select(&[at(&mut random)]);
        let from = doc.selections()[0].head;
        let is_hidden = layout.is_hidden(doc.text().line_of(from));
        let row = all.iter().rposition(|row| row.start <= from).unwrap();
        assert_eq!(layout.row_of(doc.text(), from, Purpose::Caret), row);
        let forward = random.below(2) == 1;
        let inside = if is_hidden { all[row].text.len() } else { from - all[row].start };
        let column = wrap.column(&all[row].text, all[row].indent, inside);
        doc.move_by_rows(&mut layout, forward, Motion::Line, count, false);
        let to = heads(&doc)[0];
        let target = if forward { Some(row + count) } else { row.checked_sub(count) };
        match target {
            None => assert_eq!(to, 0),
            Some(target) if target >= all.len() => {
                let last = all.last().unwrap();
                assert_eq!(to, last.start + last.text.len());
            }
            Some(target) => {
                let Row { line, start, text, indent, goes_on } = &all[target];
                assert!(*start <= to && to <= start + text.len(), "{source:?}: row {target}, and not at {to}");
                assert!(!layout.is_hidden(*line));
                // The character at the column holds it, or is the last there is.
                let cells = |at: usize| wrap.column(text, *indent, at);
                let next = wrap.characters(text, *indent).find(|(range, _, _)| range.start == to - start);
                assert!(cells(to - start) <= column || to == *start, "{source:?} from {from}");
                match next {
                    Some((range, ..)) => assert!(cells(range.end) > column || *goes_on && range.end == text.len()),
                    None => assert!(!goes_on),
                }
                // A caret that was put inside a character comes back in front of it.
                let mut edges = wrap.characters(&all[row].text, all[row].indent).map(|(range, _, _)| range.start);
                if !is_hidden && (inside == all[row].text.len() || edges.any(|edge| edge == inside)) {
                    doc.move_by_rows(&mut layout, !forward, Motion::Line, count, false);
                    // On either side of characters without a width, which stand in the same cell.
                    let back = heads(&doc)[0].checked_sub(all[row].start).filter(|&at| at <= all[row].text.len());
                    let cell = back.map(|at| wrap.column(&all[row].text, all[row].indent, at));
                    assert_eq!(cell, Some(column), "{source:?} there and back from {from}");
                }
            }
        }
        // To the edges, from each place as it comes.
        for forward in [true, false] {
            place(&mut doc, &[Selection::cursor(from)]);
            let (start, end) =
                (doc.text().line_start(doc.text().line_of(from)), doc.text().line_end(doc.text().line_of(from)));
            let first = start
                + doc.text().line(doc.text().line_of(from)).find(|c: char| !c.is_whitespace()).unwrap_or(end - start);
            doc.move_by_rows(&mut layout, forward, Motion::LineEdge, 1, false);
            let last = wrap.characters(&all[row].text, all[row].indent).last().map_or(0, |(range, ..)| range.start);
            let expected = match forward {
                true if is_hidden || !all[row].goes_on || from == all[row].start + last => end,
                true => all[row].start + last,
                false if is_hidden || all[row].start == start || from == all[row].start => {
                    if from == first {
                        start
                    } else {
                        first
                    }
                }
                false => all[row].start,
            };
            assert_eq!(heads(&doc)[0], expected, "{source:?} from {from}, {forward}");
        }
        // Several cursors go as each alone, and one step at a time as all at once.
        let cursors: Vec<_> = (0..1 + random.below(6)).map(|_| at(&mut random)).collect();
        doc.select(&cursors);
        let cursors = doc.selections().to_vec();
        for motion in [Motion::Line, Motion::LineEdge] {
            let mut alone: Vec<_> = cursors
                .iter()
                .map(|&cursor| {
                    place(&mut doc, &[cursor]);
                    doc.move_by_rows(&mut layout, forward, motion, count, false);
                    heads(&doc)[0]
                })
                .collect();
            alone.sort_unstable();
            alone.dedup();
            place(&mut doc, &cursors);
            doc.move_by_rows(&mut layout, forward, motion, count, false);
            assert_eq!(heads(&doc), alone, "{source:?} {cursors:?}");
        }
        place(&mut doc, &cursors[..1]);
        (0..count).for_each(|_| doc.move_by_rows(&mut layout, forward, Motion::Line, 1, false));
        let steps = heads(&doc);
        place(&mut doc, &cursors[..1]);
        doc.move_by_rows(&mut layout, forward, Motion::Line, count, false);
        // Past an end the column is still known, but a step at a time stays there as well.
        assert_eq!(heads(&doc), steps, "{source:?} {count} from {:?}", cursors[0]);
    }
}

#[test]
fn the_column_is_kept_in_cells_over_shorter_rows() {
    let mut doc = Document::open("日本語日本語\nab\nabcdefgh\n".as_bytes()).unwrap();
    let mut layout = laid_out(&doc, 20, &[]);
    doc.select(&[Selection::cursor(9)]);
    doc.move_by_rows(&mut layout, true, Motion::Line, 1, false);
    assert_eq!(heads(&doc), [21]);
    doc.move_by_rows(&mut layout, true, Motion::Line, 1, false);
    assert_eq!(heads(&doc), [22 + 6]);
    // Without the layout a column is a character, and what was kept in cells does not count.
    doc.move_heads(false, Motion::Line, 2, false);
    assert_eq!(heads(&doc), [18]);
    doc.move_by_rows(&mut layout, true, Motion::Line, 2, true);
    assert_eq!(doc.selections(), [Selection { anchor: 18, head: 22 + 8 }]);
}
