//! Holds the program to conformance/assist.txt, and times what runs while someone types.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[path = "support/worked.rs"]
mod worked;

struct Host {
    child: Child,
    input: Option<ChildStdin>,
    output: ChildStdout,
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
        // As docs/protocol.md asks of a host.
        let release = "glibc.malloc.mmap_threshold=131072:glibc.malloc.trim_threshold=131072:glibc.malloc.arena_max=1";
        command.env("GLIBC_TUNABLES", release);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take(), child.stdout.take().unwrap());
        Self { child, input, output }
    }

    fn ask(&mut self, operation: u8, document: usize, fields: &[&[u8]]) -> Reply {
        let body = [&number(7)[..], &[operation], &number(document), &fields.concat()].concat();
        self.input.as_mut().unwrap().write_all(&[&number(body.len())[..], &body].concat()).unwrap();
        loop {
            let mut length = [0; 4];
            self.output.read_exact(&mut length).unwrap();
            let mut body = vec![0; u32::from_le_bytes(length) as usize];
            self.output.read_exact(&mut body).unwrap();
            let mut reply = Reply(body, 0);
            if reply.number() == 7 {
                return reply;
            }
        }
    }

    fn open(&mut self, document: usize, name: &str, content: &str) {
        assert_eq!(self.ask(1, document, &[&text(name), &text(content)]).byte(), 1);
    }

    fn select(&mut self, document: usize, selections: &[(usize, usize)]) {
        let mut fields = number(selections.len()).to_vec();
        selections.iter().for_each(|s| fields.extend([number(s.0), number(s.1)].concat()));
        assert_eq!(self.ask(4, document, &[&fields]).byte(), 2);
    }

    fn saved(&mut self, document: usize) -> String {
        let mut reply = self.ask(13, document, &[]);
        assert_eq!(reply.byte(), 4);
        reply.number();
        reply.text()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.input = None;
        assert!(self.child.wait().unwrap().success(), "the engine ends cleanly when its input closes");
    }
}

fn unmark(marked: &str) -> (String, Vec<(usize, usize)>) {
    let (mut text, mut selections, mut head, mut anchor) = (String::new(), Vec::new(), None, None);
    for c in marked.chars() {
        match c {
            '|' if anchor.is_some() => selections.push((anchor.take().unwrap(), text.len())),
            '|' => selections.extend(head.replace(text.len()).map(|at| (at, at))),
            '^' if head.is_some() => selections.push((text.len(), head.take().unwrap())),
            '^' => anchor = Some(text.len()),
            '␍' => text.push('\r'),
            '¦' => text.push('|'),
            c => text.push(c),
        }
    }
    selections.extend(head.map(|at| (at, at)));
    (text, selections)
}

#[rustfmt::skip]
const KINDS: [&str; 14] = [
    "comment", "string", "escape", "number", "keyword", "type", "function", "constant", "name", "property",
    "annotation", "directive", "operator", "punctuation",
];

/// What a reply says, in the words of the conformance file. Rows give their selections.
fn told(mut reply: Reply) -> Result<Vec<(usize, usize)>, String> {
    let pair = |reply: &mut Reply| (reply.number(), reply.number());
    Err(match reply.byte() {
        0 => format!("error {}", reply.text()),
        2 => {
            pair(&mut reply);
            reply.byte();
            return Ok((0..reply.number()).map(|_| pair(&mut reply)).collect());
        }
        3 => {
            reply.byte();
            reply.text();
            let places = (0..reply.number()).map(|_| {
                let (start, end) = pair(&mut reply);
                pair(&mut reply);
                reply.byte();
                reply.text();
                format!(" {start}-{end}")
            });
            format!("matches{}", places.collect::<String>())
        }
        8 => {
            let (what, (at, partner)) = (reply.byte(), pair(&mut reply));
            match what {
                0 => "none".to_owned(),
                1 => format!("pair {at} {partner}"),
                2 => format!("single {at}"),
                _ => format!("unknown {at}"),
            }
        }
        9 => {
            let folds = (0..reply.number()).map(|_| {
                let ((first, last), kind) = (pair(&mut reply), reply.byte());
                format!("{first}-{last} {}", ["block", "comment", "imports", "section"][kind as usize])
            });
            let folds = folds.collect::<Vec<_>>().join("\n");
            if folds.is_empty() { "no folds".to_owned() } else { folds }
        }
        15 => {
            let (start, end) = pair(&mut reply);
            let names = (0..reply.number()).map(|_| format!(", {} {}", reply.text(), KINDS[reply.byte() as usize]));
            format!("names {start}-{end}{}", names.collect::<String>())
        }
        other => panic!("a reply of kind {other}"),
    })
}

#[test]
fn assist_conformance() {
    let data = include_str!("../../../conformance/assist.txt");
    let mut host = Host::start();
    let (mut count, mut wrong) = (0, Vec::new());
    for case in data.split("\n=== ").skip(1) {
        let (head, mut body) = case.split_once('\n').unwrap();
        let mut requests = Vec::new();
        while let Some(rest) = body.strip_prefix(": ") {
            let (request, rest) = rest.split_once('\n').unwrap();
            requests.push(request.replace('⏎', "\n").replace('¦', "|"));
            body = rest;
        }
        let (before, after) = body.trim_end_matches('\n').split_once("\n---\n").unwrap();
        let (content, start) = unmark(before);
        count += 1;
        host.open(count, head.split(' ').next().unwrap(), &content);
        if !start.is_empty() {
            host.select(count, &start);
        }
        let mut last = Err(String::new());
        for request in &requests {
            let (name, rest) = request.split_once(' ').unwrap_or((request, ""));
            let n = |i: usize| rest.split(' ').nth(i).unwrap().parse::<usize>().unwrap();
            last = told(match name {
                "insert" => host.ask(5, count, &[&text(rest)]),
                "break" => host.ask(6, count, &[]),
                "erase" => host.ask(7, count, &[&[n(0) as u8, n(1) as u8]]),
                "undo" => host.ask(8, count, &[]),
                "redo" => host.ask(9, count, &[]),
                "move" => host.ask(15, count, &[&[n(0) as u8, n(1) as u8], &number(n(2)), &[n(3) as u8]]),
                "find" => host.ask(18, count, &[&text(&rest[2..]), &[n(0) as u8]]),
                "bracket" => host.ask(25, count, &[&number(n(0))]),
                "complete" => host.ask(39, count, &[&number(start[0].1)]),
                "name" => host.ask(40, count, &[&text(rest)]),
                "folds" => host.ask(26, count, &[]),
                "type" => host.ask(27, count, &[&text(rest)]),
                "replace" => {
                    let (pattern, with) = rest[4..].split_once(" => ").unwrap();
                    host.ask(28, count, &[&text(pattern), &[n(0) as u8], &text(with), &[n(1) as u8]])
                }
                other => panic!("{other}"),
            });
        }
        match last {
            Err(answer) if answer != after => wrong.push(format!("{head}\n  got  {answer}\n  want {after}")),
            Err(_) => {}
            Ok(selections) => {
                let (got, want) = ((host.saved(count), selections), unmark(after));
                if got != want {
                    wrong.push(format!("{head}\n  got  {got:?}\n  want {want:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {count}\n{}", wrong.len(), wrong.join("\n"));
    assert!(count >= 120, "only {count} cases were found");
}

/// The best time, which says most on a busy machine, and the median.
fn best_and_middle(mut times: Vec<f64>) -> (f64, f64) {
    times.sort_by(f64::total_cmp);
    (times[0], times[times.len() / 2])
}

fn timed(host: &mut Host, operation: u8, fields: &[&[u8]]) -> (f64, Reply) {
    worked::time(host, |host| &host.child, |host| host.ask(operation, 1, fields))
}

/// Lines of code, about 1.2 MB, with one long block around all of them.
fn large() -> String {
    format!("class A {{\n{}}}\n", "    int size(Foo foo) { return foo.count(1) + \"}\"; } // }\n".repeat(20_000))
}

/// These run at every key and every move of the caret. The limits leave room for a busy machine.
#[test]
fn typing_and_brackets_in_a_large_file_are_answered_quickly() {
    let mut host = Host::start();
    let content = large();
    host.open(1, "A.java", &content);
    host.ask(3, 1, &[&number(10_000), &number(60)]);
    // Waits for the colors.
    host.ask(12, 1, &[]);
    let line = content[600_000..].find('\n').unwrap() + 600_001;
    let mut run = |name: &str, limit: f64, at: usize, operation: u8, keys: &[&str]| {
        let half = || {
            let times = (0..200).map(|i| {
                if at > 0 && i % 20 == 0 {
                    host.select(1, &[(at, at)]);
                }
                let fields = if operation == 25 { number(at.max(1)).to_vec() } else { text(keys[i % keys.len()]) };
                timed(&mut host, operation, &[&fields]).0
            });
            let (best, time) = best_and_middle(times.collect());
            println!("1.2 MB, 60 rows, {name}: best {best:.2} ms, p50 {time:.2} ms of {limit}");
            time
        };
        assert!(worked::is_within(limit, half), "half of the times {name} takes longer");
    };
    run("bracket out of reach", 5.0, content.len() - 2, 25, &[]);
    run("bracket out of reach forward", 5.0, 8, 25, &[]);
    run("a letter", 5.0, line, 27, &["k"]);
    run("a pair and over it", 5.0, line, 27, &["(", ")"]);
    run("line breaks", 5.0, line, 27, &["\n"]);
    // The opening bracket is the one around everything, out of reach.
    run("a closing bracket on a blank line", 8.0, line, 27, &["\n", "}"]);
}

#[test]
fn a_request_over_a_large_file_does_not_take_long() {
    let mut host = Host::start();
    host.open(1, "A.java", &large());
    let mut takes_long = |name: &str, limit: f64, operation: u8, fields: &[&[u8]]| {
        let (time, mut reply) = timed(&mut host, operation, fields);
        println!("1.2 MB, {name}: {time:.1} ms of {limit}");
        assert_ne!(reply.byte(), 0, "{name}: {}", reply.text());
        time >= limit
    };
    let mut all_are_quick = || {
        let slow = [
            takes_long("folds", 500.0, 26, &[]),
            takes_long("find what is not there", 1000.0, 18, &[&text(r"foo\.cost\(\d+\)"), &[4]]),
            takes_long("find words of many lengths", 3000.0, 18, &[&text(r"\w{3,20}x"), &[4]]),
            takes_long("replace by pattern", 2000.0, 28, &[&text(r"(\w+)\.(\w+)"), &[4], &text("$2.$1\n"), &[0]]),
            takes_long("undo it", 2000.0, 8, &[]),
        ];
        slow == [false; 5]
    };
    assert!((0..5).any(|_| all_are_quick()));
}

/// A pattern may be made to take long; the engine says so instead of hanging.
#[test]
fn a_search_without_end_is_refused() {
    let mut host = Host::start();
    host.open(1, "a.txt", &"a".repeat(1_000_000));
    let (time, mut reply) = timed(&mut host, 18, &[&text("(?:a?){900}b"), &[4]]);
    println!("refused after {:.1} s", time / 1e3);
    assert_eq!((reply.byte(), reply.text().as_str()), (0, "this pattern takes too long on this text"));
    assert!(time < 30_000.0);
}

#[test]
fn bad_requests_change_nothing() {
    let mut host = Host::start();
    host.open(1, "a.txt", "text");
    let mut error = |operation: u8, fields: &[&[u8]]| {
        let mut reply = host.ask(operation, 1, fields);
        assert_eq!(reply.byte(), 0);
        reply.text()
    };
    assert_eq!(error(25, &[&number(5)]), "no such position");
    assert_eq!(error(27, &[&text("\0")]), "text cannot hold a zero byte");
    assert_eq!(error(28, &[&text("e"), &[0], &text("\0"), &[0]]), "text cannot hold a zero byte");
    assert_eq!(error(28, &[&text("e"), &[0], &text("a"), &[2]]), "no such scope");
    assert_eq!(error(28, &[&text("e"), &[0], &text("a")]), "the request ends early");
    assert_eq!(host.saved(1), "text");
}

/// KiB the engine takes at the moment (`VmRSS`), of that what it asked for itself (`RssAnon`) and not the parts of the program
/// that the system has loaded, or the most since `clear_refs` was written (`VmHWM`).
#[cfg(target_os = "linux")]
fn memory(host: &Host, which: &str) -> usize {
    let status = std::fs::read_to_string(format!("/proc/{}/status", host.child.id())).unwrap();
    let line = status.lines().find(|l| l.starts_with(which)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn requests_take_little_memory_and_keep_none() {
    let mut host = Host::start();
    let block = "  int size(Foo foo) {\n    return foo.count(1);\n  }\n";
    let content = format!("class A {{\n{}}}\n", block.repeat(1_200_000 / block.len()));
    host.open(1, "A.java", &content);
    host.ask(3, 1, &[&number(0), &number(60)]);
    let mut run = |name: &str, most: usize, kept: usize, operation: u8, fields: &[&[u8]]| {
        let (before, own) = (memory(&host, "VmRSS"), memory(&host, "RssAnon"));
        std::fs::write(format!("/proc/{}/clear_refs", host.child.id()), "5").unwrap();
        assert_ne!(host.ask(operation, 1, fields).byte(), 0, "{name}");
        // A reply is freed after it is sent; the next answer comes later than that.
        host.ask(3, 1, &[&number(0), &number(60)]);
        let (peak, after) = (memory(&host, "VmHWM") - before, memory(&host, "RssAnon").saturating_sub(own));
        println!("1.2 MB, {name}: {peak} KiB at most, {after} KiB stay");
        assert!(peak < most && after < kept, "{name}: {peak} KiB at most, {after} KiB stay");
    };
    // The first request of a kind also loads its part of the program, which counts for the most and not for what stays.
    run("bracket", 512, 256, 25, &[&number(8)]);
    run("folds", 1500, 256, 26, &[]);
    run("find", 1500, 256, 18, &[&text(r"\w+\(\w+ \w+\)"), &[4]]);
    run("find with a large program", 2500, 256, 18, &[&text(r"(\w{1,900}|\d{1,900})!"), &[4]]);
    run("find over line breaks", 3000, 256, 18, &[&text(r"\}\n\}"), &[4]]);
    run("a pair", 256, 256, 27, &[&text("(")]);
    // Undo keeps what a replacement took out and put in.
    run("replace", 9000, 3500, 28, &[&text(r"(\w+)\.(\w+)"), &[4], &text("$2.$1"), &[0]]);
}

#[cfg(target_os = "linux")]
#[test]
fn typing_in_pairs_with_many_cursors_stays_small() {
    let mut host = Host::start();
    host.open(1, "a.js", &"a;\n".repeat(100));
    host.select(1, &(0..100).map(|i| (i * 3 + 2, i * 3 + 2)).collect::<Vec<_>>());
    let before = memory(&host, "RssAnon");
    for i in 0..240 {
        assert_eq!(host.ask(27, 1, &[&text(["(", "k", "k", ")"][i % 4])]).byte(), 2);
    }
    let after = memory(&host, "RssAnon");
    println!("typing in pairs with 100 cursors: {} KiB", after - before);
    assert!(after < before + 300, "{before} KiB before typing, {after} after");
}
