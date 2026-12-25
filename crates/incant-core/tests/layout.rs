use incant_core::document::{Document, LineEdit, Selection, Unit};
use incant_core::layout::{LONG, Layout, Purpose};
use incant_core::text::Text;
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

fn counted(wrap: Wrap, text: &Text, hidden: &[(usize, usize)], below: &[usize], last: Option<&Layout>) -> Layout {
    let mut layout = Layout::new(wrap, text.line_count(), hidden, below, last);
    assert!(layout.advance(text, usize::MAX));
    layout
}

/// The rows of a line, broken from its start.
fn rows_of(wrap: Wrap, line: &str) -> Vec<&str> {
    let (indent, mut at, mut rows) = (wrap.indent(line), 0, Vec::new());
    while rows.is_empty() || at < line.len() {
        let end = wrap.end(line, at, if at == 0 { 0 } else { indent });
        rows.push(&line[at..end]);
        at = end;
    }
    rows
}

/// Compares a layout with the text broken line by line, and every way to a row with the others.
fn check(layout: &mut Layout, text: &Text, below: &[usize], every: usize) {
    let wrap = layout.wrap();
    let mut number = 0;
    let mut rows = Vec::new();
    for line in 0..text.line_count() {
        let (start, whole) = (text.line_start(line), text.line(line));
        if layout.is_hidden(line) {
            assert_eq!(layout.rows_of(line), 0);
            continue;
        }
        if whole.len() > LONG {
            // Its rows depend on the edits before.
            number += layout.rows_of(line);
            rows.push((line, usize::MAX, whole));
            continue;
        }
        let broken = rows_of(wrap, &whole);
        assert_eq!(layout.rows_of(line), broken.len(), "line {line}: {whole:?}");
        number += broken.len();
        let mut at = start;
        for row in broken {
            rows.push((line, at, row.to_owned()));
            at += row.len();
        }
    }
    assert_eq!(layout.len(), number);
    let mut found = layout.rows_from(text, 0, Purpose::View);
    let (mut number, mut places) = (0, Vec::new());
    for (i, (line, at, row)) in rows.iter().enumerate() {
        if *at < usize::MAX {
            assert_eq!((found.line(), found.position(), found.text()), (*line, *at, row.as_str()));
            assert_eq!(found.number(), number);
            places.push(found.position());
            number += 1;
            assert_eq!(found.go_on(), i + 1 < rows.len());
            continue;
        }
        let (indent, mut column) = (wrap.indent(row), 0);
        loop {
            assert_eq!((found.line(), found.column(), found.number()), (*line, column, number));
            assert_eq!(found.indent(), if column == 0 { 0 } else { indent });
            // The same row as from the text itself, unless a part ends there.
            let end = wrap.end(row, column, found.indent());
            let own = column + found.text().len();
            assert!(own <= end && row[column..].starts_with(found.text()), "row {number} at {column}: {own} {end}");
            places.push(found.position());
            number += 1;
            column = own;
            let goes_on = found.goes_on();
            let more = found.go_on();
            if !goes_on {
                assert_eq!((column, more), (row.len(), i + 1 < rows.len()));
                break;
            }
        }
    }
    assert_eq!(number, layout.len());
    for (row, &at) in places.iter().enumerate().step_by(every) {
        assert_eq!(layout.row_of(text, at, Purpose::Caret), row);
        assert_eq!(layout.rows_from(text, row, Purpose::View).position(), at);
    }
    let first_below = |line: usize| (0..=line).map(|line| layout.rows_of(line)).sum::<usize>();
    let expected: Vec<_> = below.iter().map(|&line| first_below(line)).collect();
    assert_eq!(layout.rows_below(), expected, "below {below:?}");
}

/// Looks for a place and a row from the ones that are remembered, and compares them with what a new layout finds.
fn check_near(layout: &mut Layout, text: &Text, random: &mut Random) {
    let hidden: Vec<_> = (0..text.line_count()).filter(|&l| layout.is_hidden(l)).map(|l| (l, l)).collect();
    let mut anew = counted(layout.wrap(), text, &hidden, &[], None);
    let (at, row) = (text.clamp(random.below(text.len() + 1)), random.below(anew.len()));
    assert_eq!(layout.line_of_row(row), anew.line_of_row(row), "the line of row {row}");
    assert_eq!(layout.row_of(text, at, Purpose::Caret), anew.row_of(text, at, Purpose::Caret), "the row of {at}");
    let start = anew.rows_from(text, row, Purpose::View).position();
    assert_eq!(layout.rows_from(text, row, Purpose::View).position(), start, "the start of row {row}");
}

const PIECES: [&str; 14] = [
    "a",
    "word ",
    "\n",
    "\n\n",
    "\r\n",
    "é",
    "日本",
    "👩‍💻",
    "\t",
    "  ",
    "x\ny\nz",
    "a longer run of words, ",
    "\u{301}",
    "-",
];

fn edit(random: &mut Random, doc: &mut Document) -> Vec<LineEdit> {
    let units = [Unit::Character, Unit::Word, Unit::Line];
    let len = doc.text().len() + 1;
    if random.below(2) == 0 {
        let cursors = (0..1 + random.below(6)).map(|_| {
            let anchor = random.below(len);
            let head = if random.below(3) > 0 { anchor } else { (anchor + random.below(60)).min(len) };
            Selection { anchor, head }
        });
        let cursors: Vec<_> = cursors.collect();
        doc.select(&cursors);
    }
    match random.below(10) {
        0 => doc.insert_line_break(0),
        1 | 2 => doc.erase_backward(units[random.below(3)], 0),
        3 => doc.erase_forward(units[random.below(3)], 0),
        4 => doc.undo(),
        5 => doc.redo(),
        6 => doc.insert(&PIECES[random.below(PIECES.len())].repeat(random.below(40)), 0),
        _ => doc.insert(PIECES[random.below(PIECES.len())], 0),
    }
}

#[test]
fn edits_leave_what_a_count_from_the_start_gives() {
    let mut random = Random(5);
    for round in 0..150 {
        let source: String = (0..random.below(300)).map(|_| PIECES[random.below(PIECES.len())]).collect();
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let wrap = Wrap::new(10 + random.below(30), 1 + random.below(8)).unwrap();
        let lines = doc.text().line_count();
        let hidden: Vec<_> = (0..random.below(5))
            .map(|_| {
                let first = random.below(lines + 2);
                (first, first + random.below(6))
            })
            .collect();
        let mut below: Vec<_> = (0..random.below(6)).map(|_| random.below(lines)).collect();
        let mut layout = counted(wrap, doc.text(), &hidden, &below, None);
        for line in 0..lines {
            let within = line > 0 && hidden.iter().any(|&(first, last)| first <= line && line <= last);
            assert_eq!(layout.is_hidden(line), within);
        }
        check(&mut layout, doc.text(), &below, 1);
        for step in 0..40 {
            let before: Vec<_> = (0..doc.text().line_count()).filter(|&line| layout.is_hidden(line)).collect();
            // The rows looked for last are remembered, and edits before them move them.
            layout.row_of(doc.text(), random.below(doc.text().len() + 1), Purpose::Caret);
            layout.rows_from(doc.text(), random.below(layout.len()), Purpose::View);
            let edits = edit(&mut random, &mut doc);
            layout.edited(&edits);
            // A count that is not over is picked up where it was, edits between or not.
            if step % 3 > 0 {
                while !layout.advance(doc.text(), 1 + random.below(50)) {}
            }
            let moved = |line: usize| edits.iter().fold((line, 0), |place, edit| edit.moved(place)).0;
            below.iter_mut().for_each(|line| *line = moved(*line));
            assert!(layout.advance(doc.text(), usize::MAX));
            check_near(&mut layout, doc.text(), &mut random);
            check(&mut layout, doc.text(), &below, 1);
            // What no edit touched is hidden as before.
            if edits.iter().all(|edit| edit.removed == 0 && edit.inserted == 0) {
                let touched = |line: usize| edits.iter().any(|edit| edit.first == line);
                let mut runs = before.chunk_by(|a, b| a + 1 == *b);
                assert!(
                    runs.all(|run| run.iter().all(|&line| layout.is_hidden(line) != run.iter().any(|&l| touched(l))))
                );
            }
        }
        // The same width again takes over what was counted.
        let hidden = [(random.below(20), random.below(20)), (random.below(20) + 20, 30)];
        let hidden: Vec<_> = hidden.into_iter().filter(|range| range.0 <= range.1).collect();
        let mut again = counted(wrap, doc.text(), &hidden, &[0], Some(&layout));
        check(&mut again, doc.text(), &[0], 1);
        let mut anew = counted(wrap, doc.text(), &hidden, &[0], None);
        assert_eq!(anew.len(), again.len(), "round {round}");
        check(&mut anew, doc.text(), &[0], 7);
    }
}

#[test]
fn a_line_of_several_parts_follows_edits() {
    let mut random = Random(9);
    for piece in ["some words in a row, ", "nothingbutletters", "日本語", "e\u{301}", "\tif 日 "] {
        let source = format!("before\n{}\nafter\n", piece.repeat(4 * LONG / piece.len()));
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let wrap = Wrap::new(37, 4).unwrap();
        let mut layout = counted(wrap, doc.text(), &[], &[0, 1, 2], None);
        check(&mut layout, doc.text(), &[0, 1, 2], 97);
        for step in 0..60 {
            let mut edits = edit(&mut random, &mut doc);
            if step % 10 == 9 {
                // A long stretch goes or comes, also over an end of the line.
                let (from, reach) = (random.below(doc.text().len()), random.below(2 * LONG));
                doc.select(&[Selection { anchor: from, head: from + reach }]);
                layout.edited(&edits);
                edits = doc.insert(&piece.repeat(random.below(2 * LONG) / piece.len()), 0);
            }
            layout.edited(&edits);
            assert!(layout.advance(doc.text(), usize::MAX));
            if step % 5 == 0 {
                let below: Vec<_> = layout.rows_below();
                assert_eq!(below.len(), 3);
                let lines = doc.text().line_count();
                let mut anew = counted(wrap, doc.text(), &[], &[], None);
                check(&mut anew, doc.text(), &[], 997);
                check_long(&mut layout, doc.text(), 997);
                // Parts that end a row early are few.
                assert!(layout.len().abs_diff(anew.len()) <= 40 + 2 * lines, "{} {}", layout.len(), anew.len());
            }
        }
    }
}

/// The rows that go on hang by the line's blanks, so new blanks change those of every part.
#[test]
fn a_long_line_gets_another_indent() {
    for piece in ["some words in a row, ", "日本語"] {
        let mut doc = Document::open(piece.repeat(4 * LONG / piece.len()).as_bytes()).unwrap();
        let wrap = Wrap::new(37, 4).unwrap();
        let mut layout = counted(wrap, doc.text(), &[], &[], None);
        let before = layout.len();
        for (text, erases) in [("        ", false), ("\t", false), ("", true)] {
            doc.select(&[Selection { anchor: 0, head: if erases { 9 } else { 0 } }]);
            let edits = doc.insert(text, 0);
            layout.edited(&edits);
            assert!(layout.advance(doc.text(), usize::MAX));
            check(&mut layout, doc.text(), &[], 499);
            assert_eq!(layout.len() > before + before / 10, !erases);
        }
    }
}

fn check_long(layout: &mut Layout, text: &Text, every: usize) {
    let below = std::mem::take(&mut layout.rows_below());
    assert!(below.is_sorted());
    // The lines are not known here any more, so only the rest is compared.
    let mut same = Layout::new(layout.wrap(), text.line_count(), &[], &[], Some(layout));
    assert!(same.advance(text, usize::MAX));
    check(&mut same, text, &[], every);
}

#[test]
fn what_the_edits_of_a_change_do_to_a_place() {
    let mut doc = Document::open(b"one\ntwo\nthree\n").unwrap();
    let moved = |edits: &[LineEdit], place| edits.iter().fold(place, |place, edit: &LineEdit| edit.moved(place));
    // A line break at the start of a line moves the line, and one in it does not.
    doc.select(&[Selection::cursor(4), Selection::cursor(9)]);
    let edits = doc.insert("\n", 0);
    let places = [(0, 3), (1, 0), (1, 2), (2, 0), (2, 1), (2, 4)].map(|place| moved(&edits, place));
    assert_eq!(places, [(0, 3), (2, 0), (2, 2), (3, 0), (4, 0), (4, 3)]);
    let edits = doc.undo();
    let places = places.map(|place| moved(&edits, place));
    assert_eq!(places, [(0, 3), (1, 0), (1, 2), (2, 0), (2, 1), (2, 4)]);
    // What was removed is where the edit starts.
    doc.select(&[Selection { anchor: 2, head: 10 }]);
    let edits = doc.insert("xy", 0);
    let places = [(0, 1), (0, 2), (0, 3), (1, 1), (2, 1), (2, 2), (2, 5), (3, 0)].map(|place| moved(&edits, place));
    assert_eq!(places, [(0, 1), (0, 2), (0, 2), (0, 2), (0, 2), (0, 4), (0, 7), (1, 0)]);
}
