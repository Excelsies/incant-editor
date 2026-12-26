//! Prints how long it takes to lay out made-up texts, and what the layout takes in memory.
//!
//! Usage: tools/cargo.sh run --release -p incant-core --example layout

use incant_core::document::{Document, Selection};
use incant_core::layout::{Layout, Purpose};
use incant_core::text::Text;
use incant_core::wrap::Wrap;
use std::hint::black_box;
use std::time::{Duration, Instant};

const MEGABYTE: usize = 1 << 20;
/// Steps of counting in one slice.
const SLICE: usize = 300_000;

/// Paragraphs of `words` until there are so many bytes.
fn prose(words: &[&str], bytes: usize) -> String {
    let (mut text, mut seed) = (String::with_capacity(bytes + 1000), 1u32);
    let mut next = |limit: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as usize % limit
    };
    while text.len() < bytes {
        // Many paragraphs are a line, and between them are empty ones.
        for _ in 0..next(90) {
            text.push_str(words[next(words.len())]);
            text.push(' ');
        }
        text.push_str("end.\n\n");
    }
    text
}

/// The shortest time of several runs.
fn time(runs: usize, mut run: impl FnMut()) -> Duration {
    let once = |_| {
        let start = Instant::now();
        run();
        start.elapsed()
    };
    (0..runs).map(once).min().unwrap_or_default()
}

/// The longest of the slices the engine counts in, each at its best of several runs.
fn longest_slice(new: impl Fn() -> Layout, text: &Text) -> Duration {
    let mut best: Vec<Duration> = Vec::new();
    for _ in 0..5 {
        let (mut layout, mut slice, mut done) = (new(), 0, false);
        while !done {
            let start = Instant::now();
            done = layout.advance(text, SLICE);
            let took = start.elapsed();
            match best.get_mut(slice) {
                Some(best) => *best = took.min(*best),
                None => best.push(took),
            }
            slice += 1;
        }
    }
    best.into_iter().max().unwrap_or_default()
}

fn main() {
    let plain = ["a", "text", "of", "words", "that", "differ", "in", "length", "considerably", "as", "they", "do"];
    let french = ["déjà", "vu", "à", "l’été", "où", "la", "forêt", "était", "verte", "et", "naïve"];
    let japanese = ["日本語の文章は、", "空白なしで", "書かれています。", "折り返しは", "どこでも", "できます。"];
    let long = 4 * MEGABYTE;
    let texts = [
        ("1 MB of plain prose", prose(&plain, MEGABYTE)),
        ("32 MB of plain prose", prose(&plain, 32 * MEGABYTE - 1000)),
        ("1 MB of French", prose(&french, MEGABYTE)),
        ("32 MB of French", prose(&french, 32 * MEGABYTE - 1000)),
        ("32 MB of Japanese", prose(&japanese, 32 * MEGABYTE - 1000)),
        ("32 MB of short lines", "let a = 1;\n".repeat(32 * MEGABYTE / 11)),
        ("32 MB of short lines, tabs", "\ta = 1;\n".repeat(32 * MEGABYTE / 9)),
        ("32 MB of line breaks", "\n".repeat(32 * MEGABYTE)),
        ("4 MB in one line, blanks", prose(&plain, long).replace('\n', "")),
        ("4 MB in one line, no blanks", prose(&plain, long).replace([' ', '\n'], "")),
        ("4 MB in one line, French", prose(&french, long).replace('\n', "")),
    ];
    for width in [10, 60, 1000] {
        let name = format!("Rows of {width} cells");
        let titles = ["count", "slice", "one key", "far row"].map(|title| format!("{title:>12}")).concat();
        println!("{name:<30}{:>9}{:>9}{titles}{:>10}", "lines", "rows", "memory");
        texts.iter().for_each(|(name, text)| measure(Wrap::new(width, 4).expect("the width is allowed"), name, text));
    }
}

fn measure(wrap: Wrap, name: &str, text: &str) {
    let mut doc = Document::open(text.as_bytes()).expect("it is text");
    let lines = doc.text().line_count();
    let mut layout = Layout::new(wrap, lines, &[], &[], None);
    let count = time(5, || {
        layout = Layout::new(wrap, lines, &[], &[], None);
        layout.advance(doc.text(), usize::MAX);
    });
    let slice = longest_slice(|| Layout::new(wrap, lines, &[], &[], None), doc.text());
    doc.select(&[Selection::cursor(doc.text().len() / 2)]);
    let mut key = Duration::MAX;
    for _ in 0..20 {
        let edits = doc.insert("x", 0);
        key = key.min(time(1, || {
            layout.edited(&edits);
            layout.advance(doc.text(), usize::MAX);
        }));
    }
    let mut row = 0;
    let far = time(20, || {
        row = (row + layout.len() * 2 / 5) % layout.len();
        black_box(layout.rows_from(doc.text(), row, Purpose::View).position());
    });
    let kilobytes = layout.bytes().div_ceil(1024);
    println!(
        "{name:<30}{lines:>9}{:>9}{count:>12.2?}{slice:>12.2?}{key:>12.2?}{far:>12.2?}{kilobytes:>7} KB",
        layout.len()
    );
}
