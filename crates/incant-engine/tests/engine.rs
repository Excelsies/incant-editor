//! Talks to the real program over its pipes, as a host does. INCANT_ENGINE names another program to hold to the same
//! behavior.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Instant;

struct Host {
    child: Child,
    input: Option<ChildStdin>,
    output: ChildStdout,
}

#[derive(Debug)]
struct Row {
    start: usize,
    text: String,
    known: bool,
    tokens: Vec<(usize, usize, u8)>,
}

#[derive(Debug)]
struct Rows {
    lines: usize,
    modified: bool,
    selections: Vec<(usize, usize)>,
    caret: (usize, usize),
    rows: Vec<Row>,
}

struct Reply(Vec<u8>, usize);

impl Reply {
    fn byte(&mut self) -> u8 {
        self.1 += 1;
        self.0[self.1 - 1]
    }

    fn number(&mut self) -> usize {
        self.1 += 4;
        u32::from_le_bytes(self.0[self.1 - 4..self.1].try_into().unwrap()) as usize
    }

    fn text(&mut self) -> String {
        let length = self.number();
        self.1 += length;
        String::from_utf8(self.0[self.1 - length..self.1].to_vec()).unwrap()
    }

    fn rows(mut self) -> Rows {
        assert_eq!(self.byte(), 2, "{}", String::from_utf8_lossy(&self.0));
        self.number();
        let (lines, modified) = (self.number(), self.byte() == 1);
        let selections = (0..self.number()).map(|_| (self.number(), self.number())).collect();
        let caret = (self.number(), self.number());
        self.number();
        let rows = (0..self.number()).map(|_| Row {
            start: self.number(),
            text: self.text(),
            known: self.byte() & 1 == 1,
            tokens: (0..self.number()).map(|_| (self.number(), self.number(), self.byte())).collect(),
        });
        let rows = rows.collect();
        assert_eq!(self.1, self.0.len(), "bytes are left over");
        Rows { lines, modified, selections, caret, rows }
    }

    fn error(mut self) -> String {
        assert_eq!(self.byte(), 0);
        self.text()
    }
}

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_le_bytes()
}

fn text(value: &str) -> Vec<u8> {
    [&number(value.len())[..], value.as_bytes()].concat()
}

impl Host {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take(), child.stdout.take().unwrap());
        Self { child, input, output }
    }

    fn send(&mut self, operation: u8, document: usize, fields: &[&[u8]]) {
        let body = [&number(7)[..], &[operation], &number(document), &fields.concat()].concat();
        self.input.as_mut().unwrap().write_all(&[&number(body.len())[..], &body].concat()).unwrap();
    }

    fn receive(&mut self) -> (usize, Reply) {
        let mut length = [0; 4];
        self.output.read_exact(&mut length).unwrap();
        let mut body = vec![0; u32::from_le_bytes(length) as usize];
        self.output.read_exact(&mut body).unwrap();
        let mut reply = Reply(body, 0);
        (reply.number(), reply)
    }

    fn ask(&mut self, operation: u8, document: usize, fields: &[&[u8]]) -> Reply {
        self.send(operation, document, fields);
        loop {
            let (request, reply) = self.receive();
            if request == 7 {
                return reply;
            }
        }
    }

    fn open(&mut self, document: usize, name: &str, content: &str) {
        let mut reply = self.ask(1, document, &[&text(name), &text(content)]);
        assert_eq!(reply.byte(), 1);
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.input = None;
        assert!(self.child.wait().unwrap().success(), "the engine ends cleanly when its input closes");
    }
}

#[test]
fn a_host_edits_undoes_and_saves() {
    let mut host = Host::start();
    host.open(1, "a.java", "int a;\r\nint b;\r\n");
    let rows = host.ask(3, 1, &[&number(0), &number(10)]).rows();
    assert_eq!((rows.lines, rows.modified, rows.selections), (3, false, vec![(0, 0)]));
    assert_eq!((rows.rows[1].start, rows.rows[1].text.as_str()), (8, "int b;"));
    assert_eq!(rows.rows[0].tokens, [(0, 3, 5), (4, 5, 8), (5, 6, 13)]);
    host.ask(4, 1, &[&number(2), &number(4), &number(5), &number(12), &number(13)]).rows();
    let rows = host.ask(5, 1, &[&text("né")]).rows();
    assert_eq!((rows.modified, rows.selections), (true, vec![(7, 7), (17, 17)]));
    let mut saved = host.ask(13, 1, &[]);
    assert_eq!(saved.byte(), 4);
    let save = saved.number();
    assert_eq!(saved.text(), "int né;\r\nint né;\r\n");
    host.ask(5, 1, &[&text("x")]).rows();
    assert_eq!(host.ask(14, 1, &[&number(save)]).byte(), 5);
    assert!(host.ask(3, 1, &[&number(0), &number(1)]).rows().modified);
    let rows = host.ask(8, 1, &[]).rows();
    assert_eq!((rows.modified, rows.rows[0].text.as_str()), (false, "int né;"));
}

#[test]
fn follow_goes_to_the_declaration_and_from_there_to_the_uses() {
    let mut host = Host::start();
    host.open(1, "a.py", "def go(n):\n    return n\ngo(1)\n");
    let mut places = |at: usize| {
        let mut reply = host.ask(10, 1, &[&number(at)]);
        assert_eq!(reply.byte(), 3);
        let (what, name) = (reply.byte(), reply.text());
        let found = (0..reply.number()).map(|_| {
            let place = (reply.number(), reply.number(), reply.number());
            reply.number();
            (place, reply.byte(), reply.text())
        });
        (what, name, found.collect::<Vec<_>>())
    };
    assert_eq!(places(24), (0, "go".into(), vec![((4, 6, 0), 2, "def go(n):".into())]));
    let (what, _, found) = places(4);
    assert_eq!((what, found.len(), found[1].0), (1, 2, (24, 26, 2)));
}

#[test]
fn bad_requests_get_an_error_and_change_nothing() {
    let mut host = Host::start();
    host.open(1, "a.txt", "text");
    assert_eq!(host.ask(3, 9, &[]).error(), "no such document");
    assert_eq!(host.ask(99, 1, &[]).error(), "no such operation");
    assert_eq!(host.ask(15, 1, &[&[2, 0], &number(1), &[0]]).error(), "no such direction");
    assert_eq!(host.ask(16, 1, &[&number(0), &[3, 0]]).error(), "no such unit");
    assert_eq!(host.ask(19, 1, &[&[7]]).error(), "no such action");
    assert_eq!(host.ask(19, 1, &[&[2]]).error(), "this language has no line comments");
    assert_eq!(host.ask(5, 1, &[&number(900)]).error(), "the request ends early");
    assert_eq!(host.ask(5, 1, &[&text("a\0")]).error(), "text cannot hold a zero byte");
    assert_eq!(host.ask(1, 2, &[&text("b"), &number(1), &[0xFF]]).error(), "not UTF-8 text (byte 0)");
    assert_eq!(host.ask(10, 1, &[&number(5)]).error(), "no such position");
    let rows = host.ask(3, 1, &[&number(50), &number(5)]).rows();
    assert_eq!((rows.modified, rows.rows.len(), rows.rows[0].text.as_str()), (false, 1, "text"));
}

#[test]
fn guessed_colors_are_sent_again_when_they_are_known() {
    let mut host = Host::start();
    let content = format!("/*\n{}", "word\n".repeat(60_000));
    host.open(1, "a.c", &content);
    host.send(3, 1, &[&number(59_000), &number(5)]);
    let mut rows = host.receive().1.rows();
    while !rows.rows[0].known {
        let (request, reply) = host.receive();
        assert_eq!(request, 0);
        rows = reply.rows();
    }
    assert_eq!(rows.rows[0].tokens, [(0, 4, 0)]);
}

/// The slowest part of a keystroke in a host is this trip, so it is watched. The limit leaves room for a busy machine.
#[test]
fn a_keystroke_in_a_large_file_is_answered_quickly() {
    let mut host = Host::start();
    let content = "public int size(Foo foo) { return foo.count + 12; } // end\n".repeat(20_000);
    host.open(1, "A.java", &content);
    host.ask(3, 1, &[&number(10_000), &number(60)]).rows();
    host.ask(4, 1, &[&number(1), &number(590_000), &number(590_000)]).rows();
    let mut times: Vec<_> = (0..500)
        .map(|_| {
            let start = Instant::now();
            host.ask(5, 1, &[&text("k")]);
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("1.2 MB, 60 rows: p50 {:.2} ms, p99 {:.2} ms, max {:.2} ms", times[250], times[495], times[499]);
    assert!(times[250] < 4.0, "half of the keystrokes took over {:.2} ms", times[250]);
}

/// Takes the marks out of a text: `|` is a head and `^` the anchor of the head that comes next or came before.
fn unmark(marked: &str) -> (String, Vec<(usize, usize)>) {
    let (mut text, mut selections, mut head, mut anchor) = (String::new(), Vec::new(), None, None);
    for c in marked.chars() {
        match c {
            '|' if anchor.is_some() => selections.push((anchor.take().unwrap(), text.len())),
            '|' => {
                selections.extend(head.replace(text.len()).map(|at| (at, at)));
            }
            '^' if head.is_some() => selections.push((text.len(), head.take().unwrap())),
            '^' => anchor = Some(text.len()),
            '␍' => text.push('\r'),
            c => text.push(c),
        }
    }
    selections.extend(head.map(|at| (at, at)));
    (text, selections)
}

#[test]
fn editing_conformance() {
    let data = include_str!("../../../conformance/editing.txt");
    let mut host = Host::start();
    let (mut count, mut wrong) = (0, Vec::new());
    for case in data.split("\n=== ").skip(1) {
        let (head, body) = case.split_once('\n').unwrap();
        let (before, after) = body.trim_end_matches('\n').split_once("\n---\n").unwrap();
        let (file, title) = head.split_once(' ').unwrap();
        let ((content, start), (expected, end)) = (unmark(before), unmark(after));
        count += 1;
        host.open(count, file, &content);
        let mut fields = number(start.len()).to_vec();
        start.iter().for_each(|s| fields.extend([number(s.0), number(s.1)].concat()));
        let mut rows = host.ask(4, count, &[&fields]).rows();
        for step in title.split_once(": ").unwrap().1.split(", ") {
            let words: Vec<_> = step.split(' ').collect();
            let n = |i: usize| words[i].parse::<usize>().unwrap();
            let reply = match words[0] {
                "insert" => host.ask(5, count, &[&text(words[1])]),
                "undo" => host.ask(8, count, &[]),
                "redo" => host.ask(9, count, &[]),
                "move" => host.ask(15, count, &[&[n(1) as u8, n(2) as u8], &number(n(3)), &[n(4) as u8]]),
                "pick" => host.ask(16, count, &[&number(n(1)), &[n(2) as u8, n(3) as u8]]),
                "lines" => host.ask(19, count, &[&[n(1) as u8]]),
                other => panic!("{other}"),
            };
            rows = reply.rows();
        }
        let mut saved = host.ask(13, count, &[]);
        saved.byte();
        saved.number();
        let saved = saved.text();
        if (saved.as_str(), &rows.selections) != (expected.as_str(), &end) {
            wrong.push(format!("{head}\n  got  {saved:?} {:?}\n  want {expected:?} {end:?}", rows.selections));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    assert!(count >= 30, "only {count} cases were found");
}

#[test]
fn rows_say_where_the_caret_is() {
    let mut host = Host::start();
    host.open(1, "a.txt", "one\ntwo\nthree\nfour");
    host.ask(3, 1, &[&number(0), &number(1)]).rows();
    assert_eq!(host.ask(15, 1, &[&[1, 3], &number(2), &[0]]).rows().caret, (2, 0));
    // Another cursor above: the caret is the one put there last, and an edit does not change which.
    assert_eq!(host.ask(16, 1, &[&number(5), &[0, 1]]).rows().caret, (1, 1));
    let rows = host.ask(5, 1, &[&text("xy")]).rows();
    assert_eq!((rows.selections, rows.caret), (vec![(7, 7), (12, 12)], (1, 3)));
    assert_eq!(host.ask(16, 1, &[&number(16), &[0, 1]]).rows().caret, (2, 6));
}

#[test]
fn copy_gives_the_selections_or_whole_lines() {
    let mut host = Host::start();
    host.open(1, "a.txt", "one\r\ntwo\r\nend");
    let mut copied = |fields: &[usize]| {
        let list: Vec<u8> = fields.iter().flat_map(|&n| number(n)).collect();
        host.ask(4, 1, &[&number(fields.len() / 2), &list]).rows();
        let mut reply = host.ask(17, 1, &[]);
        assert_eq!(reply.byte(), 6);
        (reply.byte(), reply.text())
    };
    assert_eq!(copied(&[1, 3, 5, 6]), (0, "ne\r\nt".to_owned()));
    assert_eq!(copied(&[1, 1, 2, 2, 12, 12]), (1, "one\r\nend\r\n".to_owned()));
}

#[test]
fn find_goes_by_case_and_whole_words() {
    let mut host = Host::start();
    host.open(1, "a.txt", "Id id identity ID\nÉté été aaa");
    let mut find = |pattern: &str, options: u8| {
        let mut reply = host.ask(18, 1, &[&text(pattern), &[options]]);
        assert_eq!((reply.byte(), reply.byte(), reply.text().as_str()), (3, 3, pattern));
        let places = (0..reply.number()).map(|_| {
            let start = reply.number();
            (0..3).for_each(|_| _ = reply.number());
            assert_eq!(reply.byte(), 254);
            reply.text();
            start
        });
        places.collect::<Vec<_>>()
    };
    assert_eq!(find("id", 0), [0, 3, 6, 15]);
    assert_eq!(find("id", 1), [3, 6]);
    assert_eq!(find("id", 2), [0, 3, 15]);
    assert_eq!(find("id", 3), [3]);
    assert_eq!(find("ÉTÉ", 0), [18, 24]);
    assert_eq!(find("aa", 1), [30]);
    assert_eq!(find("ID\né", 1), [] as [usize; 0]);
    assert_eq!(find("ID\nÉ", 1), [15]);
    assert_eq!(find("", 0), [] as [usize; 0]);
}
