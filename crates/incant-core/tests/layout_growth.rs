//! Laying out a text takes about twice as long when the text is twice as long, whatever it holds.

use incant_core::document::{Document, Selection};
use incant_core::layout::{LONG, Layout, Purpose};
use incant_core::motion::Motion;
use incant_core::wrap::Wrap;

#[path = "support/clock.rs"]
mod clock;

use clock::{compare, grows};

const MB: usize = 1_000_000;

/// Texts of `n` bytes that differ in where rows end and in what that costs.
fn texts(n: usize) -> Vec<(&'static str, String)> {
    let of = |piece: &str| piece.repeat(n / piece.len());
    vec![
        ("prose", of(&("Some words that make a paragraph of a few rows. ".repeat(5) + "\n\n"))),
        ("line breaks", of("\n")),
        ("tabs", of("\t")),
        ("blanks", of(" ")),
        ("words in one line", of("word ")),
        ("one long word", of("w")),
        ("wide characters", of("日本語")),
        ("opening brackets", of("「")),
        ("marks", of("\u{301}")),
        ("letters with marks", of("e\u{301}")),
        ("joined emoji", of("👩\u{200d}")),
    ]
}

fn open(text: &str) -> Document {
    Document::open(text.as_bytes()).unwrap()
}

fn counted(doc: &Document, width: usize, hidden: &[(usize, usize)]) -> Layout {
    let mut layout = Layout::new(Wrap::new(width, 4).unwrap(), doc.text().line_count(), hidden, &[], None);
    layout.advance(doc.text(), usize::MAX);
    layout
}

#[test]
fn counting() {
    for width in [10, 80, 1000] {
        for (i, (name, _)) in texts(100).iter().enumerate() {
            let ready = |n: usize| open(&texts(n)[i].1);
            grows(&format!("{name} in {width} cells"), MB / 2, ready, |doc| {
                (0..5).for_each(|_| drop(counted(doc, width, &[])));
            });
        }
    }
    let ranges = |n: usize| {
        let doc = open(&"a line\n".repeat(3 * n));
        (doc, (0..n).rev().map(|i| (3 * i + 1, 3 * i + 2)).collect::<Vec<_>>())
    };
    grows("hidden ranges", 20_000, ranges, |(doc, hidden)| drop(counted(doc, 80, hidden)));
}

#[test]
fn following_an_edit_at_many_cursors() {
    for (name, piece) in [("lines", "some text\n"), ("one line", "some text "), ("hidden lines", "\nab\n")] {
        for with in ["x", "\n"] {
            let ready = |n: usize| {
                let mut doc = open(&piece.repeat(n));
                let hidden = if name == "hidden lines" { n } else { 0 };
                let layout = counted(&doc, 80, &(0..hidden).map(|i| (2 * i, 2 * i)).collect::<Vec<_>>());
                doc.select(&(0..n).map(|i| Selection::cursor(i * piece.len() + 2)).collect::<Vec<_>>());
                let edits = doc.insert(with, 0);
                (doc, layout, edits)
            };
            grows(&format!("{name}, {with:?}"), 10_000, ready, |(doc, layout, edits)| {
                layout.edited(edits);
                layout.advance(doc.text(), usize::MAX);
            });
        }
    }
}

/// What a key costs depends on the part it is in, not on how long the line is.
#[test]
fn a_key_in_a_long_line() {
    for (i, (name, _)) in texts(100).iter().enumerate() {
        let ready = |parts: usize| {
            let mut doc = open(&texts(parts * LONG)[i].1);
            let layout = counted(&doc, 80, &[]);
            doc.select(&[Selection::cursor(doc.text().len() / 2)]);
            (doc, layout)
        };
        let ask = |(doc, layout): &mut (Document, Layout)| {
            for _ in 0..50 {
                let edits = doc.insert("x", 0);
                layout.edited(&edits);
                layout.advance(doc.text(), usize::MAX);
                layout.row_of(doc.text(), doc.selections()[0].head, Purpose::Caret);
            }
        };
        // The part at hand is of up to twice the length, and the line's other parts are passed over.
        compare(&format!("fifty keys in {name}"), [4, 40], ready, ask);
    }
}

#[test]
fn moving_many_cursors() {
    let texts = [
        ("lines", "some text\n"),
        ("one line", "some text "),
        ("hidden lines", "\nab\n"),
        ("marks", "ab\u{301}\u{301}"),
    ];
    for (name, piece) in texts {
        for (motion, forward) in [(Motion::Line, true), (Motion::Line, false), (Motion::LineEdge, true)] {
            let ready = |n: usize| {
                let mut doc = open(&piece.repeat(n));
                let hidden = if name == "hidden lines" { n } else { 0 };
                let layout = counted(&doc, 80, &(0..hidden).map(|i| (2 * i + 1, 2 * i + 1)).collect::<Vec<_>>());
                doc.select(&(0..n).map(|i| Selection::cursor(i * piece.len() + 2)).collect::<Vec<_>>());
                (doc, layout)
            };
            let what = format!("{motion:?} in {name}, forward: {forward}");
            grows(&what, 10_000, ready, |(doc, layout)| doc.move_by_rows(layout, forward, motion, 3, false));
        }
    }
    // All in one long run of hidden lines.
    let ready = |n: usize| {
        let mut doc = open(&"a\n".repeat(20 * n));
        let layout = counted(&doc, 80, &[(1, 20 * n - 1)]);
        doc.select(&(0..n).map(|i| Selection::cursor(i * 40 + 10)).collect::<Vec<_>>());
        (doc, layout)
    };
    grows("down from hidden lines", 10_000, ready, |(doc, layout)| {
        doc.move_by_rows(layout, true, Motion::Line, 1, false);
    });
}
