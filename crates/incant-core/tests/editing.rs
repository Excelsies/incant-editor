use incant_core::document::{Document, Selection, Unit};
use incant_core::lines::LineAction;
use incant_core::motion::{Motion, Pick};
use incant_core::syntax::{Highlighter, for_file};

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

/// Requests in any order leave the selections ordered and on characters, the colors as if read afresh, and a
/// history that leads back to the first byte and forward again.
fn random_requests(seeds: std::ops::Range<u64>) {
    let source = "fn a() {\r\n    // é👩‍💻\n\tlet x = \"s\";\n\n  /* b\n */ y\r\n}\nend";
    let units = [Motion::Character, Motion::Word, Motion::LineEdge, Motion::Line, Motion::Document];
    let picks = [Pick::Cursor, Pick::Word, Pick::Line, Pick::Document];
    let actions = [
        LineAction::Indent,
        LineAction::Outdent,
        LineAction::Comment("//"),
        LineAction::MoveUp,
        LineAction::MoveDown,
        LineAction::Duplicate,
        LineAction::Delete,
    ];
    for seed in seeds {
        let mut random = Random(seed * 7919 + 1);
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let mut colors = Highlighter::new(for_file("a.rs"), doc.text());
        colors.advance(doc.text(), usize::MAX);
        for step in 0..60 {
            let edits = match random.below(8) {
                0..=2 => {
                    let (unit, count) = (units[random.below(5)], random.below(4));
                    doc.move_heads(random.below(2) == 0, unit, count, random.below(2) == 0);
                    Vec::new()
                }
                3 => {
                    let at = random.below(doc.text().len() + 1);
                    doc.pick(at, picks[random.below(4)], random.below(3) > 0);
                    Vec::new()
                }
                4 => doc.insert(["x", "\n", "é", "*/", ""][random.below(5)], step * 400),
                5 => doc.erase_backward(Unit::Character, step * 400),
                _ if doc.text().len() > 4000 => doc.undo(),
                _ => doc.edit_touched_lines(actions[random.below(7)], step * 400),
            };
            edits.into_iter().for_each(|edit| colors.edited(edit));
            colors.advance(doc.text(), usize::MAX);
            let selections = doc.selections();
            assert!(selections.windows(2).all(|w| w[0].range().end <= w[1].range().start), "seed {seed} step {step}");
            for s in selections {
                assert_eq!((doc.text().clamp(s.anchor), doc.text().clamp(s.head)), (s.anchor, s.head), "seed {seed}");
            }
            assert!(selections.iter().any(|s| s.head == doc.caret()));
            let mut fresh = Highlighter::new(for_file("a.rs"), doc.text());
            fresh.advance(doc.text(), usize::MAX);
            let (mut a, mut b) = (Vec::new(), Vec::new());
            for line in 0..doc.text().line_count() {
                let text = doc.text().line(line);
                colors.tokens(line, &text, &mut a);
                fresh.tokens(line, &text, &mut b);
                assert_eq!(a, b, "seed {seed} step {step} line {line}");
            }
        }
        let text = |doc: &Document| doc.file_pieces().collect::<String>();
        let (last, selections) = (text(&doc), doc.selections().to_vec());
        while !doc.redo().is_empty() {}
        let last = if text(&doc) == last { last } else { text(&doc) };
        while !doc.undo().is_empty() {}
        assert_eq!(text(&doc), source, "seed {seed}");
        while !doc.redo().is_empty() {}
        assert_eq!(text(&doc), last, "seed {seed}");
        assert!(!selections.is_empty());
    }
}

#[test]
fn random_requests_a() {
    random_requests(0..300);
}

#[test]
fn random_requests_b() {
    random_requests(300..600);
}

#[test]
fn random_requests_c() {
    random_requests(600..900);
}

#[test]
fn a_line_edit_that_changes_nothing_is_not_a_step() {
    let mut doc = Document::open(b"a\nb").unwrap();
    doc.select(&[Selection { anchor: 0, head: 3 }]);
    assert!(doc.edit_touched_lines(LineAction::Outdent, 0).is_empty());
    assert!(!doc.is_modified());
    assert_eq!(doc.selections(), [Selection { anchor: 0, head: 3 }]);
}

#[test]
fn undo_after_two_line_edits_goes_back_one_at_a_time() {
    let mut doc = Document::open(b"a\nb\nc").unwrap();
    doc.edit_touched_lines(LineAction::MoveDown, 0);
    doc.edit_touched_lines(LineAction::MoveDown, 10);
    doc.undo();
    assert_eq!(doc.text().slice(0..5), "b\na\nc");
}
