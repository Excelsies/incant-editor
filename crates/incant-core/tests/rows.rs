//! Moving by the rows of a layout, compared with a plain list of its rows.

use incant_core::document::{Document, Selection, Unit};
use incant_core::layout::{Layout, Purpose};
use incant_core::motion::{Motion, Pick};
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

impl Row {
    /// Whether a head can be behind its last character though the line goes on.
    fn has_place(&self, layout: &Layout) -> bool {
        layout.has_row_ends() && self.goes_on && !self.text.ends_with([' ', '\t'])
    }

    fn end(&self) -> usize {
        self.start + self.text.len()
    }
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

/// Where the heads are, and which of them are at the ends of rows.
fn places(doc: &Document) -> Vec<(usize, bool)> {
    heads(doc).into_iter().enumerate().map(|(i, head)| (head, doc.is_at_row_end(i))).collect()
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
        layout.set_row_ends(random.below(3) > 0);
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
        let (to, is_at_end) = places(&doc)[0];
        let target = if forward { Some(row + count) } else { row.checked_sub(count) };
        match target {
            None => assert_eq!((to, is_at_end), (0, false)),
            Some(target) if target >= all.len() => {
                let last = all.last().unwrap();
                assert_eq!((to, is_at_end), (last.end(), false));
            }
            Some(target) => {
                let has_place = all[target].has_place(&layout);
                let Row { line, start, text, indent, goes_on } = &all[target];
                assert!(*start <= to && to <= start + text.len(), "{source:?}: row {target}, and not at {to}");
                assert!(!layout.is_hidden(*line));
                // The character at the column holds it, or is the last there is.
                let cells = |at: usize| wrap.column(text, *indent, at);
                let next = wrap.characters(text, *indent).find(|(range, _, _)| range.start == to - start);
                assert!(cells(to - start) <= column || to == *start, "{source:?} from {from}");
                match next {
                    Some((range, ..)) => {
                        assert!(cells(range.end) > column || *goes_on && !has_place && range.end == text.len());
                    }
                    None => assert!(!goes_on || has_place),
                }
                assert_eq!(is_at_end, has_place && to == all[target].end(), "{source:?} from {from}");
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
            let has_place = all[row].has_place(&layout) && !is_hidden;
            let expected = match forward {
                true if has_place => all[row].end(),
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
            let expected = (expected, forward && has_place);
            assert_eq!(places(&doc)[0], expected, "{source:?} from {from}, {forward}");
        }
        // From the end of a row, wherever a host puts it. It is one only where the row has a place there.
        let row = random.below(all.len());
        let end = Selection::cursor(all[row].end());
        let (has_place, line) = (all[row].has_place(&layout), all[row].line);
        let there = row + usize::from(all[row].goes_on && !has_place);
        let have_place: Vec<_> = all.iter().map(|row| row.has_place(&layout)).collect();
        let mut go = |forward, motion| {
            place(&mut doc, &[]);
            doc.select_at_row_ends(&[end], &[0]);
            assert_eq!(layout.row_of_head(doc.text(), end.head, true), there, "{source:?} at {}", end.head);
            doc.move_by_rows(&mut layout, forward, motion, 1, false);
            (places(&doc)[0], doc.text().line_start(line), doc.text().line_end(line))
        };
        if has_place {
            let ((to, is_at_end), _, line_end) = go(true, Motion::LineEdge);
            assert_eq!((to, is_at_end), (line_end, false), "{source:?} from the end of row {row}");
            let ((to, is_at_end), line_start, _) = go(false, Motion::LineEdge);
            assert!(!is_at_end && (all[row].start == line_start || to == all[row].start), "{source:?} {row}");
            assert!((line_start..=all[row].end()).contains(&to));
            let column = wrap.column(&all[row].text, all[row].indent, all[row].text.len());
            for (to_row, forward) in [(Some(row + 1), true), (row.checked_sub(1), false)] {
                let Some(to_row) = to_row else { continue };
                let ((to, is_at_end), ..) = go(forward, Motion::Line);
                let next = &all[to_row];
                let (at, is_wide) = (to - next.start, wrap.column(&next.text, next.indent, next.text.len()) > column);
                assert!(at <= next.text.len() && wrap.column(&next.text, next.indent, at) <= column || at == 0);
                assert_eq!(is_at_end, at == next.text.len() && next.goes_on);
                let is_end = is_at_end || !next.goes_on && at == next.text.len();
                assert!(is_end || is_wide || !have_place[to_row] && next.goes_on, "{source:?} {row} to {to_row}");
            }
        } else {
            let from = go(true, Motion::Line);
            place(&mut doc, &[end]);
            doc.move_by_rows(&mut layout, true, Motion::Line, 1, false);
            assert_eq!(places(&doc)[0], from.0, "{source:?} from the end of row {row}");
        }
        // Several selections go as each alone, from the ends of rows as from elsewhere, and one step at a time as all at
        // once. Where some come to the end of a row and others to the start of the next, the caret's side counts.
        let mut numbers = Vec::new();
        let given: Vec<_> = (0..1 + random.below(6))
            .map(|i| {
                let head = if random.below(2) == 1 { all[random.below(all.len())].end() } else { at(&mut random).head };
                (random.below(3) > 0).then(|| numbers.push(i));
                Selection { anchor: if random.below(2) == 1 { head } else { at(&mut random).head }, head }
            })
            .collect();
        for (motion, extend) in [(Motion::Line, false), (Motion::LineEdge, true), (Motion::Line, true)] {
            place(&mut doc, &[]);
            doc.select_at_row_ends(&given, &numbers);
            let (from, caret) = (doc.selections().to_vec(), doc.primary());
            let sides: Vec<_> = (0..from.len()).map(|i| doc.is_at_row_end(i)).collect();
            doc.move_by_rows(&mut layout, forward, motion, count, extend);
            let (moved, at_ends) = (doc.selections().to_vec(), places(&doc));
            let alone: Vec<_> = (0..from.len())
                .map(|i| {
                    place(&mut doc, &[]);
                    doc.select_at_row_ends(&from[i..=i], &[0][..usize::from(sides[i])]);
                    doc.move_by_rows(&mut layout, forward, motion, count, extend);
                    (doc.selections()[0], doc.is_at_row_end(0))
                })
                .collect();
            doc.select(&alone.iter().map(|&(s, _)| s).collect::<Vec<_>>());
            assert_eq!(moved, doc.selections(), "{source:?} {given:?} {numbers:?}");
            for (head, is_at_end) in at_ends {
                let some = alone.iter().any(|&(s, is_at_end)| s.head == head && is_at_end);
                let expected = if alone[caret].0.head == head { alone[caret].1 } else { some };
                assert_eq!(is_at_end, expected, "{source:?} at {head} from {given:?} {numbers:?}");
            }
        }
        let cursors = [at(&mut random)];
        place(&mut doc, &cursors[..1]);
        (0..count).for_each(|_| doc.move_by_rows(&mut layout, forward, Motion::Line, 1, false));
        let steps = places(&doc);
        place(&mut doc, &cursors[..1]);
        doc.move_by_rows(&mut layout, forward, Motion::Line, count, false);
        // Past an end the column is still known, but a step at a time stays there as well.
        assert_eq!(places(&doc), steps, "{source:?} {count} from {:?}", cursors[0]);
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

/// One word of three rows of ten characters and one of five.
fn one_word(has_row_ends: bool) -> (Document, Layout) {
    let mut doc = Document::open("abcdefghij".repeat(3).as_bytes()).unwrap();
    doc.move_heads(true, Motion::Document, 1, false);
    doc.insert("12345", 0);
    let mut layout = laid_out(&doc, 10, &[]);
    layout.set_row_ends(has_row_ends);
    assert_eq!(rows(&mut layout, &doc).iter().map(|row| row.start).collect::<Vec<_>>(), [0, 10, 20, 30]);
    (doc, layout)
}

#[test]
fn the_end_of_a_row_inside_a_word_is_behind_its_last_character() {
    let (mut doc, mut layout) = one_word(true);
    for (from, end) in [(3, 10), (13, 20), (10, 20), (29, 30)] {
        doc.select(&[Selection::cursor(from)]);
        doc.move_by_rows(&mut layout, true, Motion::LineEdge, 1, false);
        assert_eq!(places(&doc), [(end, true)], "from {from}");
        assert_eq!(layout.row_of_head(doc.text(), end, true), end / 10 - 1);
        // Once more goes to the end of the line.
        doc.move_by_rows(&mut layout, true, Motion::LineEdge, 1, false);
        assert_eq!(places(&doc), [(35, false)], "from {from}");
    }
    doc.move_by_rows(&mut layout, true, Motion::LineEdge, 1, false);
    assert_eq!(places(&doc), [(35, false)]);
    // Selecting takes the last character of the row with it.
    doc.select(&[Selection::cursor(12)]);
    doc.move_by_rows(&mut layout, true, Motion::LineEdge, 1, true);
    assert_eq!((doc.selections(), doc.is_at_row_end(0)), (&[Selection { anchor: 12, head: 20 }][..], true));
}

#[test]
fn a_program_that_knows_no_row_ends_gets_none() {
    let (mut doc, mut layout) = one_word(false);
    doc.select(&[Selection::cursor(3)]);
    doc.move_by_rows(&mut layout, true, Motion::LineEdge, 1, false);
    assert_eq!(places(&doc), [(9, false)]);
    doc.move_by_rows(&mut layout, true, Motion::LineEdge, 1, false);
    assert_eq!(places(&doc), [(35, false)]);
    // One that was put there anyway counts as at the start of the row below.
    doc.select_at_row_ends(&[Selection::cursor(10)], &[0]);
    assert_eq!(layout.row_of_head(doc.text(), 10, true), 1);
    doc.move_by_rows(&mut layout, true, Motion::Line, 1, false);
    assert_eq!(places(&doc), [(20, false)]);
}

#[test]
fn up_and_down_stay_at_the_right_edge() {
    let (mut doc, mut layout) = one_word(true);
    let mut go = |doc: &mut Document, forward| {
        doc.move_by_rows(&mut layout, forward, Motion::Line, 1, false);
        places(doc)[0]
    };
    doc.select_at_row_ends(&[Selection::cursor(10)], &[0]);
    assert_eq!([(); 3].map(|()| go(&mut doc, true)), [(20, true), (30, true), (35, false)]);
    // The shorter last row does not change where they aim.
    assert_eq!([(); 4].map(|()| go(&mut doc, false)), [(30, true), (20, true), (10, true), (0, false)]);
    // The same place in the text at the start of the row aims elsewhere, also right after the end was left there.
    doc.select_at_row_ends(&[Selection::cursor(10)], &[0]);
    go(&mut doc, true);
    doc.select(&[Selection::cursor(20)]);
    assert_eq!(go(&mut doc, true), (30, false));
}

#[test]
fn whatever_else_moves_or_edits_leaves_the_end_of_the_row() {
    type Act = fn(&mut Document);
    let acts: [(&str, Act, usize); 9] = [
        ("left", |doc| doc.move_heads(false, Motion::Character, 1, false), 9),
        ("right", |doc| doc.move_heads(true, Motion::Character, 1, false), 11),
        ("select", |doc| doc.select(&[Selection::cursor(10)]), 10),
        ("typing", |doc| drop(doc.insert("x", 0)), 11),
        ("erase", |doc| drop(doc.erase_backward(Unit::Character, 0)), 9),
        ("undo", |doc| drop(doc.undo()), 30),
        ("a line", |doc| doc.pick(10, Pick::Line, false, true), 35),
        ("cursor", |doc| doc.pick(10, Pick::Cursor, false, false), 10),
        ("go", |doc| doc.go_to(0, 10), 10),
    ];
    for (name, act, head) in acts {
        let (mut doc, _) = one_word(true);
        doc.select_at_row_ends(&[Selection::cursor(10)], &[0]);
        assert_eq!(places(&doc), [(10, true)]);
        act(&mut doc);
        assert_eq!(places(&doc), [(head, false)], "{name}");
    }
}

#[test]
fn a_cursor_is_added_at_the_end_of_a_row() {
    let (mut doc, _) = one_word(true);
    doc.pick(10, Pick::Cursor, false, true);
    doc.pick(20, Pick::Cursor, true, false);
    doc.pick(30, Pick::Cursor, true, true);
    assert_eq!(places(&doc), [(10, true), (20, false), (30, true)]);
    assert_eq!(doc.caret(), 30);
    // At a place that has one, the last click counts.
    doc.pick(30, Pick::Cursor, true, false);
    doc.pick(20, Pick::Cursor, true, true);
    assert_eq!(places(&doc), [(10, true), (20, true), (30, false)]);
    // Two selections meet in one place of the text, and it is the caret that says where that is.
    let two = [Selection { anchor: 4, head: 10 }, Selection { anchor: 13, head: 10 }];
    for (given, at_ends, expected) in
        [([0, 1], &[1][..], true), ([1, 0], &[1], true), ([0, 1], &[0], false), ([0, 1], &[1, 0], true)]
    {
        doc.select_at_row_ends(&given.map(|i: usize| two[i]), at_ends);
        assert_eq!((doc.selections(), places(&doc)), (&two[..], vec![(10, expected); 2]), "{given:?} {at_ends:?}");
    }
    // They may come in any order, and lie past the end or inside of a character.
    let mut wide = Document::open("日本語日本語".as_bytes()).unwrap();
    wide.select_at_row_ends(&[16, 4, 99].map(Selection::cursor), &[2, 0, 1]);
    assert_eq!(places(&wide), [(3, true), (15, true), (18, true)]);
}

#[test]
fn the_caret_stays_with_its_selection() {
    let (mut doc, mut layout) = one_word(true);
    let three = [Selection { anchor: 24, head: 20 }, Selection::cursor(3), Selection { anchor: 14, head: 10 }];
    for (first, head) in [(0, 20), (1, 30), (2, 13)] {
        // The caret is that of the last one given.
        let given = [three[first], three[(first + 1) % 3], three[(first + 2) % 3]];
        doc.select(&given);
        doc.move_by_rows(&mut layout, true, Motion::Line, 1, false);
        assert_eq!((heads(&doc), doc.caret()), (vec![13, 20, 30], head), "{given:?}");
    }
}

#[test]
fn picking_one_more_leaves_the_others_at_the_ends_of_rows() {
    for what in [Pick::Cursor, Pick::Word, Pick::Line] {
        let mut doc = Document::open(("abcdefghij".repeat(3) + "\none two").as_bytes()).unwrap();
        doc.select_at_row_ends(&[Selection::cursor(10)], &[0]);
        doc.pick(36, what, true, false);
        assert_eq!((doc.selections().len(), places(&doc)[0]), (2, (10, true)), "{what:?}");
    }
}

#[test]
fn a_row_and_the_one_above_it_agree_on_the_place_between_them() {
    let line = ["abcdefghijklm", " ", "no\t", "日本語日本語", "é", "\t\t", "a b  c"].concat();
    let doc = Document::open((line.repeat(9000) + "\n" + &line).as_bytes()).unwrap();
    let (mut with, mut without) = (0, 0);
    for has_row_ends in [true, false] {
        let mut layout = laid_out(&doc, 11, &[]);
        layout.set_row_ends(has_row_ends);
        let mut rows = layout.rows_from(doc.text(), 0, Purpose::View);
        let mut above = false;
        loop {
            assert_eq!(rows.has_place_above(), above, "at {}", rows.position());
            above = rows.has_place_at_end();
            assert!(has_row_ends || !above);
            *(if above { &mut with } else { &mut without }) += 1;
            if !rows.go_on() {
                break;
            }
        }
    }
    assert!(with > 1000 && without > 1000, "{with} {without}");
}

#[test]
fn a_selection_that_takes_in_others_keeps_the_end_of_the_row() {
    // A head that is still one stays where it was put.
    let (mut doc, mut layout) = one_word(true);
    let cursors = [3, 10].map(Selection::cursor);
    doc.select_at_row_ends(&cursors, &[1]);
    doc.move_by_rows(&mut layout, true, Motion::Line, 1, true);
    assert_eq!((doc.selections(), places(&doc)), (&[Selection { anchor: 3, head: 20 }][..], vec![(20, true)]));
    doc.select_at_row_ends(&[Selection { anchor: 5, head: 15 }, Selection { anchor: 12, head: 20 }], &[1]);
    assert_eq!((doc.selections(), places(&doc)), (&[Selection { anchor: 5, head: 20 }][..], vec![(20, true)]));
    doc.select(&[Selection { anchor: 3, head: 10 }]);
    doc.pick(10, Pick::Cursor, true, true);
    assert_eq!((doc.selections(), places(&doc)), (&[Selection { anchor: 3, head: 10 }][..], vec![(10, true)]));
    // The other end is none.
    let both_ways = [Selection { anchor: 10, head: 0 }, Selection { anchor: 0, head: 10 }];
    doc.select_at_row_ends(&both_ways, &[1]);
    assert_eq!((doc.selections(), places(&doc)), (&both_ways[..1], vec![(0, false)]));
}
