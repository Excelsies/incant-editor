use incant_core::changes::{Change, ChangeKind, MAX_CHANGES, changed_words, changes};
use incant_core::document::{Document, Selection};
use incant_core::lines::LineAction;
use incant_core::marks::{MAX_MARKS, Mark};
use incant_core::motion::Motion;
use incant_core::replace::Search;
use incant_core::text::Text;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// The lines of a text, each with its break.
fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn solid(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The lines two texts have in common in order, at most.
fn common(a: &[String], b: &[String]) -> usize {
    let mut row = vec![0; b.len() + 1];
    for x in a {
        let mut corner = 0;
        for (j, y) in b.iter().enumerate() {
            let next = if x == y { corner + 1 } else { row[j].max(row[j + 1]) };
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

#[test]
fn changes_lead_from_the_old_text_to_the_new_one() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let kinds = ["a\n", "b\n", "  a\n", "\ta\n", "\n", "a\r\n", "}\n", "    }\n", "é b\n"];
    for round in 0..20_000 {
        let mut text = || {
            let mut text: String = (0..random.below(14)).map(|_| kinds[random.below(kinds.len())]).collect();
            if random.below(3) == 0 {
                text.push_str("end");
            }
            text
        };
        let (old, new) = (text(), text());
        let ignore = round % 2 == 0;
        let same = |line: &&str| if ignore { solid(line) } else { (*line).to_owned() };
        let (a, b) = (lines(&old), lines(&new));
        let found = changes(&Text::new(&old), &Text::new(&new), ignore);
        let (mut i, mut j, mut changed) = (0, 0, 0);
        let end = Change { old: a.len()..a.len(), new: b.len()..b.len(), kind: ChangeKind::Text };
        for (at, change) in found.iter().chain([&end]).enumerate() {
            let context = format!("{old:?} {new:?} {found:?}");
            assert_eq!(change.old.start - i, change.new.start - j, "{context}");
            assert!(at == 0 || at == found.len() || change.old.start > i, "changes touch: {context}");
            for (x, y) in a[i..change.old.start].iter().zip(&b[j..change.new.start]) {
                assert_eq!(same(x), same(y), "{context}");
            }
            let (was, is) = (a[change.old.clone()].concat(), b[change.new.clone()].concat());
            if at < found.len() {
                assert!(!(was.is_empty() && is.is_empty()), "{context}");
                let bare = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
                let kind = match () {
                    () if was.is_empty() || is.is_empty() || solid(&was) != solid(&is) => ChangeKind::Text,
                    () if bare(&was) == bare(&is) => ChangeKind::LineBreaks,
                    () => ChangeKind::Blanks,
                };
                assert_eq!(change.kind, kind, "{context}");
            }
            changed += change.old.len() + change.new.len();
            (i, j) = (change.old.end, change.new.end);
        }
        let (a, b): (Vec<_>, Vec<_>) = (a.iter().map(same).collect(), b.iter().map(same).collect());
        assert_eq!(changed, a.len() + b.len() - 2 * common(&a, &b), "not the fewest: {old:?} {new:?} {found:?}");
    }
}

#[test]
fn texts_with_little_in_common_still_match_at_their_unique_lines() {
    let line = |i: usize, version: usize| {
        if i.is_multiple_of(10) { format!("kept {i}\n") } else { format!("{version} {i}\n") }
    };
    let text = |version: usize| (0..20_000).map(|i| line(i, version)).collect::<String>();
    let found = changes(&Text::new(&text(1)), &Text::new(&text(2)), false);
    assert_eq!(found.len(), 2000);
    assert!(found.iter().all(|c| c.old == c.new && c.old.len() == 9), "{:?}", &found[..3]);
}

#[test]
fn more_changes_than_the_limit_end_in_one_that_covers_the_rest() {
    let text =
        |version: usize| (0..2 * MAX_CHANGES + 100).map(|i| format!("{} {i}\n", i % 2 * version)).collect::<String>();
    let found = changes(&Text::new(&text(1)), &Text::new(&text(2)), false);
    assert_eq!(found.len(), MAX_CHANGES);
    assert_eq!(found[MAX_CHANGES - 1].old.end, 2 * MAX_CHANGES + 100);
    assert_eq!(found[MAX_CHANGES - 1].new.end, 2 * MAX_CHANGES + 100);
}

#[test]
fn texts_without_a_common_line_do_not_take_long() {
    let text = |version: usize| {
        (0..400_000).map(|i| format!("{}\n", (i * 7919 + version) % 5000 * 2 + version)).collect::<String>()
    };
    let (old, new) = (Text::new(&text(0)), Text::new(&text(1)));
    let start = std::time::Instant::now();
    let found = changes(&old, &new, false);
    assert_eq!(found.len(), 1);
    assert!(start.elapsed().as_secs() < 3, "{:?}", start.elapsed());
}

#[test]
fn many_stretches_with_nothing_in_common_do_not_take_long() {
    // Every stretch between two lines that both have is too different for the fewest changes to be found.
    let line = |i: usize, version: usize| match i % 2500 {
        0 => format!("kept {i}\n"),
        n => format!("{}\n", n * 2 + version),
    };
    let text = |version: usize| (0..1_000_000).map(|i| line(i, version)).collect::<String>();
    let (old, new) = (Text::new(&text(0)), Text::new(&text(1)));
    let start = std::time::Instant::now();
    let found = changes(&old, &new, false);
    println!("{:?}", start.elapsed());
    assert_eq!(found.len(), 400);
    assert!(start.elapsed().as_millis() < 1500, "{:?}", start.elapsed());
}

#[test]
fn changed_words_refuse_lines_that_are_not_there() {
    let text = Text::new("a\nb\n");
    let ask = |old: std::ops::Range<usize>, new| {
        changed_words(&text, &text, &Change { old, new, kind: ChangeKind::Text }, false)
    };
    assert_eq!(ask(0..9, 0..1), (vec![], vec![]));
    assert_eq!(ask(5..usize::MAX, 0..1), (vec![], vec![]));
    assert_eq!(ask(0..1, 1..1), (vec![], vec![]));
}

fn mark(start: usize, end: usize, id: u32) -> Mark {
    Mark { start: start as u32, end: end as u32, id, layer: 1, changed: false }
}

/// Where the marks are, as the text they hold.
fn held(doc: &Document) -> Vec<(u32, String, bool)> {
    doc.marks().iter().map(|m| (m.id, doc.text().slice(m.start as usize..m.end as usize), m.changed)).collect()
}

#[test]
fn marks_stay_on_their_text() {
    let mut random = Random(0xA5A5_1234_9E37_79B9);
    for round in 0..4000 {
        // In half of the rounds nothing takes the place of other text.
        let pure = round % 2 == 0;
        // Every byte of the text at the start is a different one, and what is typed is `-`.
        let start: String = ('A'..='Z').chain('a'..='z').collect();
        let mut doc = Document::open(start.as_bytes()).unwrap();
        let marks: Vec<_> = (0..8)
            .map(|id| {
                let (a, b) = (random.below(53), random.below(53));
                mark(a.min(b), a.max(b), id)
            })
            .collect();
        assert!(doc.set_marks(1, &marks));
        for step in 0..12 {
            match random.below(6) {
                0 => drop(doc.undo()),
                1 => drop(doc.redo()),
                _ => {
                    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
                    let mut at = 0;
                    for _ in 0..1 + random.below(3) {
                        let from = at + 1 + random.below(12);
                        let to = from + random.below(5);
                        if to > doc.text().len() {
                            break;
                        }
                        let added = if pure && from < to { 0 } else { random.below(4) };
                        edits.push((from..to, "-".repeat(added)));
                        at = to;
                    }
                    doc.replace(edits, step * 5000);
                }
            }
            let text = doc.text().slice(0..doc.text().len());
            assert!(doc.marks().is_sorted_by_key(|m| m.start));
            for m in doc.marks() {
                let own = &start[marks[m.id as usize].start as usize..marks[m.id as usize].end as usize];
                let now = text[m.start as usize..m.end as usize].to_owned();
                // Everything of its text that was never taken away is in it, and nothing of the text around it.
                let letters: String = now.chars().filter(|&c| c != '-').collect();
                assert!(!pure && m.changed || letters.chars().all(|c| own.contains(c)), "{now:?} is not of {own:?}");
                if !m.changed {
                    assert_eq!(now, own);
                }
                assert!(!now.starts_with('-') && !now.ends_with('-') || m.changed, "{now:?} of {own:?}");
            }
        }
    }
}

#[test]
fn text_at_the_edges_of_a_mark_stays_outside() {
    let mut doc = Document::open(b"one two three").unwrap();
    doc.set_marks(1, &[mark(4, 7, 1), mark(7, 7, 2)]);
    doc.replace(vec![(4..4, "<".to_owned()), (7..7, ">".to_owned())], 0);
    assert_eq!(held(&doc), [(1, "two".to_owned(), false), (2, String::new(), false)]);
    doc.replace(vec![(6..7, "W".to_owned())], 5000);
    assert_eq!(held(&doc)[0], (1, "tWo".to_owned(), true));
    doc.undo();
    assert_eq!(held(&doc)[0], (1, "two".to_owned(), true));
}

#[test]
fn a_mark_whose_text_is_gone_stays_where_it_was() {
    let mut doc = Document::open(b"one two three").unwrap();
    doc.set_marks(1, &[mark(4, 7, 1)]);
    doc.replace(vec![(2..10, String::new())], 0);
    assert_eq!(doc.marks(), [Mark { changed: true, ..mark(2, 2, 1) }]);
}

#[test]
fn layers_are_apart_and_limited() {
    let mut doc = Document::open("é one\r\ntwo".as_bytes()).unwrap();
    assert!(doc.set_marks(1, &[mark(9, 3, 1), mark(1, 900, 2)]));
    assert!(doc.set_marks(2, &[Mark { layer: 7, ..mark(0, 1, 3) }]));
    // Ends are put in order, on characters and inside the text.
    assert_eq!(
        doc.marks().iter().map(|m| (m.start, m.end, m.id, m.layer)).collect::<Vec<_>>(),
        [(0, 11, 2, 1), (0, 0, 3, 2), (3, 9, 1, 1)]
    );
    assert!(!doc.set_marks(3, &vec![mark(0, 0, 0); MAX_MARKS - 2]));
    assert_eq!(doc.marks().len(), 3);
    assert!(doc.set_marks(1, &vec![mark(0, 0, 0); MAX_MARKS - 1]));
    assert!(doc.set_marks(1, &[]));
    assert_eq!(doc.marks().len(), 1);
}

#[test]
fn marks_follow_a_text_that_is_replaced_as_a_whole() {
    let mut doc = Document::open(b"{\"a\":1,\"b\":[true,null]}\n").unwrap();
    doc.set_marks(1, &[mark(12, 16, 1), mark(1, 4, 2)]);
    doc.replace_all("{\n  \"a\": 1,\n  \"b\": [\n    true,\n    null\n  ]\n}\n", 1000, 0).unwrap();
    assert_eq!(held(&doc), [(2, "\"a\"".to_owned(), false), (1, "true".to_owned(), false)]);
    doc.undo();
    assert_eq!(held(&doc), [(2, "\"a\"".to_owned(), false), (1, "true".to_owned(), false)]);
}

fn at(doc: &Document, needle: &str) -> usize {
    doc.text().to_string().find(needle).unwrap()
}

fn marked(content: &str, needles: &[&str]) -> Document {
    let mut doc = Document::open(content.as_bytes()).unwrap();
    let mark = |(id, needle): (usize, &&str)| mark(at(&doc, needle), at(&doc, needle) + needle.len(), id as u32);
    let marks: Vec<_> = needles.iter().enumerate().map(mark).collect();
    assert!(doc.set_marks(1, &marks));
    doc
}

fn by_id(doc: &Document) -> Vec<(String, bool)> {
    let mut held = held(doc);
    held.sort();
    held.into_iter().map(|(_, text, changed)| (text, changed)).collect()
}

fn unchanged(texts: &[&str]) -> Vec<(String, bool)> {
    texts.iter().map(|text| ((*text).to_owned(), false)).collect()
}

#[test]
fn marks_stay_when_text_around_them_is_replaced() {
    let search = Search { pattern: "foo", match_case: true, whole_words: false, regex: false };
    let mut doc = marked("foo note foo\nfoo\nother\nfoo", &["note", "other", "note foo"]);
    doc.replace_matches(search, "bar", false, usize::MAX, 0).unwrap();
    let after = [("note".to_owned(), false), ("other".to_owned(), false), ("note bar".to_owned(), true)];
    assert_eq!(by_id(&doc), after);
    doc.undo();
    assert_eq!(by_id(&doc)[..2], unchanged(&["note", "other"]));
    doc.redo();
    assert_eq!(by_id(&doc), after);
}

#[test]
fn a_mark_holds_what_takes_the_place_of_its_text() {
    let mut doc = marked("let foo = 1;", &["foo", "let foo", "foo = 1"]);
    doc.replace(vec![(4..7, "count".to_owned())], 0);
    let texts: Vec<_> = by_id(&doc).into_iter().map(|(text, _)| text).collect();
    assert_eq!(texts, ["count", "let count", "count = 1"]);
}

#[test]
fn marks_move_with_their_lines() {
    let content = "fn a() {\n    one();\n    two();\n    three();\n}\n";
    for down in [false, true] {
        for line_break in ["\n", "\r\n"] {
            let mut doc = marked(&content.replace('\n', line_break), &["one", "two();", "    three();", "}"]);
            let start = at(&doc, "two");
            doc.select(&[Selection { anchor: start, head: start }]);
            let action = if down { LineAction::MoveDown } else { LineAction::MoveUp };
            for _ in 0..2 {
                doc.edit_touched_lines(action, 0);
                assert_eq!(by_id(&doc), unchanged(&["one", "two();", "    three();", "}"]), "{down}");
            }
            doc.undo();
            doc.undo();
            assert_eq!(by_id(&doc), unchanged(&["one", "two();", "    three();", "}"]), "{down}");
        }
    }
}

#[test]
fn marks_stay_when_a_formatter_changes_many_lines() {
    let line = |i: usize, new: bool| match i % 4 {
        0 if new => format!("  value_{i} = call({i}, new);\n"),
        0 => format!("value_{i}=call({i});\n"),
        _ => format!("keep_{i}();\n"),
    };
    let text = |new: bool| (0..10_000).map(|i| line(i, new)).collect::<String>();
    let mut doc = marked(&text(false), &["keep_5001", "keep_9999();", "value_4000"]);
    doc.replace_all(&text(true), usize::MAX, 0).unwrap();
    assert_eq!(by_id(&doc), unchanged(&["keep_5001", "keep_9999();", "value_4000"]));
    doc.undo();
    assert_eq!(by_id(&doc), unchanged(&["keep_5001", "keep_9999();", "value_4000"]));
}

#[test]
fn lines_that_are_there_twice_do_not_catch_a_mark() {
    // The second `x` is gone; the mark on it is not put on the first.
    let mut doc = Document::open(b"x\na\nx\nb\n").unwrap();
    doc.set_marks(1, &[mark(4, 5, 1)]);
    doc.replace(vec![(0..8, "x\nq\nr\ns\n".to_owned())], 0);
    assert!(held(&doc)[0].2);
}

#[test]
fn a_file_that_changed_is_taken_over_as_it_is() {
    let mut random = Random(0x1234_5678_9ABC_DEF1);
    let kinds = ["a\n", "b\r\n", "  c\n", "\n", "é b\n", "\r\n"];
    for _ in 0..5000 {
        let mut text = || {
            let mut text = if random.below(4) == 0 { "\u{FEFF}".to_owned() } else { String::new() };
            (0..random.below(9)).for_each(|_| text.push_str(kinds[random.below(kinds.len())]));
            if random.below(2) == 0 { text + "end" } else { text }
        };
        let (old, new, other) = (text(), text(), text());
        let mut doc = Document::open(old.as_bytes()).unwrap();
        doc.insert("typed", 0);
        let typed = doc.text().to_string();
        for file in [&new, &other] {
            doc.reload(file.as_bytes(), 0).unwrap();
            assert_eq!(doc.file_pieces().collect::<String>(), *file, "{old:?}");
            assert!(!doc.is_modified());
        }
        // Undo leads back, and then there is something to save.
        while !doc.undo().is_empty() && doc.text().to_string() != typed {
            assert!(doc.is_modified());
        }
        assert_eq!(doc.text().to_string(), typed);
    }
}

#[test]
fn selections_and_marks_stay_when_a_file_changed() {
    let mut doc = marked("one\ntwo\nthree\nfour\n", &["three", "two"]);
    let (three, four) = (at(&doc, "three"), at(&doc, "four"));
    doc.select(&[Selection { anchor: three + 5, head: three }, Selection { anchor: four + 2, head: four + 2 }]);
    doc.reload(b"zero\none\nthree\r\nfour more\n", 0).unwrap();
    assert_eq!(by_id(&doc)[0], ("three".to_owned(), false));
    let (three, four) = (at(&doc, "three"), at(&doc, "four"));
    let expected = [Selection { anchor: three + 5, head: three }, Selection { anchor: four + 2, head: four + 2 }];
    assert_eq!(doc.selections(), expected);
    assert!(doc.reload(b"a\0b", 0).is_err());
    assert!(doc.reload(b"\xFF", 0).is_err());
    assert_eq!(doc.selections(), expected);
}

#[test]
fn many_cursors_move_fewer_steps_at_once() {
    let mut doc = Document::open("a".repeat(3000).as_bytes()).unwrap();
    let moved = |doc: &mut Document, cursors: usize| {
        let all: Vec<_> = (0..cursors).map(|at| Selection { anchor: at, head: at }).collect();
        doc.select(&all);
        doc.move_heads(true, Motion::Character, 5000, false);
        doc.selections()[0].head
    };
    assert_eq!(moved(&mut doc, 1), 1000);
    assert_eq!(moved(&mut doc, 100), 1000);
    assert_eq!(moved(&mut doc, 200), 500);
    assert_eq!(moved(&mut doc, 1500), 66);
}

#[test]
fn the_start_of_a_line_is_read_without_the_rest() {
    let content = format!("{}\nnext\r\n{}", "é".repeat(100_000), "z".repeat(50_000));
    let text = Text::new(&content);
    let (mut lines, mut line) = (text.lines_from(0), String::new());
    assert!(lines.next_start(&mut line, 10));
    assert!(line.len() > 10 && line.len() < 20_000 && "é".repeat(100_000).starts_with(&line), "{}", line.len());
    assert_eq!(lines.offset(), 200_001);
    assert!(lines.next_start(&mut line, 10));
    assert_eq!((line.trim_end(), lines.offset()), ("next", 200_007));
    assert!(lines.next_start(&mut line, 60_000));
    assert_eq!(line.len(), 50_000);
    assert!(!lines.next_start(&mut line, 10));
}
