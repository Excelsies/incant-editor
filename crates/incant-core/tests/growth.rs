//! Requests on the text that costs them most take about twice as long when it is twice as long.

use incant_core::complete::complete;
use incant_core::config::Style;
use incant_core::document::{Document, LineEdit, Selection, Unit};
use incant_core::folds::folds;
use incant_core::layout::Layout;
use incant_core::lines::LineAction;
use incant_core::motion::Motion;
use incant_core::navigation::Outline;
use incant_core::replace::Search;
use incant_core::syntax::{Highlighter, Language, for_file, languages};
use incant_core::wrap::Wrap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[path = "support/clock.rs"]
mod clock;

use clock::{grows, time, within};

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
    let same = |n: usize| (open(&"a".repeat(1000 * n)), vec![Selection { anchor: 0, head: 1000 * n }; n]);
    grows("the same place many times", 10_000, same, |(doc, places)| doc.select(places));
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
        drop(doc.change_places(old, "xy", starts, |_, _| false, usize::MAX, 0));
    };
    grows("every other letter", MB / 2, |n| open(&"a ".repeat(n / 2)), |doc| change(doc, "a", 2));
    let cursors = |n: usize| selected(&"a ".repeat(n * 5), (0..n).map(|i| (i * 10, i * 10 + 1)));
    grows("at 10,000 cursors", 10_000, cursors, |doc| change(doc, "a", 10));
    let long = |n: usize| open(&("a".repeat(n) + "b"));
    grows("a long text that is not there twice", MB / 2, long, |doc| {
        let old = "a".repeat(doc.text().len() / 2) + "b";
        assert!(doc.change_places(&old, "x", vec![0], |_, _| false, usize::MAX, 0).is_err());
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

/// What lies between the ends of many selections, or a line that many are in, is not gone over for each.
#[test]
fn selections_whose_lines_move() {
    const N: usize = 2000;
    let reload = |(doc, new): &mut (Document, String)| {
        doc.reload(new.as_bytes(), 0).unwrap();
    };
    let case = |old: String, new: String, own: Vec<(usize, usize)>| (selected(&old, own.into_iter()), new);
    let numbered = |n: usize, line: &dyn Fn(usize) -> String| (0..n).map(line).collect::<String>();
    let rest = "some\nother\nlines\n";
    // Words of a line that moves, with many blanks in it now.
    let words = |n: usize| {
        let (first, more) = ("a ", "b ".repeat(n / 10));
        let new = format!("{rest}{first}{}{more}\n", " ".repeat(n * 200));
        case(format!("{first}{more}\n{rest}"), new, (0..n / 10).map(|i| (i * 2, i * 2 + 1)).collect())
    };
    grows("words of a line that moves", N, words, reload);
    // Pairs of lines of seven bytes each. Copies of a line that had many blanks come in between.
    let pair = |i: usize| (format!("a{i:05}\n"), format!("b{i:05}\n"));
    let pairs = |n: usize| numbered(n, &|i| pair(i).0 + &pair(i).1);
    let own = |n: usize| (0..n).map(|i| (i * 14, i * 14 + 14)).collect::<Vec<_>>();
    let copies = |n: usize| {
        let new = numbered(n, &|i| format!("{}o p\n{}", pair(i).0, pair(i).1));
        case(format!("{}o{}p\n", pairs(n), " ".repeat(n * 200)), new, own(n))
    };
    grows("copies in between", N, copies, reload);
    // Only the second line of each is left, behind other lines.
    for (name, between) in
        [("long blank lines", ""), ("blank lines", "\n"), ("new lines", "new\n"), ("blank and other lines", "\n \n\n")]
    {
        let behind = |n: usize| {
            let long = format!("{}\n", " ".repeat(n * 10)).repeat(20);
            let new = if between.is_empty() { long } else { between.repeat(n * 10) }
                + rest
                + &numbered(n, &|i| pair(n - 1 - i).1);
            case(pairs(n) + rest, new, own(n))
        };
        grows(name, N, behind, reload);
    }
    // Blanks between words that go far apart.
    let apart = |n: usize| {
        let more = numbered(n / 5, &|i| format!(" w{i:04}"));
        let own = (0..n / 5).map(|i| (i * 6 + 1, i * 6 + 2)).collect();
        case(format!("a{more}\n{rest}"), format!("{rest}a{}{more}\n", " ".repeat(n * 200)), own)
    };
    grows("blanks between words", N, apart, reload);
}

fn colored(doc: Document) -> (Document, Highlighter) {
    colored_as("a.js", doc)
}

fn colored_as(file: &str, doc: Document) -> (Document, Highlighter) {
    let mut highlighter = Highlighter::new(for_file(file), doc.text());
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
    for piece in ["_ab_ ", "`c` _ab ", "_ab_ `c` ", "*c* ab_ "] {
        let line = |n: usize| colored_as("a.md", open(&("ab\n".to_owned() + &piece.repeat(n))));
        grows(&format!("one long line of {piece}"), 4_000, line, ask);
    }
    grows("no such name", MB / 4, |n| colored(open(&("zq\n".to_owned() + &"a b\n".repeat(n / 4)))), ask);
    grows("one long word", MB / 4, |n| colored(open(&("ab ".to_owned() + &"ab".repeat(n / 2)))), ask);
    let long = |n: usize| colored(open(&("a".repeat(n) + &"\n".repeat(20 * n))));
    let behind = |(doc, highlighter): &mut (Document, Highlighter)| {
        let end = doc.text().line_end(0);
        drop(complete(doc.text(), highlighter, end));
    };
    grows("a long part and empty lines", 500, long, behind);
    grows("a part too long and empty lines", 10_000, long, behind);
    let put =
        |(doc, highlighter): &mut (Document, Highlighter)| drop(doc.put_name("total", highlighter, usize::MAX, 0));
    let cursors = |text: &str, n: usize| colored(selected(text, (0..n).map(|i| (i * 3 + 2, i * 3 + 2))));
    grows("a name at cursors in short lines", 5_000, |n| cursors(&"ab\n".repeat(n), n), put);
    grows("a name at cursors in one long line", 5_000, |n| cursors(&"ab ".repeat(n), n), put);
    grows("a name at cursors in one long word", 5_000, |n| cursors(&"abc".repeat(n), n), put);
}

#[test]
fn coloring_marks_that_nothing_closes() {
    for mark in ["(", "[", "<", "<a ", "[a", "&", "**a", "`a``", "*a", "[a](", "~~a ", "_a "] {
        let ready = |n: usize| (Highlighter::new(for_file("a.md"), open("").text()), mark.repeat(n));
        let ask = |(highlighter, line): &mut (Highlighter, String)| highlighter.tokens(0, line, &mut Vec::new());
        grows(&format!("many {mark}"), 20_000, ready, ask);
    }
}

/// All that may mean something in a language: any mark by itself, those of more than one character, a letter and a blank.
fn marks_of(language: &'static Language) -> Vec<String> {
    let mut marks: Vec<_> =
        (b' '..=b'~').filter(|b| !b.is_ascii_alphanumeric()).map(|b| char::from(b).into()).collect();
    let quotes = language.quotes.iter().flat_map(|quote| [quote.open, quote.close]);
    let comments = language.block_comment.iter().flat_map(|comment| [comment.open, comment.close]);
    let words = ["a", "1", "@a ", "case ", "def ", "let ", "var "];
    let known = quotes.chain(comments).chain(language.line_comments.iter().copied()).chain(words);
    marks.extend(known.map(str::to_owned));
    marks.sort_unstable();
    marks.dedup();
    marks
}

/// What a mark means is not looked up again from each one of a row, whatever language it is.
#[test]
fn reading_rows_of_any_marks() {
    const N: usize = 1_000;
    let read = |language: &'static Language, text: &str| {
        let doc = open(text);
        let mut highlighter = Highlighter::new(language, doc.text());
        while !highlighter.advance(doc.text(), usize::MAX) {}
        highlighter.tokens(0, text.lines().next().unwrap_or_default(), &mut Vec::new());
        drop(folds(doc.text(), &highlighter));
        drop(Outline::read(doc.text(), &highlighter));
    };
    // Timing all of them well would take long, and most take next to no time, or twice as much for twice the text. Some
    // only do so once the text is longer than what is looked at from each mark.
    let least = Duration::from_micros(550);
    let check = |language: &'static Language, piece: &str| {
        let ready = |n: usize| piece.repeat(n / piece.len());
        let start = Instant::now();
        read(language, &ready(N));
        if start.elapsed() < least {
            return;
        }
        let took = |n: usize| time(ready(n), |text| read(language, text));
        let seems_to_grow = |n: usize, factor: f64| {
            let mut half = Duration::MAX;
            (0..3).all(|_| {
                let whole = took(n);
                whole > least && {
                    half = half.min(took(n / 2)).min(took(n / 2));
                    whole > half.mul_f64(factor)
                }
            })
        };
        if seems_to_grow(N, 2.1) && seems_to_grow(8 * N, 2.8) {
            grows(&format!("{piece:?} in {}", language.name), 40 * N, ready, |text| read(language, text));
        }
    };
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some(language) = languages().get(next.fetch_add(1, Ordering::Relaxed)) {
            let marks = marks_of(language);
            for one in &marks {
                for other in marks.iter().map(String::as_str).chain([""]) {
                    // Which of two comes first says nothing in a row.
                    if other <= one {
                        check(language, &format!("{one}{other}"));
                    }
                    check(language, &format!("{one}{other}\n"));
                }
            }
        }
    };
    std::thread::scope(|scope| (0..4).for_each(|_| drop(scope.spawn(work))));
}

#[test]
fn reading_code_between_dollars() {
    let numbered = |n: usize| (0..n).map(|i| format!("as $a{i}$ $b$ ")).collect::<String>();
    for (what, line) in [
        ("marks of code", &(|n: usize| "do $$ ".repeat(n)) as &dyn Fn(usize) -> String),
        ("other marks", &numbered),
        ("dollars", &|n| "$".repeat(5 * n)),
        ("a name with dollars", &|n| "$a".repeat(3 * n)),
        ("dollars behind a name", &|n| "a$$ ".repeat(n)),
        ("names of loops", &|n| "for a, a, a, ".repeat(n) + &"a, ".repeat(n)),
    ] {
        let ready = |n: usize| (Highlighter::new(for_file("a.sql"), open("").text()), line(n));
        let ask = |(highlighter, line): &mut (Highlighter, String)| highlighter.tokens(0, line, &mut Vec::new());
        grows(what, 20_000, ready, ask);
        for lines in [line, &|n| line(n).replace(' ', "\n")] {
            let ready = |n: usize| colored_as("a.sql", open(&lines(n)));
            grows(&format!("the outline of {what}"), 20_000, ready, |(doc, highlighter)| {
                drop(Outline::read(doc.text(), highlighter));
            });
            let ready = |n: usize| colored_as("a.sql", open(&("{".repeat(n) + "\n" + &lines(n))));
            grows(&format!("folds of {what}"), 20_000, ready, |(doc, highlighter)| {
                drop(folds(doc.text(), highlighter));
                drop(Outline::read(doc.text(), highlighter));
            });
        }
    }
}

#[test]
fn reading_a_line_of_batch() {
    for (what, piece) in [
        ("percent signs", "%"),
        ("variables without an end", "%a:"),
        ("letters that change a variable", "%%~nx"),
        ("exclamation marks", "!a"),
        ("quotes", "\""),
        ("carets", "^"),
        ("conditions", "if not a==b "),
        ("names that are set", "set a & "),
        ("calculations", "set /a (a+=1 & "),
        ("blocks", "(set a "),
        ("lists", "for %%i in ("),
        ("marks", ".\\"),
    ] {
        let ready = |n: usize| (Highlighter::new(for_file("a.bat"), open("").text()), piece.repeat(n));
        let ask = |(highlighter, line): &mut (Highlighter, String)| highlighter.tokens(0, line, &mut Vec::new());
        grows(what, 20_000, ready, ask);
    }
}

#[test]
fn tidying() {
    let new = |text: String| {
        let doc = open(&text);
        let highlighter = Highlighter::new(for_file("a.js"), doc.text());
        (doc, highlighter)
    };
    let ask = |(doc, highlighter): &mut (Document, Highlighter)| drop(doc.tidy(true, true, highlighter, usize::MAX, 0));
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

/// Every line is an edit, so finding the place of one must not take longer in a large text.
#[test]
fn editing_every_line() {
    let lines = |n: usize| "x".repeat(63) + "\n" + &("x".repeat(63) + "\n").repeat(n / 64);
    let all = |n: usize| selected(&lines(n), [(0, n)].into_iter());
    let act = |action| move |doc: &mut Document| drop(doc.edit_touched_lines(action, usize::MAX, 0).unwrap());
    grows("indent", 8 * MB, all, act(LineAction::Indent));
    let indented = |n: usize| {
        let mut doc = all(n);
        act(LineAction::Indent)(&mut doc);
        doc
    };
    grows("outdent", 8 * MB, indented, act(LineAction::Outdent));
    grows("undo", 8 * MB, indented, |doc| drop(doc.undo()));
    grows("comment", 8 * MB, all, act(LineAction::Comment("//")));
    let cursors = |n: usize| selected(&lines(n), (0..n / 64).map(|i| (i * 64, i * 64)));
    grows("typing on every line", 4 * MB, cursors, |doc| drop(doc.insert("k", 0)));
}

#[test]
fn moving_by_rows() {
    // Two selections meet at the end of every other row of one line, one of them put there and one below it.
    let laid_out = |n: usize, row: &str, has_row_ends: bool| {
        let mut doc = open(&row.repeat(n / 10));
        let mut layout = Layout::new(Wrap::new(10, 4).unwrap(), 1, &[], &[], None);
        layout.set_row_ends(has_row_ends);
        layout.advance(doc.text(), usize::MAX);
        let meet = |at: usize| [(at - 6, at), (at + 3, at)].map(|(anchor, head)| Selection { anchor, head });
        let selections: Vec<_> = (1..n / 20).flat_map(|i| meet(i * 20)).collect();
        let at_ends: Vec<_> = (0..selections.len()).filter(|i| i % 2 == 1).collect();
        doc.select_at_row_ends(&selections, &at_ends);
        (doc, layout)
    };
    // Only in the first one is there a place at the end of a row.
    for (row, has_row_ends) in [("abcdefghij", true), ("abcdefghi ", true), ("abcdefghij", false)] {
        for (name, motion, extend) in [("to the edge", Motion::LineEdge, true), ("down", Motion::Line, false)] {
            let ready = |n| laid_out(n, row, has_row_ends);
            grows(name, 30_000, ready, |(doc, layout)| doc.move_by_rows(layout, true, motion, 1, extend));
        }
    }
}

/// Lines below which something is shown do not go through all of the edits each.
#[test]
fn following_many_edits() {
    let search = |pattern| Search { pattern, match_case: true, whole_words: false, regex: true };
    // Edits on one line and one that joins the next line to it, and edits that each join two lines.
    for (name, unit, pattern, with) in [("one line", "ab ", r"a|\n", "b"), ("joined lines", "ab\n", "b\n", " \n\n")] {
        let ready = |n: usize| {
            let mut doc = open(&(unit.repeat(n) + "\nlast"));
            let lines = doc.text().line_count();
            let below: Vec<_> = (0..1000).map(|i| i * lines / 1000).collect();
            let layout = Layout::new(Wrap::new(80, 4).unwrap(), lines, &[], &below, None);
            (doc.replace_matches(search(pattern), with, false, usize::MAX, 0).unwrap(), layout)
        };
        let follow = |(edits, layout): &mut (Vec<LineEdit>, Layout)| layout.edited(edits);
        within(&format!("edits on {name}"), 50, || ready(200_000), follow);
        grows(&format!("edits on {name}"), 100_000, ready, follow);
    }
}

/// A word, a character or a line is read once for all cursors in it.
#[test]
fn stepping_in_long_words_and_characters() {
    const N: usize = 1500;
    let cursors = |unit: &str, n: usize| {
        let line = unit.repeat(8 * n);
        let places = (1..n).map(|i| i * 8 * unit.len()).map(|at| (at, at)).collect::<Vec<_>>();
        selected(&line, places.into_iter())
    };
    let steps = |unit| {
        move |doc: &mut Document| {
            for forward in [true, false] {
                doc.move_heads(forward, unit, 1, false);
            }
        }
    };
    for unit in ["ab", " ", "=", "\u{301}", "🇫🇷", "🇫", "\u{200D}🇫"] {
        // Those that stay apart come back to one place, so each way starts with all of them.
        for forward in [true, false] {
            for (name, motion, by) in
                [("word", Motion::Word, Unit::Word), ("character", Motion::Character, Unit::Character)]
            {
                let what = format!("{name} of {unit:?}, forward {forward}");
                grows(&what, N, |n| cursors(unit, n), |doc| doc.move_heads(forward, motion, 1, false));
                let erase = |doc: &mut Document| {
                    drop(if forward { doc.erase_forward(by, 0) } else { doc.erase_backward(by, 0) });
                };
                grows(&format!("erasing a {what}"), N, |n| cursors(unit, n), erase);
            }
        }
        grows(&format!("the words at {unit:?}"), N, |n| cursors(unit, n), |doc| doc.add_occurrence(false));
    }
    // Several steps for each cursor, in words that are all long.
    let words = |n: usize| {
        let doc = cursors("a", n);
        let mut line = doc.text().slice(0..doc.text().len());
        (1..40).for_each(|i| line.replace_range(i * line.len() / 40..i * line.len() / 40 + 1, " "));
        selected(&line, (0..500).map(|i| (i * 4, i * 4)))
    };
    grows("many words at once", 20 * N, words, |doc| doc.move_heads(true, Motion::Word, 30, false));
    for unit in ["é", "\u{301}"] {
        let twice = |doc: &mut Document| (0..2).for_each(|_| steps(Motion::Line)(doc));
        grows(&format!("up and down in {unit:?}"), N, |n| cursors(unit, n), twice);
    }
    // Characters of two bytes, or one that is as long as the line.
    for unit in ["é", "\u{301}"] {
        let two = |n: usize| {
            let line = unit.repeat(8 * n);
            selected(&format!("{line}\n{line}"), (0..n).map(|i| (i * 16, i * 16)))
        };
        grows(&format!("down and up again in {unit:?}"), N, two, steps(Motion::Line));
        for forward in [true, false] {
            let what = format!("a line of {unit:?}, forward {forward}");
            grows(&what, N, two, |doc| doc.move_heads(forward, Motion::Line, 1, false));
        }
    }
    grows(
        "the start of a blank line",
        N,
        |n| cursors(" ", n),
        |doc| {
            doc.move_heads(false, Motion::LineEdge, 1, true);
        },
    );
}

#[test]
fn reading_settings() {
    let ask = |(path, content): &mut (String, String)| {
        Style::read(&[(path.as_str(), content.as_bytes())]).unwrap();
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
