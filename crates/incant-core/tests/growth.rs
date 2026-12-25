//! Requests on the text that costs them most take about twice as long when it is twice as long.

use incant_core::complete::complete;
use incant_core::config::Style;
use incant_core::document::{Document, Selection};
use incant_core::syntax::{Highlighter, for_file};
use std::time::Duration;

/// The processor time this test took so far, so that a busy machine does not fail it.
fn now() -> Duration {
    // The kernel counts it when a thread stops running, and else a thousand times a second or less often.
    std::thread::yield_now();
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").ok();
    let used = own.and_then(|line| line.split(' ').next()?.parse().ok());
    used.map_or_else(|| std::time::UNIX_EPOCH.elapsed().unwrap(), Duration::from_nanos)
}

/// Times `ask` on what `ready` makes for a size of `n` and of twice that, the best of a few tries each. Other programs
/// can only make a try slower, so there are more of them as long as the times do not fit.
fn grows<T>(what: &str, n: usize, ready: impl Fn(usize) -> T, ask: impl Fn(&mut T)) {
    let time = |n: usize| {
        let mut value = ready(n);
        let start = now();
        ask(&mut value);
        now() - start
    };
    let (mut once, mut twice) = (Duration::MAX, Duration::MAX);
    for tries in 1..=40 {
        (once, twice) = (once.min(time(n)), twice.min(time(2 * n)));
        // What takes next to no time is measured badly.
        if tries >= 5 && twice < once * 3 + Duration::from_millis(4) {
            println!("{what}: {:.2} ms, then {:.2} ms", once.as_secs_f64() * 1e3, twice.as_secs_f64() * 1e3);
            return;
        }
    }
    panic!("{what}: {once:?}, then {twice:?}");
}

fn open(text: &str) -> Document {
    Document::open(text.as_bytes()).unwrap()
}

fn selected(text: &str, places: impl Iterator<Item = (usize, usize)>) -> Document {
    let mut doc = open(text);
    doc.select(&places.map(|(anchor, head)| Selection { anchor, head }).collect::<Vec<_>>());
    doc
}

const MB: usize = 1_000_000;

#[test]
fn the_next_occurrence() {
    let ask = |doc: &mut Document| doc.add_occurrence(false);
    // Every place is taken, or none is there.
    grows("all selected", 10_000, |n| selected(&"foo ".repeat(n), (0..n).map(|i| (i * 4, i * 4 + 3))), ask);
    grows("one long line", MB / 2, |n| selected(&("ab".to_owned() + &"a ".repeat(n / 2)), [(0, 2)].into_iter()), ask);
    grows("short lines", MB / 2, |n| selected(&("ab".to_owned() + &"a\n".repeat(n / 2)), [(0, 2)].into_iter()), ask);
    grows("half the text", MB / 2, |n| selected(&("a".repeat(n) + "b"), [(0, n / 2 + 1)].into_iter()), ask);
    let lines = |n: usize| ("a".repeat(n / 2) + "b\n") + &"a\n".repeat(n / 4);
    grows("a long text and short lines", MB / 2, |n| selected(&lines(n), [(0, n / 2 + 1)].into_iter()), ask);
    let breaks = |n: usize| "x\ny".to_owned() + &"\r\n".repeat(n / 2);
    grows("breaks that are not whole", MB / 2, |n| selected(&breaks(n), [(1, 2)].into_iter()), ask);
    grows("cursors in one word", 10_000, |n| selected(&"a".repeat(100 * n), (0..n).map(|i| (i, i))), ask);
    let words = |n: usize| ("a".repeat(40) + "\n") + &("a".repeat(n) + "\n");
    let whole = |n: usize| {
        let mut doc = open(&words(n));
        doc.add_occurrence(false);
        doc
    };
    grows("a long word that is not whole", MB / 2, whole, ask);
}

#[test]
fn going_to_a_column() {
    grows("the end of a long line", MB / 2, |n| open(&"é".repeat(n / 2)), |doc| doc.go_to(0, usize::MAX));
}

#[test]
fn changing_places() {
    let change = |doc: &mut Document, old: &str, every: usize| {
        let starts = (0..doc.text().len() / every).map(|i| i * every).collect();
        drop(doc.change_places(old, "xy", starts, usize::MAX, 0));
    };
    grows("every other letter", MB / 2, |n| open(&"a ".repeat(n / 2)), |doc| change(doc, "a", 2));
    let cursors = |n: usize| selected(&"a ".repeat(n * 5), (0..n).map(|i| (i * 10, i * 10 + 1)));
    grows("at 10,000 cursors", 10_000, cursors, |doc| change(doc, "a", 10));
    let long = |n: usize| open(&("a".repeat(n) + "b"));
    grows("a long text that is not there twice", MB / 2, long, |doc| {
        let old = "a".repeat(doc.text().len() / 2) + "b";
        assert!(doc.change_places(&old, "x", vec![0], usize::MAX, 0).is_err());
    });
}

#[test]
fn taking_lines() {
    let lines = |n: usize, word: &str| (0..n).map(|i| format!("{word} {i}\n")).collect::<String>();
    let take = |(doc, new): &mut (Document, String)| {
        let all = 0..doc.text().line_count();
        doc.replace_lines(all, new, usize::MAX, 0).unwrap();
    };
    grows("lines that all differ", 20_000, |n| (open(&lines(n, "old")), lines(n, "new")), take);
    let moved = |n: usize| lines(n, "old") + "new\n";
    let cursors = |n: usize| {
        let text = "new\n".to_owned() + &lines(n, "old");
        let starts: Vec<_> = text.match_indices("old").map(|(at, _)| (at, at)).take(10_000).collect();
        (selected(&text, starts.into_iter()), moved(n))
    };
    grows("10,000 cursors and lines that moved", 20_000, cursors, take);
    grows("one long line", MB / 4, |n| (open(&"a ".repeat(n)), "b ".repeat(n)), take);
}

fn colored(doc: Document) -> (Document, Highlighter) {
    let mut highlighter = Highlighter::new(for_file("a.js"), doc.text());
    while !highlighter.advance(doc.text(), usize::MAX) {}
    (doc, highlighter)
}

#[test]
fn completing() {
    let ask = |(doc, highlighter): &mut (Document, Highlighter)| drop(complete(doc.text(), highlighter, 2));
    let names =
        |n: usize| (0..n).map(|i| format!("ab{i}{}", if i % 100 == 0 { "\n" } else { " " })).collect::<String>();
    grows("many names", 20_000, |n| colored(open(&("ab\n".to_owned() + &names(n)))), ask);
    grows("one long line of names", 4_000, |n| colored(open(&("ab ".to_owned() + &names(n).replace('\n', " ")))), ask);
    grows("no such name", MB / 4, |n| colored(open(&("zq\n".to_owned() + &"a b\n".repeat(n / 4)))), ask);
    grows("one long word", MB / 4, |n| colored(open(&("ab ".to_owned() + &"ab".repeat(n / 2)))), ask);
    let long = |n: usize| colored(open(&("a".repeat(n) + &"\n".repeat(20 * n))));
    let behind = |(doc, highlighter): &mut (Document, Highlighter)| {
        let end = doc.text().line_end(0);
        drop(complete(doc.text(), highlighter, end));
    };
    grows("a long part and empty lines", 500, long, behind);
    grows("a part too long and empty lines", 10_000, long, behind);
    let put = |(doc, highlighter): &mut (Document, Highlighter)| drop(doc.put_name("total", highlighter, 0));
    let cursors = |text: &str, n: usize| colored(selected(text, (0..n).map(|i| (i * 3 + 2, i * 3 + 2))));
    grows("a name at cursors in short lines", 5_000, |n| cursors(&"ab\n".repeat(n), n), put);
    grows("a name at cursors in one long line", 5_000, |n| cursors(&"ab ".repeat(n), n), put);
    grows("a name at cursors in one long word", 5_000, |n| cursors(&"abc".repeat(n), n), put);
}

#[test]
fn coloring_marks_that_nothing_closes() {
    for mark in ["(", "[", "<", "<a ", "[a", "&", "**a", "`a``"] {
        let ready = |n: usize| (Highlighter::new(for_file("a.md"), open("").text()), mark.repeat(n));
        let ask = |(highlighter, line): &mut (Highlighter, String)| highlighter.tokens(0, line, &mut Vec::new());
        grows(&format!("many {mark}"), 20_000, ready, ask);
    }
}

#[test]
fn tidying() {
    let new = |text: String| {
        let doc = open(&text);
        let highlighter = Highlighter::new(for_file("a.js"), doc.text());
        (doc, highlighter)
    };
    let ask = |(doc, highlighter): &mut (Document, Highlighter)| drop(doc.tidy(true, true, highlighter, 0));
    grows("blanks at line ends", MB / 4, |n| new("a \n".repeat(n / 3)), ask);
    grows("blank lines", MB / 4, |n| new(" \n".repeat(n / 2)), ask);
    grows("blank lines above code", MB / 4, |n| new(" \n".repeat(n / 2) + "a"), ask);
    grows("a line of blanks", MB, |n| new(" ".repeat(n)), ask);
    grows("a string of blank lines", MB / 4, |n| new("`".to_owned() + &" \n".repeat(n / 2)), ask);
    let marks = |n: usize| {
        let (mut doc, highlighter) = new("a \n".repeat(n));
        doc.select(&(0..n).map(|i| Selection::cursor(i * 3 + 2)).collect::<Vec<_>>());
        (doc, highlighter)
    };
    grows("a cursor on every line", 10_000, marks, ask);
}

#[test]
fn reading_settings() {
    let ask = |(path, content): &mut (String, String)| {
        Style::read([(path.as_str(), content.as_str())].into_iter()).unwrap();
    };
    let ready = |unit: &str, last: &str, n: usize| ("a".repeat(2000), format!("[{}{last}]", unit.repeat(n)));
    grows("stars", 500, |n| ready("*a", "b", n), ask);
    grows("pairs of stars", 500, |n| ready("**a", "b", n), ask);
    grows("one of two, again and again", 300, |n| ready("{a,aa}", "b", n), ask);
    grows("brackets in brackets", 500, |n| ready("{", &("a".to_owned() + &",b}".repeat(n)), n), ask);
    grows("a longer path", 1000, |n| ("a".repeat(n), format!("[{}b]", "*{a,aa}".repeat(200))), ask);
    grows("many names", 5000, |n| ("a/b.c".to_owned(), "[*.{c,h}]\nindent_size=4\n".repeat(n)), ask);
    grows("brackets that stay open", 2000, |n| ready("[{", "", n), ask);
    grows("backslashes", 2000, |n| ready("\\", "", n), ask);
}
