//! Holds the program to conformance/changes.txt, and tests what it offers hosts to build on: capabilities, marks and
//! reading. INCANT_ENGINE names another program to hold to the same behavior.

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

    fn open(&mut self, document: usize, name: &str, content: &str) {
        assert_eq!(self.ask(1, document, &[text(name), text(content)].concat()).0, 1);
    }

    fn error(&mut self, operation: u8, document: usize, fields: &[u8]) -> String {
        let (kind, reply) = self.ask(operation, document, fields);
        assert_eq!(kind, 0, "an error");
        let (text, reason) = reply[4..].split_at(reply.len() - 5);
        let text = String::from_utf8(text.to_vec()).unwrap();
        assert_eq!(reason, [reason_of(&text)], "{text}");
        text
    }
}

/// The number a host tells some errors apart by.
fn reason_of(message: &str) -> u8 {
    match message {
        "the engine failed on this document; it can only be rescued or closed" => 1,
        "the text changed" => 2,
        "a later request took its place" => 3,
        "the document was closed" => 4,
        _ => 0,
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        assert!(self.0.wait().unwrap().success(), "the engine ends cleanly when its input closes");
    }
}

fn numbers(values: &[usize]) -> Vec<u8> {
    values.iter().flat_map(|&value| number(value)).collect()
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

    fn ranges(&mut self) -> Vec<(usize, usize)> {
        (0..self.number()).map(|_| (self.number(), self.number())).collect()
    }

    /// The first line and the text of each row.
    fn rows(&mut self) -> (usize, Vec<String>) {
        let first = self.number();
        let row = |reply: &mut Self| {
            reply.number();
            let text = reply.text();
            assert_eq!(reply.byte() & 1, 1, "colors are known");
            for _ in 0..reply.number() {
                reply.number();
                reply.number();
                reply.byte();
            }
            text
        };
        (first, (0..self.number()).map(|_| row(self)).collect())
    }

    /// Layer, start, end, id and whether the text changed.
    fn marks(&mut self) -> Vec<(usize, usize, usize, usize, u8)> {
        (0..self.number()).map(|_| (self.number(), self.number(), self.number(), self.number(), self.byte())).collect()
    }

    fn end(&self) {
        assert_eq!(self.1, self.0.len(), "nothing else in the reply");
    }
}

/// Lines with their places and without their breaks.
fn lines(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    let mut found = Vec::new();
    for line in text.split_inclusive('\n') {
        found.push((at, line.trim_end_matches(['\r', '\n'])));
        at += line.len();
    }
    found
}

fn show(out: &mut String, sign: char, text: &str, line: (usize, &str), words: &[(usize, usize)]) {
    out.push(sign);
    let (start, end) = (line.0, line.0 + line.1.len());
    let mut at = start;
    for &(from, to) in words.iter().filter(|w| w.0 < end && w.1 > start || w.0 == end) {
        out.push_str(&text[at..from.max(start)]);
        out.push('⟦');
        out.push_str(&text[from.max(start)..to.min(end)]);
        if to > end {
            // It goes on over the break.
            out.push('␊');
            at = end;
            continue;
        }
        out.push('⟧');
        at = to;
    }
    out.push_str(&text[at..end]);
    out.push('\n');
}

#[test]
fn changes_conformance() {
    let data = include_str!("../../../conformance/changes.txt");
    let mut host = Host::start();
    let (mut count, mut wrong) = (0, Vec::new());
    for case in data.split("\n=== ").skip(1) {
        let (title, body) = case.split_once('\n').unwrap();
        let texts: Vec<_> = format!("\n{}", body.trim_end_matches('\n')).split("\n---").map(str::to_owned).collect();
        let plain = |text: &str| {
            text.strip_prefix('\n').unwrap_or("").replace("\n␊", "␊").replace('␍', "\r").replace('␊', "\n")
        };
        let (old, new, want) = (plain(&texts[0]), plain(&texts[1]), texts[2].strip_prefix('\n').unwrap_or(""));
        count += 1;
        host.open(2 * count, "a.txt", &old);
        host.open(2 * count + 1, "a.txt", &new);
        let options = u8::from(title.starts_with("blanks:"));
        let (kind, reply) = host.ask(34, 2 * count + 1, &[&number(2 * count)[..], &[options]].concat());
        assert_eq!(kind, 13);
        let mut reply = Reply(reply, 0);
        let (a, b) = (lines(&old), lines(&new));
        let (mut got, mut at) = (String::new(), 0);
        for _ in 0..reply.number() {
            let change = [reply.number(), reply.number(), reply.number(), reply.number()];
            b[at..change[2]].iter().for_each(|&line| show(&mut got, ' ', &new, line, &[]));
            got.push_str(["", "(blanks)\n", "(line breaks)\n"][reply.byte() as usize]);
            let (kind, words) =
                host.ask(35, 2 * count + 1, &[numbers(&[2 * count]), numbers(&change), vec![options]].concat());
            assert_eq!(kind, 14);
            let mut words = Reply(words, 0);
            let (gone, come) = (words.ranges(), words.ranges());
            words.end();
            a[change[0]..change[0] + change[1]].iter().for_each(|&line| show(&mut got, '-', &old, line, &gone));
            b[change[2]..change[2] + change[3]].iter().for_each(|&line| show(&mut got, '+', &new, line, &come));
            at = change[2] + change[3];
        }
        assert_eq!(reply.byte(), 0, "byte order marks");
        reply.end();
        b[at..].iter().for_each(|&line| show(&mut got, ' ', &new, line, &[]));
        if got.trim_end_matches('\n') != want {
            wrong.push(format!("{title}\n{got}"));
        }
    }
    assert_eq!(count, 20);
    assert!(wrong.is_empty(), "{} of {count} are wrong\n\n{}", wrong.len(), wrong.join("\n"));
}

/// Taking the older lines of every change gives the older text, and the other way round the newer one. Only line breaks
/// may be left, as those are the document's own.
#[test]
fn every_change_can_be_taken_back_or_over() {
    let data = include_str!("../../../conformance/changes.txt");
    let mut host = Host::start();
    let mut taken = 0;
    for (i, case) in data.split("\n=== ").skip(1).enumerate() {
        let body = case.split_once('\n').unwrap().1;
        let texts: Vec<_> = format!("\n{}", body.trim_end_matches('\n')).split("\n---").map(str::to_owned).collect();
        let plain = |text: &str| {
            text.strip_prefix('\n').unwrap_or("").replace("\n␊", "␊").replace('␍', "\r").replace('␊', "\n")
        };
        for (from, to) in [(0, 1), (1, 0)] {
            let (this, other) = (4 * i + 2 * from + 1, 4 * i + 2 * from + 2);
            host.open(this, "a.txt", &plain(&texts[to]));
            host.open(other, "a.txt", &plain(&texts[from]));
            let compare = |host: &mut Host| {
                let (kind, reply) = host.ask(34, this, &[&number(other)[..], &[0]].concat());
                assert_eq!(kind, 13);
                let mut reply = Reply(reply, 0);
                let count = reply.number();
                let change = |_| ([reply.number(), reply.number(), reply.number(), reply.number()], reply.byte());
                (0..count).map(change).collect::<Vec<_>>()
            };
            // From the last one, as each moves the lines below it.
            for (change, _) in compare(&mut host).into_iter().rev() {
                assert_eq!(host.ask(43, this, &[&number(other)[..], &numbers(&change)].concat()).0, 2);
                taken += 1;
            }
            let left = compare(&mut host);
            assert!(left.iter().all(|&(_, kind)| kind == 2), "{case}: {left:?}");
        }
    }
    assert!(taken > 30, "{taken}");
}

#[test]
fn a_host_can_ask_what_the_engine_does() {
    let mut host = Host::start();
    let (kind, reply) = host.ask(30, 0, &[]);
    assert_eq!(kind, 10);
    let mut reply = Reply(reply, 0);
    assert!(!reply.text().is_empty());
    let operations: Vec<u8> = (0..reply.number()).map(|_| reply.byte()).collect();
    let languages: Vec<(String, u8)> = (0..reply.number()).map(|_| (reply.text(), reply.byte())).collect();
    reply.end();
    let names: std::collections::BTreeSet<_> = languages.iter().map(|language| &language.0).collect();
    assert_eq!(names.len(), languages.len(), "each once: {languages:?}");
    assert!(names.contains(&"PHP".to_owned()));
    // Bit 0 is a formatter, bit 1 a comment to toggle; what is said holds.
    let extensions = [
        ("Rust", "rs", 2),
        ("JSON", "json", 3),
        ("CSS", "css", 2),
        ("SCSS", "scss", 3),
        ("Markdown", "md", 2),
        ("Diff", "diff", 0),
    ];
    for (name, extension, can) in extensions {
        let said = languages.iter().find(|language| language.0 == name).unwrap().1;
        host.open(1, &format!("a.{extension}"), "a");
        let does = u8::from(host.error(22, 1, &[]) != format!("there is no formatter for {name}"));
        assert_eq!(said & 1, does, "{name}");
        assert_eq!(said >> 1, u8::from(host.ask(19, 1, &[2]).0 == 2), "{name}");
        assert_eq!(said & 2, can & 2, "{name}");
        host.ask(2, 1, &[]);
    }
    // The list and what the engine takes are the same. A request without fields does nothing.
    for operation in 0..=255 {
        host.open(1, "a.txt", "a");
        let (kind, reply) = host.ask(operation, 1, &[]);
        let known = kind != 0 || reply[4..] != *b"no such operation\0";
        assert_eq!(known, operations.contains(&operation), "operation {operation}");
        host.ask(2, 1, &[]);
    }
}

#[test]
fn marks_come_with_the_rows_and_follow_edits() {
    let mut host = Host::start();
    host.open(1, "a.txt", "one\ntwo\nthree\nfour\n");
    let rows = |host: &mut Host, operation: u8, fields: &[u8]| {
        let (kind, reply) = host.ask(operation, 1, fields);
        assert_eq!(kind, 2);
        let mut reply = Reply(reply, 0);
        reply.number();
        reply.number();
        reply.byte();
        reply.ranges();
        reply.number();
        reply.number();
        reply.rows();
        reply
    };
    rows(&mut host, 3, &numbers(&[1, 2])).end();
    // Two layers; a mark that is not among the rows is left out.
    let mut reply = rows(&mut host, 31, &numbers(&[5, 3, 0, 3, 10, 4, 7, 11, 14, 19, 12]));
    assert_eq!(reply.marks(), [(5, 4, 7, 11, 0)]);
    reply.end();
    let mut reply = rows(&mut host, 31, &numbers(&[6, 1, 7, 7, 20]));
    assert_eq!(reply.marks(), [(5, 4, 7, 11, 0), (6, 7, 7, 20, 0)]);
    host.ask(4, 1, &numbers(&[1, 5, 5]));
    let mut reply = rows(&mut host, 5, &text("--"));
    assert_eq!(reply.marks(), [(5, 4, 9, 11, 1), (6, 9, 9, 20, 0)]);
    let (kind, reply) = host.ask(32, 1, &number(5));
    assert_eq!(kind, 11);
    let mut reply = Reply(reply, 0);
    assert_eq!(reply.marks(), [(5, 0, 3, 10, 0), (5, 4, 9, 11, 1), (5, 16, 21, 12, 0)]);
    reply.end();
    // A document without marks has nothing after its rows.
    rows(&mut host, 31, &numbers(&[5, 0]));
    rows(&mut host, 31, &numbers(&[6, 0])).end();
    let many = [numbers(&[5, 100_001]), numbers(&[0, 0, 0]).repeat(100_001)].concat();
    assert_eq!(host.error(31, 1, &many), "the document has too many marks");
    assert_eq!(host.error(31, 1, &numbers(&[5, 4_000_000_000])), "the request ends early");
}

#[test]
fn a_host_reads_parts_of_a_document_and_moves_nothing() {
    let mut host = Host::start();
    let content: String = (0..5000).map(|i| format!("line {i}\n")).collect();
    host.open(1, "a.java", &content);
    let before = host.ask(3, 1, &numbers(&[10, 2]));
    host.ask(31, 1, &numbers(&[1, 1, 0, 4, 9]));
    let (kind, reply) = host.ask(33, 1, &numbers(&[3, 0, 2, 4998, 100, 4_000_000_000, 5]));
    assert_eq!(kind, 12);
    let mut reply = Reply(reply, 0);
    assert_eq!((reply.number(), reply.number()), (5001, 3));
    assert_eq!(reply.rows(), (0, vec!["line 0".to_owned(), "line 1".to_owned()]));
    assert_eq!(reply.marks(), [(1, 0, 4, 9, 0)]);
    assert_eq!(reply.rows(), (4998, vec!["line 4998".to_owned(), "line 4999".to_owned(), String::new()]));
    assert_eq!(reply.marks(), []);
    assert_eq!(reply.rows(), (5000, vec![String::new()]));
    assert_eq!(reply.marks(), []);
    reply.end();
    assert_eq!(host.error(33, 1, &numbers(&[2, 0, 1000, 0, 1001])), "too many lines at once");
    assert_eq!(
        host.error(
            33,
            1,
            &numbers(&[2001].iter().chain([0, 0].iter().cycle().take(4002)).copied().collect::<Vec<_>>())
        ),
        "too many lines at once"
    );
    host.ask(31, 1, &numbers(&[1, 0]));
    assert_eq!(host.ask(3, 1, &numbers(&[10, 2])), before);
}

#[test]
fn comparing_needs_two_open_documents() {
    let mut host = Host::start();
    host.open(1, "a.txt", "a\n");
    let ask = [&number(2)[..], &[0]].concat();
    assert_eq!(host.error(34, 1, &ask), "no such document");
    assert_eq!(host.error(34, 2, &[&number(1)[..], &[0]].concat()), "no such document");
    assert_eq!(host.error(35, 1, &numbers(&[2, 0, 1, 0, 1])), "no such document");
    // A document is the same as itself, and lines that are not there have no words.
    assert_eq!(host.ask(34, 1, &[&number(1)[..], &[0]].concat()), (13, [&number(0)[..], &[0]].concat()));
    assert_eq!(
        host.ask(35, 1, &[numbers(&[1, 0, 9, 4_000_000_000, 4_000_000_000]), vec![0]].concat()),
        (14, numbers(&[0, 0]))
    );
}

/// Sends requests without waiting, and gives the number, kind and message of every reply up to the last one.
fn ask_all(host: &mut Host, requests: &[(usize, u8, usize, Vec<u8>)]) -> Vec<(usize, u8, String)> {
    for (request, operation, document, fields) in requests {
        let body = [&number(*request)[..], &[*operation], &number(*document), fields].concat();
        host.0.stdin.as_mut().unwrap().write_all(&[&number(body.len())[..], &body].concat()).unwrap();
    }
    let mut replies = Vec::new();
    while replies.len() < requests.len() {
        let mut length = [0; 4];
        let output = host.0.stdout.as_mut().unwrap();
        output.read_exact(&mut length).unwrap();
        let mut body = vec![0; u32::from_le_bytes(length) as usize];
        output.read_exact(&mut body).unwrap();
        let request = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
        if request != 0 {
            let mut message = String::new();
            if body[4] == 0 {
                message = String::from_utf8(body[9..body.len() - 1].to_vec()).unwrap();
                assert_eq!(body.last(), Some(&reason_of(&message)), "{message}");
            }
            replies.push((request, body[4], message));
        }
    }
    replies
}

#[test]
fn slow_requests_let_others_go_first_and_all_get_an_answer() {
    let mut host = Host::start();
    let content = "class A { int value(int a) { return a; } }\n".repeat(100_000);
    let (rows, places) = (2, 3);
    let kinds = |replies: &[(usize, u8, String)]| replies.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>();
    host.open(1, "a.java", &content);
    // The outline comes after what was asked behind it.
    let got =
        ask_all(&mut host, &[(10, 12, 1, vec![]), (11, 4, 1, numbers(&[1, 5, 5])), (12, 4, 1, numbers(&[1, 6, 6]))]);
    assert_eq!(kinds(&got), [(11, rows), (12, rows), (10, places)]);
    // An edit ends it.
    let got = ask_all(&mut host, &[(20, 12, 1, vec![]), (21, 10, 1, number(6).to_vec()), (22, 5, 1, text("x"))]);
    let changed = "the text changed".to_owned();
    assert_eq!(got, [(22, rows, String::new()), (20, 0, changed.clone()), (21, 0, changed)]);
    // So does a later one of its kind, but not one of another kind.
    let got = ask_all(&mut host, &[(30, 12, 1, vec![]), (31, 11, 1, number(7).to_vec()), (32, 12, 1, vec![])]);
    assert_eq!(kinds(&got), [(30, 0), (31, places), (32, places)]);
    assert_eq!(got[0].2, "a later request took its place");
    // Undo that changes nothing leaves it alone.
    host.ask(8, 1, &[]);
    let got = ask_all(&mut host, &[(40, 12, 1, vec![]), (41, 8, 1, vec![])]);
    assert_eq!(kinds(&got), [(41, rows), (40, places)]);
    // Closing answers what waits.
    let got = ask_all(&mut host, &[(50, 12, 1, vec![]), (51, 2, 1, vec![])]);
    assert_eq!(got, [(51, 5, String::new()), (50, 0, "the document was closed".to_owned())]);
}

#[test]
fn what_was_asked_before_the_input_closes_is_answered() {
    let mut host = Host::start();
    host.open(1, "a.java", &"class A { int value(int a) { return a; } }\n".repeat(50_000));
    let body = [&number(9)[..], &[12], &number(1)].concat();
    let mut stdin = host.0.stdin.take().unwrap();
    stdin.write_all(&[&number(body.len())[..], &body].concat()).unwrap();
    drop(stdin);
    let mut rest = Vec::new();
    host.0.stdout.as_mut().unwrap().read_to_end(&mut rest).unwrap();
    assert_eq!((&rest[4..8], rest[8]), (&number(9)[..], 3));
}

#[test]
fn a_file_that_changed_on_disk_is_taken_over() {
    let mut host = Host::start();
    host.open(1, "a.txt", "a\nb");
    host.ask(31, 1, &numbers(&[1, 1, 2, 3, 9]));
    let (kind, reply) = host.ask(36, 1, &text("\u{FEFF}x\r\na\nb\n"));
    assert_eq!((kind, reply[8]), (2, 0), "not modified");
    let content = host.ask(13, 1, &[]).1;
    assert_eq!(content[8..], *"\u{FEFF}x\r\na\nb\n".as_bytes());
    let mut marks = Reply(host.ask(32, 1, &number(1)).1, 0);
    assert_eq!(marks.marks(), [(1, 5, 6, 9, 0)]);
    assert_eq!(host.error(36, 1, &[&number(1)[..], &[0xFF]].concat()), "not UTF-8 text (byte 0)");
    // Only the byte order mark differs from another document with the same text.
    host.open(2, "a.txt", "x\r\na\nb\n");
    assert_eq!(host.ask(34, 1, &[&number(2)[..], &[0]].concat()), (13, [&number(0)[..], &[2]].concat()));
    assert_eq!(host.ask(34, 2, &[&number(1)[..], &[0]].concat()), (13, [&number(0)[..], &[1]].concat()));
}

#[test]
fn a_header_keeps_its_language_while_it_is_edited() {
    let mut host = Host::start();
    let (c, cpp) = ("struct a *new;\n", "class A {\npublic:\n  int new_one();\n};\n");
    let language = |reply: (u8, Vec<u8>)| Reply(reply.1, 0).text();
    let opened = [host.ask(1, 1, &[text("a.h"), text(c)].concat()), host.ask(1, 2, &[text("a.h"), text(cpp)].concat())];
    assert_eq!(opened.map(language), ["C", "C++"]);
    // Whether a document declares what the same text does in a file whose name tells the language.
    let reads_as = |host: &mut Host, document: usize, name: &str| {
        let content = host.ask(13, document, &[]).1[8..].to_vec();
        host.ask(1, 9, &[text(name), number(content.len()).to_vec(), content].concat());
        let same = host.ask(12, 9, &[]) == host.ask(12, document, &[]);
        host.ask(2, 9, &[]);
        same
    };
    host.ask(5, 1, &text(cpp));
    assert!(reads_as(&mut host, 1, "a.c") && !reads_as(&mut host, 1, "a.cpp"));
    host.ask(23, 1, &text(&[cpp, "int b;"].concat()));
    host.ask(8, 1, &[]);
    assert!(reads_as(&mut host, 1, "a.c") && !reads_as(&mut host, 1, "a.cpp"));
    // Reading the file again decides anew.
    host.ask(36, 1, &text(&[cpp, c].concat()));
    assert!(reads_as(&mut host, 1, "a.cpp") && !reads_as(&mut host, 1, "a.c"));
    host.ask(36, 2, &text(&[c, "class\n*b;"].concat()));
    assert!(reads_as(&mut host, 2, "a.c") && !reads_as(&mut host, 2, "a.cpp"));
    // The text from before comes back with its language, and so does the one that was read.
    host.ask(8, 2, &[]);
    assert!(reads_as(&mut host, 2, "a.cpp") && !reads_as(&mut host, 2, "a.c"));
    host.ask(9, 2, &[]);
    assert!(reads_as(&mut host, 2, "a.c") && !reads_as(&mut host, 2, "a.cpp"));
    // A file that comes in parts does the same.
    for (old, new, languages) in [(c, cpp, ["a.c", "a.cpp"]), (cpp, c, ["a.cpp", "a.c"])] {
        host.open(5, "a.h", old);
        let half = new.len() / 2;
        let part = |bytes: &str| text(bytes);
        assert_eq!(host.ask(54, 5, &[&number(new.len())[..], &part(&new[..half])].concat()).0, 5);
        assert_eq!(host.ask(50, 5, &part(&new[half..])).0, 2);
        for (operation, now) in [(8, 1), (9, 0), (8, 1)] {
            assert!(reads_as(&mut host, 5, languages[now]) && !reads_as(&mut host, 5, languages[1 - now]));
            host.ask(operation, 5, &[]);
        }
        host.ask(2, 5, &[]);
    }
    // So does what only the start of a file tells.
    let (script, page) = ("#!/bin/sh\na() { :; }\n", "<?xml version='1.0'?><a>\na() { :; }\n</a>");
    host.open(6, "run", script);
    host.ask(36, 6, &text(page));
    assert!(reads_as(&mut host, 6, "a.xml") && !reads_as(&mut host, 6, "a.sh"));
    host.ask(8, 6, &[]);
    assert!(reads_as(&mut host, 6, "a.sh") && !reads_as(&mut host, 6, "a.xml"));
    // Other names say all.
    host.open(4, "a.rs", "fn a() {}");
    host.ask(36, 4, &text("use a::{b as c, d};"));
    assert!(reads_as(&mut host, 4, "a.rs") && !reads_as(&mut host, 4, "a.cpp"));
    // So it does when the text stays as it is, and an outline half read as another language is none.
    let large = "int value(int a) { return a; }\n".repeat(100_000);
    host.open(3, "a.h", &large);
    host.ask(5, 3, &text(cpp));
    let got = ask_all(&mut host, &[(10, 12, 3, vec![]), (11, 36, 3, text(&[cpp, &large].concat()))]);
    let changed = "the text changed".to_owned();
    assert_eq!(got, [(11, 2, String::new()), (10, 0, changed)]);
}

#[test]
fn a_bracket_far_from_its_partner_is_answered_late_when_asked() {
    let mut host = Host::start();
    let content = format!("{{\n{}}}\n(", "f({a: [1]});\n".repeat(600_000));
    host.open(1, "a.js", &content);
    let far = |at: usize| [&number(at)[..], &[1]].concat();
    let last = content.len() - 3;
    let mut ask = |fields: &[u8]| {
        let (kind, fields) = host.ask(25, 1, fields);
        let number = |at: usize| u32::from_le_bytes(fields[at..at + 4].try_into().unwrap()) as usize;
        (kind, fields[0], number(1), number(5))
    };
    // One that does not ask for more is answered at once.
    assert_eq!(ask(&number(0)), (8, 3, 0, 0));
    assert_eq!(ask(&far(0)), (8, 1, 0, last));
    assert_eq!(ask(&far(last)), (8, 1, last, 0));
    assert_eq!(ask(&far(content.len())), (8, 2, content.len() - 1, 0));
    // Other requests go first, the next move of the caret takes its place, and an edit ends it.
    let (rows, bracket) = (2, 8);
    let got = ask_all(
        &mut host,
        &[
            (10, 25, 1, far(0)),
            (11, 4, 1, numbers(&[1, 5, 5])),
            (12, 25, 1, far(last)),
            (13, 25, 1, number(3).to_vec()),
            (14, 25, 1, far(0)),
            (15, 5, 1, text("x")),
        ],
    );
    let replaced = || "a later request took its place".to_owned();
    let mut kinds: Vec<_> = got.iter().map(|r| (r.0, r.1, r.2.clone())).collect();
    kinds.sort();
    let wanted = [
        (10, 0, replaced()),
        (11, rows, String::new()),
        (12, 0, replaced()),
        (13, bracket, String::new()),
        (14, 0, "the text changed".to_owned()),
        (15, rows, String::new()),
    ];
    assert_eq!(kinds, wanted);
    let place = |request: usize| got.iter().position(|r| r.0 == request).unwrap();
    assert!(place(11) < place(10), "{got:?}");
}

/// A bracket is asked for at every move of the caret, and a search may take long.
#[test]
fn a_bracket_does_not_wait_for_a_search_in_another_document() {
    let mut host = Host::start();
    let code = format!("{{\n{}}}\n", "f({a: [1]});\n".repeat(60_000));
    let words = "some words here zz\n".repeat(200_000);
    // Which document is looked at first is up to chance.
    for (bracket, search) in [(1, 2), (4, 3), (5, 6), (8, 7), (9, 10)] {
        host.open(bracket, "a.js", &code);
        host.open(search, "a.txt", &words);
        let pattern = [&text("(w.*r.*q|h.*e.*q)")[..], &[4]].concat();
        let far = [&number(0)[..], &[1]].concat();
        let got = ask_all(&mut host, &[(10, 18, search, pattern), (11, 25, bracket, far)]);
        assert_eq!(got.iter().map(|reply| (reply.0, reply.1)).collect::<Vec<_>>(), [(11, 8), (10, 3)]);
    }
}
