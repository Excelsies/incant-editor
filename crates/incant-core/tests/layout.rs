use incant_core::document::{Document, LineEdit, Selection, Unit};
use incant_core::layout::{LONG, Layout, Purpose};
use incant_core::replace::Search;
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
            if own < end {
                let mut edges =
                    wrap.characters(&row[column..end], found.indent()).map(|(range, ..)| column + range.end);
                assert!(edges.any(|edge| edge == own), "row {number} at {column} cuts a character at {own}");
            }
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
        0 => doc.insert_line_break(usize::MAX, 0).unwrap(),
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
            let mut edits = Vec::new();
            // Another change may come before the first is counted.
            for _ in 0..1 + usize::from(step % 4 == 0) {
                let mut change = edit(&mut random, &mut doc);
                // An undo step may hold several.
                (0..random.below(3)).for_each(|_| change.extend(edit(&mut random, &mut doc)));
                layout.edited(&change);
                // A line that is joined to another one is that one from then on.
                let moved = |line: usize| change.iter().fold((line, 0), |place, edit| edit.moved(place)).0;
                below.iter_mut().for_each(|line| *line = moved(*line));
                edits.push(change);
            }
            // A count that is not over is picked up where it was, edits between or not.
            if step % 3 > 0 {
                while !layout.advance(doc.text(), 1 + random.below(50)) {}
            }
            assert!(layout.advance(doc.text(), usize::MAX));
            check_near(&mut layout, doc.text(), &mut random);
            check(&mut layout, doc.text(), &below, 1);
            // What no edit touched is hidden as before.
            if edits.iter().flatten().all(|edit| edit.removed == 0 && edit.inserted == 0) {
                let touched = |line: usize| edits.iter().flatten().any(|edit| edit.first == line);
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

/// However many changes are made, undone and made again at once, lines between them stay hidden, and what is shown
/// below a line stays there.
#[test]
fn many_changes_at_once_leave_the_lines_between_them_alone() {
    type Change = fn(&mut Document) -> Vec<LineEdit>;
    let pasted = |doc: &mut Document| doc.insert(&("y".repeat(69) + "\n").repeat(160), 0);
    let typed = |doc: &mut Document| doc.insert("x", 0);
    let replaced = |doc: &mut Document| {
        let search = Search { pattern: "word", match_case: true, whole_words: false, regex: false };
        doc.replace_matches(search, "other\n", false, usize::MAX, 0).unwrap()
    };
    let wrap = Wrap::new(80, 4).unwrap();
    for (count, change) in [(100, pasted as Change), (15_000, typed), (300, replaced), (15_000, replaced)] {
        // Every third line is hidden, and so are some of those behind the changes.
        let source = "word\nab\nab\n".repeat(count) + &"ab\n".repeat(20);
        let mut doc = Document::open(source.as_bytes()).unwrap();
        doc.select(&(0..count).map(|i| Selection::cursor(i * 11)).collect::<Vec<_>>());
        let hidden: Vec<_> = (0..count + 3).map(|i| (i * 3 + 1, i * 3 + 1)).collect();
        let lines: Vec<_> = (0..count).step_by(count / 100).map(|i| i * 3 + 2).collect();
        let mut layout = counted(wrap, doc.text(), &hidden, &lines, None);
        let before = doc.text().line_count();
        let steps: [Change; 4] = [change, |doc| doc.undo(), |doc| doc.redo(), |doc| doc.undo()];
        for (step, make) in steps.into_iter().enumerate() {
            layout.edited(&make(&mut doc));
            layout.advance(doc.text(), usize::MAX);
            let added = (doc.text().line_count() - before) / count;
            let moved = |line: usize| line + added * (line / 3 + 1).min(count);
            let still: Vec<_> = (0..doc.text().line_count()).filter(|&line| layout.is_hidden(line)).collect();
            assert_eq!(still, hidden.iter().map(|&(line, _)| moved(line)).collect::<Vec<_>>(), "{count}, step {step}");
            let first_below = |line: usize| moved(line) + 1 - (line / 3 + 1);
            assert_eq!(layout.rows_below(), lines.iter().map(|&line| first_below(line)).collect::<Vec<_>>());
        }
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

/// Where the rows of a text start.
fn starts(layout: &mut Layout, text: &Text) -> Vec<usize> {
    let mut rows = layout.rows_from(text, 0, Purpose::View);
    let mut starts = vec![rows.position()];
    while rows.go_on() {
        starts.push(rows.position());
    }
    starts
}

/// The starts of the rows around those of the first parts.
fn near_parts(starts: &[usize]) -> Vec<usize> {
    let near = |part: usize| starts.partition_point(|&at| at < part * LONG);
    [1, 2].into_iter().flat_map(|part| starts[near(part) - 2..near(part) + 2].iter().copied()).collect()
}

/// Laid out again, the rows are those of the text itself.
fn check_again(layout: &Layout, text: &Text) {
    let mut again = counted(layout.wrap(), text, &[], &[], Some(layout));
    let mut anew = counted(layout.wrap(), text, &[], &[], None);
    assert!(starts(&mut again, text) == starts(&mut anew, text), "{} cells: rows end early", layout.wrap().width());
}

/// The parts that stay can be whole ones, of which the last row of one and the first of the next have room in one now.
#[test]
fn a_whole_part_goes() {
    let wrap = Wrap::new(20, 4).unwrap();
    let mut doc = Document::open("abcdefghi abcdefghijklmnopqrs ".repeat(5 * LONG / 30).as_bytes()).unwrap();
    let mut layout = counted(wrap, doc.text(), &[], &[], None);
    let near = near_parts(&starts(&mut layout, doc.text()));
    for (i, &anchor) in near.iter().enumerate() {
        for &head in &near[i + 1..] {
            doc.select(&[Selection { anchor, head }]);
            layout.edited(&doc.insert("", 0));
            assert!(layout.advance(doc.text(), usize::MAX));
            check(&mut layout, doc.text(), &[], 499);
            check_again(&layout, doc.text());
            doc.undo();
            layout = counted(wrap, doc.text(), &[], &[], None);
        }
    }
}

#[test]
fn a_part_starts_with_a_character_after_every_edit() {
    let (flags, family) = ("🇦🇧".repeat(3 * LONG / 8), "👩‍👩‍👧".repeat(3 * LONG / 18));
    let wrap = Wrap::new(60, 4).unwrap();
    let texts = ["nothingbutletters".repeat(12_000), "日本語".repeat(20_000), flags, family, "e\u{301}".repeat(65_000)];
    for source in texts {
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let mut layout = counted(wrap, doc.text(), &[], &[], None);
        let near = near_parts(&starts(&mut layout, doc.text()));
        for at in near {
            // What joins the character before it, or the one behind it, or shifts the halves of flags.
            for (at, text) in [
                (at, "\u{301}"),
                (at, "\u{200D}"),
                (at, "\u{FE0F}"),
                (at, "\u{1F1E8}"),
                (at + 9, "\u{1F1E8}"),
                (at.saturating_sub(500), "\u{1F1E8}"),
                (at, "x\u{200D}"),
                (at, "x\u{301}"),
            ] {
                doc.select(&[Selection::cursor(at)]);
                let mut edits = doc.insert(text, 0);
                for takes_back in [false, true] {
                    if takes_back {
                        edits = doc.undo();
                    }
                    layout.edited(&edits);
                    assert!(layout.advance(doc.text(), usize::MAX));
                    check(&mut layout, doc.text(), &[], 499);
                }
            }
        }
    }
}

/// Text goes so that a mark comes to stand where a part starts, and whole parts go, which leaves none to count.
#[test]
fn a_part_starts_with_a_character_after_text_went() {
    let wrap = Wrap::new(60, 4).unwrap();
    let plain = "nothingbutletters".repeat(16_000);
    let mut layout = counted(wrap, Document::open(plain.as_bytes()).unwrap().text(), &[], &[], None);
    let near = near_parts(&starts(&mut layout, Document::open(plain.as_bytes()).unwrap().text()));
    for &from in &near {
        for &to in near.iter().filter(|&&to| to >= from) {
            let mut source = plain.clone();
            source.insert(to, '\u{301}');
            let mut doc = Document::open(source.as_bytes()).unwrap();
            let mut layout = counted(wrap, doc.text(), &[], &[], None);
            for (anchor, head) in [(from, to), (from - 1, to)] {
                doc.select(&[Selection { anchor, head }]);
                layout.edited(&doc.insert("", 0));
                assert!(layout.advance(doc.text(), usize::MAX));
                check(&mut layout, doc.text(), &[], 499);
                check_again(&layout, doc.text());
                layout.edited(&doc.undo());
                assert!(layout.advance(doc.text(), usize::MAX));
                check(&mut layout, doc.text(), &[], 499);
                check_again(&layout, doc.text());
            }
        }
    }
}

/// Rows that edits left short, or that end where a row must not, are those of the text again once it is laid out anew.
#[test]
fn laying_out_again_gives_what_the_text_does() {
    let mut random = Random(3);
    let mut early = 0;
    for piece in ["some words in a row, ", "nothingbutletters", "日本「語", "e\u{301}", "🇦🇧🇨"] {
        let source = format!("before\n{}\nafter\n", piece.repeat(5 * LONG / piece.len()));
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let wrap = Wrap::new(20, 4).unwrap();
        let mut layout = counted(wrap, doc.text(), &[], &[], None);
        for _ in 0..40 {
            for _ in 0..3 {
                let at = random.below(doc.text().len());
                doc.select(&[Selection::cursor(at)]);
                let breaks = random.below(3) == 0;
                let edits =
                    if breaks { doc.insert_line_break(usize::MAX, 0).unwrap() } else { doc.insert("xyz「", 0) };
                layout.edited(&edits);
                // Few breaks stay, as they would soon leave no long line.
                if if breaks { random.below(20) > 0 } else { random.below(4) == 0 } {
                    layout.edited(&doc.undo());
                }
                assert!(layout.advance(doc.text(), usize::MAX));
            }
            let from_text = starts(&mut counted(wrap, doc.text(), &[], &[], None), doc.text());
            early += usize::from(starts(&mut layout, doc.text()) != from_text);
            layout = counted(wrap, doc.text(), &[(2, 2)], &[], Some(&layout));
            layout = counted(wrap, doc.text(), &[], &[], Some(&layout));
            assert!(starts(&mut layout, doc.text()) == from_text, "{piece} laid out again");
        }
    }
    assert!(early > 20, "{early} with rows that end early");
}

/// A key in a long line counts the part it is in, and no more.
#[test]
fn a_key_in_a_long_line_counts_one_part() {
    for piece in ["some words in a row, ", "nothingbutletters", "日本語"] {
        let mut doc = Document::open(piece.repeat(20 * LONG / piece.len()).as_bytes()).unwrap();
        let mut layout = counted(Wrap::new(20, 4).unwrap(), doc.text(), &[], &[], None);
        for key in 0..20 {
            doc.select(&[Selection::cursor(5 * LONG + key)]);
            layout.edited(&doc.insert("x", 0));
            // One turn counts one part, and the next finds that nothing is left.
            layout.advance(doc.text(), 1);
            assert!(layout.advance(doc.text(), 1), "key {key} in {piece}");
        }
        // Laying out again counts from where a row ends early, and nothing when none does.
        let mut last = counted(layout.wrap(), doc.text(), &[], &[], Some(&layout));
        for _ in 0..2 {
            let mut again = Layout::new(layout.wrap(), 1, &[], &[], Some(&last));
            assert!(again.advance(doc.text(), 1), "{piece} is counted again");
            last = again;
        }
    }
}

/// Turns of the same work count about as much of a text as they take time for, whatever its lines are like.
#[test]
fn work_is_what_lines_rows_and_bytes_cost() {
    let turns = |piece: &str, width: usize| {
        let doc = Document::open(piece.repeat((4 << 20) / piece.len()).as_bytes()).unwrap();
        let mut layout = Layout::new(Wrap::new(width, 4).unwrap(), doc.text().line_count(), &[], &[], None);
        (1..).find(|_| layout.advance(doc.text(), 10_000)).unwrap()
    };
    // A line has a cost of its own, a longer one a higher one, and rows add to it.
    let (empty, short, long) = (turns("\n", 1000), turns("let a = 1;\n", 1000), turns(&("x".repeat(990) + "\n"), 1000));
    assert!(empty > 5 * short && short > 2 * long && long > 20, "{empty} {short} {long}");
    let (narrow, wide) = (turns("some words in a row, ", 10), turns("some words in a row, ", 1000));
    assert!(narrow > 2 * wide, "{narrow} {wide}");
}

/// The rows of a layout that is not touched by edits are those of the lines, parts or not.
fn check_exact(layout: &mut Layout, text: &Text) {
    let mut wanted = Vec::new();
    for line in (0..text.line_count()).filter(|&line| !layout.is_hidden(line)) {
        let (mut at, whole) = (text.line_start(line), text.line(line));
        for row in rows_of(layout.wrap(), &whole) {
            wanted.push(at);
            at += row.len();
        }
    }
    assert_eq!(layout.len(), wanted.len());
    assert!(starts(layout, text) == wanted);
}

#[test]
fn parts_end_where_rows_of_any_width_do() {
    for piece in ["nothingbutletters", "日本「語", "some words in a row, ", "\u{200B}"] {
        let doc = Document::open(piece.repeat(4 * LONG / piece.len()).as_bytes()).unwrap();
        for width in [10, 61, 200, 999] {
            check_exact(&mut counted(Wrap::new(width, 4).unwrap(), doc.text(), &[], &[], None), doc.text());
        }
    }
}

/// Lines of many rows, in parts or not, are hidden and shown again.
#[test]
fn long_lines_are_hidden_and_shown() {
    let source = format!("one\n{}\ntwo\n{}\nthree", "ab ".repeat(9000), "nothingbutletters".repeat(9000));
    let doc = Document::open(source.as_bytes()).unwrap();
    let wrap = Wrap::new(20, 4).unwrap();
    let mut layout = counted(wrap, doc.text(), &[], &[4], None);
    for hidden in [&[(1, 1)][..], &[(3, 3)], &[(1, 3)], &[], &[(2, 3)], &[(3, 4)], &[]] {
        layout = counted(wrap, doc.text(), hidden, &[4], Some(&layout));
        check_exact(&mut layout, doc.text());
        assert_eq!(layout.rows_below(), [layout.len()], "{hidden:?}");
    }
}

/// What was counted for another text is of no use.
#[test]
fn a_layout_takes_over_only_what_has_as_many_lines() {
    let wrap = Wrap::new(20, 4).unwrap();
    let texts = ["a\nb", "a\nb\nsome words that take two rows\n", "a"].map(|t| Document::open(t.as_bytes()).unwrap());
    let mut last = counted(wrap, texts[0].text(), &[], &[], None);
    for doc in &texts {
        last = counted(wrap, doc.text(), &[], &[], Some(&last));
        check_exact(&mut last, doc.text());
    }
}

/// Only the first row of a line has no indent, so a part that starts a line now, or does no more, is counted again. Its
/// text starts with the line's own blanks here, which leaves the indent as it is.
#[test]
fn a_part_becomes_the_start_of_a_line() {
    let piece = " abcdefghi  abcdef";
    let mut starts_like_the_line = 0;
    for width in (10..30).step_by(3) {
        let mut doc = Document::open(piece.repeat(3 * LONG / piece.len()).as_bytes()).unwrap();
        let mut layout = counted(Wrap::new(width, 4).unwrap(), doc.text(), &[], &[], None);
        for at in near_parts(&starts(&mut layout, doc.text())) {
            let next = doc.text().slice(at..at + 2);
            starts_like_the_line += usize::from(next.starts_with(' ') && next != "  ");
            for breaks in [true, false] {
                doc.select(&[Selection { anchor: if breaks { at } else { 0 }, head: at }]);
                layout.edited(&doc.insert(if breaks { "\n" } else { "" }, 0));
                assert!(layout.advance(doc.text(), usize::MAX));
                check(&mut layout, doc.text(), &[], 499);
                check_again(&layout, doc.text());
                layout.edited(&doc.undo());
                assert!(layout.advance(doc.text(), usize::MAX));
                check(&mut layout, doc.text(), &[], 499);
                check_again(&layout, doc.text());
            }
        }
    }
    assert!(starts_like_the_line > 5, "{starts_like_the_line}");
}

/// What edits leave of parts does not pile up, and what comes behind a line counts alone.
#[test]
fn parts_stay_few_and_large() {
    let mut doc = Document::open(["nothingbutletters".repeat(20_000), "end".to_owned()].join("\n").as_bytes()).unwrap();
    let mut layout = counted(Wrap::new(20, 4).unwrap(), doc.text(), &[], &[], None);
    let (before, line) = (layout.bytes(), doc.text().line_end(0));
    doc.select(&[Selection { anchor: line, head: line + 1 }]);
    layout.edited(&doc.insert("", 0));
    layout.advance(doc.text(), 1);
    assert!(layout.advance(doc.text(), 1), "a line behind another counts more than one part");
    check(&mut layout, doc.text(), &[], 499);
    // A line break leaves some of a part on each side, and they stay apart when it goes.
    let mut random = Random(7);
    for _ in 0..300 {
        let at = random.below(doc.text().len());
        for (range, new) in [(at..at, "\n"), (at..at + 1, "")] {
            doc.select(&[Selection { anchor: range.start, head: range.end }]);
            layout.edited(&doc.insert(new, 0));
            assert!(layout.advance(doc.text(), usize::MAX));
        }
    }
    check(&mut layout, doc.text(), &[], 499);
    assert!(layout.bytes() < before + 100, "{before} bytes became {}", layout.bytes());
}
