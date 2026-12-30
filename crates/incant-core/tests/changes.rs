use incant_core::changes::{Change, ChangeKind, MAX_CHANGES, changed_words, changes};
use incant_core::document::{Document, LinesError, Selection, Unit};
use incant_core::lines::LineAction;
use incant_core::marks::{MAX_MARKS, Mark};
use incant_core::motion::Motion;
use incant_core::replace::Search;
use incant_core::text::Text;
use std::cmp::Ordering;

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

#[path = "support/clock.rs"]
mod clock;

#[test]
fn changes_lead_from_the_old_text_to_the_new_one() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let kinds = ["a\n", "b\n", "  a\n", "\ta\n", "\n", "a\r\n", "}\n", "    }\n", "é b\n"];
    let mut only_breaks = 0;
    for round in 0..20_000 {
        let mut text = || {
            let mut text: String = (0..random.below(14)).map(|_| kinds[random.below(kinds.len())]).collect();
            if random.below(3) == 0 {
                text.push_str("end");
            }
            text
        };
        let (old, mut new) = (text(), text());
        if round % 8 == 1 {
            new = old.lines().map(|line| line.to_owned() + ["\n", "\r\n"][random.below(2)]).collect();
        }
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
        if !ignore && old.lines().eq(new.lines()) {
            only_breaks += usize::from(found.len() > 1);
            assert!(found.iter().all(|change| change.kind == ChangeKind::LineBreaks), "{old:?} {new:?} {found:?}");
        } else {
            assert_eq!(changed, a.len() + b.len() - 2 * common(&a, &b), "not the fewest: {old:?} {new:?} {found:?}");
        }
    }
    assert!(only_breaks > 1000, "{only_breaks}");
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
    let ready = || (Text::new(&text(0)), Text::new(&text(1)));
    clock::within("changes", 3000, ready, |(old, new)| assert_eq!(changes(old, new, false).len(), 1));
}

#[test]
fn many_stretches_with_nothing_in_common_do_not_take_long() {
    // Every stretch between two lines that both have is too different for the fewest changes to be found.
    let line = |i: usize, version: usize| match i % 2500 {
        0 => format!("kept {i}\n"),
        n => format!("{}\n", n * 2 + version),
    };
    let text = |version: usize| (0..1_000_000).map(|i| line(i, version)).collect::<String>();
    let ready = || (Text::new(&text(0)), Text::new(&text(1)));
    clock::within("changes", 1500, ready, |(old, new)| assert_eq!(changes(old, new, false).len(), 400));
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
fn marks_follow_each_place_that_changes() {
    let mut doc = Document::open(b"f;x;f").unwrap();
    doc.set_marks(1, &[mark(0, 1, 1), mark(2, 3, 2)]);
    doc.change_places("f", "a\nb", vec![0, 4], |_, _| false, usize::MAX, 0).unwrap();
    assert_eq!(held(&doc), [(1, "a\nb".to_owned(), true), (2, "x".to_owned(), false)]);
    doc.undo();
    assert_eq!(held(&doc), [(1, "f".to_owned(), true), (2, "x".to_owned(), false)]);

    let mut random = Random(0x1357_9BDF_0246_8ACE);
    let mut seen = [0; 3];
    for round in 0..20_000 {
        let start: String = (0..random.below(30)).map(|_| ["f", "x", ";", "\n", " "][random.below(5)]).collect();
        let old = ["f", "x", ";", "fx", "\n", " x"][random.below(6)];
        let new = ["g", "a\nb", "", "ff", "x;x", "f", "\n"][random.below(7)];
        let all: Vec<_> = start.match_indices(old).map(|(at, _)| at).collect();
        let some: Vec<_> = all.iter().copied().filter(|_| random.below(3) > 0).collect();
        let ends = |random: &mut Random| [random.below(start.len() + 1), random.below(start.len() + 1)];
        let marks: Vec<_> = (0..5).map(|id| (id, ends(&mut random))).collect();
        let marks: Vec<_> = marks.into_iter().map(|(id, [a, b])| mark(a.min(b), a.max(b), id)).collect();
        let mut doc = Document::open(start.as_bytes()).unwrap();
        assert!(doc.set_marks(1, &marks));
        // Asked for by their places, or found by a search.
        let places = if round % 2 == 0 {
            doc.change_places(old, new, some.clone(), |_, _| false, usize::MAX, 0).unwrap();
            some
        } else {
            let search = Search { pattern: old, match_case: true, whole_words: false, regex: false };
            doc.replace_matches(search, new, false, usize::MAX, 0).unwrap();
            all
        };
        let where_now = |doc: &Document, id: u32| *doc.marks().iter().find(|m| m.id == id).unwrap();
        let mut whole = Vec::new();
        for own in &marks {
            let (from, to) = (own.start as usize, own.end as usize);
            let inside = |&&at: &&usize| from <= at && at + old.len() <= to;
            // What becomes of a mark that holds a part of a place is a matter of taste.
            if places.iter().any(|&at| at < to && at + old.len() > from && !inside(&&at)) {
                continue;
            }
            let after = |end: usize| {
                let before = places.iter().filter(|&&at| at + old.len() <= end).count();
                end + before * new.len() - before * old.len()
            };
            let changed = old != new && places.iter().any(|at| inside(&at));
            let now = where_now(&doc, own.id);
            let wanted = Mark { changed, ..mark(after(from), after(to), own.id) };
            assert_eq!(now, wanted, "{own:?} in {start:?}, {old:?} to {new:?} at {places:?}");
            seen[usize::from(changed)] += 1;
            whole.push(*own);
        }
        doc.undo();
        for own in whole.iter().filter(|_| !new.is_empty()) {
            let now = where_now(&doc, own.id);
            assert_eq!((now.start, now.end), (own.start, own.end), "{start:?}, {old:?} to {new:?} at {places:?}");
            seen[2] += 1;
        }
    }
    assert!(seen.iter().all(|&count| count > 5_000), "{seen:?}");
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
                doc.edit_touched_lines(action, usize::MAX, 0).unwrap();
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
    let kinds = ["a\n", "b\r\n", "  c\n", "\n", "é b\n", "\r\n", "c\r\n", " c \n", "\ta\r\n", " \n", "c\r a\n"];
    for _ in 0..20_000 {
        let mut text = || {
            let mut text = if random.below(4) == 0 { "\u{FEFF}".to_owned() } else { String::new() };
            (0..random.below(9)).for_each(|_| text.push_str(kinds[random.below(kinds.len())]));
            text + ["", "", "end", "a \t\r", " c", "\r"][random.below(6)]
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
        for _ in [&new, &other] {
            if doc.text().to_string() != typed {
                doc.undo();
                assert!(doc.is_modified());
            }
        }
        assert_eq!(doc.text().to_string(), typed);
    }
}

#[test]
fn a_replaced_text_is_the_new_one_but_for_its_breaks() {
    let mut random = Random(0xFEDC_BA98_7654_3211);
    let kinds = ["a\n", "b\r\n", "  c\n", "\n", "é b\n", "\r\n", "c\r\n", " c \n", "\ta\r\n", " \n", "c\r a\n"];
    for _ in 0..20_000 {
        let mut text = || {
            let mut text: String = (0..random.below(9)).map(|_| kinds[random.below(kinds.len())]).collect();
            text.push_str(["", "", "end", "a \t\r", " c", "\r"][random.below(6)]);
            text
        };
        let (old, new) = (text(), text());
        let mut doc = Document::open(old.as_bytes()).unwrap();
        doc.replace_all(&new, usize::MAX, 0).unwrap();
        let mut want = new.as_str();
        if !old.is_empty() && !old.ends_with('\n') && new.ends_with('\n') {
            want = new.trim_end_matches(['\r', '\n']);
        }
        let found = doc.text().to_string();
        assert_eq!(found.replace("\r\n", "\n"), want.replace("\r\n", "\n"), "{old:?} to {new:?}");
        // Lines that stay but for their blanks keep their breaks, and others get the document's.
        if !old.contains("\r\n") {
            assert!(!found.contains("\r\n"), "{old:?} to {new:?}");
        }
        doc.undo();
        assert_eq!(doc.text().to_string(), old);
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

fn reloaded(old: &str, new: &str, marks: &[(usize, usize)]) -> Document {
    let mut doc = Document::open(old.as_bytes()).unwrap();
    let marks: Vec<_> = marks.iter().enumerate().map(|(id, m)| mark(m.0, m.1, id as u32)).collect();
    doc.set_marks(1, &marks);
    doc.reload(new.as_bytes(), 0).unwrap();
    assert_eq!(doc.text().to_string(), new);
    doc
}

/// The places of every `needle`.
fn all(text: &str, needle: &str) -> Vec<(usize, usize)> {
    text.match_indices(needle).map(|(at, _)| (at, at + needle.len())).collect()
}

#[test]
fn marks_and_selections_stay_when_every_line_changes() {
    let lines = |count: usize, line_break: &str| -> String {
        let line = |i: usize| if i % 5 == 4 { "}".to_owned() } else { format!("  value{i} = [{i}, 1]") };
        (0..count).map(|i| line(i) + line_break).collect()
    };
    let old = lines(6000, "\r\n");
    let values = [all(&old, "}"), all(&old, "value")].concat();
    let texts = [
        lines(6000, "\n"),
        lines(6000, "\r\n").replace(',', ";"),
        lines(6000, "\r\n").replace("  ", "\t"),
        // And with a line more at the start.
        "first\n".to_owned() + &lines(6000, "\n").replace(',', ";").replace("  ", "    "),
    ];
    for new in texts {
        let ask = |(): &mut ()| {
            let mut doc = reloaded(&old, &new, &values);
            for _ in 0..2 {
                assert_eq!(doc.marks().len(), values.len());
                for m in doc.marks() {
                    let expected = if (m.id as usize) < 1200 { "}" } else { "value" };
                    assert_eq!(doc.text().slice(m.start as usize..m.end as usize), expected);
                    assert!(!m.changed);
                }
                doc.undo();
            }
        };
        clock::within("reload and undo", 3000, || (), ask);
        // The cursor is on the same bracket, though there are many of them.
        let mut doc = Document::open(old.as_bytes()).unwrap();
        let (place, nth) = (all(&old, "}")[700].0, all(&new, "}")[700].0);
        doc.select(&[Selection { anchor: place, head: place }]);
        doc.reload(new.as_bytes(), 0).unwrap();
        assert_eq!(doc.selections(), [Selection { anchor: nth, head: nth }]);
        // `replace all` keeps the line breaks there were.
        let mut doc = Document::open(old.as_bytes()).unwrap();
        doc.select(&[Selection { anchor: place, head: place }]);
        doc.replace_all(&new, usize::MAX, 0).unwrap();
        let nth = all(&doc.text().to_string(), "}")[700].0;
        assert_eq!(doc.selections(), [Selection { anchor: nth, head: nth }]);
    }
}

#[test]
fn a_cursor_in_text_that_is_another_one_stays_near() {
    let lines = |word: &str| (0..3000).map(|i| format!("{word} {}\n", i * 7)).collect::<String>();
    let mut doc = Document::open(lines("one").as_bytes()).unwrap();
    let place = doc.text().line_start(2000) + 5;
    doc.select(&[Selection { anchor: place, head: place }]);
    let new: String = lines("other").lines().map(|line| line.chars().rev().collect::<String>() + "\n").collect();
    doc.reload(new.as_bytes(), 0).unwrap();
    assert_eq!(doc.text().line_of(doc.selections()[0].head), 2000);
}

#[test]
fn marks_follow_a_line_to_another_place() {
    let old = "one\ntwo\nthree\nfour\nfive\n";
    // With and without its line break, one over two lines, and one on a part of a line.
    let doc = reloaded(old, "two\nfive\nfour\none\n", &[(0, 3), (0, 4), (1, 2), (14, 18)]);
    assert_eq!(by_id(&doc), unchanged(&["one", "one\n", "n", "four"]));
    let doc = reloaded(old, "three\nfour\nfive\nX\none\ntwo\n", &[(0, 7), (2, 5)]);
    assert_eq!(by_id(&doc), unchanged(&["one\ntwo", "e\nt"]));
    // Its line break is not the same any more.
    let doc = reloaded(old, "two\nthree\nfour\nfive\none", &[(0, 3), (0, 4)]);
    assert_eq!(by_id(&doc), [("one".to_owned(), false), ("one".to_owned(), true)]);
    let doc = reloaded("one\ntwo\nthree", "three\none\ntwo\n", &[(8, 13)]);
    assert_eq!(by_id(&doc), unchanged(&["three"]));
    // One of the lines it is on stayed.
    let doc = reloaded(old, "two\nthree\nfour\none\nfive\n", &[(0, 7)]);
    assert!(doc.marks()[0].changed);
    // A bracket somewhere else is another bracket.
    let doc = reloaded("}\na\nb\nc\nd\n", "a\nb\nc\nd\n}\n", &[(0, 1)]);
    assert_eq!(by_id(&doc), [(String::new(), true)]);
}

#[test]
fn marks_with_their_line_break_move_with_the_line() {
    for (action, line) in [(LineAction::MoveDown, 0), (LineAction::MoveUp, 1), (LineAction::MoveUp, 2)] {
        let mut doc = Document::open(b"aa\nbb\ncc\n").unwrap();
        doc.set_marks(1, &[mark(0, 3, 0), mark(3, 6, 1), mark(6, 9, 2)]);
        let place = line * 3;
        doc.select(&[Selection { anchor: place, head: place }]);
        doc.edit_touched_lines(action, usize::MAX, 0).unwrap();
        assert_eq!(by_id(&doc), unchanged(&["aa\n", "bb\n", "cc\n"]));
        doc.undo();
        assert_eq!(by_id(&doc), unchanged(&["aa\n", "bb\n", "cc\n"]));
    }
}

#[test]
fn marks_on_a_part_of_a_word_stay() {
    let search = Search { pattern: "get_", match_case: true, whole_words: false, regex: false };
    for content in ["get_user get_name\n", "get_user\n", "get_user\nget_name\n"] {
        let mut doc = marked(content, &["user"]);
        doc.replace_matches(search, "fetch_", false, usize::MAX, 0).unwrap();
        assert_eq!(by_id(&doc), unchanged(&["user"]));
        doc.undo();
        assert_eq!(by_id(&doc), unchanged(&["user"]));
    }
}

#[test]
fn a_mark_knows_that_a_line_break_in_it_changed() {
    let doc = reloaded("aa\r\nbb\r\ncc\r\n", "aa\nbb\ncc\n", &[(0, 6), (4, 6), (4, 8)]);
    let texts = [("aa\nbb".to_owned(), true), ("bb".to_owned(), false), ("bb\n".to_owned(), true)];
    assert_eq!(by_id(&doc), texts);
}

#[test]
fn no_mark_ends_inside_a_line_break() {
    let mut doc = Document::open(b"a\rx\nb").unwrap();
    doc.set_marks(1, &[mark(0, 2, 0), mark(1, 3, 1), mark(3, 4, 2)]);
    doc.replace(vec![(2..3, String::new())], 0);
    for m in doc.marks() {
        assert!(m.start != 2 && m.end != 2, "{m:?}");
    }
}

#[test]
fn a_mark_on_a_line_break_knows_when_it_is_another_one() {
    let doc = reloaded("a\nb\n", "a\r\nb\r\n", &[(1, 2), (1, 3), (2, 3)]);
    let texts = [("\r\n".to_owned(), true), ("\r\nb".to_owned(), true), ("b".to_owned(), false)];
    assert_eq!(by_id(&doc), texts);
}

#[test]
fn a_large_file_with_other_line_breaks_keeps_its_marks() {
    let line = |i: usize| format!("{{ line {} }}", i % 1000);
    let text = |line_break: &str| (0..700_000).map(|i| line(i) + line_break).collect::<String>();
    let (old, new) = (text("\r\n"), text("\n"));
    let marks: Vec<_> = all(&old, "line 7 ").iter().map(|m| (m.0, m.1 - 1)).collect();
    // Every line below the first is one further down.
    let new = format!("first\n{new}");
    let ask = |(): &mut ()| {
        let doc = reloaded(&old, &new, &marks);
        for (m, place) in doc.marks().iter().zip(all(&new, "line 7 ")) {
            assert_eq!((m.start as usize, m.end as usize, m.changed), (place.0, place.1 - 1, false));
        }
        assert_eq!(doc.marks().len(), 700);
    };
    clock::within("reload", 6000, || (), ask);
}

/// A step holds only the text that the document has not, so it has to get the other one from there, however often and
/// from wherever it is undone.
#[test]
fn undo_and_redo_go_through_every_text_there_was() {
    let mut random = Random(0x51DE_C0DE_0F0F_1234);
    let words = ["one", "zwei é", "日本", "  ", "\n", "\n", "\r\n", "}", "x"];
    let (mut undone, mut large) = (0, 0);
    for round in 0..400 {
        // Few that take long: what is over 1 MiB is kept in another way.
        let is_large = round % 40 == 0;
        let mut text = |count: usize| -> String {
            let count = if is_large && random.below(3) > 0 { 300_000 + random.below(200_000) } else { count };
            (0..random.below(count)).map(|_| words[random.below(words.len())]).collect()
        };
        let texts: Vec<String> = (0..12).map(|_| text(60)).collect();
        let mut doc = Document::open(texts[0].as_bytes()).unwrap();
        let state = |doc: &Document| (doc.text().to_string(), doc.selections().to_vec());
        let place = |doc: &Document, random: &mut Random| doc.text().clamp(random.below(doc.text().len() + 1));
        doc.select(&[Selection { anchor: place(&doc, &mut random), head: place(&doc, &mut random) }]);
        // The states between steps, and the number of the one at hand. Selecting is no step.
        let (mut states, mut at) = (vec![(state(&doc), state(&doc))], 0_usize);
        for (i, new) in texts.iter().cycle().enumerate().skip(1).take(if is_large { 25 } else { 60 }) {
            let now = i as u64 * 10_000;
            if random.below(5) < 3 {
                let back = random.below(3) > 0;
                let next = if back { at.checked_sub(1) } else { Some(at + 1).filter(|&next| next < states.len()) };
                let before = doc.text().to_string();
                if back {
                    doc.undo()
                } else {
                    doc.redo()
                };
                let Some(next) = next else {
                    assert_eq!(doc.text().to_string(), before, "round {round}");
                    continue;
                };
                let wanted = if back { &states[at].0 } else { &states[next].1 };
                assert!(state(&doc) == *wanted, "round {round}, step {i}, back {back}");
                (at, undone) = (next, undone + 1);
                continue;
            }
            let selected = Selection { anchor: place(&doc, &mut random), head: place(&doc, &mut random) };
            let all = Selection { anchor: 0, head: doc.text().len() };
            let more = Selection::cursor(place(&doc, &mut random));
            match random.below(4) {
                0 => doc.select(&[all]),
                1 => doc.select(&[selected]),
                _ => doc.select(&[selected, more]),
            }
            let before = state(&doc);
            match random.below(5) {
                0 => _ = doc.reload(new.as_bytes(), now).unwrap(),
                1 => _ = doc.replace_all(new, usize::MAX, now).unwrap(),
                2 => _ = doc.erase_backward(incant_core::document::Unit::Character, now),
                3 => _ = doc.insert("typed", now),
                _ => _ = doc.insert(new, now),
            }
            let after = state(&doc);
            if after.0 != before.0 {
                states.truncate(at + 1);
                // The step from one state to the next is undone to what was selected before it.
                states.push((before, after));
                at += 1;
                large += usize::from(is_large);
            }
        }
    }
    assert!(undone > 5000 && large > 50, "{undone} undone, {large} large");
}

#[test]
fn undoing_a_reload_brings_its_line_break_and_byte_order_mark_back() {
    let mut doc = Document::open(b"aa\r\nbb\r\n").unwrap();
    doc.reload("\u{FEFF}aa\nbb\n".as_bytes(), 0).unwrap();
    let typed = |doc: &mut Document| {
        doc.select(&[Selection { anchor: 2, head: 2 }]);
        doc.insert_line_break(usize::MAX, 0).unwrap();
        let file = doc.file_pieces().collect::<String>();
        doc.undo();
        file
    };
    assert_eq!(typed(&mut doc), "\u{FEFF}aa\n\nbb\n");
    doc.undo();
    assert_eq!(doc.file_pieces().collect::<String>(), "aa\r\nbb\r\n");
    doc.redo();
    assert_eq!(doc.file_pieces().collect::<String>(), "\u{FEFF}aa\nbb\n");
    doc.undo();
    assert_eq!(typed(&mut doc), "aa\r\n\r\nbb\r\n");
}

/// A step goes back to the file it was made in, so that no text comes together with a mark it never had.
#[test]
fn a_reload_that_only_changes_the_byte_order_mark_is_a_step() {
    let file = |doc: &Document| doc.file_pieces().collect::<String>();
    for (old, new) in [("", "\u{FEFF}"), ("\u{FEFF}", "")] {
        let mut doc = Document::open(format!("{old}abc").as_bytes()).unwrap();
        doc.insert("x", 0);
        assert_eq!(doc.reload(format!("{new}xabc").as_bytes(), 0).unwrap(), []);
        assert!(!doc.is_modified());
        doc.undo();
        assert_eq!((file(&doc), doc.is_modified()), (format!("{old}xabc"), true));
        doc.undo();
        assert_eq!(file(&doc), format!("{old}abc"));
        doc.redo();
        doc.redo();
        assert_eq!((file(&doc), doc.is_modified()), (format!("{new}xabc"), false));
        // The same file again is none.
        doc.reload(format!("{new}xabc").as_bytes(), 0).unwrap();
        doc.undo();
        assert_eq!(file(&doc), format!("{old}xabc"));
        // What was undone is not done again in another file.
        doc.undo();
        doc.reload(format!("{new}abc").as_bytes(), 0).unwrap();
        assert!(doc.redo().is_empty());
        assert_eq!(file(&doc), format!("{new}abc"));
    }
}

/// The same for the line break that new lines get, which a file has from most of its lines.
#[test]
fn a_reload_that_changes_the_line_break_is_undone_with_it() {
    let state = |doc: &Document| (doc.line_break(), doc.text().to_string());
    let mut doc = Document::open(b"a\r\nb\r\nc\n").unwrap();
    doc.reload(b"a\r\nb\nc\n", 0).unwrap();
    assert_eq!(doc.line_break(), "\n");
    doc.undo();
    assert_eq!(state(&doc), ("\r\n", "a\r\nb\r\nc\n".to_owned()));
    doc.redo();
    assert_eq!(state(&doc), ("\n", "a\r\nb\nc\n".to_owned()));
    // Also when the text is the same: an edit leaves the break as it is, and reading the file anew does not.
    let mut doc = Document::open(b"a\r\nb\r\nc\n").unwrap();
    doc.select(&[Selection { anchor: 0, head: 6 }]);
    doc.insert("", 0);
    assert_eq!(state(&doc), ("\r\n", "c\n".to_owned()));
    assert_eq!(doc.reload(b"c\n", 0).unwrap(), []);
    assert_eq!(state(&doc), ("\n", "c\n".to_owned()));
    doc.undo();
    assert_eq!(state(&doc), ("\r\n", "c\n".to_owned()));
    doc.redo();
    assert_eq!(state(&doc), ("\n", "c\n".to_owned()));
}

#[test]
fn a_step_that_changes_no_text_keeps_the_cursors() {
    let mut doc = Document::open(b"one two three").unwrap();
    let own = [Selection { anchor: 9, head: 8 }, Selection { anchor: 0, head: 3 }];
    let state = |doc: &Document| (doc.selections().to_vec(), doc.primary());
    doc.select(&own);
    let before = state(&doc);
    assert_eq!(before, (vec![own[1], own[0]], 0));
    doc.reload("\u{FEFF}one two three".as_bytes(), 0).unwrap();
    assert_eq!(state(&doc), before);
    doc.select(&[]);
    doc.undo();
    assert_eq!(state(&doc), before);
    doc.select(&[]);
    doc.redo();
    assert_eq!(state(&doc), before);
}

#[test]
fn a_reload_ends_the_step_of_the_typing_at_hand() {
    for file in ["\u{FEFF}a", "a"] {
        let mut doc = Document::open(b"").unwrap();
        doc.insert("a", 0);
        doc.reload(file.as_bytes(), 1).unwrap();
        doc.insert("b", 2);
        doc.undo();
        assert_eq!(doc.text().to_string(), "a", "{file:?}");
    }
}

#[test]
fn many_marks_do_not_make_undo_slow() {
    let lines: Vec<String> = (0..60_000).map(|i| format!("line {i} of the text here\n")).collect();
    let (old, new) = (lines.concat(), [&lines[30_000..], &lines[..30_000]].concat().concat());
    let starts = all(&old, "line");
    // On one line each, and over many.
    for (count, far) in [(60_000, 0), (15_000, 14_000)] {
        let marks: Vec<_> = (0..count).map(|i| (starts[i].0, starts[i + far].1)).collect();
        let ask = |(): &mut ()| {
            let mut doc = reloaded(&old, &new, &marks);
            assert!(doc.marks().iter().all(|m| !m.changed && m.start < m.end));
            doc.undo();
            assert!(doc.marks().iter().all(|m| !m.changed && m.start < m.end));
        };
        clock::within("reload and undo", 4000, || (), ask);
    }
}

#[test]
fn only_lines_that_moved_as_a_whole_take_their_marks_along() {
    // Of `one` only a part of the line went away.
    let mut doc = marked("x one\ntwo\nthree\n", &["one"]);
    doc.replace(vec![(1..9, String::new()), (16..16, " one\ntwo\n".to_owned())], 0);
    assert_eq!((doc.text().to_string().as_str(), by_id(&doc)), ("x\nthree\n one\ntwo\n", vec![(String::new(), true)]));
    // Which of the two lines it was cannot be told.
    let doc = reloaded("same\na\nsame\nb\nc\n", "a\nb\nc\nsame\n", &[(0, 4), (7, 11)]);
    assert_eq!(by_id(&doc), [(String::new(), true), (String::new(), true)]);
    // The bracket goes with the line below it, though there are others.
    let doc = reloaded("k\nl\nm\n{\n  u\n{\n  v\n", "{\n  u\nk\nl\nm\n{\n  v\n", &[(6, 7), (12, 13)]);
    assert_eq!(by_id(&doc), unchanged(&["{", "{"]));
    assert_eq!(doc.marks()[0].start, 0);
    // Two lines that went to different places are not one text any more.
    let doc = reloaded("one\ntwo\na\nb\nc\nd\n", "a\nb\ntwo\nc\nd\none\n", &[(0, 7), (0, 3), (4, 7)]);
    assert!(by_id(&doc)[0].1);
    assert_eq!(by_id(&doc)[1..], unchanged(&["one", "two"]));
}

#[test]
fn a_mark_does_not_go_to_a_word_that_is_there_by_chance() {
    let doc = reloaded("alpha beta gamma = 1\n", "x y z w = 2\nq r s t u v\n", &[(17, 18)]);
    assert!(doc.marks()[0].changed);
}

#[test]
fn a_mark_at_the_start_of_a_word_stays_there() {
    let mut doc = marked("a get_user b\n", &["et_", "get"]);
    doc.replace(vec![(2..10, "get_name".to_owned())], 0);
    assert_eq!(by_id(&doc), unchanged(&["et_", "get"]));
}

#[test]
fn a_mark_that_gets_the_rest_of_a_line_break_has_changed() {
    let mut doc = Document::open(b"a\nb").unwrap();
    doc.set_marks(1, &[mark(1, 3, 0), mark(1, 1, 1)]);
    doc.replace(vec![(1..1, "\r".to_owned())], 0);
    assert_eq!(by_id(&doc), [("\r\nb".to_owned(), true), (String::new(), false)]);
}

#[test]
fn marks_stay_on_a_line_that_was_edited_when_others_came_beside_it() {
    let line = "a();\n  total = load - parent;\nb();\n";
    let above = "a();\n  child = set_result();\n  total = load - parent + 1;\nb();\n";
    let below = "a();\n  total = load - parent + 1;\n  child = set_result();\n  other = more(child);\nb();\n";
    let within = "a();\n  try {\n    total = load - parent;\n  } catch (e) {\n    log(\"could not\", e);\n  }\nb();\n";
    for new in [above, below, within] {
        assert_eq!(by_id(&reloaded(line, new, &all(line, "load"))), unchanged(&["load"]), "{new}");
        assert_eq!(by_id(&reloaded(new, line, &all(new, "load"))), unchanged(&["load"]), "back from {new}");
    }
}

#[test]
fn a_cursor_stays_when_lines_are_split_or_joined() {
    let cases = [
        ("|{\"name\": 1}\n", "|{\n    \"name\": 1\n}\n"),
        ("{\"name\": 1}\n|", "{\n    \"name\": 1\n}\n|"),
        ("if (x)\n|{\n  y();\n}\n", "if (x) |{\n  y();\n}\n"),
        ("{\n    |line=19;\n}\n", "{\n\t|line=19;\n}\n"),
        ("a();\nreturn child;\nn|ode=72;\n", "a();\nn|ode=value,72;\n"),
    ];
    for (old, want) in cases {
        for reload in [false, true] {
            let mut doc = Document::open(old.replace('|', "").as_bytes()).unwrap();
            let at = old.find('|').unwrap();
            doc.select(&[Selection { anchor: at, head: at }]);
            let new = want.replace('|', "");
            if reload {
                doc.reload(new.as_bytes(), 0).unwrap();
            } else {
                doc.replace_all(&new, usize::MAX, 0).unwrap();
            }
            let mut got = doc.text().to_string();
            got.insert(doc.selections()[0].head, '|');
            assert_eq!(got, want, "reload {reload}");
        }
    }
}

/// The text with its cursors as `|` and the anchors of what is selected as `^`.
fn shown(doc: &Document) -> String {
    let mut text = doc.text().to_string();
    let ends = |s: &Selection| match s.anchor.cmp(&s.head) {
        Ordering::Less => vec![(s.anchor, '^'), (s.head, '|')],
        Ordering::Equal => vec![(s.head, '|')],
        Ordering::Greater => vec![(s.head, '|'), (s.anchor, '^')],
    };
    let places: Vec<_> = doc.selections().iter().flat_map(ends).collect();
    places.iter().rev().for_each(|&(at, mark)| text.insert(at, mark));
    text
}

/// Opens a text with marks as [`shown`] gives them. A `^` that is the last mark is the anchor of the `|` before it.
fn placed(marked: &str) -> Document {
    let mut doc = Document::open(marked.replace(['|', '^'], "").as_bytes()).unwrap();
    let (mut selections, mut anchor): (Vec<Selection>, _) = (Vec::new(), None);
    for (before, (at, mark)) in marked.match_indices(['|', '^']).enumerate() {
        match mark {
            "^" if !marked[at..].contains('|') => selections.last_mut().unwrap().anchor = at - before,
            "^" => anchor = Some(at - before),
            _ => selections.push(Selection { anchor: anchor.take().unwrap_or(at - before), head: at - before }),
        }
    }
    doc.select(&selections);
    doc
}

#[test]
fn a_cursor_keeps_its_place_in_a_word_that_another_one_replaces() {
    let cases = [
        // At the end, inside and before.
        ("select| a\n", "SELECT| a\n"),
        ("sel|ect a\n", "SEL|ECT a\n"),
        ("|select a\n", "|SELECT a\n"),
        ("x |select a\n", "x |SELECT a\n"),
        ("  |select a\n", "|SELECT a\n"),
        ("|select a\n", "  |SELECT a\n"),
        ("a abcdef|g b\n", "a XYZ| b\n"),
        ("a abcd|\n", "a X|\n"),
        ("a ab|cd b\n", "a XYZ|cd b\n"),
        ("a b1| c\n", "a b1|0 c\n"),
        ("a b|1 c\n", "a b|10 c\n"),
        ("x a|B c\n", "x !a|b c\n"),
        ("aa b|bb c dd ee\n", "XXXX Y|YY c dd ee\n"),
        ("a xx|xx b\n", "a é| b\n"),
        ("a x|xxx b\n", "a |日 b\n"),
        ("x = 0XA|B\n", "x = 0xa|b;\n"),
        ("x = 0XAB|\n", "x = 0xab|;\n"),
        ("x = .5|\n", "x = 0.5|;\n"),
        ("f('ab'|)\n", "f(\"ab\"|);\n"),
        ("f('ab')|\n", "f(\"ab\")|;\n"),
        ("ab  |\n", "ab|;\n"),
        ("x = 'a'|\n", "x = \"a\"|;\n"),
        // Both the words and the blanks between them are other ones.
        ("left  jo|in a\n", "LEFT JO|IN a\n"),
        ("left|  join a\n", "LEFT| JOIN a\n"),
        // Behind an operator, typing goes on in front of the next word, and behind a word with that.
        ("x=|1\n", "x = |1;\n"),
        ("x|=1\n", "x| = 1;\n"),
        ("f(a,|b)\n", "f(a, |b)\n"),
        ("x=|'a'\n", "x = |'a'\n"),
        ("f(|)\n", "f(| )\n"),
        ("f()|{\n", "f()| {\n"),
        ("'a'|+b\n", "'a'| + b\n"),
        ("a;|b\n", "a;|\nb\n"),
        ("^x=|1\n", "^x =| 1\n"),
        // Selections, and cursors that meet.
        ("^select| a\n", "^SELECT| a\n"),
        ("s^ele|ct a\n", "S^ELE|CT a\n"),
        ("|select^ a\n", "|SELECT^ a\n"),
        ("a abc|de|fg| b\n", "a XY| b\n"),
    ];
    for (old, want) in cases {
        let new = want.replace(['|', '^'], "");
        for way in ["reload", "replace all", "take"] {
            let mut doc = placed(old);
            match way {
                "reload" => drop(doc.reload(new.as_bytes(), 0).unwrap()),
                "replace all" => drop(doc.replace_all(&new, usize::MAX, 0).unwrap()),
                _ => drop(doc.replace_lines(0..1, &new, usize::MAX, 0).unwrap()),
            }
            assert_eq!(shown(&doc), want, "{old:?} {way}");
            doc.undo();
            assert_eq!(shown(&doc), shown(&placed(old)), "{old:?} {way}, undone");
            doc.redo();
            assert_eq!(shown(&doc), want, "{old:?} {way}, done again");
        }
    }
}

/// Words, numbers and operators get other letters and other blanks between them. A cursor in or at the end of one is
/// at the same distance from its start then, or behind the blanks that came after an operator.
#[test]
fn cursors_keep_their_words_in_random_lines() {
    let mut random = Random(0x5DEE_CE66_D1CE_4E5B);
    let signs = ["=", "+", ",", "<=", "(", "&&"];
    for round in 0..30_000 {
        let count = 1 + random.below(7);
        let (mut old, mut new, mut places) = (String::new(), String::new(), Vec::new());
        for i in 0..count {
            let sign = i % 2 == 1;
            let blanks = [random.below(3), random.below(3)].map(|n| if i == 0 { 0 } else { n });
            old.push_str(&" ".repeat(blanks[0]));
            new.push_str(&" ".repeat(blanks[1]));
            let word = if sign { signs[i / 2].to_owned() } else { format!("w{}ord{i}", "é".repeat(random.below(2))) };
            let other = match random.below(4) {
                _ if sign => word.clone(),
                0 => word.to_uppercase(),
                1 => "Z".repeat(1 + random.below(9)),
                _ => word.clone(),
            };
            places.push((old.len(), word.len(), new.len(), other.len()));
            old.push_str(&word);
            new.push_str(&other);
        }
        let mut at = random.below(old.len() + 1);
        while !old.is_char_boundary(at) {
            at -= 1;
        }
        let mut doc = Document::open(format!("{old}\nend\n").as_bytes()).unwrap();
        doc.select(&[Selection { anchor: at, head: at }]);
        doc.replace_all(&format!("{new}\nend\n"), usize::MAX, 0).unwrap();
        let head = doc.caret();
        // The word it touches, first the one before it; in blanks it stays between two.
        let own = places.iter().position(|&(start, length, ..)| start < at && at <= start + length);
        let next = places.iter().position(|&(start, ..)| start >= at);
        let (low, high) = match (own, next) {
            (Some(i), _) => {
                let (start, length, new_start, new_length) = places[i];
                let end = new_start + new_length;
                let same = old[start..start + length] == new[new_start..end];
                let mut place = new_start + (at - start).min(new_length);
                while !new.is_char_boundary(place) {
                    place -= 1;
                }
                if at == start + length {
                    place = end;
                }
                let glued = i % 2 == 1 && same && places.get(i + 1).is_some_and(|next| next.0 == at);
                let place = if glued { places[i + 1].2 } else { place };
                (place, place)
            }
            (None, Some(i)) if places[i].0 == at => (places[i].2, places[i].2),
            (None, Some(i)) => (places[i - 1].2 + places[i - 1].3, places[i].2),
            (None, None) => unreachable!(),
        };
        assert!(low <= head && head <= high, "{round}: {old:?} at {at} to {new:?} gave {head}, not {low} to {high}");
    }
}

/// Words of several lines go, come, change and get other blanks between them. Those that stay are on the same side of
/// each cursor then, and a cursor in one of them is at the same letter.
#[test]
fn words_that_stay_are_on_the_same_side_of_the_cursors() {
    let mut random = Random(0x0BAD_5EED_0BAD_CAFE);
    for round in 0..15_000 {
        let (mut old, mut new, mut kept) = (String::new(), String::new(), Vec::new());
        let one_in = 10 + random.below(20);
        for i in 0..4 + random.below(30) {
            let gap = [" ", " ", "  ", "\n", "\n  "][random.below(5)];
            let word = format!("w{i}x");
            // The first word of a line does not go, as too little may be left to know the line by.
            let what = random.below(one_in).max(usize::from(gap.contains('\n')) * 2);
            if what != 1 {
                old.push_str(gap);
                let start = old.len();
                old.push_str(&word);
                let others = if gap.contains('\n') { ["\n", "\n\t", "\n    "] } else { [" ", "   ", "\t"] };
                new.push_str(if what == 3 { others[random.below(3)] } else { gap });
                match what {
                    0 => {}
                    2 => new.push_str(&"Y".repeat(1 + random.below(6))),
                    _ => {
                        kept.push((start, new.len(), word.len()));
                        new.push_str(&word);
                    }
                }
            } else {
                new.push_str(&format!(" n{i}"));
            }
        }
        let mut places: Vec<usize> = (0..1 + random.below(4)).map(|_| random.below(old.len() + 1)).collect();
        places.sort_unstable();
        places.dedup();
        for &at in &places {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            doc.select(&[Selection { anchor: at, head: at }]);
            doc.reload(new.as_bytes(), 0).unwrap();
            let head = doc.caret();
            for &(start, new_start, length) in &kept {
                let is_right = if at <= start {
                    head <= new_start
                } else if at >= start + length {
                    head >= new_start + length
                } else {
                    head == new_start + at - start
                };
                assert!(is_right, "{round}: {old:?} at {at} to {new:?} gave {head}");
            }
        }
        // Many cursors go where each would by itself.
        let mut each: Vec<usize> = places.iter().map(|&at| moved_cursors(&old, &new, &[at])[0]).collect();
        let mut together = moved_cursors(&old, &new, &places);
        together.dedup();
        each.dedup();
        assert_eq!(together, each, "{round}: {old:?} at {places:?} to {new:?}");
    }
}

#[test]
fn what_comes_beside_a_selection_is_not_in_it() {
    let cases = [
        // A line behind it and before it.
        ("^abc\n|def\n", "^abc\n|new\ndef\n"),
        ("abc\n^def|\n", "abc\nnew\n^def|\n"),
        ("^abc\n|", "^abc\n|new\n"),
        ("abc\n^\n|def\n", "abc\n^\n|new\ndef\n"),
        // When its own line gets more as well.
        ("^abc\n|def\n", "^abc;\n|new\ndef\n"),
        ("a\n^    foo()\n|b\n", "a\n    bar();\n^    foo();\n|b\n"),
        ("a\n  ^  foo()\n|b\n", "a\n    bar();\n  ^  foo();\n|b\n"),
        // Text on the same line.
        ("^abc|\ndef\n", "^abc|;\ndef\n"),
        ("abc^\n|def\n", "abc;^\n|def\n"),
        ("a ^bc| d\n", "a new ^bc| new d\n"),
        ("a^ |d\n", "a!^ |d\n"),
        ("a^ |d\n", "a^ |new d\n"),
        ("^a |d\n", "^a |new d\n"),
        ("^abc\n|def\n", "^abc\n|    def\n"),
        // A line that comes to the end of another one.
        ("some words^\n|and others\n", "some words^ |and others\n"),
        ("^some words\n|and others\n", "^some words |and others\n"),
        ("^some words\n|and others\n", "^some words plus |and others\n"),
        ("^some words {\n|}\n", "^some words {|}\n"),
        ("^some words {\n|\n\n}\n", "^some words {|}\n"),
        // Lines that change places.
        ("^some words\n|and others\n", "and others\n^some words\n|"),
        ("0\n^1 a\n2 b\n|3 c\n4 d\n5 e\n", "0\n^1 a\n|3 c\n4 d\n5 e\n2 b\n"),
        ("0\n^1 a\n2 b|\n3 c\n4 d\n5 e\n", "0\n^1 a\n|3 c\n4 d\n5 e\n2 b\n"),
        ("0\n1 ^a\n2 b|\n3 c\n4 d\n5 e\n", "2 b\n0\n1 ^a\n|3 c\n4 d\n5 e\n"),
        ("0\n^1 a\n2 b\n|3 c\n4 d\n5 e\n", "0\n2 b\n^1 a\n|3 c\n4 d\n5 e\n"),
        ("0\n^1 a\n2 b\n|3 c\n4 d\n5 e\n", "0\n3 c\n4 d\n^1 a\n2 b\n|5 e\n"),
        ("^1 a\n2 b\n3 c\n4 d\n|", "2 b\n3 c\n4 d\n^1 a\n|"),
        // The lines at its start or its end go, too.
        ("0\n^1 a\n2 b\n|3 c\n4 d\n5 e\n", "0\n4 d\n^2 b\n|3 c\n5 e\n"),
        ("0\n^1 a\n2 b\n6 f\n|3 c\n4 d\n5 e\n", "0\n4 d\n^2 b\n|3 c\n5 e\n"),
        ("0\n^1 a\n2 b\n6 f\n|3 c\n4 d\n5 e\n", "0\n4 d\n^2 b\n|5 e\n3 c\n"),
        ("0^\n1 a\n2 b\n|3 c\n4 d\n5 e\n", "0^\n|4 d\n3 c\n5 e\n"),
        ("0 x^\n\n|1 a\n2 b\n3 c\n", "0 x^\n|2 b\n\n1 a\n3 c\n"),
        // One that comes in between, once more or changed as well.
        ("0\n^1 a\n2 b\n|3 c\n4 d\n5 e\n", "0\n^1 a\n|4 d\n2 b\n3 c\n5 e\n"),
        ("0\n^1 a\n2 b\n|3 c\n4 d\n5 e\n", "0\n^1 a\n|4 d\n2 b\n3 c\n4 d\n5 e\n"),
        ("0\n^1 a\n2 b\n|3 c\n4 d word\n5 e\n", "0\n^1 a\n|4 d word more\n2 b\n3 c\n5 e\n"),
        ("0\n^1 a\n2 b\n|3 c\n4 d\n5 e\n", "0\n^1 a\nnew\n2 b\n|3 c\n4 d\n5 e\n"),
        // Common lines, of which nobody can tell where they are from.
        ("0\n^1 a\n2 b\n|return x\n4 d\nreturn x\n", "0\n^1 a\nreturn x\n2 b\n|return x\n4 d\nreturn x\n"),
        ("0\n^1 a\n2 b\n|}\n4 d\n", "0\n^1 a\n}\n2 b\n|}\n4 d\n"),
        // One that only looks like another one now.
        ("0\n^call(first)\n|call(second)\n3 c\n", "0\n^call(second)\n|call(second)\n3 c\n"),
        ("0\n^call(first)\n|call(second)\n3 c\nend\n", "0\n^call(second)\n|call(second)\n3 c\nend.\n"),
        // One that is still there, and once more.
        ("^import a\n|x = 1\n", "  ^import a\n|x = 1\nimport a\n"),
        // The first sign that is left of it is in a line that is another one now.
        ("x^\n  a b;\n  c {\ni j }\nk l\n  f(\n  |g h;\n", "x\n  g h;\n^  c {\nk l\n  f(\n  a b;\n|"),
        // Words that are still where they were, or may be those that were selected.
        ("some = 0\n^1 a\n2 b\n|5 e\n", "some = 0\n^1 a\ncall some\n2 b\n|5 e\n"),
        ("0\n^1 a\n2 b\nsome c\n|5 some\n6 f\n", "0\n^1 a\ncall some\n2 b\n|7 g\n6 f\n"),
        // The break behind it goes.
        ("^abc\n|", "^abc|"),
        ("^some words\n|", "^some words;|"),
        // Several, of which one ends at text that is another one now.
        (
            "^abc\n|def\nsame line here\n1\n2\n3\n4\nthat too\n^the last word|\n",
            "^abc;\n|new\nsame line here\nthat too\n^the last ones|\n",
        ),
        // Those that touch stay two, and what comes between them is in one of them.
        ("^foo\n|^\tbar|\n", "^foo |^bar|\n"),
        ("^foo(\n|^  a)|\n", "^foo( |^a)|\n"),
        ("^a = b\n|^    + c\n|^    + d;\n|x\n", "^a = b |^+ c |^+ d;\n|x\n"),
        // Lines that look alike change places.
        ("^import alpha\n|x = 1\ny = 2\nimport beta\n", "import beta\nx = 1\ny = 2\n^import alpha\n|"),
        ("import alpha\nx = 1\ny = 2\n^import beta|\n", "^import beta|\nx = 1\ny = 2\nimport alpha\n"),
        ("^  \"b\": 1,\n|  \"x\": 2,\n  \"a\": 4,\n", "  \"a\": 4,\n  \"x\": 2,\n^  \"b\": 1,\n|"),
        ("^one;\n|two;\nthree;\nfour;\n", "four;\ntwo;\nthree;\n^one;\n|"),
        ("^import os\n|x = 1\ny = 2\nimport os.path\n", "import os.path\nx = 1\ny = 2\n^import os\n|"),
        ("import os\nx = 1\ny = 2\n^import os.path\n|", "^import os.path\n|x = 1\ny = 2\nimport os\n"),
        ("^import alpha\n|x = 1\n", "import gamma\nx = 1\n^import alpha\n|"),
        ("^import alpha\n|x = 1\n", "^import gamma\n|x = 1\nimport alpha\nimport alpha\n"),
        ("^import alpha\nfoo\n|x = 1\nimport beta\n", "import beta\n^foo\n|x = 1\n"),
        ("a^\nimport alpha\n|x = 1\nimport beta\n", "a\nimport beta\nx = 1\n^import alpha\n|"),
        ("t^wo;\nae\n|\tone a\ntwo\n", "two\nae\n\tone a\nt^wo;\n|"),
        ("ae\n ^ ret|urn x\n", "\n^ret|urn x\nae\n"),
        ("0\n^}\n|1 a\n2 b\n", "0\n1 a\n^}\n|2 b\n"),
        ("0 x\n^1 a|", "^1 a|\t\n0 x"),
        ("0 x\n^1 a  |\n", "^1 a |\n0 x\n"),
        // An accent comes behind its last letter.
        ("x = fo^o|\n", "x\n= fo^o\u{301}|\n"),
        // Its word gets longer, and lines come behind it.
        ("x = ^foo|\ny\n", "x = ^foo|_bar\nq()\ny\n"),
        ("^x = foo|\ny\n", "^x = foo|_bar\nq()\ny\n"),
        ("a = ^b|\nz\n", "a = ^b|c\nnew line\nz\n"),
        ("import a\n\n^x = 1|\n", "import a\n\n^x = 1|2\ny = 2\n"),
    ];
    for (old, want) in cases {
        for way in WAYS {
            for other in [false, old.matches('^').count() == 1] {
                let turned = |text: &str| {
                    let turn = |c| match c {
                        '^' if other => '|',
                        '|' if other => '^',
                        c => c,
                    };
                    text.chars().map(turn).collect()
                };
                let (old, want): (String, String) = (turned(old), turned(want));
                let mut doc = placed(&old);
                become_by(way, &mut doc, &want.replace(['|', '^'], ""));
                assert_eq!(shown(&doc), want, "{old:?} {way}");
                doc.undo();
                assert_eq!(shown(&doc), old, "{old:?} {way}, undone");
                doc.redo();
                assert_eq!(shown(&doc), want, "{old:?} {way}, done again");
            }
        }
    }
    // Longer lines are not looked up.
    let long = "word ".repeat(1000);
    let mut doc = placed(&format!("^one a\ntwo b\n|q\n{long}\n"));
    doc.reload(format!("one a\n{long}\ntwo b\nq\n").as_bytes(), 0).unwrap();
    assert_eq!(shown(&doc), format!("^one a\n{long}\ntwo b\n|q\n"));
    // The next line goes in front of this one, and a text of which too little stays is another one as a whole.
    for (old, want) in [("^some other words\n|and\n", "and ^some other words\n|"), ("^;\t|", "^ba\nx;\t|")] {
        let mut doc = placed(old);
        doc.reload(want.replace(['|', '^'], "").as_bytes(), 0).unwrap();
        assert_eq!(shown(&doc), want, "{old:?}");
    }
}

/// Lines go, come and get other words, blanks and breaks. What is selected holds the characters it held then, whichever
/// way round it was made: nothing that comes in front of its first one or behind its last one is in it.
#[test]
fn a_selection_takes_in_nothing_that_comes_beside_it() {
    let mut random = Random(0x05E1_EC7E_D0E5_0F1A);
    let mut beside = 0;
    for round in 0..45_000 {
        let way = WAYS[round % 3];
        // Where each character that stays was and is, with its length then and now. Of blanks and empty lines beside new
        // ones, nobody knows which of them stayed.
        let (mut old, mut new, mut kept) = (String::new(), String::new(), Vec::<[usize; 4]>::new());
        let keep = |old: &mut String, new: &mut String, kept: &mut Vec<[usize; 4]>, was: &str, is: &str| {
            kept.push([old.len(), was.len(), new.len(), is.len()]);
            old.push_str(was);
            new.push_str(is);
        };
        // Where others come, a line that goes may be taken for one of those, and so may several that change.
        let (goes, count) = (round % 8 == 0, 1 + random.below(6));
        for line in 0..count {
            let changes = !goes && line % 2 == round % 2;
            match random.below(16) {
                _ if goes && (line == 0 || random.below(3) > 0) => {}
                _ if goes => {
                    old.push_str(&format!("gone{line}\n"));
                    continue;
                }
                _ if !changes => {}
                0 | 1 => new.push_str(&format!("new{line}\n")),
                // The end of this indentation may be that of the next line where only what differs is put in.
                2 if way != "replace all" => new.push_str(&format!("    more{line} of it\nand{line}\n")),
                3 => {
                    new.push('\n');
                    kept.pop_if(|c| new[c[2]..].starts_with(['\r', '\n']));
                }
                _ => {}
            }
            let (words, change) = (1 + random.below(3), if changes { random.below(12) } else { 12 });
            let indents = ["", "  ", "    ", "\t"];
            let indent = random.below(4);
            match change {
                0 | 1 => {
                    old.push_str(indents[indent]);
                    new.push_str([indents[random.below(4)], &format!("{}first ", indents[indent])][change]);
                }
                _ => indents[indent].split_inclusive(|_| true).for_each(|c| keep(&mut old, &mut new, &mut kept, c, c)),
            }
            for word in 0..words {
                if word > 0 && change == 2 {
                    old.push(' ');
                    new.push_str(["  ", " plus ", "\t"][random.below(3)]);
                } else if word > 0 {
                    keep(&mut old, &mut new, &mut kept, " ", " ");
                }
                for c in format!("w{line}é{word}x").split_inclusive(|_| true) {
                    keep(&mut old, &mut new, &mut kept, c, c);
                }
            }
            new.push_str(["", ";", " last", "  "][[3, 4, 5].iter().position(|&c| c == change).map_or(0, |i| i + 1)]);
            if line + 1 < count || random.below(2) == 0 {
                let breaks = ["\n", if change == 6 { "\r\n" } else { "\n" }];
                keep(&mut old, &mut new, &mut kept, breaks[random.below(2)], breaks[random.below(2)]);
            }
        }
        // The others give what comes the breaks of the document.
        if way != "reload" && (old.contains('\r') || new.contains('\r')) {
            continue;
        }
        let mut doc = Document::open(old.as_bytes()).unwrap();
        let [anchor, head] = [0; 2].map(|_| doc.text().clamp(random.below(old.len() + 1)));
        if anchor == head {
            continue;
        }
        doc.select(&[Selection { anchor, head }]);
        become_by(way, &mut doc, &new);
        let (start, end) = (anchor.min(head), anchor.max(head));
        let made = doc.selections()[0];
        let is = made.range();
        let context = format!("{round}, {way}: {old:?} from {anchor} to {head} in {new:?} gave {made:?}");
        assert!(is.is_empty() || (made.anchor < made.head) == (anchor < head), "{context}");
        for &[from, long, to, now_long] in &kept {
            let was_in = start <= from && from < end;
            let is_in = is.start <= to && to + now_long <= is.end;
            assert!(if was_in { is_in } else { to + now_long <= is.start || is.end <= to }, "{to}, {context}");
            assert!(from != start || is.start == to, "{context}");
            assert!(from + long != end || is.end == to + now_long, "{context}");
            beside += usize::from(from == start) + usize::from(from + long == end);
        }
    }
    assert!(beside > 30_000, "{beside} ends beside a character that stayed");
}

#[test]
fn a_selection_whose_text_is_gone_becomes_a_cursor() {
    let cases = [
        ("0\n1 a\n2 b\n3 c\n", "1 a\n", "0\n2 b\n3 c\n"),
        ("0\n1 a\n2 b\n3 c\n", "1 a\n2 b\n", "0\n3 c\n"),
        // The next line is not the same any more.
        ("0\nab cd ef\nghi\n5 e\n", "cd", "0\nghix\n5 e\n"),
        // Another one like it is there still.
        ("return value;\nx\nreturn value;\n", "return value;\n", "x y\nreturn value;\n"),
    ];
    for (old, own, new) in cases {
        for way in WAYS {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            let at = old.find(own).unwrap();
            doc.select(&[Selection { anchor: at, head: at + own.len() }]);
            become_by(way, &mut doc, new);
            assert!(doc.selections()[0].is_empty(), "{old:?} {own:?} {way}: {:?}", doc.selections());
        }
    }
    // Or is behind it, and blanks that were not selected are between the two.
    for (old, own, new) in [("\ntwo b\n", "two b\n", "two b_q\n\n"), ("  \none;\n", "ne", "one; more\n  \n")] {
        let mut doc = Document::open(old.as_bytes()).unwrap();
        let at = old.find(own).unwrap();
        doc.select(&[Selection { anchor: at, head: at + own.len() }]);
        doc.reload(new.as_bytes(), 0).unwrap();
        assert!(doc.selections()[0].is_empty(), "{old:?} {own:?}: {:?}", doc.selections());
    }
}

/// Lines of letters of which each is there only once move, change places, are doubled, go, come and change; in every
/// other round they all start alike. Whatever is selected then was selected before or is new.
#[test]
fn no_text_from_outside_gets_into_a_selection() {
    let mut random = Random(0x0DD5_EED5_0FA1_1E55);
    let (mut ways, mut moved, mut left, mut apart) = ([0; 3], 0, 0, 0);
    for round in 0..90_000 {
        let mut next = 0x4E00;
        let mut letters = |count: usize| -> String {
            next += count as u32;
            (next - count as u32..next).filter_map(char::from_u32).collect()
        };
        let indents = ["", "", "  ", "\t"].map(|indent| format!("{indent}{}", ["", "use a::"][round / 3 % 2]));
        let mut lines: Vec<String> = (0..1 + random.below(14))
            .map(|_| match random.below(12) {
                0 => String::new(),
                1 => format!("{}{} {}", indents[random.below(4)], letters(1 + random.below(3)), letters(2)),
                _ => format!("{}{}", indents[random.below(4)], letters(1 + random.below(5))),
            })
            .collect();
        let way = round % 3;
        // The others leave the end of the text.
        let ends = ["\n", ""][usize::from(WAYS[way] == "reload" && random.below(4) == 0)];
        let old = lines.join("\n") + ends;
        for _ in 0..1 + random.below(5) {
            let (from, to) = (random.below(lines.len()), random.below(lines.len()));
            match random.below(8) {
                0 | 1 => {
                    let line = lines.remove(from);
                    lines.insert(to, line);
                }
                2 => lines.swap(from, to),
                // A copy that is changed as well is new, and so may one be that starts as the line it is put in for.
                3 if indents[0].is_empty() && old.contains(lines[from].trim()) => {
                    let line = lines[from].clone();
                    lines.insert(to, line);
                }
                4 if lines.len() > 1 => drop(lines.remove(from)),
                5 => lines.insert(to, format!("{}{}", indents[0], letters(1 + random.below(4)))),
                6 => lines[from] = format!("{}{}", ["", "", "  ", "\t"][random.below(4)], lines[from].trim_start()),
                7 if indents[0].is_empty()
                    && lines.iter().filter(|line| line.trim() == lines[from].trim()).count() == 1 =>
                {
                    let more = format!(" {}", letters(1));
                    lines[from].push_str(&more);
                }
                _ => {}
            }
        }
        let new = lines.join("\n") + ends;
        let mut doc = Document::open(old.as_bytes()).unwrap();
        let mut places: Vec<usize> = (0..2 * (1 + random.below(3)))
            .map(|_| {
                let at = doc.text().clamp(random.below(old.len() + 1));
                // Whole lines are what is selected most often.
                if random.below(2) == 0 { doc.text().line_start(doc.text().line_of(at)) } else { at }
            })
            .collect();
        places.sort_unstable();
        places.dedup();
        // Or every line, so that the selections touch.
        let touch = random.below(4) == 0;
        if touch {
            places = old.match_indices('\n').flat_map(|(at, _)| [at + 1; 2]).collect();
            places.insert(0, 0);
            places.push(old.len());
        }
        let backward = random.below(2) == 0;
        let turned = |pair: &[usize]| match backward {
            true => Selection { anchor: pair[1], head: pair[0] },
            false => Selection { anchor: pair[0], head: pair[1] },
        };
        let pairs = places.as_chunks::<2>().0.iter().filter(|pair| pair[0] < pair[1]);
        let selections: Vec<_> = pairs.map(|pair| turned(pair)).collect();
        if selections.is_empty() {
            continue;
        }
        doc.select(&selections);
        let before = doc.selections().to_vec();
        become_by(WAYS[way], &mut doc, &new);
        ways[way] += 1;
        let after = doc.selections().to_vec();
        for s in &after {
            let context = || format!("{round}, {}: {old:?} with {before:?} became {new:?} with {after:?}", WAYS[way]);
            assert!(s.is_empty() || (s.head < s.anchor) == backward, "{}", context());
            let (mut is_in, mut has_old) = (vec![true; before.len()], false);
            for (at, c) in new[s.range()].char_indices().filter(|(_, c)| !c.is_whitespace() && !c.is_ascii()) {
                let Some(was) = old.find(c) else { continue };
                assert!(before.iter().any(|s| s.range().contains(&was)), "{c} came in, {}", context());
                is_in.iter_mut().zip(&before).for_each(|(is_in, s)| *is_in &= s.range().contains(&was));
                moved += usize::from(was != s.range().start + at);
                has_old = true;
            }
            // Selections that meet become one.
            assert!(!has_old || after.len() < before.len() || is_in.contains(&true), "{}", context());
        }
        // Each line that is still there is selected.
        if touch {
            let there: Vec<&str> = new.lines().map(str::trim).collect();
            for line in old.lines().map(str::trim).filter(|line| !line.is_empty()) {
                let count = there.iter().filter(|now| **now == line).count();
                let is_in = |s: &Selection| new[s.range()].contains(line);
                assert!(
                    count != 1 || after.iter().any(is_in),
                    "{line}, {round}, {}: {old:?} became {new:?} with {after:?}",
                    WAYS[way]
                );
                apart += count;
            }
        }
        // While one of the lines that are selected as a whole is there, something is selected.
        if let [s] = before[..] {
            let starts = old[..s.range().start].is_empty() || old[..s.range().start].ends_with('\n');
            let own = old[s.range()].split_inclusive('\n').skip(usize::from(!starts));
            let own: Vec<&str> = own.filter(|line| line.ends_with('\n')).map(str::trim).collect();
            let is_left = new.lines().any(|line| !line.trim().is_empty() && own.contains(&line.trim()));
            assert!(
                !is_left || !new[after[0].range()].trim().is_empty(),
                "{round}, {}: {old:?} {before:?} {new:?} {after:?}",
                WAYS[way]
            );
        }
        // A line that is still there is selected as before, if nothing else was.
        if let [s] = before[..]
            && let own = old[s.range()].trim_end_matches('\n')
            && !own.trim().is_empty()
            && !old[s.range()].trim_end_matches('\n').contains('\n')
            && old[s.range()].matches('\n').count() < 2
            && (old[..s.range().start].is_empty() || old[..s.range().start].ends_with('\n'))
            && (old[..s.range().end].ends_with('\n') || old[s.range().end..].is_empty())
            && new.matches(own.trim()).count() == 1
            && new.split('\n').any(|line| line == own)
        {
            let is = new[after[0].range()].trim_end_matches('\n');
            assert!(is == own, "{round}, {}: {old:?} {before:?} {new:?} {after:?}", WAYS[way]);
            left += 1;
        }
    }
    assert!(ways.iter().all(|&count| count > 10_000), "{ways:?}");
    assert!(moved > 10_000 && left > 1_000 && apart > 50_000, "{moved} {left} {apart}");
}

/// Lists of lines that differ in a word are sorted, and two lines change places.
#[test]
fn a_selected_line_is_followed_among_those_that_look_like_it() {
    let mut random = Random(0x51A1_1A12_0B5E_55ED);
    let words = "alpha beta gamma delta state store reader writer config client server error parser lexer token buffer \
                 layout motion search replace format folds marks lines words cells rows wrap text undo";
    let words: Vec<&str> = words.split_whitespace().collect();
    for round in 0..12_000 {
        let mut names = words.clone();
        let line = |name: &str, number: usize| match round % 6 {
            0 => format!("import {name}"),
            1 => format!("use crate::{name}::{name};"),
            2 => format!("  \"{name}\": {number},"),
            3 => format!("import {{ {name} }} from './{name}'"),
            4 => format!("  {name}: {number}px;"),
            _ => format!("    {name},"),
        };
        let lines: Vec<String> =
            (0..8).map(|_| line(names.swap_remove(random.below(names.len())), random.below(100))).collect();
        let mut new = lines.clone();
        let (one, other) = (random.below(8), random.below(7));
        match random.below(3) {
            0 => new.sort(),
            1 => new.swap(one, other),
            _ => new.swap(other, other + 1),
        }
        let own = random.below(8);
        let start: usize = lines[..own].iter().map(|line| line.len() + 1).sum();
        let mut range = start..start + lines[own].len() + 1;
        if random.below(2) == 0 {
            range = range.end - 1 - lines[own].trim_start().len()..range.end - 1;
        }
        let (old, new) = (lines.join("\n") + "\n", new.join("\n") + "\n");
        for way in WAYS {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            doc.select(&[Selection { anchor: range.start, head: range.end }]);
            become_by(way, &mut doc, &new);
            let is = &new[doc.selections()[0].range()];
            assert_eq!(is, &old[range.clone()], "{round}, {way}: {old:?} became {new:?}");
        }
    }
}

#[test]
fn a_line_is_known_when_the_edit_only_took_text_away_beside_it() {
    let cases = [
        // The line at its start is gone, and only the one at its end is somewhere else.
        ("(\nx;\n", 0..3, "x;\n\n(", 0..1),
        // A line became one like it when a word in front of it went away, by itself or with what was before.
        ("b c;\nd\nx b c;\n", 0..5, "d\nb c;\n", 2..7),
        ("b c;\nd\nx b c;\n", 0..5, "q r\nb c;\n", 4..9),
    ];
    for (old, own, new, now) in cases {
        let mut doc = Document::open(old.as_bytes()).unwrap();
        doc.select(&[Selection { anchor: own.start, head: own.end }]);
        doc.reload(new.as_bytes(), 0).unwrap();
        assert_eq!(doc.selections(), [Selection { anchor: now.start, head: now.end }], "{old:?} to {new:?}");
    }
}

#[test]
fn many_new_lines_do_not_hide_what_comes_behind_them() {
    let (more, blank) = ("new\n".repeat(40), "\n".repeat(24));
    let cases = [
        // A line that was not selected, and one with a word that was not.
        ("^a b\nc d\n|1\n2\ne f\ng h\n", format!("^a b\n|{more}e f\nc d\n1\n2\ng h\n")),
        ("^a b\nc d\n|e long f\ng h\n", format!("^a b\n|{more}i long j\nx y\nc d\ng h\n")),
        // The blank one is the last of what was selected that is still in front of another line.
        ("^a b\n\nc d\n|e f\ng h\n", format!("^a b\n{more}\n|e f\nc d\ng h\n")),
        // Blank ones in front of a line that was selected, of a word that was, and up to where the selection was.
        ("^(} |\nx y \n{ cd ef \n  \n", format!("x y \n{{ cd ef \n^(}} \n{blank}(}} | \n")),
        (" ^  foo=\n  |{\n=\n\n}", format!("  {{\n^=\n\n{blank}}}   foo|=\n")),
        ("= {\n^(}\n= |\n", format!("cd ef= {{\n= \n^(}}{blank}|\n")),
    ];
    for (marked, expected) in cases {
        let (at, end) = (marked.find('^').unwrap(), marked.find('|').unwrap() - 1);
        let mut doc = Document::open(marked.replace(['^', '|'], "").as_bytes()).unwrap();
        doc.select(&[Selection { anchor: at, head: end }]);
        doc.reload(expected.replace(['^', '|'], "").as_bytes(), 0).unwrap();
        assert_eq!(shown(&doc), expected);
    }
}

/// The nearest line like the one that was selected is one that was not, and much between the two goes.
#[test]
fn a_line_that_is_gone_is_not_found_in_a_copy_that_stayed() {
    let line = "        continue;\n";
    let more = |from: usize, to: usize| (from..to).map(|i| format!("f{i:04}();\n")).collect::<String>();
    for (near, all) in [(810, 830), (400, 440), (900, 1000), (10, 30)] {
        for now in ["", "        return 1;\n"] {
            let below = (
                format!("a\n{line}{}{line}b\n", more(0, all)),
                format!("a\n{now}{}{line}b\n", more(all - near, all)),
                2,
            );
            let above = (
                format!("a\n{line}{}{line}b\n", more(0, all)),
                format!("a\n{line}{}{now}b\n", more(0, near)),
                2 + line.len() + all * 9,
            );
            for (old, new, at) in [below, above] {
                for way in WAYS {
                    let mut doc = Document::open(old.as_bytes()).unwrap();
                    doc.select(&[Selection { anchor: at, head: at + line.len() }]);
                    become_by(way, &mut doc, &new);
                    let is = &new[doc.selections()[0].range()];
                    assert!(now.contains(is.trim()), "{is:?} {way} {near} of {all}");
                }
            }
        }
    }
}

/// Lines that are there several times go, come, move, change and are split, with much text between them. One that is
/// indented anew may as well be another one like it, and none is.
#[test]
fn no_line_that_stayed_and_was_not_selected_gets_into_a_selection() {
    let mut random = Random(0x0C09_1E5A_11A1_1CE5);
    let kinds: Vec<Vec<String>> = (0..5)
        .map(|kind| {
            (0..4)
                .map(|part| (0..3).filter_map(|i| char::from_u32(0x4E00 + kind * 12 + part * 3 + i)).collect())
                .collect()
        })
        .collect();
    let (mut stayed, mut whole) = (0, 0);
    for round in 0..9_000 {
        let mut fill = 0;
        let mut some = |random: &mut Random| match random.below(3) {
            0 => {
                fill += 1;
                format!("{fill}{}", ".".repeat([10, 1000, 2500, 4000][random.below(4)]))
            }
            _ => kinds[random.below(kinds.len())].join(" "),
        };
        let mut lines: Vec<String> = (0..2 + random.below(8)).map(|_| some(&mut random)).collect();
        let count = lines.len();
        let old = lines.join("\n") + "\n";
        for _ in 0..1 + random.below(4) {
            let (from, to) = (random.below(lines.len()), random.below(lines.len()));
            match random.below(5) {
                0 if lines.len() > 1 => drop(lines.remove(from)),
                1 => lines.insert(to, some(&mut random)),
                2 => {
                    let line = lines.remove(from);
                    lines.insert(to, line);
                }
                3 => lines[from] = lines[from].replace(' ', "\n  "),
                _ => lines[from] = format!("{}!", lines[from]),
            }
        }
        let new = lines.join("\n") + "\n";
        let first = random.below(count);
        let starts =
            |text: &str| [0].into_iter().chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect::<Vec<_>>();
        let (olds, news) = (starts(&old), starts(&new));
        let own = olds[first]..olds[(first + 1 + random.below(2)).min(count)];
        let mut doc = Document::open(old.as_bytes()).unwrap();
        doc.select(&[Selection { anchor: own.start, head: own.end }]);
        let edits = match round % 3 {
            0 => doc.reload(new.as_bytes(), 0).unwrap(),
            1 => doc.replace_all(&new, usize::MAX, 0).unwrap(),
            _ => doc.replace_lines(0..doc.text().line_count(), &new, usize::MAX, 0).unwrap(),
        };
        let is = doc.selections()[0].range();
        whole += usize::from(solid(&new[is.clone()]) == solid(&old[own.clone()]));
        // What is between the edits, of which the last comes first, was left alone.
        let (mut was, mut now) = (0, 0);
        for edit in edits.iter().rev().map(Some).chain([None]) {
            let old_start = edit.map_or(old.len(), |edit| olds[edit.first] + edit.column);
            let start = now + old_start - was;
            assert_eq!(old[was..old_start], new[now..start], "{edits:?}");
            for at in now.max(is.start)..start.min(is.end) {
                if !new.as_bytes()[at].is_ascii() {
                    let context = || {
                        let own = &old[own.clone()];
                        let all = format!("{round}: {own:?} of {old:?} became {:?} of {new:?}", &new[is.clone()]);
                        all.replace(&".".repeat(10), "")
                    };
                    assert!(own.contains(&(was + at - now)), "{}", context());
                    stayed += 1;
                }
            }
            if let Some(edit) = edit {
                was = olds[edit.first + edit.removed] + edit.old_end;
                now = match edit.inserted {
                    0 => start + edit.new_end - edit.column,
                    more => news[news.partition_point(|&line| line <= start) - 1 + more] + edit.new_end,
                };
            }
        }
    }
    assert!(stayed > 100_000 && whole > 5_000, "{stayed} {whole}");
}

/// Only blanks and breaks change. Selections that touch keep their text, each its own.
#[test]
fn selections_that_touch_stay_as_many() {
    let mut random = Random(0x70_0C41_4765_7E57);
    for round in 0..30_000 {
        let blanks = ["", " ", "  ", "\t", "\n", "\n  ", "\n\t", " \n", "\n\n"];
        let (mut old, mut new, mut places) = (String::new(), String::new(), vec![0]);
        for word in 0..2 + random.below(8) {
            let word = [format!("w{word}x"), format!("v{word}("), format!(".{word}y"), format!("+ {word};")];
            let (word, is_line) = (&word[random.below(4)], random.below(2) == 0);
            old.push_str(word);
            new.push_str(word);
            places.extend((random.below(4) == 0).then_some(old.len()));
            old.push_str(if is_line { "\n" } else { " " });
            places.extend((random.below(2) == 0).then_some(old.len()));
            old.push_str(blanks[random.below(4)]);
            new.push_str([" ", "\n"][random.below(2)]);
            new.push_str(blanks[random.below(blanks.len())]);
        }
        places.push(old.len());
        places.dedup();
        old.push('\n');
        new.push('\n');
        let ranges = places.windows(2).map(|pair| pair[0]..pair[1]);
        let selections: Vec<_> = ranges.map(|range| Selection { anchor: range.start, head: range.end }).collect();
        let held = |doc: &Document, text: &str| -> Vec<String> {
            let held = doc.selections().iter().map(|s| solid(&text[s.range()]));
            held.filter(|text: &String| !text.is_empty()).collect()
        };
        // Taken lines are compared with those in their place first, and a word may have gone to the next one.
        for way in ["reload", "replace all"] {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            doc.select(&selections);
            let before = held(&doc, &old);
            become_by(way, &mut doc, &new);
            let context = format!("{round}, {way}: {old:?} at {places:?} to {new:?}: {:?}", doc.selections());
            assert_eq!(held(&doc, &new), before, "{context}");
        }
    }
}

/// Where cursors at `places` are when `old` became `new`.
fn moved_cursors(old: &str, new: &str, places: &[usize]) -> Vec<usize> {
    let mut doc = Document::open(old.as_bytes()).unwrap();
    doc.select(&places.iter().map(|&at| Selection { anchor: at, head: at }).collect::<Vec<_>>());
    doc.reload(new.as_bytes(), 0).unwrap();
    doc.selections().iter().map(|s| s.head).collect()
}

/// How a text can become another one as a whole.
const WAYS: [&str; 3] = ["reload", "replace all", "take"];

fn become_by(way: &str, doc: &mut Document, new: &str) {
    match way {
        "reload" => drop(doc.reload(new.as_bytes(), 0).unwrap()),
        "replace all" => drop(doc.replace_all(new, usize::MAX, 0).unwrap()),
        _ => drop(doc.replace_lines(0..doc.text().line_count(), new, usize::MAX, 0).unwrap()),
    }
    assert_eq!(doc.text().to_string(), new, "{way}");
}

/// Blocks in blocks with a name of its own on every line but those of brackets, blank ones and some that repeat.
fn code(random: &mut Random, depth: usize, names: &mut usize, lines: &mut Vec<(usize, String)>) {
    for _ in 0..1 + random.below(4) {
        *names += 1;
        let line = match random.below(6) {
            0 => "again();".to_owned(),
            1 => String::new(),
            2 => format!("x{names} = [{names}, 1];"),
            _ if depth < 5 => {
                lines.push((depth, format!("if a{names} {{")));
                code(random, depth + 1, names, lines);
                "}".to_owned()
            }
            _ => format!("call{names}();"),
        };
        lines.push((depth, line));
    }
}

fn indented(lines: &[(usize, String)], step: &str) -> String {
    let line = |(depth, line): &(usize, String)| match line.as_str() {
        "" => "\n".to_owned(),
        _ => format!("{}{line}\n", step.repeat(*depth)),
    };
    lines.iter().map(line).collect()
}

#[test]
fn cursors_stay_in_their_line_when_it_is_indented_anew() {
    let mut random = Random(0x1DEA_5EED_1DEA_5EED);
    let solid = |text: &str| text.bytes().filter(|b| !b.is_ascii_whitespace()).count();
    for round in 0..150 {
        let mut lines = Vec::new();
        code(&mut random, 0, &mut 0, &mut lines);
        let old = indented(&lines, "    ");
        // Every line, or those of a block that gets another one around it or loses it.
        for step in ["  ", "\t", "        "] {
            let new = indented(&lines, step);
            for way in &WAYS[..2] {
                for at in (0..old.len()).filter(|&at| !old.as_bytes()[at].is_ascii_whitespace()) {
                    if random.below(8) == 0 {
                        let mut doc = Document::open(old.as_bytes()).unwrap();
                        doc.select(&[Selection { anchor: at, head: at }]);
                        become_by(way, &mut doc, &new);
                        let head = doc.caret();
                        assert_eq!(solid(&new[..head]), solid(&old[..at]), "{round} {way}: {old} at {at}");
                    }
                }
            }
        }
        let first = random.below(lines.len());
        let depth = lines[first].0;
        let count = lines[first..].iter().take_while(|line| line.0 >= depth).count();
        let mut wrapped = lines.clone();
        wrapped[first..first + count].iter_mut().for_each(|line| line.0 += 1);
        wrapped.insert(first + count, (depth, "}".to_owned()));
        wrapped.insert(first, (depth, "if ready {".to_owned()));
        let wrapped = indented(&wrapped, "    ");
        for (from, to) in [(&old, &wrapped), (&wrapped, &old)] {
            for name in (1..lines.len()).flat_map(|n| [format!(" a{n} "), format!("x{n} ="), format!("call{n}(")]) {
                let (Some(at), Some(want)) = (from.find(&name), to.find(&name)) else { continue };
                for way in &WAYS[..2] {
                    let mut doc = Document::open(from.as_bytes()).unwrap();
                    doc.select(&[Selection { anchor: at + 2, head: at + 2 }]);
                    become_by(way, &mut doc, to);
                    assert_eq!(doc.caret(), want + 2, "{round} {way}: {from} at {at} to {to}");
                }
            }
        }
    }
}

#[test]
fn cursors_stay_on_brackets_in_lines_indented_anew() {
    let old = "fn x() {\n    if a {\n    }\n    call4();\n}\n";
    let wrapped = "fn x() {\n    if r {\n        if a {\n        }\n        call4();\n    }\n}\n";
    // The places of the same characters, by their number among those that are no blanks.
    let place = |text: &str, n: usize| text.char_indices().filter(|(_, c)| !c.is_whitespace()).nth(n).unwrap().0;
    let count = solid(old).len();
    for n in 0..count {
        let want = if n < 6 { n } else { n + if n + 1 < count { 4 } else { 5 } };
        for way in WAYS {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            doc.select(&[Selection { anchor: place(old, n), head: place(old, n) + 1 }]);
            become_by(way, &mut doc, wrapped);
            let start = place(wrapped, want);
            assert_eq!(doc.selections(), [Selection { anchor: start, head: start + 1 }], "{way}, {n}");
        }
    }
}

#[test]
fn a_new_indentation_takes_little_to_undo() {
    // Only blanks change, also where a line came: marks on the words know no change.
    let old: String = (0..500).map(|i| format!("    if a{i} {{\n        b{i}();\n    }}\n")).collect();
    let new = "first\n".to_owned() + &old.replace("    ", "  ");
    let values: Vec<_> = (0..500).map(|i| all(&old, &format!("b{i}("))[0]).collect();
    let mut doc = reloaded(&old, &new, &values);
    assert!(doc.marks().iter().all(|m| !m.changed));
    doc.undo();
    assert_eq!(doc.text().to_string(), old);
    assert!(doc.marks().iter().all(|m| !m.changed));
}

#[test]
fn cursors_keep_their_words_when_lines_are_split_and_put_in_capitals() {
    let old = "select id, name from users where total > 3 and name is not null;\nselect total from orders;\n";
    let new = "SELECT id, name\nFROM users\nWHERE total > 3\n  AND name IS NOT NULL;\nSELECT total\nFROM orders;\n";
    for at in (0..old.len()).filter(|&at| old.as_bytes()[at].is_ascii_alphanumeric()) {
        for way in WAYS {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            doc.select(&[Selection { anchor: at, head: at }]);
            become_by(way, &mut doc, new);
            assert_eq!(solid(&new[..doc.caret()]).len(), solid(&old[..at]).len(), "{way}, {at}");
        }
    }
}

#[test]
fn lines_and_words_are_found_again_in_capitals() {
    // Words, in a line that is not only split.
    for (place, behind) in [(8, "D\n"), (11, "ROM"), (16, "SERS")] {
        for way in WAYS {
            let mut doc = Document::open(b"Select Id From Users;\n").unwrap();
            doc.select(&[Selection { anchor: place, head: place }]);
            become_by(way, &mut doc, "SELECT DISTINCT\n    ID\nFROM\n    ACTIVE,\n    USERS;\n");
            assert_eq!(doc.caret(), at(&doc, behind), "{way}");
        }
    }
    // Lines, with one more among them.
    for way in WAYS {
        let mut doc = marked("begin;\nselect a;\nend;\n", &["select a;"]);
        become_by(way, &mut doc, "BEGIN;\nset x = 1;\nset y = 2;\nSELECT A;\nEND;\n");
        assert_eq!(by_id(&doc), [("SELECT A;".to_owned(), true)], "{way}");
    }
}

#[test]
fn a_cursor_goes_with_the_text_behind_it_to_another_line() {
    for (before, new) in [("foo;", "bar;\n  "), ("  =", "b\n  "), ("a=", "b\n  ")] {
        let mut doc = Document::open(format!("{before}x\n").as_bytes()).unwrap();
        doc.select(&[Selection { anchor: before.len(), head: before.len() }]);
        doc.replace_all(&format!("{new}x\n"), usize::MAX, 0).unwrap();
        assert_eq!(doc.caret(), new.len(), "{before}|x to {new}x");
    }
}

#[test]
fn a_cursor_behind_an_operator_goes_behind_the_blanks_that_come() {
    let signs = ["=", "+", "-", "*", "/", "%", "<", ">", "&", "|", "^", "~", "!", "?", ":", ",", ";", "(", "{", "["];
    for sign in signs.iter().copied().chain(["==", "=>", "&&", "||", "+=", "=-", "=!"]) {
        for blanks in ["", " "] {
            assert_moved(&format!("x{sign}"), "1", &format!("x{blanks}{sign}"), " 1");
        }
    }
    // None of these is an operator that something follows.
    for word in ["x", "x1", ")", "]", "}", "'", "\"", ".", "i--", "i++", "f()--", "a[1]++", "é--", "$--"] {
        assert_stays(word, "-1", " - 1");
    }
    assert_moved("x = --", "i", "x = --", " i");
    assert_moved("x-", "-i", "x -", " -i");
    // Closing brackets, and what is far away.
    assert_stays("f(", ")", " )");
    assert_moved("x =", "1", "x =", &(" ".repeat(1000) + "1"));
    assert_stays("x =", "1", &(" ".repeat(1001) + "1"));
}

/// A cursor between two texts goes to the last character of the second one.
#[track_caller]
fn assert_moved(before: &str, behind: &str, new_before: &str, new_behind: &str) {
    let want = new_before.len() + new_behind.len() - new_behind.trim_start().len();
    assert_cursor(before, behind, &format!("{new_before}{new_behind}"), want);
}

/// A cursor between two texts stays behind the first one.
#[track_caller]
fn assert_stays(before: &str, behind: &str, new_behind: &str) {
    assert_cursor(before, behind, &format!("{before}{new_behind}"), before.len());
}

#[track_caller]
fn assert_cursor(before: &str, behind: &str, new: &str, want: usize) {
    for way in &WAYS[..2] {
        let mut doc = Document::open(format!("{before}{behind}\n").as_bytes()).unwrap();
        doc.select(&[Selection { anchor: before.len(), head: before.len() }]);
        become_by(way, &mut doc, &format!("{new}\n"));
        assert_eq!(doc.caret(), want, "{way}: {before}|{behind} to {new}");
    }
}

#[test]
fn cursors_land_where_steps_by_characters_do() {
    let mut random = Random(0x5EED_CAFE_1234_5678);
    // Letters, and what joins the one before or behind it, or does not though it takes no cell.
    let parts = [
        "a",
        "b",
        " ",
        "\t",
        "\n",
        "\r\n",
        "é",
        "日",
        "\u{301}",
        "ท",
        "\u{E35}",
        "\u{E48}",
        "ก",
        "ำ",
        "ह",
        "ि",
        "\u{94D}",
        "\u{5C1}",
        "か",
        "\u{3099}",
        "ᄀ",
        "\u{1161}",
        "\u{11A8}",
        "\u{200C}",
        "\u{200B}",
        "\u{200D}",
        "\u{1F468}",
        "\u{1F3FD}",
        "\u{1F1E9}",
        "\u{1F1EA}",
        "\u{FE0F}",
    ];
    for round in 0..100_000 {
        let mut text = || (0..random.below(14)).map(|_| parts[random.below(parts.len())]).collect::<String>();
        let (old, new) = (text(), text());
        let mut doc = Document::open(old.as_bytes()).unwrap();
        let mut at = 0;
        let mut starts = vec![0];
        while at < doc.text().len() {
            at = doc.after(at, Unit::Character);
            starts.push(at);
        }
        let at = starts[random.below(starts.len())];
        // And the ends of what is selected.
        let anchor = if random.below(2) == 0 { at } else { starts[random.below(starts.len())] };
        doc.select(&[Selection { anchor, head: at }]);
        let way = ["reload", "replace all"][round % 2];
        match way {
            "reload" => drop(doc.reload(new.as_bytes(), 0).unwrap()),
            _ => drop(doc.replace_all(&new, usize::MAX, 0).unwrap()),
        }
        for end in [doc.selections()[0].anchor, doc.caret()] {
            let mut place = 0;
            while place < end {
                place = doc.after(place, Unit::Character);
            }
            assert_eq!(place, end, "{way}: {old:?} from {anchor} to {at}, {:?}", doc.text().to_string());
        }
    }
}

#[test]
fn no_cursor_lands_inside_of_a_joined_character() {
    for joined in
        ["e\u{301}", "ที่", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", "\u{1F44D}\u{1F3FD}", "\u{1F1E9}\u{1F1EA}"]
    {
        for (before, behind) in [("x", "yz"), ("", ""), ("\u{1F1E9}\u{1F1EA}", "y")] {
            let new = format!("{before}{joined}{behind}");
            let edges = |at: usize| {
                let ends = [0, before.len(), before.len() + joined.len(), new.len()];
                at >= before.len() + joined.len() && new.is_char_boundary(at) || ends.contains(&at)
            };
            for at in 0..=8 {
                for way in ["reload", "replace all", "take", "replace", "change places"] {
                    let mut doc = Document::open(b"q abcdefgh q\n").unwrap();
                    doc.select(&[Selection { anchor: 2 + at, head: 2 + at }]);
                    let search = Search { pattern: "abcdefgh", match_case: true, whole_words: false, regex: false };
                    match way {
                        "replace" => drop(doc.replace_matches(search, &new, false, usize::MAX, 0).unwrap()),
                        "change places" => {
                            drop(doc.change_places("abcdefgh", &new, vec![2], |_, _| false, usize::MAX, 0).unwrap());
                        }
                        _ => become_by(way, &mut doc, &format!("q {new} q\n")),
                    }
                    let head = doc.caret();
                    assert!(edges(head - 2), "{way}: {new:?} at {at} gave {head}");
                    doc.undo();
                    doc.redo();
                    assert_eq!(doc.caret(), head, "{way}");
                }
            }
        }
    }
    // Also far in one of very many marks.
    let marks = "\u{301}".repeat(400);
    let mut doc = Document::open(format!("q {} q\n", "b".repeat(801)).as_bytes()).unwrap();
    doc.select(&[Selection { anchor: 401, head: 401 }]);
    doc.reload(format!("q e{marks} q\n").as_bytes(), 0).unwrap();
    assert!([2, 3 + marks.len()].contains(&doc.caret()), "{}", doc.caret());
    // The letter stays, and an accent comes behind it.
    let mut doc = placed("cafe| a\n");
    doc.reload("cafe\u{301} a\n".as_bytes(), 0).unwrap();
    assert_eq!(shown(&doc), "cafe\u{301}| a\n");
    // So many that they are put in another way.
    let mut doc = Document::open("ab ".repeat(500_001).as_bytes()).unwrap();
    doc.select(&[Selection { anchor: 1, head: 1 }]);
    let search = Search { pattern: "ab", match_case: true, whole_words: false, regex: false };
    doc.replace_matches(search, "e\u{301}", false, usize::MAX, 0).unwrap();
    assert_eq!(doc.caret(), 0);
    // A break is one character, too.
    for way in WAYS {
        let mut doc = Document::open(b"abcd\r\n").unwrap();
        doc.select(&[Selection { anchor: 4, head: 4 }]);
        become_by(way, &mut doc, "XYZ\r\nQ");
        assert_eq!(doc.caret(), 3, "{way}");
    }
    // Between two flags is no place inside of one, though each half could be the first of another one.
    let mut doc = placed("\u{1F1E9}\u{1F1EA}|x\n");
    doc.reload("\u{1F1E9}\u{1F1EA}\u{1F1EB}\u{1F1F7}\n".as_bytes(), 0).unwrap();
    assert_eq!(shown(&doc), "\u{1F1E9}\u{1F1EA}|\u{1F1EB}\u{1F1F7}\n");
    // Many letters with accents, far from the start of the line.
    let long = "e\u{301}".repeat(5000);
    let mut doc = Document::open(format!("{} b\n", "a".repeat(15_000)).as_bytes()).unwrap();
    doc.select(&[Selection { anchor: 10_001, head: 10_001 }]);
    doc.reload(format!("{long} b\n").as_bytes(), 0).unwrap();
    assert_eq!(doc.caret(), 9999);
}

#[test]
fn a_mark_that_got_more_text_at_its_start_has_changed() {
    let doc = reloaded("user = foobar;\n", "myuser = foobaz;\n", &[(0, 10)]);
    assert_eq!(by_id(&doc), [("myuser = foo".to_owned(), true)]);
}

#[test]
fn lines_that_change_places_in_two_neighboring_blocks_keep_their_marks() {
    let mut doc = marked("l1\nl0\nl2\nl3", &["l1", "l0", "l2", "l3"]);
    doc.replace(vec![(0..6, "l0\nl1\n".to_owned()), (6..11, "l3\nl2".to_owned())], 0);
    assert_eq!(by_id(&doc), unchanged(&["l1", "l0", "l2", "l3"]));
    doc.undo();
    assert_eq!(by_id(&doc), unchanged(&["l1", "l0", "l2", "l3"]));
}

#[test]
fn a_mark_does_not_go_to_words_that_are_strewn_about_or_to_other_signs() {
    let strewn =
        "open the first of several doors here;\nthe file is somewhere in between them;\nany other mode will do;\n";
    for (old, new, at) in [("open(file, mode)\n", strewn, "mode"), ("});\n", "if (x) {\n  y(z);\n}\n", ")")] {
        let doc = reloaded(old, new, &all(old, at));
        assert!(doc.marks()[0].changed, "{old}");
    }
}

#[test]
fn a_long_line_that_is_split_keeps_its_marks() {
    let items = |between: &str| (0..900).map(|i| format!("\"key{i}\": {i}")).collect::<Vec<_>>().join(between);
    let (old, new) = (format!("{{{}}}\n", items(", ")), format!("{{\n  {}\n}}\n", items(",\n  ")));
    assert_eq!(by_id(&reloaded(&old, &new, &all(&old, "key500"))), unchanged(&["key500"]));
    assert_eq!(by_id(&reloaded(&new, &old, &all(&new, "key500"))), unchanged(&["key500"]));
}

#[test]
fn a_line_that_moved_is_found_though_another_one_like_it_stayed() {
    let (old, new) = ("p\ndup\na\nb\nc\ndup\nd\ne\nf\n", "q\ndup\na\nb\nc\nd\ne\nf\ndup");
    let mut doc = Document::open(old.as_bytes()).unwrap();
    doc.set_marks(1, &[mark(12, 15, 0)]);
    doc.replace(vec![(0..old.len(), new.to_owned())], 0);
    assert_eq!((by_id(&doc), doc.marks()[0].start), (unchanged(&["dup"]), 18));
}

#[test]
fn a_mark_on_one_character_knows_that_a_blank_took_its_place() {
    // With a second change in the line, so that its words are compared.
    let (old, new) = ("if (!first.done(one, two)) return three;\n", "if ( first.done(one, six)) return three;\n");
    let doc = reloaded(old, new, &all(old, "!"));
    assert!(doc.marks().iter().all(|mark| mark.changed), "{:?}", held(&doc));
}

#[test]
fn no_mark_says_unchanged_on_another_text() {
    let mut seed = 7u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % below
    };
    let words = ["größe", "über", "straße", "漢字", "alpha", "bravo", "delta", "(x)", "end;"];
    let mut kept = 0;
    // Both sides of the limits for blocks compared as one.
    for lines in [3, 20, 110, 300].repeat(12) {
        // Lines from only some of the words, so that a text may have little in common with the next one.
        let mut body = |lines: usize| -> String {
            let from = random(words.len());
            (0..lines)
                .map(|_| {
                    let line: Vec<_> = (0..3 + random(5))
                        .map(|_| format!("{}{}", words[(from + random(3)) % words.len()], random(9)))
                        .collect();
                    format!("    {};\n", line.join(" "))
                })
                .collect()
        };
        let (same, more) = (body(4), body(2));
        let old = format!("{same}{}{same}", body(lines));
        let new = format!("{more}{same}{}", body(lines + 7));
        let places: Vec<usize> = old.char_indices().map(|(i, _)| i).collect();
        let marks: Vec<_> = (0..80)
            .map(|_| {
                let first = random(places.len() - 9);
                (places[first], places[first + 1 + random(8)])
            })
            .collect();
        let doc = reloaded(&old, &new, &marks);
        for m in doc.marks() {
            let range = m.start as usize..m.end as usize;
            assert!(new.is_char_boundary(range.start) && new.is_char_boundary(range.end), "{m:?}");
            if !m.changed {
                let (start, end) = marks[m.id as usize];
                assert_eq!(new[range], old[start..end], "{m:?}");
                kept += 1;
            }
        }
    }
    assert!(kept > 500, "{kept}");
}

#[test]
fn lines_take_no_more_room_than_there_is() {
    let mut doc = Document::open(b"a\r\n").unwrap();
    // With the breaks they get.
    assert_eq!(doc.replace_lines(0..1, "a\nb\n", 2, 0), Err(LinesError::TooLarge));
    assert!(!doc.is_modified());
    assert!(doc.replace_lines(0..1, "a\nb\n", 3, 0).is_ok());
    assert_eq!(doc.text().to_string(), "a\r\nb\r\n");
}
