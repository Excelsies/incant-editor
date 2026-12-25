//! Holds the program to conformance/format.txt. INCANT_ENGINE names another program to hold to the same behavior.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_le_bytes()
}

fn text(value: &str) -> Vec<u8> {
    [&number(value.len())[..], value.as_bytes()].concat()
}

struct Host(Child);

impl Host {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
        // As docs/protocol.md asks of a host.
        let release = "glibc.malloc.mmap_threshold=131072:glibc.malloc.trim_threshold=131072:glibc.malloc.arena_max=1";
        command.env("GLIBC_TUNABLES", release);
        Self(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap())
    }

    /// The kind of the reply and what follows it.
    fn ask(&mut self, operation: u8, document: usize, fields: &[u8]) -> (u8, Vec<u8>) {
        let body = [&number(7)[..], &[operation], &number(document), fields].concat();
        self.0.stdin.as_mut().unwrap().write_all(&[&number(body.len())[..], &body].concat()).unwrap();
        loop {
            let mut length = [0; 4];
            let output = self.0.stdout.as_mut().unwrap();
            output.read_exact(&mut length).unwrap();
            let mut body = vec![0; u32::from_le_bytes(length) as usize];
            output.read_exact(&mut body).unwrap();
            if body[..4] == number(7) {
                return (body[4], body[5..].to_vec());
            }
        }
    }

    /// The selections, or the message of an error.
    fn edit(&mut self, operation: u8, document: usize, fields: &[u8]) -> Result<Vec<(usize, usize)>, String> {
        let (kind, reply) = self.ask(operation, document, fields);
        if kind == 0 {
            return Err(String::from_utf8(reply[4..reply.len() - 1].to_vec()).unwrap());
        }
        assert_eq!(kind, 2);
        let n = |at: usize| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap()) as usize;
        Ok((0..n(9)).map(|i| (n(13 + i * 8), n(17 + i * 8))).collect())
    }

    fn content(&mut self, document: usize) -> String {
        let (kind, reply) = self.ask(13, document, &[]);
        assert_eq!(kind, 4);
        String::from_utf8(reply[8..].to_vec()).unwrap()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        assert!(self.0.wait().unwrap().success(), "the engine ends cleanly when its input closes");
    }
}

/// Takes the marks out of a text: `|` is a head and `^` the anchor of the head that comes next.
fn unmark(marked: &str) -> (String, Vec<(usize, usize)>) {
    let (mut text, mut selections, mut anchor) = (String::new(), Vec::new(), None);
    for c in marked.replace("\n␊", "␊").chars() {
        match c {
            '|' => selections.push((anchor.take().unwrap_or(text.len()), text.len())),
            '^' => anchor = Some(text.len()),
            '␍' => text.push('\r'),
            '␊' => text.push('\n'),
            c => text.push(c),
        }
    }
    (text, selections)
}

#[test]
fn format_conformance() {
    let data = include_str!("../../../conformance/format.txt");
    let mut host = Host::start();
    let (mut count, mut wrong) = (0, Vec::new());
    for case in data.split("\n=== ").skip(1) {
        let (head, body) = case.split_once('\n').unwrap();
        let file = head.split_once(' ').unwrap().0;
        let texts: Vec<_> = body.trim_end_matches('\n').split("\n---").map(|t| t.trim_start_matches('\n')).collect();
        let (content, start) = unmark(texts[0]);
        let expected = texts[texts.len() - 1];
        count += 1;
        assert_eq!(host.ask(1, count, &[text(file), text(&content)].concat()).0, 1);
        let mut fields = number(start.len()).to_vec();
        start.iter().for_each(|s| fields.extend([number(s.0), number(s.1)].concat()));
        host.edit(4, count, &fields).unwrap();
        let (operation, fields) = if texts.len() == 3 { (23, text(&unmark(texts[1]).0)) } else { (22, Vec::new()) };
        let done = host.edit(operation, count, &fields);
        let got = host.content(count);
        if let Some(message) = expected.strip_prefix("error: ") {
            if (done.as_ref().err().map(String::as_str), &got) != (Some(message), &content) {
                wrong.push(format!("{head}\n  got  {done:?}\n{got}"));
            }
            continue;
        }
        let (after, mut end) = unmark(expected);
        if end.is_empty() {
            end.push((0, 0));
        }
        if got != after || done.as_ref() != Ok(&end) {
            wrong.push(format!("{head}\n  got  {done:?}\n{got}\n  want {end:?}\n{after}"));
            continue;
        }
        let again = host.edit(operation, count, &fields);
        if (again, host.content(count)) != (Ok(end), got) {
            wrong.push(format!("{head}\n  changes the second time\n{}", host.content(count)));
        }
        let back = host.edit(8, count, &[]).unwrap();
        if host.content(count) != content || (!start.is_empty() && content != after && back != start) {
            wrong.push(format!("{head}\n  undo gives {back:?}\n{}", host.content(count)));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n\n"));
    assert!(count >= 49, "only {count} cases were found");
}

#[test]
fn bad_requests_change_nothing() {
    let mut host = Host::start();
    host.ask(1, 1, &[text("a.txt"), text("text")].concat());
    assert_eq!(host.edit(23, 1, &text("a\0")), Err("text cannot hold a zero byte".to_owned()));
    assert_eq!(host.edit(23, 1, &number(9)), Err("the request ends early".to_owned()));
    assert_eq!(host.edit(22, 1, &[]), Err("there is no formatter for Plain Text".to_owned()));
    let large = text(&"x".repeat((64 << 20) + 5));
    assert_eq!(host.edit(23, 1, &large), Err("the document would grow too large".to_owned()));
    assert_eq!(host.content(1), "text");
}

/// Undo keeps the blanks that changed and not the file, and a request keeps nothing else.
#[cfg(target_os = "linux")]
#[test]
fn a_large_file_is_formatted_in_little_memory() {
    let kib = |host: &Host, which: &str| -> usize {
        let status = std::fs::read_to_string(format!("/proc/{}/status", host.0.id())).unwrap();
        let line = status.lines().find(|line| line.starts_with(which)).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    };
    let rows = |step: &str| {
        let row = format!(
            "{step}{{\n{step}{step}\"name\": \"a name of some length\",\n{step}{step}\"on\": true\n{step}}},\n"
        );
        format!("[\n{}{step}0\n]\n", row.repeat(150_000))
    };
    let (right, wrong) = (rows("  "), rows("  ").replace("\n    \"on", "\n \"on"));
    let size = right.len() / 1024;
    // What is formatted, what replaces it, and what may stay and what may be needed for a moment.
    let cases = [
        (&right, None, 256, 256),
        (&wrong, None, size / 2, size / 2 + 1024),
        (&right, Some(right.clone()), 256, size * 5 / 4),
        (&wrong, Some(right.clone()), size / 2, size * 9 / 4),
        (&right, Some(rows("    ")), size * 7 / 4, size * 10 / 3),
    ];
    for (i, (content, new, stays, needs)) in cases.into_iter().enumerate() {
        let mut host = Host::start();
        host.ask(1, 1, &[text("a.json"), text(content)].concat());
        host.edit(3, 1, &[number(0), number(60)].concat()).unwrap();
        // What it holds is without the parts of the program itself that are in memory, which the system chooses.
        let (open, held) = (kib(&host, "VmRSS"), kib(&host, "RssAnon"));
        let peak_open = kib(&host, "VmHWM");
        let (operation, fields) = new.map_or((22, Vec::new()), |new| (23, text(&new)));
        host.edit(operation, 1, &fields).unwrap();
        // A reply is freed after it is sent; the next answer comes later than that.
        host.edit(3, 1, &[number(0), number(60)].concat()).unwrap();
        let (peak, after) = (kib(&host, "VmHWM"), kib(&host, "RssAnon"));
        assert!(after < held + stays, "case {i}: {after} KiB after, {held} before");
        assert!(peak <= peak_open.max(open + needs), "case {i}: {peak} KiB at most, {open} before");
    }
}
