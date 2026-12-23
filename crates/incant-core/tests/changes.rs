use incant_core::changes::{Change, ChangeKind, MAX_CHANGES, changed_words, changes};
use incant_core::document::Document;
use incant_core::marks::{MAX_MARKS, Mark};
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
    for _ in 0..3000 {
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
                        edits.push((from..to, "-".repeat(random.below(4))));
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
                assert!(letters.chars().all(|c| own.contains(c)), "{now:?} is not of {own:?}");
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
