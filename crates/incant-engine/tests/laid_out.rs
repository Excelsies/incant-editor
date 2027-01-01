//! What a host gets that lays documents out: what is refused, how long others wait, and what it costs. INCANT_ENGINE
//! names another program to hold to the same behavior.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

#[path = "support/worked.rs"]
mod worked;

struct Host(Child);

/// The number of the request, the kind of the reply and what follows it.
type Reply = (usize, u8, Vec<u8>);

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_le_bytes()
}

fn numbers(values: &[usize]) -> Vec<u8> {
    values.iter().flat_map(|&value| number(value)).collect()
}

fn text(value: &str) -> Vec<u8> {
    [&number(value.len())[..], value.as_bytes()].concat()
}

/// `lay out` in rows of `width` cells, showing `count` of them from the start, without hidden lines.
fn lay_out(layout: usize, width: usize, count: usize) -> Vec<u8> {
    numbers(&[layout, width, 4, 0, 0, count, 0, 0])
}

/// The same for a host that draws a caret at the end of a row.
fn lay_out_with_row_ends(layout: usize, width: usize, count: usize) -> Vec<u8> {
    [lay_out(layout, width, count), vec![1]].concat()
}

/// The selections at the ends of rows, which a reply without marks ends with, when there are so many.
fn row_ends(fields: &[u8], length: usize) -> Vec<usize> {
    let numbers = fields[fields.len() - 4 * (length + 2)..].chunks(4);
    let numbers: Vec<_> = numbers.map(|n| u32::from_le_bytes(n.try_into().unwrap()) as usize).collect();
    assert_eq!(numbers[..2], [0, length], "no marks, and then the list");
    numbers[2..].to_vec()
}

/// `look`, from what, which one, how many rows above and how many in all.
fn look(from: u8, which: usize, above: usize, count: usize) -> Vec<u8> {
    [&[from][..], &numbers(&[which, above, count])].concat()
}

/// Of laid out rows: the layout, how many there are, the one of the caret, the first shown and how many are.
#[derive(Debug, PartialEq)]
struct Shown {
    layout: usize,
    rows: usize,
    caret: usize,
    first: usize,
    count: usize,
}

fn shown(fields: &[u8]) -> Shown {
    let at = |at: usize| u32::from_le_bytes(fields[at..at + 4].try_into().unwrap()) as usize;
    // Document, line count, modified, selections, and three numbers of the caret.
    let state = 13 + at(9) * 8 + 12;
    let list = state + 16 + at(state + 12) * 4;
    Shown { layout: at(state), rows: at(state + 4), caret: at(state + 8), first: at(list), count: at(list + 4) }
}

impl Host {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
        command.env("INCANT_FAULT", "1").stderr(Stdio::null());
        Self(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap())
    }

    fn send(&mut self, operation: u8, document: usize, fields: &[u8]) {
        let body = [&number(7)[..], &[operation], &number(document), fields].concat();
        self.0.stdin.as_mut().unwrap().write_all(&[&number(body.len())[..], &body].concat()).unwrap();
    }

    fn receive(&mut self) -> Reply {
        let mut length = [0; 4];
        let output = self.0.stdout.as_mut().unwrap();
        output.read_exact(&mut length).unwrap();
        let mut body = vec![0; u32::from_le_bytes(length) as usize];
        output.read_exact(&mut body).unwrap();
        (u32::from_le_bytes(body[..4].try_into().unwrap()) as usize, body[4], body[5..].to_vec())
    }

    /// The next reply that is not `rows` sent again with their colors.
    fn next_but_colors(&mut self) -> Reply {
        loop {
            let reply = self.receive();
            if (reply.0, reply.1) != (0, 2) {
                return reply;
            }
        }
    }

    /// The kind of the reply and what follows it, after any rows sent before it.
    fn ask(&mut self, operation: u8, document: usize, fields: &[u8]) -> (u8, Vec<u8>) {
        self.send(operation, document, fields);
        loop {
            let (request, kind, fields) = self.receive();
            if request == 7 {
                return (kind, fields);
            }
        }
    }

    fn open(&mut self, document: usize, name: &str, content: &str) {
        assert_eq!(self.ask(1, document, &[text(name), text(content)].concat()).0, 1);
    }

    /// The rows of a layout, which may come later.
    fn laid_out(&mut self, document: usize, fields: &[u8]) -> Shown {
        let (kind, reply) = self.ask(46, document, fields);
        let layout = u32::from_le_bytes(fields[..4].try_into().unwrap()) as usize;
        if kind == 17 && shown(&reply).layout == layout {
            return shown(&reply);
        }
        let (request, kind, reply) = self.next_but_colors();
        assert_eq!((request, kind), (0, 17));
        shown(&reply)
    }

    fn error(&mut self, operation: u8, document: usize, fields: &[u8]) -> String {
        let (kind, reply) = self.ask(operation, document, fields);
        assert_eq!(kind, 0, "operation {operation} is refused");
        String::from_utf8(reply[4..reply.len() - 1].to_vec()).unwrap()
    }

    /// At rest, once all colors are read, the engine takes no time at all.
    fn comes_to_rest(&mut self) {
        if !cfg!(target_os = "linux") {
            // Elsewhere `time` goes by the clock, which never stands still. What is still counted has time to be told.
            return std::thread::sleep(Duration::from_secs(2));
        }
        let mut rests = || self.time(|_| std::thread::sleep(Duration::from_millis(300))).0 == 0.0;
        assert!((0..60).any(|_| rests()), "it goes on reading");
    }

    /// Milliseconds the engine works until `ask` is done.
    fn time<R>(&mut self, ask: impl FnOnce(&mut Self) -> R) -> (f64, R) {
        worked::time(self, |host| &host.0, ask)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const MB: usize = 1 << 20;

#[test]
fn what_makes_no_sense_is_refused_and_changes_nothing() {
    let mut host = Host::start();
    host.open(1, "a.txt", &"some words on a line\n".repeat(9));
    let before = host.laid_out(1, &lay_out(1, 12, 5));
    assert_eq!(before, Shown { layout: 1, rows: 19, caret: 0, first: 0, count: 5 });
    let request = |change: &[(usize, usize)], hidden: &[usize], lines: &[usize]| {
        let mut fields = [2, 20, 4, 0, 0, 5];
        change.iter().for_each(|&(at, value)| fields[at] = value);
        [numbers(&fields), numbers(&[hidden.len() / 2]), numbers(hidden), numbers(&[lines.len()]), numbers(lines)]
            .concat()
    };
    let width = "a width is 10 to 1000 cells and a tab 1 to 16";
    let refused = [
        (request(&[(0, 0)], &[], &[]), "a layout needs a number"),
        (request(&[(1, 9)], &[], &[]), width),
        (request(&[(1, 1001)], &[], &[]), width),
        (request(&[(2, 0)], &[], &[]), width),
        (request(&[(2, 17)], &[], &[]), width),
        (request(&[], &[3, 2], &[]), "a hidden range ends before it starts"),
        (request(&[], &[1; 200_002], &[]), "too many lines in a list"),
        (request(&[], &[], &[1; 1001]), "too many lines in a list"),
        // A list says it is longer than all that follows.
        ([numbers(&[2, 20, 4, 0, 0, 5, usize::MAX]), numbers(&[1; 50])].concat(), "the request ends early"),
        ([numbers(&[2, 20, 4, 0, 0, 5, 0, 1 << 30]), numbers(&[1; 50])].concat(), "the request ends early"),
    ];
    for (fields, why) in &refused {
        assert_eq!(host.error(46, 1, fields), *why);
    }
    let whole = request(&[], &[1, 2], &[4]);
    for length in 0..whole.len() {
        assert_eq!(host.error(46, 1, &whole[..length]), "the request ends early", "{length} bytes");
    }
    for length in 0..13 {
        assert_eq!(host.error(47, 1, &look(0, 3, 0, 5)[..length]), "the request ends early", "{length} bytes");
    }
    assert_eq!(host.error(47, 1, &look(3, 0, 0, 5)), "no such place to look from");
    let after = shown(&host.ask(4, 1, &numbers(&[1, 0, 0])).1);
    assert_eq!(after, before);
    // Ranges that overlap, come in any order or lie past the end, and the first line, which stays.
    let hidden = [5, 5, 2, 3, 3, 4, 0, 0, 8, usize::MAX, 70, 80, 9, 9];
    let laid_out = host.laid_out(1, &request(&[(5, 99)], &hidden, &[usize::MAX, 0, 3]));
    assert_eq!(laid_out, Shown { layout: 2, rows: 4, caret: 0, first: 0, count: 4 });
    // Numbers past the end show the last row.
    for from in 0..3 {
        let last = shown(&host.ask(47, 1, &look(from, u32::MAX as usize, 1, u32::MAX as usize)).1);
        assert_eq!((last.first, last.count), (2, 2), "from {from}");
    }
    assert_eq!(host.laid_out(1, &numbers(&[3, 1000, 1, u32::MAX as usize, 0, 9, 0, 0])).first, 9);
}

/// A click behind the last character of a row, and the end of a row by a key. The host hears of it as long as the row
/// that it shows or the one below is in the reply.
#[test]
fn a_caret_is_at_the_end_of_a_row() {
    let mut host = Host::start();
    host.open(1, "a.txt", &"x".repeat(35));
    host.laid_out(1, &lay_out_with_row_ends(1, 10, 9));
    let select = |ends: &[usize]| [numbers(&[2, 3, 3, 12, 20, ends.len()]), numbers(ends)].concat();
    let ask = |host: &mut Host, operation: u8, fields: &[u8], length: usize| {
        let (kind, reply) = host.ask(operation, 1, fields);
        assert_eq!(kind, 17);
        (shown(&reply).caret, row_ends(&reply, length))
    };
    assert_eq!(ask(&mut host, 4, &select(&[1]), 1), (1, vec![1]));
    assert_eq!(ask(&mut host, 4, &select(&[]), 0), (2, vec![]));
    // A host that says nothing of it gets the start of the row below.
    assert_eq!(ask(&mut host, 4, &numbers(&[1, 20, 20]), 0), (2, vec![]));
    let click = |is_at_end: u8| [&number(20)[..], &[0, 0, is_at_end]].concat();
    assert_eq!(ask(&mut host, 16, &click(1), 1), (1, vec![0]));
    assert_eq!(ask(&mut host, 16, &click(0), 0), (2, vec![]));
    let end = [&[1, 2][..], &number(1), &[0]].concat();
    assert_eq!(ask(&mut host, 15, &end, 1), (2, vec![0]));
    // None of the rows shown is that row: it is said when the one below is there, as the caret is not in it.
    for (row, listed) in [(1, true), (2, true), (3, false)] {
        ask(&mut host, 16, &click(1), 1);
        let (caret, list) = ask(&mut host, 47, &look(0, row, 0, 1), usize::from(listed));
        assert_eq!((caret, list), (1, if listed { vec![0] } else { vec![] }), "row {row}");
    }
    // Behind a blank there is no such place, also when that row is not shown.
    host.open(2, "b.txt", "one two three four");
    host.laid_out(2, &lay_out_with_row_ends(1, 10, 9));
    host.ask(4, 2, &numbers(&[1, 8, 8, 1, 0]));
    let (kind, reply) = host.ask(47, 2, &look(0, 1, 0, 1));
    assert_eq!((kind, shown(&reply).caret, row_ends(&reply, 0)), (17, 1, vec![]));
    // Nor is there one at the start of a line.
    host.open(3, "c.txt", "one\ntwo");
    host.laid_out(3, &lay_out_with_row_ends(1, 10, 9));
    host.ask(4, 3, &numbers(&[1, 4, 4, 1, 0]));
    let (kind, reply) = host.ask(47, 3, &look(0, 1, 0, 1));
    assert_eq!((kind, shown(&reply).caret, row_ends(&reply, 0)), (17, 1, vec![]));
    // Wider rows end elsewhere, and there again when they are as they were.
    host.laid_out(1, &lay_out_with_row_ends(2, 12, 9));
    assert_eq!(ask(&mut host, 47, &look(0, 0, 0, 9), 0), (1, vec![]));
    host.laid_out(1, &lay_out_with_row_ends(3, 10, 9));
    assert_eq!(ask(&mut host, 47, &look(0, 0, 0, 9), 1), (1, vec![0]));
    // A reply without rows has none of them, and the caret in its row all the same.
    ask(&mut host, 16, &click(1), 1);
    assert_eq!(ask(&mut host, 47, &look(0, 2, 0, 0), 0), (1, vec![]));
    // Several cursors go on from where each of them is.
    let from = |ends: &[usize]| [numbers(&[2, 10, 10, 20, 20, ends.len()]), numbers(ends)].concat();
    host.ask(47, 1, &look(0, 0, 0, 9));
    host.ask(4, 1, &from(&[1]));
    assert_eq!(ask(&mut host, 15, &end, 1), (3, vec![0]), "to 20 and 35");
    host.ask(4, 1, &from(&[0]));
    assert_eq!(ask(&mut host, 15, &end, 1), (2, vec![0]), "to 35 and 30");
    // A host that did not ask for it gets a reply that ends with the marks, and one place for each caret. Only bit 0 asks.
    for options in [&[][..], &[0], &[2], &[0xFE]] {
        host.laid_out(1, &[&lay_out(4, 10, 9), options].concat());
        assert_eq!(ask(&mut host, 16, &click(1), 0), (2, vec![]), "{options:?}");
    }
    assert_eq!(host.error(4, 1, &select(&[2])), "no such selection");
    assert_eq!(host.error(4, 1, &select(&[1])[..24]), "the request ends early");
}

#[test]
fn the_ends_of_rows_go_with_the_layout_that_is_shown() {
    let mut host = Host::start();
    host.open(1, "a.txt", &("x".repeat(35) + &"\ndéjà vu à l’été, où la forêt était verte et naïve".repeat(400_000)));
    let at_end = [&number(20)[..], &[0, 0, 1]].concat();
    // While another one is counted, replies are as those before it, in either direction. Rows end at 20 in all of them.
    host.ask(46, 1, &lay_out(1, 10, 9));
    host.next_but_colors();
    let is = |reply: &[u8], layout: usize, asked: bool| {
        let row = 20 / [20, 10][layout % 2] - usize::from(asked);
        assert_eq!((shown(reply).layout, shown(reply).caret), (layout, row));
        assert_eq!(row_ends(reply, usize::from(asked)), [0][..usize::from(asked)], "layout {layout}");
    };
    for (number, asks) in [(2, true), (3, false), (4, true)] {
        let width = [20, 10][number % 2];
        let fields = if asks { lay_out_with_row_ends(number, width, 9) } else { lay_out(number, width, 9) };
        let (kind, first) = host.ask(46, 1, &fields);
        assert_eq!((kind, shown(&first).layout), (17, number - 1), "the layout from before");
        is(&host.ask(16, 1, &at_end).1, number - 1, !asks);
        is(&host.next_but_colors().2, number, asks);
    }
}

#[test]
fn others_are_answered_while_a_layout_is_counted() {
    // With the longest that anybody waits.
    let start = || {
        let mut host = Host::start();
        host.open(1, "a.txt", &"déjà vu à l’été, où la forêt était verte et naïve\n".repeat(400_000));
        host.open(2, "b.txt", "short");
        host.ask(3, 1, &numbers(&[100, 3]));
        // From three rows above the end, which nobody asks for any more once they looked elsewhere.
        let end = numbers(&[1, 20, 4, u32::MAX as usize, 3, 5, 0, 0]);
        let (mut longest, (kind, _)) = host.time(|host| host.ask(46, 1, &end));
        assert_eq!(kind, 2, "the rows from before");
        // The place is where it was looked last, and follows edits.
        assert_eq!(host.error(47, 1, &look(0, 0, 0, 5)), "the document is not laid out");
        host.ask(3, 1, &numbers(&[200_000, 4]));
        assert_eq!(host.ask(5, 1, &text("one\ntwo\n")).0, 2);
        for _ in 0..5 {
            host.send(5, 2, &text("x"));
            let (took, reply) = host.time(Host::next_but_colors);
            // An answer comes before the layout is done, unless this test had to wait for as long.
            longest = longest.max(if reply.0 == 7 { took } else { f64::MAX });
        }
        println!("{longest:.1} ms until an answer");
        (host, longest)
    };
    // A slice is about 10 ms, and a busy machine makes it longer.
    let mut host = None;
    let wait = || {
        let (started, longest) = start();
        host = Some(started);
        longest
    };
    assert!(worked::is_within(60.0, wait), "others wait for a layout");
    let mut host = host.unwrap();
    let (request, kind, reply) = host.next_but_colors();
    let done = shown(&reply);
    assert_eq!((request, kind, done.layout, done.count), (0, 17, 1, 4));
    // Each line takes three rows, and the first ones two and three more.
    let line = shown(&host.ask(47, 1, &look(2, 200_002, 0, 4)).1);
    assert_eq!(done.first, line.first);
    // A later layout takes the place of one that is counted, which is never heard of again.
    host.ask(46, 1, &lay_out(2, 30, 5));
    assert_eq!(host.laid_out(1, &lay_out(3, 40, 5)).layout, 3);
    host.ask(46, 1, &lay_out(4, 50, 5));
    assert_eq!(host.ask(46, 1, &lay_out(5, 0, 5)).0, 2);
    host.send(5, 2, &text("x"));
    assert_eq!(host.receive().0, 7);
    host.comes_to_rest();
}

/// Replies hold at most 2,000 rows, whichever request asks for more.
#[test]
fn a_reply_holds_so_many_rows_and_no_more() {
    let mut host = Host::start();
    host.open(1, "a.txt", &"x\n".repeat(5000));
    let all = u32::MAX as usize;
    assert_eq!(host.laid_out(1, &lay_out(1, 20, all)).count, 2000);
    assert_eq!(shown(&host.ask(47, 1, &look(0, 100, 0, all)).1).count, 2000);
    assert_eq!(shown(&host.ask(3, 1, &numbers(&[200, all])).1).count, 2000);
    // Also one that comes later, and was looked for before.
    host.open(2, "b.txt", &"déjà vu à l’été, où la forêt était verte et naïve\n".repeat(400_000));
    host.laid_out(2, &lay_out(1, 20, 5));
    assert_eq!(shown(&host.ask(46, 2, &lay_out(2, 30, 5)).1).layout, 1);
    assert_eq!(shown(&host.ask(47, 2, &look(0, 100, 0, all)).1).layout, 1);
    let (_, kind, reply) = host.next_but_colors();
    let coming = shown(&reply);
    assert_eq!((kind, coming.layout, coming.count), (17, 2, 2000));
}

#[test]
fn a_document_the_engine_failed_on_is_not_laid_out_any_more() {
    let mut host = Host::start();
    host.open(1, "a.txt", &"déjà vu à l’été, où la forêt était verte et naïve\n".repeat(400_000));
    host.open(2, "b.txt", "short");
    let broken = "the engine failed on this document; it can only be rescued or closed";
    // While it is counted, of which nobody hears again.
    assert_eq!(host.ask(46, 1, &lay_out(1, 20, 5)).0, 2);
    assert_eq!(host.error(255, 1, &[]), broken);
    host.comes_to_rest();
    host.send(5, 2, &text("x"));
    assert_eq!(host.receive().0, 7, "the first that comes");
    assert_eq!(host.error(47, 1, &look(0, 0, 0, 5)), broken);
}

/// A line that is counted in parts ends where it does in the text, so what stands below it has its own colors.
#[test]
fn lines_below_one_that_is_laid_out_in_parts_have_their_colors() {
    let mut host = Host::start();
    let below = "<a href=\"x\">y</a>\n".repeat(10) + "<script>\n" + &"let a = \"b\";\n".repeat(2000);
    for (document, length) in (1..).step_by(2).zip([70_000, 73_000, 90_000]) {
        let content = "<p>some text</p>".repeat(length / 16) + "\n" + &below;
        for document in [document, document + 1] {
            host.open(document, "a.html", &content);
        }
        host.laid_out(document, &lay_out(1, 80, 20));
        for at in (0..length + 400).step_by(1500) {
            let (kind, reply) = host.ask(47, document, &look(1, at, 0, 20));
            assert_eq!(kind, 17, "{length}, {at}: {}", String::from_utf8_lossy(&reply));
        }
        let lines = numbers(&[1, 0, 20]);
        assert_eq!(host.ask(33, document, &lines), host.ask(33, document + 1, &lines), "{length}");
    }
}

/// Rows far along a long line do not hold up others until their colors are read.
#[test]
fn rows_far_along_a_line_come_before_their_colors() {
    let mut host = Host::start();
    host.open(1, "a.js", &"x + 1; ".repeat(140_000));
    let is_known = |fields: &[u8]| {
        let at = |at: usize| u32::from_le_bytes(fields[at..at + 4].try_into().unwrap()) as usize;
        let state = 13 + at(9) * 8 + 12;
        let row = state + 24 + at(state + 12) * 4;
        // Behind its line, position, indent and text.
        fields[row + 16 + at(row + 12)] & 1 == 1
    };
    host.send(46, 1, &lay_out(1, 80, 20));
    host.send(47, 1, &look(1, 900_000, 0, 20));
    let replies = std::iter::from_fn(|| Some(host.receive())).filter(|(_, kind, _)| *kind == 17);
    let mut far = replies.filter(|(_, _, fields)| shown(fields).first > 10_000).map(|(_, _, fields)| is_known(&fields));
    assert_eq!(far.next(), Some(false));
    assert_eq!(far.next(), Some(true));
}

/// Colors at the end of a large file take much longer than its rows, and a view can do without them for that long.
#[test]
fn rows_are_counted_before_the_colors_of_what_is_far_down() {
    let mut host = Host::start();
    let source = "let forêt = \"où\"; // déjà vu, à la fin\n";
    host.open(1, "a.rs", &source.repeat(400_000));
    host.open(2, "b.txt", &"déjà vu à l’été, où la forêt était verte et naïve\n".repeat(60_000));
    let guessed = |host: &mut Host| assert_eq!(host.ask(3, 1, &numbers(&[399_990, 5])).0, 2);
    // A layout of another document does not wait for these colors either.
    for (document, layout) in [(2, 1), (1, 2)] {
        guessed(&mut host);
        assert_eq!(host.ask(46, document, &lay_out(layout, 20, 5)).0, 2);
        let (request, kind, reply) = host.receive();
        assert_eq!((request, kind), (0, 17), "the first that comes");
        assert_eq!(shown(&reply).layout, layout);
    }
}

#[test]
fn requests_take_twice_as_long_on_twice_the_text() {
    let texts = [
        ("prose", "Some words that make a paragraph of a few rows, more or less, and end here.\n\n"),
        ("line breaks", "\n"),
        ("tabs", "\t"),
        ("words in one line", "word "),
        ("one long word", "w"),
        ("wide characters", "日本語"),
        ("marks", "\u{301}"),
    ];
    for (name, piece) in texts {
        // Opening, laying out, a key, a row down and a look at the end.
        let times = |bytes: usize| {
            let mut host = Host::start();
            [
                host.time(|host| host.open(1, "a.txt", &piece.repeat(bytes / piece.len()))).0,
                host.time(|host| host.laid_out(1, &lay_out(1, 10, 50))).0,
                host.time(|host| {
                    host.ask(4, 1, &numbers(&[1, bytes / 2, bytes / 2]));
                    host.ask(5, 1, &text("x"));
                })
                .0,
                host.time(|host| host.ask(15, 1, &[&[1, 3][..], &number(1), &[0]].concat())).0,
                host.time(|host| host.ask(47, 1, &look(1, bytes * 2, 40, 50))).0,
            ]
        };
        // The best of as many tries as it takes to fit.
        let fits = |bytes: usize| {
            let mut best = [[f64::MAX; 5]; 2];
            let is_steady = (0..15).any(|_| {
                for (i, bytes) in [(0, bytes), (0, bytes), (1, 2 * bytes)] {
                    best[i].iter_mut().zip(times(bytes)).for_each(|(best, time)| *best = time.min(*best));
                }
                // What takes next to no time is measured badly.
                best[0].iter().zip(&best[1]).all(|(once, twice)| *twice < once * 3.0 + 5.0)
            });
            println!("{name}: open, lay out, key, down, end: {:.1?}, then {:.1?}", best[0], best[1]);
            is_steady
        };
        // The larger size may only be the first that a cache does not hold.
        assert!(fits(MB / 2) || fits(MB), "{name}");
    }
}
