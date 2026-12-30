use incant_core::cluster;
use incant_core::document::{Document, HISTORY_BYTES, OpenError, Selection, Unit};
use incant_core::lines::LineAction;
use incant_core::motion::{Motion, Pick};
use incant_core::replace::Search;
use incant_core::search::find;
use incant_core::text::Text;

#[path = "support/clock.rs"]
mod clock;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

const PIECES: [&str; 9] = ["a", "word ", "\n", "\r\n", "é", "日本", "👩‍💻", "\t", "x\ny\nz"];

fn sample(random: &mut Random, pieces: usize) -> String {
    (0..pieces).map(|_| PIECES[random.below(PIECES.len())]).collect()
}

fn written(doc: &Document) -> String {
    doc.file_pieces().collect()
}

fn boundary(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn random_edits_match_a_plain_string(seeds: std::ops::RangeInclusive<u64>) {
    for seed in seeds {
        let mut random = Random(seed * 0x9E37_79B9);
        let mut plain = sample(&mut random, 9000);
        let mut text = Text::new(&plain);
        for round in 0..300 {
            let a = boundary(&plain, random.below(plain.len() + 1));
            // Now and then a long cut or paste, so that chunks merge and split.
            let reach = if round % 9 == 0 { 20_000 } else { 12 };
            let b = boundary(&plain, (a + random.below(reach)).min(plain.len())).max(a);
            let pieces = if round % 7 == 0 { 4000 } else { random.below(4) };
            let with = sample(&mut random, pieces);
            plain.replace_range(a..b, &with);
            text.replace(a..b, &with);
            assert_eq!(text.len(), plain.len());
            assert_eq!(text.line_count(), plain.matches('\n').count() + 1);
            let at = boundary(&plain, random.below(plain.len() + 1));
            assert_eq!(text.line_of(at), plain[..at].matches('\n').count());
            let line = random.below(text.line_count());
            let start = if line == 0 { 0 } else { plain.match_indices('\n').nth(line - 1).unwrap().0 + 1 };
            assert_eq!(text.line_start(line), start);
            let body = plain[start..].split('\n').next().unwrap();
            let has_break = start + body.len() < plain.len();
            let body = if has_break { body.strip_suffix('\r').unwrap_or(body) } else { body };
            assert_eq!(text.line(line), body);
            assert_eq!(text.line_end(line), start + body.len());
            let before = plain[..at].rfind('\n').map_or(0, |i| i + 1);
            assert_eq!(text.line_at(at), (text.line_of(at), before));
        }
        assert_eq!(text.to_string(), plain);
    }
}

#[test]
fn random_edits_match_a_plain_string_a() {
    random_edits_match_a_plain_string(1..=2);
}

#[test]
fn random_edits_match_a_plain_string_b() {
    random_edits_match_a_plain_string(3..=4);
}

#[test]
fn random_edits_match_a_plain_string_c() {
    random_edits_match_a_plain_string(5..=6);
}

#[test]
fn random_edits_match_a_plain_string_d() {
    random_edits_match_a_plain_string(7..=8);
}

#[test]
fn random_edits_match_a_plain_string_e() {
    random_edits_match_a_plain_string(9..=10);
}

#[test]
fn random_edits_match_a_plain_string_f() {
    random_edits_match_a_plain_string(11..=12);
}

#[test]
fn undo_returns_every_state_and_redo_repeats_it() {
    for seed in 1..=20 {
        let mut random = Random(seed * 0xD134_2543);
        let original = sample(&mut random, 400);
        let mut doc = Document::open(original.as_bytes()).unwrap();
        let mut now = 0;
        for _ in 0..200 {
            now += random.below(3000) as u64;
            let len = doc.text().len() + 1;
            if random.below(3) == 0 {
                let cursors: Vec<_> = (0..1 + random.below(4))
                    .map(|_| Selection { anchor: random.below(len), head: random.below(len) })
                    .collect();
                doc.select(&cursors);
            }
            match random.below(6) {
                0 => doc.insert_line_break(usize::MAX, now).unwrap(),
                1 => doc.erase_backward([Unit::Character, Unit::Word, Unit::Line][random.below(3)], now),
                2 => doc.erase_forward([Unit::Character, Unit::Word, Unit::Line][random.below(3)], now),
                3 => doc.insert("pasted\ntext", now),
                _ => doc.insert("k", now),
            };
        }
        let last = written(&doc);
        let cursors = doc.selections().to_vec();
        let mut steps = 0;
        while !doc.undo().is_empty() {
            steps += 1;
        }
        assert_eq!(written(&doc), original);
        assert!(!doc.is_modified());
        for _ in 0..steps {
            assert!(!doc.redo().is_empty());
        }
        assert_eq!(written(&doc), last);
        assert_eq!(doc.selections(), cursors);
    }
}

#[test]
fn untouched_bytes_are_saved_as_they_were() {
    let bytes = "\u{FEFF}one\r\ntwo\nthree\r\nfour\r\n".as_bytes();
    let mut doc = Document::open(bytes).unwrap();
    assert_eq!(written(&doc).as_bytes(), bytes);
    doc.select(&[Selection::cursor(3)]);
    doc.insert("\n", 0);
    assert_eq!(written(&doc), "\u{FEFF}one\r\n\r\ntwo\nthree\r\nfour\r\n");
}

#[test]
fn files_that_are_not_text_are_refused() {
    assert_eq!(Document::open(b"ab\xFFc").err(), Some(OpenError::NotUtf8(2)));
    assert_eq!(Document::open(b"ab\0c").err(), Some(OpenError::Binary(2)));
}

#[test]
fn typing_is_one_step_until_a_pause_a_move_or_a_save() {
    let mut doc = Document::open(b"").unwrap();
    doc.insert("a", 0);
    doc.insert("b", 1000);
    doc.insert("c", 2001);
    doc.undo();
    assert_eq!(written(&doc), "ab");
    doc.insert("d", 2002);
    doc.select(&[Selection::cursor(0)]);
    doc.insert("e", 2003);
    doc.undo();
    assert_eq!(written(&doc), "abd");
    doc.select(&[Selection::cursor(3)]);
    doc.insert("f", 2004);
    let state = doc.save_point();
    doc.insert("g", 2005);
    doc.saved(state);
    assert!(doc.is_modified());
    doc.undo();
    assert_eq!(written(&doc), "abdf");
    assert!(!doc.is_modified());
}

#[test]
fn several_cursors_edit_together() {
    let mut doc = Document::open(b"foo bar\nfoo baz\n").unwrap();
    doc.select(&[Selection { anchor: 8, head: 11 }, Selection { anchor: 0, head: 3 }]);
    doc.insert("x", 0);
    assert_eq!(written(&doc), "x bar\nx baz\n");
    assert_eq!(doc.selections(), [Selection::cursor(1), Selection::cursor(7)]);
    doc.select(&[Selection::cursor(3), Selection::cursor(5)]);
    doc.erase_backward(Unit::Word, 0);
    assert_eq!(written(&doc), "x \nx baz\n");
    assert_eq!(doc.selections(), [Selection::cursor(2)]);
}

#[test]
fn a_new_line_keeps_the_indent_up_to_the_cursor() {
    let mut doc = Document::open(b"    ab").unwrap();
    doc.select(&[Selection::cursor(6)]);
    doc.insert_line_break(usize::MAX, 0).unwrap();
    assert_eq!(written(&doc), "    ab\n    ");
    doc.select(&[Selection::cursor(2)]);
    doc.insert_line_break(usize::MAX, 0).unwrap();
    assert_eq!(written(&doc), "  \n    ab\n    ");
}

#[test]
fn a_cursor_never_lands_inside_a_character() {
    let line = "e\u{301}👩‍💻🇫🇷🇩🇪👍🏽z";
    let mut ends = vec![0];
    while *ends.last().unwrap() < line.len() {
        ends.push(cluster::next(line, *ends.last().unwrap()));
    }
    assert_eq!(ends.len(), 7);
    for pair in ends.windows(2) {
        assert_eq!(cluster::previous(line, pair[1]), pair[0]);
    }
}

#[test]
fn erasing_at_a_line_edge_takes_the_whole_break() {
    let mut doc = Document::open(b"a\r\nb\r\n").unwrap();
    doc.select(&[Selection::cursor(3)]);
    doc.erase_backward(Unit::Character, 0);
    assert_eq!(written(&doc), "ab\r\n");
    doc.select(&[Selection::cursor(2)]);
    doc.erase_forward(Unit::Line, 0);
    assert_eq!(written(&doc), "ab");
}

#[test]
fn undo_forgets_the_oldest_steps_past_its_limit_but_never_the_last() {
    let mut doc = Document::open(b"").unwrap();
    let large = "x".repeat(HISTORY_BYTES * 2 / 3);
    for step in 0..3 {
        doc.insert(&large, step * 5000);
    }
    // What was put in is the text of the document, and what was taken out is held.
    let all = |doc: &Document| Selection { anchor: 0, head: doc.text().len() };
    for step in 3..6 {
        doc.select(&[all(&doc)]);
        doc.insert(&large[..large.len() - step as usize], step * 5000);
    }
    doc.undo();
    assert_eq!(doc.text().len(), large.len() - 4);
    assert!(doc.undo().is_empty());
    doc.redo();
    assert_eq!(doc.text().len(), large.len() - 5);
    doc.select(&[all(&doc)]);
    doc.erase_backward(Unit::Character, 90_000);
    doc.undo();
    assert_eq!(doc.text().len(), large.len() - 5);
}

#[test]
fn a_large_text_that_was_put_in_does_not_make_undo_forget() {
    let mut doc = Document::open(b"").unwrap();
    let large = "x".repeat(HISTORY_BYTES * 2 / 3);
    (0..3).for_each(|step| _ = doc.insert(&large, step * 5000));
    for count in [2, 1, 0] {
        doc.undo();
        assert_eq!(doc.text().len(), large.len() * count);
    }
    (0..3).for_each(|_| _ = doc.redo());
    assert_eq!(doc.text().len(), large.len() * 3);
}

/// A change takes 12 bytes in the history besides the text it took out.
#[test]
fn very_many_small_changes_make_undo_forget() {
    let count = 100_000;
    let mut doc = Document::open(&b"a ".repeat(count)).unwrap();
    for step in 0..10 {
        let (pattern, with) = if step % 2 == 0 { ("a", "b") } else { ("b", "a") };
        let search = Search { pattern, match_case: true, whole_words: false, regex: false };
        doc.replace_matches(search, with, false, usize::MAX, step * 5000).unwrap();
    }
    let undone = (0..10).take_while(|_| !doc.undo().is_empty()).count();
    assert_eq!(undone, HISTORY_BYTES / (count * 13 + 1000));
}

#[test]
fn typing_with_very_many_cursors_is_undone_key_by_key() {
    // A step larger than 1 MiB takes in no more, also when less is left of it.
    for (count, left) in [(100, 0), (15_000, 15_000)] {
        let mut doc = Document::open(" ".repeat(count).as_bytes()).unwrap();
        doc.select(&(0..count).map(Selection::cursor).collect::<Vec<_>>());
        (0..2).for_each(|time| _ = doc.insert("x", time));
        doc.undo();
        assert_eq!(doc.text().len(), count + left);
        doc.undo();
        assert_eq!(whole(&doc), " ".repeat(count));
    }
}

type Run = &'static dyn Fn(&mut Document, u64);

#[test]
fn a_run_of_typing_or_erasing_with_several_cursors_is_undone_exactly() {
    let text = "ab cd\nef gh\nij kl\n";
    let cursors: Vec<_> = [2, 8, 14].map(Selection::cursor).into();
    let runs: [Run; 4] = [
        &|doc, at| drop(doc.insert("xy", at)),
        &|doc, at| drop(doc.insert("\u{e9}", at)),
        &|doc, at| drop(doc.erase_backward(Unit::Character, at)),
        &|doc, at| drop(doc.erase_forward(Unit::Character, at)),
    ];
    for (number, run) in runs.iter().enumerate() {
        let mut doc = Document::open(text.as_bytes()).unwrap();
        doc.select(&cursors);
        (0..2).for_each(|at| run(&mut doc, at));
        let after = (whole(&doc), doc.selections().to_vec());
        while !doc.undo().is_empty() {}
        assert_eq!((whole(&doc), doc.selections().to_vec()), (text.to_owned(), cursors.clone()), "run {number}");
        while !doc.redo().is_empty() {}
        assert_eq!((whole(&doc), doc.selections().to_vec()), after, "run {number}");
    }
}

fn whole(doc: &Document) -> String {
    doc.text().slice(0..doc.text().len())
}

#[test]
fn a_cursor_never_stands_inside_a_line_break() {
    let open = |at| {
        let mut doc = Document::open(b"ab\r\ncd\r\n").unwrap();
        doc.select(&[Selection::cursor(at)]);
        assert_eq!(doc.caret(), 2);
        doc
    };
    let mut doc = open(3);
    doc.erase_backward(Unit::Character, 0);
    assert_eq!(whole(&doc), "a\r\ncd\r\n");
    let mut doc = open(3);
    doc.insert("X", 0);
    assert_eq!(whole(&doc), "abX\r\ncd\r\n");
    // Erasing what is between the two makes a line break of them.
    let mut doc = Document::open(b"a\rx\nb").unwrap();
    doc.select(&[Selection::cursor(3)]);
    doc.erase_backward(Unit::Character, 0);
    assert_eq!((whole(&doc).as_str(), doc.caret()), ("a\r\nb", 1));
    // The two parts may be in different chunks.
    for before in 6140..6150 {
        let text = "x".repeat(before) + "\r\n" + &"y".repeat(9000);
        let doc = Document::open(text.as_bytes()).unwrap();
        assert_eq!([0, 1, 2].map(|i| doc.text().clamp(before + i)), [before, before, before + 2]);
    }
}

#[test]
fn text_over_several_lines_is_found_whatever_the_breaks_are() {
    let found = |text: &str, pattern: &str, case, whole| {
        let ranges = find(&Text::new(text), pattern, case, whole, 100);
        ranges.into_iter().map(|r| (r.start, r.end)).collect::<Vec<_>>()
    };
    assert_eq!(found("one\r\ntwo\none\ntwo", "one\ntwo", true, false), [(0, 8), (9, 16)]);
    assert_eq!(found("one\ntwo", "one\r\ntwo", true, false), [(0, 7)]);
    assert_eq!(found("a\r\nb\n", "\n", true, false), [(1, 3), (4, 5)]);
    assert_eq!(found("\n\n\n\n", "\n\n", true, false), [(0, 2), (2, 4)]);
    assert_eq!(found("ONE\n\u{c9}T\u{c9} x", "e\n\u{e9}t\u{e9}", false, false), [(2, 9)]);
    assert_eq!(found("ONE\nTWO", "one\ntwo", true, false), []);
    assert_eq!(found("one\ntwos", "one\ntwo", true, true), []);
    assert_eq!(found("bone\ntwo", "one\ntwo", true, true), []);
    assert_eq!(found("a\nb\nc\na\nb\nd", "a\nb\nd", true, false), [(6, 11)]);
}

#[test]
fn undo_and_redo_bring_back_the_cursor_that_moved_last() {
    let mut doc = Document::open(b"one\ntwo\nthree\n").unwrap();
    // The one placed last is the first in the text.
    doc.select(&[4, 8, 0].map(Selection::cursor));
    doc.insert("x", 0);
    doc.insert("y", 10);
    assert_eq!(doc.caret(), 2);
    doc.undo();
    assert_eq!((doc.selections().len(), doc.caret()), (3, 0));
    // Wherever the caret went since.
    doc.select(&[Selection::cursor(5)]);
    doc.redo();
    assert_eq!((doc.selections().len(), doc.caret()), (3, 2));
    doc.replace_all("one\n2\nthree\n", usize::MAX, 5000).unwrap();
    doc.undo();
    assert_eq!((whole(&doc).as_str(), doc.caret()), ("xyone\nxytwo\nxythree\n", 2));
}

/// Where the unit around `at` starts or ends in a line that is read whole. A word is made of whole characters, each of
/// the kind of its first code point. Marks at the start of a line belong to what follows them.
fn in_whole_line(line: &str, at: usize, unit: Unit, forward: bool) -> usize {
    let class = |c: char| (c.is_whitespace(), c.is_alphanumeric() || c == '_');
    let kind = |at: usize| class(line[at..].chars().next().unwrap());
    let is_blank = |at: usize| kind(at).0;
    match (unit, forward) {
        (Unit::Character, true) => cluster::next(line, at),
        (Unit::Character, false) => (0..at).rev().find(|&i| line.is_char_boundary(i) && starts(line, i)).unwrap_or(0),
        (Unit::Word, true) => {
            let mut end = cluster::next(line, at);
            while end < line.len() && kind(end) == kind(at) {
                end = cluster::next(line, end);
            }
            while end < line.len() && is_blank(end) {
                end = cluster::next(line, end);
            }
            end
        }
        (Unit::Word, false) => {
            let first_ones = std::iter::successors(Some(0), |&from| Some(cluster::next(line, from)));
            let mut before: Vec<usize> = first_ones.take_while(|&start| start < at).collect();
            while before.pop_if(|start| is_blank(*start)).is_some() {}
            let Some(&last) = before.last() else { return 0 };
            let first = before.iter().rposition(|&start| kind(start) != kind(last)).map_or(0, |i| before[i + 1]);
            let starts_with_marks = line.starts_with(['\u{301}', '\u{e31}', '\u{200D}']);
            if starts_with_marks && cluster::next(line, 0) == first { 0 } else { first }
        }
        (Unit::Line, true) => line.len(),
        (Unit::Line, false) => 0,
    }
}

/// Whether a character starts at `at`, going by all of them from the line's start.
fn starts(line: &str, at: usize) -> bool {
    let mut from = 0;
    while from < at {
        from = cluster::next(line, from);
    }
    from == at
}

#[test]
fn steps_in_a_long_line_are_those_of_a_line_read_whole() {
    // Runs longer than what is read around a cursor at first.
    let runs = ["é".repeat(900), "日本".repeat(500), "🇫🇷".repeat(300), " ".repeat(1500), "a\u{301}".repeat(700)];
    let runs =
        runs.into_iter().chain(["x".repeat(3000), "👩‍👩‍👧".repeat(200), "\u{301}".repeat(800), "one, two ".repeat(150)]);
    let runs: Vec<String> = runs.collect();
    let mut random = Random(77);
    for _ in 0..12 {
        let line: String = (0..5).map(|_| runs[random.below(runs.len())].as_str()).collect();
        let doc = Document::open(format!("above\r\n{line}\r\nbelow").as_bytes()).unwrap();
        for _ in 0..20 {
            let at = boundary(&line, random.below(line.len() + 1));
            for unit in [Unit::Character, Unit::Word, Unit::Line] {
                if at > 0 {
                    assert_eq!(doc.before(7 + at, unit), 7 + in_whole_line(&line, at, unit, false), "{unit:?} {at}");
                }
                if at < line.len() {
                    assert_eq!(doc.after(7 + at, unit), 7 + in_whole_line(&line, at, unit, true), "{unit:?} {at}");
                }
            }
        }
        for unit in [Unit::Character, Unit::Word, Unit::Line] {
            assert_eq!((doc.before(7, unit), doc.after(7 + line.len(), unit)), (5, 9 + line.len()));
        }
    }
}

/// What one cursor read of a long word or character serves the others, whichever way they go and wherever they start.
#[test]
fn many_cursors_step_as_each_would_alone() {
    let runs = ["é".repeat(700), "🇫🇷".repeat(300), " ".repeat(1200), "\u{301}".repeat(700), "=".repeat(1100)];
    let more = ["x".repeat(1500), "\u{200D}🇫".repeat(200), "a\u{301}".repeat(500), "\u{e31}\u{301}".repeat(300)];
    let short = [" ", "a", "\u{301}", "🇫", "\u{200D}", "-", "one two ", "\r"].map(str::to_owned);
    let runs: Vec<String> = runs.into_iter().chain(more).chain(short).collect();
    let mut random = Random(41);
    for round in 0..30 {
        let line: String = (0..7).map(|_| runs[random.below(runs.len())].as_str()).collect();
        let text = format!("above\r\n{line}\r\nbelow");
        let own = 7..7 + line.len();
        let mut at: Vec<_> = (0..40).map(|_| boundary(&text, 7 + random.below(line.len() + 1))).collect();
        at.sort_unstable();
        at.dedup();
        let cursors: Vec<_> = at.iter().map(|&at| Selection::cursor(at)).collect();
        let open = || {
            let mut doc = Document::open(text.as_bytes()).unwrap();
            doc.select(&cursors);
            doc
        };
        let step = |at: usize, unit: Unit, forward: bool| match (forward, at) {
            (false, 7) => 5,
            (true, at) if at == own.end => own.end + 2,
            _ => 7 + in_whole_line(&line, at - 7, unit, forward),
        };
        for (unit, motion) in [(Unit::Character, Motion::Character), (Unit::Word, Motion::Word)] {
            for forward in [false, true] {
                let wanted: Vec<_> = at.iter().map(|&at| step(at, unit, forward)).collect();
                let mut doc = open();
                doc.move_heads(forward, motion, 1, false);
                let mut places = open();
                places.select(&wanted.iter().map(|&at| Selection::cursor(at)).collect::<Vec<_>>());
                assert_eq!(doc.selections(), places.selections(), "round {round}, {unit:?}, forward {forward}");
                // The same in steps of which each starts where the one before it ended.
                let mut many = open();
                many.move_heads(forward, motion, 3, false);
                doc.move_heads(forward, motion, 2, false);
                assert_eq!(many.selections(), doc.selections(), "round {round}, {unit:?}, forward {forward}");
                if unit == Unit::Word {
                    let mut doc = open();
                    if forward {
                        doc.erase_forward(unit, 0)
                    } else {
                        doc.erase_backward(unit, 0)
                    };
                    let (mut left, mut done) = (String::new(), 0);
                    for (&at, &to) in at.iter().zip(&wanted) {
                        left.push_str(&text[done..at.min(to).max(done)]);
                        done = done.max(at.max(to));
                    }
                    left.push_str(&text[done..]);
                    assert_eq!(whole(&doc), left, "round {round}, forward {forward}");
                }
            }
        }
        // A word that a cursor is in or touches is the same for each of them alone.
        let alone = |&at: &usize| {
            let mut doc = Document::open(text.as_bytes()).unwrap();
            doc.select(&[Selection::cursor(at)]);
            doc.add_occurrence(false);
            doc.selections()[0]
        };
        let wanted: Vec<_> = at.iter().map(alone).collect();
        let mut doc = open();
        doc.add_occurrence(false);
        let found = doc.selections().to_vec();
        doc.select(&wanted);
        assert_eq!(found, doc.selections(), "round {round}");
    }
}

/// What a joiner brings belongs to the sign before it, wherever what is read around a cursor starts.
#[test]
fn a_joined_letter_parts_no_word_far_away() {
    for behind in 1000..1050 {
        let line = format!("==\u{200D}a{}", "=".repeat(behind));
        let doc = Document::open(line.as_bytes()).unwrap();
        assert_eq!(doc.before(line.len(), Unit::Word), 0, "{behind} signs behind it");
    }
}

#[test]
fn a_flag_with_very_many_marks_is_one_character() {
    let (flag, marks) = ("🇫🇷", "\u{301}".repeat(1000));
    let line = format!("{flag}{flag}{marks}a");
    let mut doc = Document::open(line.as_bytes()).unwrap();
    doc.select(&[0, 8].map(Selection::cursor));
    doc.move_heads(true, Motion::Character, 1, false);
    assert_eq!(doc.selections(), [8, line.len() - 1].map(Selection::cursor));
    doc.move_heads(false, Motion::Character, 1, false);
    assert_eq!(doc.selections(), [0, 8].map(Selection::cursor));
}

#[test]
fn what_is_picked_or_touched_is_that_of_a_line_read_whole() {
    let class = |c: char| if c.is_whitespace() { 0 } else { 1 + usize::from(!(c.is_alphanumeric() || c == '_')) };
    // Without marks, so that each character has a class of its own.
    let runs = ["é".repeat(700), " ".repeat(1200), "=".repeat(1100), "x".repeat(1500), "日".repeat(400), "a".into()];
    let mut random = Random(5);
    for _ in 0..40 {
        let line: String = (0..5).map(|_| runs[random.below(runs.len())].as_str()).collect();
        let at = boundary(&line, random.below(line.len() + 1));
        let run = |from: usize, own: usize| {
            let start = line[..from].char_indices().rev().take_while(|&(_, c)| class(c) == own).last();
            let end = line[from..].find(|c| class(c) != own).map_or(line.len(), |end| from + end);
            (start.map_or(from, |(start, _)| start), end)
        };
        let own = line[at..].chars().next().or(line[..at].chars().next_back()).map_or(0, class);
        let mut doc = Document::open(line.as_bytes()).unwrap();
        doc.pick(at, Pick::Word, false, false);
        assert_eq!((doc.selections()[0].anchor, doc.caret()), run(at, own), "{at}");
        doc.select(&[Selection::cursor(at)]);
        doc.add_occurrence(false);
        let wanted = run(at, 1);
        assert_eq!((doc.selections()[0].anchor, doc.caret()), if wanted.0 < wanted.1 { wanted } else { (at, at) });
    }
}

/// Up and down count the characters in front of each cursor on a line, and the line edge passes its blanks.
#[test]
fn many_cursors_on_one_line_go_up_and_down_as_each_would_alone() {
    let mut random = Random(9);
    for _ in 0..30 {
        let mut line = || (0..random.below(30)).map(|_| PIECES[random.below(PIECES.len())]).collect::<String>();
        let lines = [line(), line(), " ".repeat(1500) + &line()].map(|line| line.replace(['\r', '\n'], "e\u{301}"));
        let text = lines.join("\n") + "\n" + &lines[random.below(3)];
        let mut at: Vec<_> = (0..12).map(|_| boundary(&text, random.below(text.len() + 1))).collect();
        at.sort_unstable();
        at.dedup();
        for motion in [Motion::Line, Motion::LineEdge] {
            for forward in [false, true] {
                let step = |doc: &mut Document| {
                    let once = |doc: &mut Document| {
                        doc.move_heads(forward, motion, 1, false);
                        doc.selections().to_vec()
                    };
                    [once(doc), once(doc)]
                };
                let alone = at.iter().map(|&at| {
                    let mut doc = Document::open(text.as_bytes()).unwrap();
                    doc.select(&[Selection::cursor(at)]);
                    step(&mut doc)[0][0]
                });
                let mut doc = Document::open(text.as_bytes()).unwrap();
                doc.select(&alone.collect::<Vec<_>>());
                let wanted = doc.selections().to_vec();
                doc.select(&at.iter().map(|&at| Selection::cursor(at)).collect::<Vec<_>>());
                assert_eq!(step(&mut doc)[0], wanted, "{motion:?}, forward {forward}, {text:?}");
            }
        }
    }
}

#[test]
fn a_word_is_picked_whole_however_long_it_is() {
    let line = format!("one {}, two", "é".repeat(5000));
    let mut doc = Document::open(line.as_bytes()).unwrap();
    for (at, wanted) in [(5000, 4..10_004), (1, 0..3), (10_004, 10_004..10_005), (line.len(), 10_006..line.len())] {
        doc.pick(at, Pick::Word, false, false);
        assert_eq!(doc.selections()[0].range(), wanted);
    }
}

/// The word at a cursor is found as well when its nearest letter is far away.
#[test]
fn the_word_at_a_cursor_may_end_in_many_marks() {
    let marks = "\u{301}".repeat(3000);
    for (line, at, wanted) in [
        (format!("one ab{marks}"), 6006, 4..6006),
        (format!("one ab{marks} two"), 6006, 4..6006),
        (format!("one ab{marks}cd two"), 6006, 4..6008),
        (format!("one ab{marks}"), 3006, 4..6006),
        (format!("{marks} two"), 6000, 6000..6000),
        (format!("one={marks} two"), 6004, 6004..6004),
        (format!("one{}", " ".repeat(3000)), 2003, 2003..2003),
    ] {
        let mut doc = Document::open(line.as_bytes()).unwrap();
        doc.select(&[Selection::cursor(at)]);
        doc.add_occurrence(false);
        assert_eq!(doc.selections()[0].range(), wanted, "{at} of {}", line.len());
    }
}

#[test]
fn a_step_in_a_line_costs_the_same_however_long_the_line_is() {
    let ready = |mib: usize| {
        let doc = Document::open("some words, 日本 ".repeat((mib << 20) / 19).as_bytes()).unwrap();
        let at = doc.text().clamp(doc.text().len() / 2);
        (doc, at)
    };
    clock::compare("steps in a line", [1, 4], ready, |(doc, at)| {
        for _ in 0..5000 {
            for unit in [Unit::Character, Unit::Word] {
                std::hint::black_box((doc.before(*at, unit), doc.after(*at, unit)));
            }
        }
    });
}

/// A mark that takes no cell is no place for the caret, in any script; what only steers the text around it is one.
#[test]
fn marks_stand_on_the_character_before_them() {
    let joined = ["ที่", "กำ", "हि", "க்", "שָׁ", "بِّ", "か\u{3099}", "ᄀ\u{1161}\u{11A8}", "e\u{301}", "x\u{200C}"];
    for whole in joined {
        // The last mark of "กำ" and "हि" takes a cell of its own.
        let ends = match whole {
            "กำ" | "हि" => 2,
            _ => 1,
        };
        let mut doc = Document::open(whole.as_bytes()).unwrap();
        let steps = |doc: &Document| {
            let (mut at, mut steps) = (0, 0);
            while at < doc.text().len() {
                let next = doc.after(at, Unit::Character);
                assert_eq!(doc.before(next, Unit::Character), at, "{whole:?}");
                (at, steps) = (next, steps + 1);
            }
            steps
        };
        assert_eq!(steps(&doc), ends, "{whole:?}");
        doc.select(&[Selection::cursor(0)]);
        doc.insert("\u{200B}", 0);
        assert_eq!(steps(&doc), ends + 1, "{whole:?} behind a zero width space");
    }
    // Marks for the direction of the text around them are places of their own.
    for steers in ["\u{61C}", "\u{200E}", "\u{200F}"] {
        let doc = Document::open(format!("a{steers}b").as_bytes()).unwrap();
        assert_eq!(doc.after(1, Unit::Character), 1 + steers.len(), "{steers:?}");
        assert_eq!(doc.after(0, Unit::Character), 1, "{steers:?}");
    }
}

/// Backward, a mark that was typed by itself goes alone; an accent and what makes an emoji go with the rest.
#[test]
fn erasing_backward_takes_what_was_typed_at_once() {
    let mut left = Vec::new();
    let one_by_one = ["ที่", "น้", "ກີ່", "कु", "க்", "שָׁ", "בِّ", "ᄀ\u{1161}\u{11A8}", "ی\u{200C}", "क\u{200D}"];
    for whole in one_by_one {
        left.push((whole, whole.char_indices().next_back().unwrap().0));
    }
    let at_once = [
        "e\u{301}",
        "a\u{308}\u{301}",
        "か\u{3099}",
        "👩\u{200D}👩\u{200D}👧",
        "👍🏽",
        "🇫🇷",
        "1\u{FE0F}\u{20E3}",
        "❤\u{FE0F}",
    ];
    left.extend(at_once.map(|whole| (whole, 0)));
    for (whole, rest) in left {
        // At several cursors, the last one at the end of the text.
        let mut doc = Document::open(format!("x{whole}|x{whole}").as_bytes()).unwrap();
        let ends = [1 + whole.len(), 3 + 2 * whole.len()];
        let cursors = ends.map(Selection::cursor);
        doc.select(&cursors);
        doc.erase_backward(Unit::Character, 0);
        let kept = &whole[..rest];
        assert_eq!(written(&doc), format!("x{kept}|x{kept}"), "{whole:?}");
        // Forward, and with what a step selects, all of it goes.
        let mut doc = Document::open(format!("x{whole}").as_bytes()).unwrap();
        doc.select(&[Selection::cursor(1)]);
        doc.erase_forward(Unit::Character, 0);
        assert_eq!(written(&doc), "x", "{whole:?}");
    }
}

#[test]
fn a_word_goes_on_behind_a_joiner() {
    let doc = Document::open("ab\u{200D}\u{1F469} cd".as_bytes()).unwrap();
    assert_eq!((doc.after(0, Unit::Word), doc.before(9, Unit::Word)), (10, 0));
}

/// Words, what a pick takes and the word at a cursor start and end where the caret may stand.
#[test]
fn a_word_ends_with_the_marks_of_its_last_letter() {
    let text = "ที่นี่ ดี हिन्दी שָׁלוֹם cafe\u{301}s x\u{301}- -\u{301}x";
    let mut doc = Document::open(text.as_bytes()).unwrap();
    let mut stands = vec![0];
    while stands[stands.len() - 1] < text.len() {
        stands.push(doc.after(stands[stands.len() - 1], Unit::Character));
    }
    let blanks = text.match_indices(' ').map(|(at, _)| at);
    let words: Vec<_> =
        std::iter::once(0).chain(blanks.clone().map(|at| at + 1)).zip(blanks.chain([text.len()])).collect();
    for at in (0..text.len()).filter(|&at| text.is_char_boundary(at)) {
        // From inside a character, a step leads to its edge.
        for unit in [Unit::Character, Unit::Word] {
            let steps = [doc.before(at, unit), doc.after(at, unit)];
            assert!(steps.iter().all(|step| stands.contains(step)), "{at}: {steps:?}");
        }
        doc.pick(at, Pick::Word, false, false);
        let range = doc.selections()[0].range();
        assert!(stands.contains(&range.start) && stands.contains(&range.end), "{at}: {range:?}");
        doc.select(&[Selection::cursor(at)]);
        doc.add_occurrence(false);
        let range = doc.selections()[0].range();
        let is_start = range.start == at || stands.contains(&range.start);
        assert!(range.is_empty() || is_start && stands.contains(&range.end), "{at}: {range:?}");
    }
    for &(start, end) in &words[..5] {
        assert_eq!((doc.before(end, Unit::Word), doc.after(start, Unit::Word)), (start, end + 1));
        doc.pick(start, Pick::Word, false, false);
        assert_eq!(doc.selections()[0].range(), start..end);
    }
}

#[test]
fn a_word_longer_than_what_is_read_at_first_is_selected_whole() {
    let (before, word) = ("so ".repeat(2000), "é".repeat(5000));
    let mut doc = Document::open(format!("{before}{word} so").as_bytes()).unwrap();
    for at in [before.len(), before.len() + word.len() / 2, before.len() + word.len()] {
        doc.select(&[Selection { anchor: at, head: at }]);
        doc.add_occurrence(false);
        assert_eq!(doc.selections(), [Selection { anchor: before.len(), head: before.len() + word.len() }]);
    }
}

#[test]
fn the_start_of_a_line_is_behind_any_number_of_blanks() {
    for blanks in [5, 1023, 1024, 1025, 100_000] {
        for text in ["x", ""] {
            let mut doc = Document::open(format!("a\n{}{text}\n", " ".repeat(blanks)).as_bytes()).unwrap();
            doc.select(&[Selection::cursor(2 + blanks + text.len())]);
            let mut edge = || {
                doc.move_heads(false, Motion::LineEdge, 1, false);
                doc.selections()[0].head
            };
            let first = [edge(), edge()];
            assert_eq!(first, if text.is_empty() { [2, 2 + blanks] } else { [2 + blanks, 2] }, "{blanks} blanks");
        }
    }
}

#[test]
fn the_step_of_an_indent_is_that_of_most_lines_also_behind_a_long_start() {
    let tabs = |count: usize| "<a>\n\t<b/>\n</a>\n".repeat(count);
    let two = |count: usize| "a {\n  b {\n    c\n  }\n}\n".repeat(count);
    let long = "x".repeat(60_000);
    let cases = [
        (two(300), "  "),
        (tabs(660) + &two(2000), "  "),
        (two(396) + &"\tb\n".repeat(9000), "\t"),
        (format!("\t{long}\n\t{long}\n{}", two(50)), "  "),
        (format!("\t{long}\n").repeat(2) + &format!("  {long}\n").repeat(4), "  "),
        (tabs(1), "\t"),
        ("a\n".to_owned(), "    "),
    ];
    for (content, step) in cases {
        let mut doc = Document::open(content.as_bytes()).unwrap();
        doc.edit_touched_lines(LineAction::Indent, usize::MAX, 0).unwrap();
        assert_eq!(doc.text().to_string(), step.to_owned() + &content, "{} bytes", content.len());
    }
}
