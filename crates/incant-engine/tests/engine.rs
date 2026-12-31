//! Talks to the real program over its pipes, as a host does. INCANT_ENGINE names another program to hold to the same
//! behavior.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[path = "support/worked.rs"]
mod worked;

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
        let text = self.text();
        assert_eq!(self.byte(), u8::from(text.starts_with("the engine failed on this document")), "{text}");
        text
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
        // Rows may still come, and the engine waits until somebody reads them.
        std::io::copy(&mut self.output, &mut std::io::sink()).unwrap();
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
fn references_are_the_places_of_a_name_in_values() {
    let mut host = Host::start();
    host.open(1, "a.html", "<i id=\"né\">\n<a href=#né>né</a>\n<a href='#né'>");
    let mut places = |fields: &[&[u8]]| {
        let mut reply = host.ask(62, 1, fields);
        assert_eq!(reply.byte(), 3);
        let (what, name) = (reply.byte(), reply.text());
        let found: Vec<_> = (0..reply.number())
            .map(|_| ((reply.number(), reply.number(), reply.number(), reply.number()), reply.byte(), reply.text()))
            .collect();
        (what, name, found, reply.0[reply.1..].to_vec())
    };
    let own = ((7, 10, 0, 0), 3, "<i id=\"né\">".to_owned());
    let first = ((22, 25, 1, 0), 255, "<a href=#né>né</a>".to_owned());
    let second = ((44, 47, 2, 0), 255, "<a href='#né'>".to_owned());
    assert_eq!(places(&[&number(23), &[0]]), (0, "né".into(), vec![own.clone()], vec![]));
    assert_eq!(places(&[&number(7), &[1]]), (1, "né".into(), vec![own, first, second.clone()], vec![]));
    assert_eq!(places(&[&number(46), &[1], &number(23)]), (1, "né".into(), vec![second], vec![0]));
    assert_eq!(places(&[&number(46), &[0], &number(8)]), (0, "né".into(), vec![], vec![0]));
    let mut error = |document: usize, at: usize| host.ask(62, document, &[&number(at), &[1]]).error();
    assert_eq!(error(1, 0), "there is no name here");
    assert_eq!(error(1, 60), "no such position");
    // Another attribute may mean one of them, so only the declaration is told.
    host.open(3, "a.html", "<i id=a><a href=#a><b x=a><i id=b><a href=#b>");
    assert_eq!(host.ask(62, 3, &[&number(16), &[1]]).error(), "there is no name here");
    let mut own = host.ask(62, 3, &[&number(17), &[0]]);
    assert_eq!((own.byte(), own.byte(), own.text(), own.number(), own.number()), (3, 0, "a".into(), 1, 6));
    assert_eq!(host.ask(62, 3, &[&number(32), &[1]]).byte(), 3);
    // One that takes several slices, and has more places than a reply holds.
    host.open(2, "a.xml", &format!("<a id='n'>\n{}</a>", "<b idref='n'/>\n".repeat(12_000)));
    let mut places = |from: usize| {
        let mut reply = host.ask(62, 2, &[&number(7), &[1], &number(from)]);
        reply.0.drain(..4 + 1 + 1 + 4 + 1);
        reply.1 = 0;
        (reply.number(), reply.number(), reply.0.last() == Some(&1))
    };
    assert_eq!(
        [places(0), places(8), places(30_007)],
        [(10_000, 7, true), (10_000, 21, true), (10_000, 30_021, false)]
    );
}

#[test]
fn a_script_without_an_extension_gets_the_language_of_its_first_line() {
    let mut host = Host::start();
    let mut language = |document: usize, name: &str, content: &str| {
        let mut reply = host.ask(1, document, &[&text(name), &text(content)]);
        assert_eq!(reply.byte(), 1);
        reply.text()
    };
    assert_eq!(language(1, "bin/run", "#!/usr/bin/env python3\r\nx = 1"), "Python");
    assert_eq!(language(2, "bin/run", "\u{feff}#!/bin/sh"), "Shell");
    assert_eq!(language(3, "run.rb", "#!/bin/sh"), "Ruby");
    assert_eq!(language(4, "bin/run", "text"), "Plain Text");
    // It is chosen when the document opens and stays.
    host.ask(4, 1, &[&number(1), &number(0), &number(24)]);
    host.ask(5, 1, &[&text("")]);
    let kinds: Vec<_> = host.ask(3, 1, &[&number(0), &number(9)]).rows().rows[0].tokens.iter().map(|t| t.2).collect();
    assert_eq!(kinds, [8, 12, 3]);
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
fn a_comment_that_would_break_the_code_is_refused() {
    let page = "<div\n a>\n<!--\nb\n-->\n<style>\na {}\n</style>\n<script>\nlet a;\n</script>\nc <!-- d --> e\n";
    let text = "> ```js\n> let a;\n\n```nim2\na\n```\n\n```js\nlet a;\n```\n";
    let cases = [
        ("a.html", page, 1..2, "a comment cannot stand inside a tag or a string"),
        ("a.html", page, 3..4, "these lines are inside a comment"),
        ("a.html", page, 6..8, "a script, style sheet or code block ends in these lines"),
        ("a.html", page, 9..12, "a script, style sheet or code block ends in these lines"),
        ("a.html", page, 11..12, "a comment in these lines is in the way"),
        ("a.html", "a --!> b", 0..1, "a comment in these lines is in the way"),
        ("a.xml", "<a b=\"--\"/>", 0..1, "a comment in XML cannot hold `--`"),
        ("a.xml", "<![CDATA[\na\n]]>", 1..2, "a comment cannot stand inside a tag or a string"),
        ("a.css", "a { b: \"*/\" }", 0..1, "a comment in these lines is in the way"),
        ("a.css", "/*\n\na\n*/", 1..3, "these lines are inside a comment"),
        ("a.md", text, 1..2, "the comments of this code are not known"),
        ("a.md", text, 4..5, "the comments of this code are not known"),
        ("a.md", text, 8..10, "a script, style sheet or code block ends in these lines"),
    ];
    let mut host = Host::start();
    for (i, (name, content, lines, why)) in cases.into_iter().enumerate() {
        host.open(i, name, content);
        let start = |line: usize| content.split_inclusive('\n').take(line).map(str::len).sum::<usize>();
        let (from, to) = (start(lines.start), start(lines.end));
        host.ask(4, i, &[&number(1), &number(from), &number(to)]).rows();
        assert_eq!(host.ask(19, i, &[&[2]]).error(), why, "{name} {lines:?}");
        let rows = host.ask(3, i, &[&number(0), &number(1)]).rows();
        assert_eq!((rows.modified, rows.selections), (false, vec![(from, to)]));
    }
    // One cursor in a style sheet and one in a script.
    host.open(50, "a.html", page);
    let (style, script) = (page.find("a {}").unwrap(), page.find("let").unwrap());
    host.ask(4, 50, &[&number(2), &number(style), &number(style), &number(script), &number(script)]).rows();
    assert_eq!(host.ask(19, 50, &[&[2]]).error(), "these lines need comments of different languages");
    // Whether a line is in a comment is found out however far down it is.
    let long = format!("/*\n{}", "word\n".repeat(60_000));
    host.open(51, "a.css", &long);
    host.ask(4, 51, &[&number(1), &number(long.len() - 2), &number(long.len() - 2)]).rows();
    assert_eq!(host.ask(19, 51, &[&[2]]).error(), "these lines are inside a comment");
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
    let half = || {
        let key = |_| worked::time(&mut host, |host| &host.child, |host| host.ask(5, 1, &[&text("k")])).0;
        let mut times: Vec<_> = (0..200).map(key).collect();
        times.sort_by(f64::total_cmp);
        println!("1.2 MB, 60 rows: p50 {:.2} ms, p99 {:.2} ms, max {:.2} ms", times[100], times[197], times[199]);
        times[100]
    };
    assert!(worked::is_within(4.0, half), "half of the keystrokes take longer");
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
            '␠' => text.push(' '),
            '⏎' => text.push('\n'),
            c => text.push(c),
        }
    }
    selections.extend(head.map(|at| (at, at)));
    (text, selections)
}

/// The document that a case takes lines from has the number of the case and this.
const OTHERS: usize = 100_000;

#[test]
fn editing_conformance() {
    let data = include_str!("../../../conformance/editing.txt");
    let mut host = Host::start();
    let (mut count, mut wrong) = (0, Vec::new());
    for case in data.split("\n=== ").skip(1) {
        let (head, body) = case.split_once('\n').unwrap();
        let (before, after) = body.trim_end_matches('\n').split_once("\n---\n").unwrap();
        let (file, title) = head.split_once(' ').unwrap();
        let (other, after) = after.split_once("\n---\n").unwrap_or(("", after));
        let ((content, start), (expected, end)) = (unmark(before), unmark(after));
        count += 1;
        host.open(count, file, &content);
        host.open(OTHERS + count, file, &unmark(other).0);
        let mut fields = number(start.len()).to_vec();
        start.iter().for_each(|s| fields.extend([number(s.0), number(s.1)].concat()));
        let mut rows = host.ask(4, count, &[&fields]).rows();
        for step in title.split_once(": ").unwrap().1.split(", ") {
            let words: Vec<_> = step.split(' ').collect();
            let n = |i: usize| words[i].parse::<usize>().unwrap();
            let reply = match words[0] {
                "insert" => host.ask(5, count, &[&text(&words[1].replace('⏎', "\n"))]),
                "break" => host.ask(6, count, &[]),
                "erase" => host.ask(7, count, &[&[n(1) as u8, n(2) as u8]]),
                "undo" => host.ask(8, count, &[]),
                "redo" => host.ask(9, count, &[]),
                "move" => host.ask(15, count, &[&[n(1) as u8, n(2) as u8], &number(n(3)), &[n(4) as u8]]),
                "pick" => host.ask(16, count, &[&number(n(1)), &[n(2) as u8, n(3) as u8]]),
                "lines" => host.ask(19, count, &[&[n(1) as u8]]),
                "occurrence" => host.ask(37, count, &[&[n(1) as u8]]),
                "change" => {
                    let starts: Vec<u8> =
                        (3..words.len()).filter(|&i| words[i] != "refused").flat_map(|i| number(n(i))).collect();
                    let (old, new) = (words[1].replace('⏎', "\n"), words[2].replace('⏎', "\n"));
                    host.ask(41, count, &[&text(&old), &text(&new), &number(starts.len() / 4), &starts])
                }
                "take" => {
                    let lines: Vec<u8> = (1..5).flat_map(|i| number(n(i))).collect();
                    host.ask(43, count, &[&number(OTHERS + count), &lines])
                }
                "config" => {
                    let says = format!("[*]\n{}", words[1..].join("\n"));
                    let files = if words.len() > 1 { vec![("a", says.as_str())] } else { vec![] };
                    assert_eq!(host.ask(45, count, &[&settings(&files)]).byte(), 16);
                    host.ask(3, count, &[&number(0), &number(1)])
                }
                "tidy" => host.ask(44, count, &[&[n(1) as u8]]),
                "go" => host.ask(38, count, &[&number(n(1)), &number(n(2))]),
                other => panic!("{other}"),
            };
            if words.last() == Some(&"refused") {
                reply.error();
                continue;
            }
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

fn select_all_starts(host: &mut Host, document: usize, lines: usize, width: usize) {
    let places: Vec<u8> = (0..lines).flat_map(|i| [number(i * width); 2].concat()).collect();
    host.ask(4, document, &[&number(lines), &places]).rows();
}

/// Kind, name and number of places in a reply of places, which ends where it should.
fn count_places(mut reply: Reply) -> (u8, String, usize) {
    assert_eq!(reply.byte(), 3, "{}", String::from_utf8_lossy(&reply.0));
    let (what, name, count) = (reply.byte(), reply.text(), reply.number());
    for _ in 0..count {
        (0..4).for_each(|_| _ = reply.number());
        reply.byte();
        reply.text();
    }
    assert_eq!(reply.1, reply.0.len());
    (what, name, count)
}

#[test]
fn a_closed_document_is_gone_and_its_number_is_free() {
    let mut host = Host::start();
    host.open(1, "a.txt", "one");
    assert_eq!(host.ask(1, 1, &[&text("b"), &text("two")]).error(), "this document number is in use");
    assert_eq!(host.ask(2, 1, &[]).byte(), 5);
    assert_eq!(host.ask(13, 1, &[]).error(), "no such document");
    host.open(1, "a.txt", "two");
    assert_eq!(host.ask(3, 1, &[&number(0), &number(1)]).rows().rows[0].text, "two");
}

#[test]
fn an_outline_follows_edits_and_leaves_out_parameters() {
    let mut host = Host::start();
    host.open(1, "a.py", "import os\ndef go(n):\n    return n\n");
    assert_eq!(count_places(host.ask(12, 1, &[])), (2, String::new(), 1));
    host.ask(5, 1, &[&text("def new(): pass\n")]).rows();
    assert_eq!(count_places(host.ask(12, 1, &[])).2, 2);
}

#[test]
fn a_paste_that_would_grow_too_large_is_refused_and_the_other_documents_live() {
    let mut host = Host::start();
    host.open(1, "a.txt", &"a\n".repeat(10_000));
    host.open(2, "b.txt", "other");
    select_all_starts(&mut host, 1, 10_000, 2);
    assert_eq!(host.ask(5, 1, &[&text(&"x".repeat(10_000))]).error(), "the document would grow too large");
    let rows = host.ask(3, 1, &[&number(0), &number(1)]).rows();
    assert_eq!((rows.modified, rows.selections.len(), rows.rows[0].text.as_str()), (false, 10_000, "a"));
    assert!(host.ask(5, 2, &[&text("x")]).rows().modified);
}

#[test]
fn a_reply_holds_a_limited_number_of_places_and_marks_rows_that_were_cut() {
    let mut host = Host::start();
    host.open(1, "a.js", &("a ".repeat(100_000) + "\nlet b\n"));
    for (operation, fields) in [(11, number(0).to_vec()), (18, [&text("a")[..], &[0]].concat())] {
        let reply = host.ask(operation, 1, &[&fields]);
        assert!(reply.0.len() < 5_000_000);
        assert_eq!(count_places(reply).2, 10_000);
    }
    let mut reply = host.ask(3, 1, &[&number(0), &number(2)]);
    reply.byte();
    (0..2).for_each(|_| _ = reply.number());
    reply.byte();
    (0..7).for_each(|_| _ = reply.number());
    assert_eq!((reply.number(), reply.text().len(), reply.byte()), (0, 20_000, 3), "known and cut");
}

/// Behind the rows and the marks stands which part of each line a row holds, and how long the line is.
#[test]
fn rows_hold_the_part_of_a_line_that_a_host_asks_for() {
    let mut host = Host::start();
    // The first line has a string in it at the end of each part of ten bytes.
    host.open(1, "a.js", &format!("{}/*\nlet é*/ b\n", "x + 1; 'é'".repeat(50_000)));
    let part = |mut reply: Reply, skipped: usize| {
        reply.1 += skipped;
        let count = reply.number();
        let mut row = || {
            let (start, text, bits) = (reply.number(), reply.text(), reply.byte());
            let tokens: Vec<_> = (0..reply.number()).map(|_| (reply.number(), reply.number(), reply.byte())).collect();
            (start, text, bits, tokens)
        };
        let rows: Vec<_> = (0..count).map(|_| row()).collect();
        assert_eq!(reply.number(), 0, "marks");
        let told: Vec<_> = (0..reply.number()).map(|_| (reply.number(), reply.number())).collect();
        assert_eq!(reply.1, reply.0.len(), "bytes are left over");
        (rows, told)
    };
    // The kind, the state with one selection, the caret and the first line.
    let head = 1 + 4 + 4 + 1 + 4 + 8 + 8 + 4;
    for first in [0, 7, 20_000, 300_007, 549_982] {
        let ask = |host: &mut Host, operation: u8, fields: &[u8]| {
            host.ask(operation, 1, &[fields, &number(first), &number(8)])
        };
        let (rows, told) = part(ask(&mut host, 3, &[number(0), number(2)].concat()), head);
        // Eleven bytes, as one letter has two.
        let line = "x + 1; 'é'".repeat(3);
        let from = first % 11;
        assert_eq!((rows[0].0, rows[0].1.as_str(), rows[0].2), (first, &line[from..from + 8], 3), "{first}");
        // The string starts before the row or ends behind it.
        let strings: Vec<_> = rows[0].3.iter().filter(|t| t.2 == 1).map(|t| (t.0, t.1)).collect();
        let whole = [(7, 11), (18, 22)].map(|(a, b)| (a.max(from), b.min(from + 8))).into_iter().filter(|r| r.0 < r.1);
        assert_eq!(strings, whole.map(|r| (r.0 - from, r.1 - from)).collect::<Vec<_>>(), "{first}");
        let below = "let é*/ b";
        let start = first.min(below.len());
        assert_eq!((rows[1].0, rows[1].2), (550_003 + start, if first == 0 { 3 } else { 1 }));
        assert_eq!(told, [(first, 550_002), (start, below.len())]);
        let read = ask(&mut host, 33, &[number(1), number(0), number(2)].concat());
        // The kind, the number of lines and of parts, and the first line.
        assert_eq!(part(read, 1 + 12), (rows, told));
    }
    // Replies to other requests hold the same part, until the host asks for no part.
    let (rows, _) = part(host.ask(5, 1, &[&text("y")]), head);
    assert_eq!(rows[0].0, 549_982);
    assert_eq!(host.ask(3, 1, &[&number(0), &number(1)]).rows().rows[0].text.len(), 20_000);
    // What is behind a row says what its last word is, also in a text without a language.
    for (id, file) in [(3, "b.js"), (4, "b.txt")] {
        host.open(id, file, "size(1)\n");
        let (all, _) = part(host.ask(3, id, &[&number(0), &number(1), &number(0), &number(7)]), head);
        let (cut, _) = part(host.ask(3, id, &[&number(0), &number(1), &number(1), &number(2)]), head);
        assert_eq!((cut[0].1.as_str(), &cut[0].3), ("iz", &vec![(0, 2, all[0].3[0].2)]), "{file}");
    }
    // No row is longer than 1 MiB, and what many rows hold together is limited.
    host.open(2, "a.txt", &("a".repeat(1_200_000) + "\n").repeat(12));
    let all = [number(0), number(12), number(100), number(usize::MAX >> 32)].concat();
    let (rows, told) = part(host.ask(3, 2, &[&all]), head);
    let lengths: Vec<_> = rows.iter().map(|row| row.1.len()).collect();
    assert_eq!(lengths, [[1 << 20; 8].as_slice(), &[20_000; 4]].concat());
    assert_eq!(told, [(100, 1_200_000); 12]);
    // Not all of them were read at first, and then they come once more.
    assert!(rows.iter().any(|row| row.2 & 1 == 0));
    let (request, reply) = host.receive();
    assert_eq!(request, 0);
    assert!(part(reply, head).0.iter().all(|row| row.2 & 1 == 1));
}

/// What takes long to read again does not hold up the reply to a key, nor other documents.
#[test]
fn a_key_in_a_long_line_reads_what_it_changes() {
    let mut host = Host::start();
    let known = |reply: Reply| reply.rows().rows.iter().map(|row| row.known).collect::<Vec<_>>();
    host.open(1, "a.js", &("x + 1; ".repeat(140_000) + "\nlet b\n"));
    let mut reply = host.ask(3, 1, &[&number(0), &number(2)]);
    while known(reply) != [true, true] {
        let (request, again) = host.receive();
        assert_eq!(request, 0);
        reply = again;
    }
    host.ask(4, 1, &[&number(1), &number(140_000), &number(140_000), &number(0)]);
    assert_eq!(known(host.ask(5, 1, &[&text("y")])), [true, true]);
    // A string from there on, which has no end.
    assert_eq!(known(host.ask(5, 1, &[&text("`")])), [true, false]);
    let (request, reply) = host.receive();
    assert_eq!((request, known(reply)), (0, vec![true, true]));
    // One that is not shown is read for the row below it.
    host.open(2, "a.js", &("x + 1; ".repeat(70_000) + "\nlet b\n"));
    assert_eq!(known(host.ask(3, 2, &[&number(1), &number(1)])), [true]);
}

/// Lines without a language are read so fast that the rows of a whole screen come once.
#[test]
fn long_lines_of_plain_text_are_sent_once() {
    let mut host = Host::start();
    host.open(1, "a.txt", &("some words; ".repeat(9_000) + "\n").repeat(60));
    let reply = host.ask(3, 1, &[&number(0), &number(60)]);
    assert!(reply.rows().rows.iter().all(|row| row.known));
    // Else the rows would come first.
    host.send(3, 1, &[&number(0), &number(1)]);
    assert_ne!(host.receive().0, 0);
}

#[test]
fn colors_that_were_guessed_are_sent_again_when_something_else_made_them_known() {
    let mut host = Host::start();
    host.open(1, "a.c", &format!("/*\n{}", "word\n".repeat(60_000)));
    host.send(3, 1, &[&number(59_000), &number(5)]);
    host.send(12, 1, &[]);
    let (mut sent_again, mut outline) = (false, false);
    while !(sent_again && outline) {
        let (request, reply) = host.receive();
        if reply.0[4] == 3 {
            outline = true;
        } else {
            let known = reply.rows().rows[0].known;
            sent_again |= known;
            assert_eq!(request == 0, known);
        }
    }
}

#[test]
fn a_document_the_engine_failed_on_is_never_saved_but_can_be_rescued() {
    let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
    let mut command = Command::new(own);
    let child = command.env("INCANT_FAULT", "1").stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = child.stderr(Stdio::piped()).spawn().unwrap();
    let (input, output) = (child.stdin.take(), child.stdout.take().unwrap());
    let mut told = child.stderr.take().unwrap();
    let mut host = Host { child, input, output };
    host.open(1, "a.txt", "one");
    host.open(2, "b.txt", "two");
    host.ask(5, 1, &[&text("x")]).rows();
    let broken = "the engine failed on this document; it can only be rescued or closed";
    assert_eq!(host.ask(255, 1, &[]).error(), broken);
    assert_eq!(host.ask(5, 1, &[&text("x")]).error(), broken);
    assert_eq!(host.ask(13, 1, &[]).error(), broken);
    assert_eq!(host.ask(25, 1, &[&number(0)]).error(), broken);
    assert_eq!(host.ask(25, 1, &[&number(0), &[1]]).error(), broken);
    // A request for another document that names this one says so, with the reason of any refusal.
    for (operation, fields) in [(34, &[0][..]), (35, &[0; 17]), (43, &[0; 16])] {
        for (document, other, reason) in [(1, 2, 1), (2, 1, 0)] {
            let mut reply = host.ask(operation, document, &[&number(other), fields]);
            assert_eq!(reply.byte(), 0);
            let said = if document == 1 { broken.to_owned() } else { broken.replace("this", "the other") };
            assert_eq!((reply.text(), reply.byte()), (said, reason), "operation {operation}");
        }
    }
    let mut rescued = host.ask(21, 1, &[]);
    assert_eq!((rescued.byte(), rescued.number(), rescued.text().as_str()), (4, u32::MAX as usize, "xone"));
    assert_eq!(host.ask(2, 1, &[]).byte(), 5);
    assert!(host.ask(5, 2, &[&text("x")]).rows().modified);
    // Where it failed is told, but neither why nor any text, and only for the first failures.
    for _ in 0..30 {
        host.open(3, "c.txt", "three");
        assert_eq!(host.ask(255, 3, &[]).error(), broken);
        assert_eq!(host.ask(2, 3, &[]).byte(), 5);
    }
    drop(host.input.take());
    let mut lines = String::new();
    told.read_to_string(&mut lines).unwrap();
    assert_eq!(lines.lines().count(), 20, "{lines}");
    // Windows writes the path with its own separator.
    let place = |line: &str| line.replace('\\', "/").starts_with("incant-engine: failed at crates/");
    assert!(lines.lines().all(place), "{lines}");
}

/// Each took from three seconds to minutes when it was done cursor by cursor over the whole text.
#[test]
fn many_cursors_and_long_lines_stay_usable() {
    let mut host = Host::start();
    host.open(1, "a.txt", &"a\n".repeat(200_000));
    host.open(2, "b.txt", &"word ".repeat(200_000));
    let (time, ()) = worked::time(
        &mut host,
        |host| &host.child,
        |host| {
            select_all_starts(host, 1, 10_000, 4);
            for (operation, fields) in
                [(6, vec![]), (19, vec![3]), (19, vec![4]), (19, vec![5]), (8, vec![]), (19, vec![6])]
            {
                host.ask(operation, 1, &[&fields]).rows();
            }
            select_all_starts(host, 2, 10_000, 5);
            host.ask(7, 2, &[&[1, 0]]).rows();
            select_all_starts(host, 2, 100, 5);
            host.ask(15, 2, &[&[1, 0], &number(1000), &[0]]).rows();
        },
    );
    assert!(time < 20_000.0, "{time} ms");
}

#[test]
fn a_long_search_holds_up_no_other_request() {
    let mut host = Host::start();
    host.open(1, "a.txt", &"some words of a line = nothing\n".repeat(400_000));
    let find = |host: &mut Host, number_of: usize| {
        let fields = [&text(r"(\w+\s*)+=\s*zzq")[..], &[4]].concat();
        let body = [&number(number_of)[..], &[18], &number(1), &fields].concat();
        host.input.as_mut().unwrap().write_all(&[&number(body.len())[..], &body].concat()).unwrap();
    };
    // Moving the caret is answered first, and the search goes on.
    find(&mut host, 100);
    host.send(15, 1, &[&[1, 0], &number(1), &[0]]);
    let (request, reply) = host.receive();
    assert_eq!((request, reply.rows().selections), (7, vec![(1, 1)]));
    // A later search takes the place of the first, and an edit ends that one.
    find(&mut host, 101);
    let (request, mut reply) = host.receive();
    assert_eq!((request, reply.byte(), reply.text().as_str()), (100, 0, "a later request took its place"));
    assert_eq!(reply.byte(), 3);
    host.send(5, 1, &[&text("x")]);
    assert_eq!(host.receive().0, 7);
    let (request, mut reply) = host.receive();
    assert_eq!((request, reply.byte(), reply.text().as_str()), (101, 0, "the text changed"));
    assert_eq!(reply.byte(), 2);
    // Left alone it is answered.
    find(&mut host, 102);
    let (request, reply) = host.receive();
    assert_eq!((request, count_places(reply).2), (102, 0));
}

#[test]
fn a_search_says_whether_there_are_more_matches_when_asked() {
    let mut host = Host::start();
    for (document, count) in [(1, 10_000), (2, 10_001)] {
        host.open(document, "a.txt", &"a\n".repeat(count));
        for options in [0, 4] {
            let plain = host.ask(18, document, &[&text("a"), &[options]]).0;
            let told = host.ask(18, document, &[&text("a"), &[options | 8]]).0;
            // Hosts that do not ask get what they always got.
            assert_eq!(told[..told.len() - 1], plain);
            assert_eq!(told[told.len() - 1], u8::from(count > 10_000));
            assert_eq!(count_places(Reply(plain, 4)).2, 10_000);
        }
    }
    assert_eq!(host.ask(18, 1, &[&text(""), &[8]]).0.last(), Some(&0));
}

/// Fields of `configure` for files given as in editorconfig.txt.
fn settings(files: &[(&str, &str)]) -> Vec<u8> {
    let fields: Vec<_> = files.iter().flat_map(|(path, content)| [text(path), text(content)].concat()).collect();
    let count = files.len();
    [&number(count)[..], &fields].concat()
}

/// What a reply of `configure` says, in the words of editorconfig.txt.
fn style(host: &mut Host, files: &[(&str, &str)]) -> String {
    let mut reply = host.ask(45, 1, &[&settings(files)]);
    assert_eq!(reply.byte(), 16);
    let kind = ["-", "tabs", "spaces"][reply.byte() as usize];
    let mut columns = || Some(reply.number()).filter(|&n| n > 0).map_or("-".to_owned(), |n| n.to_string());
    let (size, tab) = (columns(), columns());
    let line_break = ["-", "lf", "crlf", "cr"][reply.byte() as usize];
    let trims = ["-", "go", "stay"][reply.byte() as usize];
    let ends = ["-", "yes", "no"][reply.byte() as usize];
    format!("{kind} {size} {tab} {line_break} {trims} {ends}")
}

#[test]
fn editorconfig_conformance() {
    let data = include_str!("../../../conformance/editorconfig.txt");
    let (cases, patterns) = data.split_once("\n=== patterns\n").unwrap();
    let mut host = Host::start();
    host.open(1, "a.txt", "");
    let mut wrong = Vec::new();
    for case in cases.split("\n=== ").skip(1) {
        let (title, body) = case.split_once('\n').unwrap();
        let (files, want) = body.trim_end().rsplit_once("---\n").unwrap();
        let files: Vec<_> = files.split("@ ").skip(1).map(|file| file.split_once('\n').unwrap()).collect();
        let got = style(&mut host, &files);
        if got != want {
            wrong.push(format!("{title}\n  got  {got}\n  want {want}"));
        }
        let ends: Vec<_> = files.iter().map(|(path, content)| (*path, content.replace('\n', "\r\n"))).collect();
        let ends: Vec<_> = ends.iter().map(|(path, content)| (*path, content.as_str())).collect();
        assert_eq!(style(&mut host, &ends), got, "{title}, with other line breaks");
    }
    for line in patterns.lines().filter(|line| !line.starts_with('?')) {
        // The paths come after the last bracket that a blank follows and that is not one of them.
        let end = line.find("] ").map(|end| if line.starts_with("[ ") { line.find(" ] ").unwrap() + 1 } else { end });
        let (pattern, paths) = line.split_at(end.unwrap() + 1);
        let content = format!("{pattern}\nindent_size = 5");
        let mut want = true;
        for path in paths.split_whitespace() {
            if path == "!" {
                want = false;
                continue;
            }
            let got = style(&mut host, &[(&path.replace('␠', " "), &content)]) == "- 5 5 - - -";
            if got != want {
                wrong.push(format!("{pattern} {} {path}", if got { "matches" } else { "does not match" }));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
