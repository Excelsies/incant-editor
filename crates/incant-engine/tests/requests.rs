//! What the requests that edit and complete refuse, and how long they hold up others. INCANT_ENGINE names another
//! program to hold to the same behavior.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};

#[path = "support/worked.rs"]
mod worked;

struct Host(Child);

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_le_bytes()
}

fn numbers(values: &[usize]) -> Vec<u8> {
    values.iter().flat_map(|&value| number(value)).collect()
}

fn text(value: &str) -> Vec<u8> {
    [&number(value.len())[..], value.as_bytes()].concat()
}

impl Host {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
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
        assert_eq!(kind, 0, "operation {operation} is refused");
        String::from_utf8(reply[4..reply.len() - 1].to_vec()).unwrap()
    }

    /// The text as it stands, and that the request at hand did or did not touch it.
    fn rescued(&mut self, document: usize) -> String {
        let (kind, reply) = self.ask(21, document, &[]);
        assert_eq!(kind, 4);
        String::from_utf8(reply[8..].to_vec()).unwrap()
    }

    /// Every shorter form of a request gets an error and leaves the text and the selections as they are.
    fn refuses_what_ends_early(&mut self, operation: u8, document: usize, fields: &[u8]) {
        let (before, rows) = (self.rescued(document), self.ask(3, document, &numbers(&[0, 5])));
        for length in 0..fields.len() {
            assert_eq!(self.error(operation, document, &fields[..length]), "the request ends early", "{length}");
        }
        assert_eq!((self.rescued(document), self.ask(3, document, &numbers(&[0, 5]))), (before, rows));
    }

    /// Milliseconds a request takes, the best of a few tries, each after `ready`. On a busy machine the engine waits for
    /// others, which does not count.
    fn time(&mut self, what: &str, operation: u8, document: usize, fields: &[u8], ready: &[(u8, Vec<u8>)]) -> f64 {
        let tries = (0..5).map(|_| {
            for (operation, fields) in ready {
                self.ask(*operation, document, fields);
            }
            let (time, (kind, reply)) =
                worked::time(self, |host| &host.0, |host| host.ask(operation, document, fields));
            assert_ne!(kind, 0, "{what}: {}", String::from_utf8_lossy(&reply));
            time
        });
        let best = tries.min_by(f64::total_cmp).unwrap();
        println!("{what}: {best:.2} ms");
        best
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        // Rows may still come, and the engine waits until somebody reads them.
        std::io::copy(self.0.stdout.as_mut().unwrap(), &mut std::io::sink()).unwrap();
        assert!(self.0.wait().unwrap().success(), "the engine ends cleanly when its input closes");
    }
}

/// Fields of `select` for these anchors and heads.
fn selections(places: impl Iterator<Item = (usize, usize)>) -> Vec<u8> {
    let places: Vec<u8> = places.flat_map(|(anchor, head)| numbers(&[anchor, head])).collect();
    [&number(places.len() / 8)[..], &places].concat()
}

/// Lines of code, 1 MB of them, as an ordinary large file.
fn code() -> String {
    "public int size(Foo foo) { return foo.count + 12; } // end\n".repeat(17_000)
}

/// A limit that leaves room for a busy machine; what is printed is what counts.
const SLOW: f64 = 100.0;

#[test]
fn occurrence_and_go_refuse_what_they_do_not_know() {
    let mut host = Host::start();
    host.open(1, "a.txt", "one one");
    assert_eq!(host.error(37, 1, &[2]), "no such action");
    assert_eq!(host.error(37, 9, &[0]), "no such document");
    host.refuses_what_ends_early(37, 1, &[0]);
    host.refuses_what_ends_early(38, 1, &numbers(&[0, 1]));
}

/// Fields of `change places`.
fn change(old: &str, new: &str, starts: &[usize]) -> Vec<u8> {
    [text(old), text(new), number(starts.len()).to_vec(), numbers(starts)].concat()
}

#[test]
fn changes_of_places_are_refused_as_a_whole() {
    let mut host = Host::start();
    let content = "\u{feff}one two one\r\n";
    host.open(1, "a.txt", content);
    let refused = [
        (change("one", "x", &[0, 4]), "the text at byte 4 is not the one to change"),
        (change("one", "x", &[8, 0, 13]), "the text at byte 13 is not the one to change"),
        (change("one", "x", &[u32::MAX as usize]), "the text at byte 4294967295 is not the one to change"),
        (change("one", "x", &[0, 2]), "the place at byte 2 overlaps the one before it"),
        (change("\r", "x", &[11]), "the text at byte 11 is not the one to change"),
        (change("\0", "x", &[13]), "the text at byte 13 is not the one to change"),
        (change("", "x", &[0]), "there is no text to change"),
        (change("one", "\0", &[0]), "text cannot hold a zero byte"),
    ];
    for (fields, why) in refused {
        assert_eq!(host.error(41, 1, &fields), why);
        assert_eq!(host.error(42, 0, &[fields, text(content)].concat()), why);
    }
    assert_eq!(host.rescued(1), content);
    // The count is larger than the request.
    assert_eq!(host.error(41, 1, &[text("one"), text("x"), numbers(&[2, 0])].concat()), "the request ends early");
    host.refuses_what_ends_early(41, 1, &change("one", "x", &[0, 8]));
    host.refuses_what_ends_early(42, 1, &[change("one", "x", &[0, 8]), text("one two one")].concat());
    let no_file = [change("one", "x", &[]), number(1).to_vec(), vec![0xFF]].concat();
    assert_eq!(host.error(42, 0, &no_file), "not UTF-8 text (byte 0)");
}

#[test]
fn a_place_in_double_quotes_of_sql_is_changed_where_it_is_the_same_name() {
    let mut host = Host::start();
    let source = "create table a (total int, \"Total\" int); select a.\"TOTAL\"";
    host.open(1, "a.sql", source);
    let starts = [16, source.rfind("TOTAL").unwrap()];
    let (fits, other) = (change("TOTAL", "sum", &starts), change("TOTAL", "sum", &[starts[0], 28, starts[1]]));
    let closed = |fields: &[u8]| [fields, &text(source), &text("a.sql")].concat();
    let refused = "the text at byte 28 is not the one to change";
    assert_eq!(host.error(41, 1, &other), refused);
    assert_eq!(host.error(42, 0, &closed(&other)), refused);
    let changed = "create table a (sum int, \"Total\" int); select a.\"sum\"";
    assert_eq!(host.ask(42, 0, &closed(&fits)), (4, [number(0).to_vec(), text(changed)].concat()));
    assert_eq!(host.ask(41, 1, &fits).0, 2);
    assert_eq!(host.rescued(1), changed);

    // Nothing shows that names stand there.
    let source = "select total, \"TOTAL\"";
    host.open(2, "a.sql", source);
    let fields = change("total", "sum", &[7, 15]);
    let refused = "the text at byte 15 is not the one to change";
    assert_eq!(host.error(41, 2, &fields), refused);
    assert_eq!(host.error(42, 0, &[&fields[..], &text(source), &text("a.sql")].concat()), refused);
}

#[test]
fn places_in_any_case_are_changed_where_names_have_any() {
    let mut host = Host::start();
    let script = "function Get-Size($Path) { $PATH }\nget-size $path";
    let changed = "function Get-Area($Path) { $PATH }\nGet-Area $path";
    let starts = [9, 35];
    let refused = "the text at byte 9 is not the one to change";
    for (document, file, is_open) in [(1, "a.ps1", true), (2, "a.PSM1", true), (3, "a.sh", false), (4, "", false)] {
        host.open(document, file, script);
        let fields = change("GET-SIZE", "Get-Area", &starts);
        let closed = [&fields[..], &text(script), &text(file)].concat();
        if is_open {
            // What `uses` gives fits.
            let (kind, reply) = host.ask(11, document, &number(10));
            let place = |at: usize| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap()) as usize;
            assert_eq!((kind, reply[0]), (3, 1));
            let first = 1 + 4 + place(1);
            assert_eq!((place(first), place(first + 4)), (2, 9));
            assert_eq!(host.ask(41, document, &fields).0, 2);
            assert_eq!(host.rescued(document), changed);
            assert_eq!(host.ask(42, 0, &closed), (4, [number(0).to_vec(), text(changed)].concat()));
        } else {
            assert_eq!(host.error(41, document, &fields), refused);
            assert_eq!(host.error(42, 0, &closed), refused);
        }
        // Without a file's name, and with other letters.
        assert_eq!(host.error(42, 0, &[&fields[..], &text(script)].concat()), refused);
        let other = [change("Get-Sizé", "x", &starts), text(script), text(file)].concat();
        assert_eq!(host.error(42, 0, &other), refused);
    }
    // The first line of a file may say its language too, and in a document each line has its own.
    let run = format!("#!/usr/bin/env pwsh\n{script}");
    let pages = ["a\n\n```powershell\nGet-Size\n```\n", "> ```pwsh\n> Get-Size\n> ```\n"];
    for (file, content) in [("run", run.as_str()), ("a.md", pages[0]), ("a.md", pages[1])] {
        let starts: Vec<_> = content.to_lowercase().match_indices("get-size").map(|(at, _)| at).collect();
        let fields = change("GET-SIZE", "Get-Area", &starts);
        let wanted = content.replace("Get-Size", "Get-Area").replace("get-size", "Get-Area");
        host.open(9, file, content);
        assert_eq!(host.ask(41, 9, &fields).0, 2, "{content}");
        assert_eq!(host.rescued(9), wanted);
        let closed = [&fields[..], &text(content), &text(file)].concat();
        assert_eq!(host.ask(42, 0, &closed), (4, [number(0).to_vec(), text(&wanted)].concat()));
        host.ask(2, 9, &[]);
        assert_eq!(host.ask(42, 0, &[&fields[..], &text(content)].concat()).0, 0);
    }
    let page = "```sh\nget-size\n```\n> ```ps1\n> a\nget-size\n```ps1\nget-size\n```\nget-size\n";
    host.open(9, "a.md", page);
    let at = |nth: usize| page.match_indices("get-size").nth(nth).unwrap().0;
    let is_changed = [0, 1, 2, 3].map(|nth| {
        let fields = [change("Get-Size", "b", &[at(nth)]), text(page), text("a.md")].concat();
        host.ask(42, 0, &fields).0 == 4
    });
    assert_eq!(is_changed, [false, false, true, false]);
    let refused = format!("the text at byte {} is not the one to change", at(3));
    assert_eq!(host.error(41, 9, &change("Get-Size", "b", &[at(2), at(3)])), refused);
}

#[test]
fn a_file_that_is_not_open_is_rewritten_and_every_other_byte_stays() {
    let mut host = Host::start();
    let content = "\u{feff}one\r\ntwo\none\r\n\r";
    let (kind, reply) = host.ask(42, 99, &[change("one", "1\n1", &[9, 0]), text(content)].concat());
    assert_eq!((kind, &reply[..4]), (4, &number(0)[..]));
    assert_eq!(reply[4..], text("\u{feff}1\r\n1\r\ntwo\n1\r\n1\r\n\r"));
    // No document came to be.
    assert_eq!(host.error(13, 99, &[]), "no such document");
}

#[test]
fn changing_places_holds_up_nobody() {
    let mut host = Host::start();
    let content = code();
    host.open(1, "A.java", &content);
    let starts: Vec<_> = content.match_indices("foo").map(|(at, _)| at).collect();
    let fields = change("foo", "other", &starts);
    // The first time changes, and the undo before each later one brings the text back.
    assert!(host.time("change 34,000 places", 41, 1, &fields, &[(8, vec![])]) < SLOW);
    assert!(host.time("rewrite 34,000 places", 42, 0, &[fields, text(&content)].concat(), &[(8, vec![])]) < SLOW);
    let line = "a ".repeat(500_000);
    host.open(2, "a.txt", &line);
    let fields = change("a", "bb", &(0..10_000).map(|i| i * 100).collect::<Vec<_>>());
    assert!(host.time("change 10,000 places in one long line", 41, 2, &fields, &[(8, vec![])]) < SLOW);
}

#[test]
fn lines_are_taken_only_from_another_document_that_has_them() {
    let mut host = Host::start();
    host.open(1, "a.txt", "a\nb\n");
    host.open(2, "a.txt", "c\nd");
    let most = u32::MAX as usize;
    let refused = [
        ([9, 0, 1, 0, 1], "no such document"),
        ([1, 0, 1, 0, 1], "a document takes no lines from itself"),
        ([2, 1, 2, 0, 1], "no such lines"),
        ([2, 3, 0, 0, 1], "no such lines"),
        ([2, 0, 1, 4, 0], "no such lines"),
        ([2, 0, 1, 1, 3], "no such lines"),
        ([2, most, most, 0, 0], "no such lines"),
        ([2, 0, 0, most, most], "no such lines"),
    ];
    for (fields, why) in refused {
        assert_eq!(host.error(43, 1, &numbers(&fields)), why);
    }
    assert_eq!(host.error(43, 9, &numbers(&[1, 0, 1, 0, 1])), "no such document");
    host.refuses_what_ends_early(43, 1, &numbers(&[2, 0, 1, 0, 1]));
    assert_eq!((host.rescued(1), host.rescued(2)), ("a\nb\n".to_owned(), "c\nd".to_owned()));
    // The last line comes without a break when it stays the last, and behind nothing it is all of the text.
    let after = [
        ([2, 1, 1, 1, 1], "a\nd"),
        ([2, 1, 1, 1, 1], "a\nd"),
        ([2, 0, 1, 2, 0], "a\nd\nc\n"),
        ([2, 0, 0, 0, 3], ""),
        ([2, 1, 1, 0, 0], "d"),
    ];
    for (fields, text) in after {
        assert_eq!(host.ask(43, 1, &numbers(&fields)).0, 2);
        assert_eq!(host.rescued(1), text, "{fields:?}");
    }
}

#[test]
fn taking_lines_holds_up_nobody() {
    let mut host = Host::start();
    let content = code();
    host.open(1, "A.java", &content);
    host.open(2, "A.java", &content.replace("count", "size"));
    let one = numbers(&[2, 8000, 3, 8000, 2]);
    assert!(host.time("take 3 lines", 43, 1, &one, &[(8, vec![])]) < SLOW);
    let all = numbers(&[2, 0, 17_000, 0, 17_000]);
    host.ask(43, 1, &all);
    assert!(host.time("take 17,000 lines that all differ", 43, 1, &all, &[(8, vec![])]) < 5.0 * SLOW);
    let cursors = selections((0..10_000).map(|i| (i * 59, i * 59)));
    let time = host.time("take them below 10,000 cursors", 43, 1, &all, &[(8, vec![]), (4, cursors)]);
    assert!(time < 20.0 * SLOW);
    let line = "a ".repeat(500_000);
    host.open(3, "a.txt", &line);
    host.open(4, "a.txt", &line.replace('a', "b"));
    assert!(host.time("take one long line", 43, 3, &numbers(&[4, 0, 1, 0, 1]), &[(8, vec![])]) < SLOW);
}

#[test]
fn complete_and_put_name_refuse_what_cannot_be() {
    let mut host = Host::start();
    host.open(1, "a.js", "let name; na");
    assert_eq!(host.error(39, 1, &number(13)), "no such position");
    assert_eq!(host.error(39, 9, &number(0)), "no such document");
    assert_eq!(host.error(40, 1, &text("a\0")), "text cannot hold a zero byte");
    host.refuses_what_ends_early(39, 1, &number(12));
    host.refuses_what_ends_early(40, 1, &text("name"));
    // Ten thousand cursors with 10 kB each are more than one step may add.
    host.open(2, "a.txt", &"a\n".repeat(10_000));
    host.ask(4, 2, &selections((0..10_000).map(|i| (i * 2 + 1, i * 2 + 1))));
    assert_eq!(host.error(40, 2, &text(&"x".repeat(10_000))), "the document would grow too large");
}

#[test]
fn at_most_fifty_names_are_given_and_the_nearest_ones() {
    let mut host = Host::start();
    let names = |numbers: std::ops::Range<usize>| numbers.map(|i| format!("name{i}();\n")).collect::<String>();
    let content = names(100..200) + "na\n" + &names(200..300);
    host.open(1, "a.js", &content);
    let (kind, reply) = host.ask(39, 1, &number(content.find("na\n").unwrap() + 2));
    assert_eq!((kind, &reply[8..12]), (15, &number(50)[..]));
    let given: Vec<_> = reply[12..].split(|&b| b == b'n').skip(1).map(|name| name[3..6].to_vec()).collect();
    // One below, one above, and so on.
    let near = (0..25).flat_map(|i| [200 + i, 199 - i]).map(|i| i.to_string().into_bytes());
    let (mut given, mut near) = (given, near.collect::<Vec<_>>());
    given.sort();
    near.sort();
    assert_eq!(given, near);
}

#[test]
fn a_name_that_nobody_types_is_not_completed() {
    let mut host = Host::start();
    let long = "a".repeat(1000);
    for (i, unit) in ["a", "a_", "ä"].into_iter().enumerate() {
        // The longest part of a name, and one that is longer.
        let own = unit.repeat(1000 / unit.len());
        host.open(i, "a.js", &format!("{own}\nx{own}\n{own}b {own}\n"));
        let names = |host: &mut Host, at: usize| {
            let (kind, reply) = host.ask(39, i, &number(at));
            assert_eq!(kind, 15);
            (reply[..8].to_vec(), reply[8])
        };
        assert_eq!(names(&mut host, own.len()), (numbers(&[0, own.len()]), 1));
        let end = 2 * own.len() + 2;
        assert_eq!(names(&mut host, end), (numbers(&[end, end]), 0));
        host.ask(4, i, &selections([(end, end)].into_iter()));
        host.ask(40, i, &text("n"));
        assert_eq!(host.rescued(i), format!("{own}\nx{own}n\n{own}b {own}\n"));
    }
    // The same where the name is no token.
    host.open(5, "a.js", &format!("// {long}\n// {long} {long}b"));
    assert_eq!(host.ask(39, 5, &number(1003)).1, [numbers(&[3, 1003, 1]), text(&long), vec![0]].concat());
    host.open(6, "a.js", &format!("// a{long}\n// a{long} a{long}b"));
    assert_eq!(host.ask(39, 6, &number(1004)).1, numbers(&[1004, 1004, 0]));
}

#[test]
fn completing_holds_up_nobody() {
    let mut host = Host::start();
    let middle = |content: &str, part: &str| {
        let at = content[..content.len() / 2].rfind('\n').map_or(content.len() / 2, |at| at + 1);
        (format!("{}{part}\n{}", &content[..at], &content[at..]), at + part.len())
    };
    let words = |count: usize| (0..count).map(|i| format!("w{i} ")).collect::<String>();
    let contents = [
        ("few names in 1 MB of code", code(), "f"),
        ("no such name", code(), "zq"),
        ("only in comments", "// count\n".repeat(110_000), "cou"),
        ("the start of a name in every line", "xa = 1; // xb\n".repeat(70_000), "x"),
        ("all names, and few of them", "a = b;\n".repeat(140_000), ""),
        ("empty lines", "\n".repeat(1_000_000), "a"),
        ("many names in one long line", words(150_000), "w"),
        ("no name in one long line", "a ".repeat(500_000), "zq"),
        ("in many long lines", (words(15_000) + "\n").repeat(12), "zq"),
        ("parts of one long word", "ab".repeat(500_000), "ab"),
        ("a long part and empty lines", "\n".repeat(1_000_000), &"a".repeat(1000)),
        ("a long part and lines nearly as long", ("a".repeat(999) + "\n").repeat(1_000), &"a".repeat(1000)),
        ("a part too long and empty lines", "\n".repeat(1_000_000), &"a".repeat(100_000)),
    ];
    for (i, (what, content, part)) in contents.into_iter().enumerate() {
        let (content, at) = middle(&content, part);
        host.open(i, "a.js", &content);
        host.ask(3, i, &numbers(&[content[..at].matches('\n').count(), 60]));
        assert!(host.time(&format!("complete, {what}"), 39, i, &number(at), &[]) < SLOW);
    }
    for (i, mark) in ["(", "[", "<", "<a ", "[a", "&", "|", "{{"].into_iter().enumerate() {
        let line = mark.repeat(99_000 / mark.len());
        host.open(60 + i, "a.md", &format!("{line}a\n{line}\n{line}\n"));
        let at = number(line.len() + 1);
        assert!(host.time(&format!("complete behind many {mark}"), 39, 60 + i, &at, &[]) < SLOW);
    }
    host.open(50, "A.java", &code());
    let cursors = selections((0..10_000).map(|i| (i * 59 + 15, i * 59 + 15)));
    let ready = [(8, vec![]), (4, cursors)];
    assert!(host.time("put a name at 10,000 cursors", 40, 50, &text("total"), &ready) < 5.0 * SLOW);
    host.open(51, "a.js", &"ab ".repeat(330_000));
    let cursors = selections((0..10_000).map(|i| (i * 99 + 2, i * 99 + 2)));
    let ready = [(8, vec![]), (4, cursors)];
    assert!(host.time("and in one long line", 40, 51, &text("total"), &ready) < 5.0 * SLOW);
}

#[test]
fn tidying_holds_up_nobody_and_knows_strings_that_start_far_above() {
    let mut host = Host::start();
    host.open(1, "a.js", "let a; ");
    host.refuses_what_ends_early(44, 1, &[1]);
    assert_eq!(host.error(44, 9, &[1]), "no such document");
    // Nothing read this far before the request.
    let string = "a = `\n".to_owned() + &"b\n".repeat(200_000) + "b  \n`;  \n";
    host.open(2, "a.js", &string);
    assert_eq!(host.ask(44, 2, &[3]).0, 2);
    assert_eq!(host.rescued(2), string.replace(";  ", ";"));
    let line = "a ".repeat(500_000) + " ";
    let contents = [
        ("code without blanks at line ends", code()),
        ("blanks at every line end", code().replace('\n', " \n")),
        ("short lines with blanks", "a \n".repeat(330_000)),
        ("blank lines only", " \n".repeat(500_000)),
        ("one long line", line),
        ("a line of blanks", " ".repeat(1_000_000)),
        ("a string", string),
    ];
    for (i, (what, content)) in contents.into_iter().enumerate() {
        host.open(10 + i, "A.java", &content);
        host.ask(44, 10 + i, &[3]);
        assert!(host.time(&format!("tidy, {what}"), 44, 10 + i, &[3], &[(8, vec![])]) < 5.0 * SLOW);
    }
}

/// Fields of `configure` for one file.
fn settings(path: &str, content: &str) -> Vec<u8> {
    [&number(1)[..], &text(path), &text(content)].concat()
}

#[test]
fn settings_that_cannot_be_read_change_nothing() {
    let mut host = Host::start();
    host.open(1, "a.txt", "a\n");
    assert_eq!(host.ask(45, 1, &settings("a.txt", "[*]\nindent_size=3\nend_of_line=crlf")).0, 16);
    let good = settings("a.txt", "[*]\nindent_size=2\nend_of_line=lf");
    host.refuses_what_ends_early(45, 1, &good);
    assert_eq!(host.error(45, 9, &good), "no such document");
    let mut many = good.clone();
    many[..4].copy_from_slice(&[255; 4]);
    assert_eq!(host.error(45, 1, &many), "the request ends early");
    let mut long = settings("a.txt", "");
    long[4..8].copy_from_slice(&[255; 4]);
    assert_eq!(host.error(45, 1, &long), "the request ends early");
    let too_large = "the project's settings are too large";
    assert_eq!(host.error(45, 1, &settings(&"a".repeat(5000), "[*]")), too_large);
    assert_eq!(host.error(45, 1, &settings("a.txt", &"#\n".repeat(200_000))), too_large);
    // Many names that could match a long path in any way.
    let stars = "[*a*a*a*a*a*a*a*a*b]\n".repeat(12_000);
    assert_eq!(host.error(45, 1, &settings(&"a".repeat(4000), &stars)), too_large);
    // So could these, but there are too many to split into their parts.
    assert_eq!(host.error(45, 1, &settings("b", &"[*.{java,kt,c,h}]\n".repeat(14_000))), too_large);
    assert_eq!(host.error(45, 1, &settings(&"a".repeat(4000), &"[]\n".repeat(80_000))), too_large);
    let many = [&number(1001)[..], &[text("a.txt"), text("")].concat().repeat(1001)].concat();
    assert_eq!(host.error(45, 1, &many), too_large);
    assert_eq!(host.error(45, 1, &many[..many.len() - 1]), "the request ends early");
    // The first settings still hold.
    host.ask(4, 1, &selections([(1, 1)].into_iter()));
    host.ask(6, 1, &[]);
    host.ask(19, 1, &[0]);
    assert_eq!(host.rescued(1), "a\r\n   \n");
    // Also when the file is read again, and until there are none.
    for (files, after) in [(None, "\r\nb\n"), (Some(number(0)), "\nb\n")] {
        files.map(|none| host.ask(45, 1, &none));
        assert_eq!(host.ask(36, 1, &text("b\n")).0, 2);
        host.ask(4, 1, &selections([(0, 0)].into_iter()));
        host.ask(6, 1, &[]);
        assert_eq!(host.rescued(1), after);
    }
    let marked = host.ask(45, 1, &settings("a.txt", "\u{FEFF}[*]\nindent_size=7"));
    assert_eq!((marked.0, marked.1[1]), (16, 7));
    // The names say all that they can, and none is too long for a file that a system can hold.
    let name = "a".repeat(1024);
    let (kind, reply) = host.ask(45, 1, &settings(&name, &format!("[{name}]\nindent_size=7")));
    assert_eq!((kind, reply[1]), (16, 7));
    // Not all files are UTF-8, and the engine reads what it can.
    let latin = [&number(1)[..], &text("a"), &number(18), b"#\xE9\n[*]\ntab_width=9"].concat();
    let (kind, reply) = host.ask(45, 1, &latin);
    assert_eq!((kind, reply[5]), (16, 9));
}

#[test]
fn configuring_holds_up_nobody() {
    let mut host = Host::start();
    host.open(1, "a.txt", "");
    let long = "a".repeat(4000);
    let contents = [
        ("a common file", "src/main/java/Foo.java", "[*.{java,kt}]\nindent_size = 4\n[**/*.md]\n".repeat(20)),
        ("many stars", &long, format!("[{}b]", "*a".repeat(500))),
        ("many pairs of stars", &long, format!("[{}b]", "**a".repeat(500))),
        ("brackets in brackets", &long, format!("[{}a{}]", "{".repeat(600), ",b}".repeat(600))),
        ("one of many after another", &long, format!("[{}b]", "{a,aa}".repeat(400))),
        ("numbers", &"1".repeat(4000), format!("[{}b]", "{1..99999}".repeat(100))),
        ("brackets without partners", "src/main/java/Foo.java", "[[[[{{{{\\\\]\n".repeat(8_000)),
        ("names without letters", &long, "[]\n".repeat(2_300)),
        ("empty lines", &long, "\n".repeat(256 * 1024)),
        ("sets", &long, format!("[{}b]", "*[!b-z]".repeat(500))),
        ("100 kB of names", "src/main/java/Foo.java", "[*.{java,kt,c,h}]\n".repeat(6_000)),
    ];
    for (what, path, content) in contents {
        assert!(host.time(&format!("configure, {what}"), 45, 1, &settings(path, &content), &[]) < SLOW);
    }
}

#[test]
fn occurrence_and_go_hold_up_nobody() {
    let mut host = Host::start();
    host.open(1, "A.java", &code());
    let one = selections([(0, 6)].into_iter());
    assert!(host.time("the next occurrence", 37, 1, &[0], &[(4, one)]) < SLOW);
    let all = selections((0..17_000).map(|i| (i * 59, i * 59 + 6)));
    assert!(host.time("no occurrence left of 17,000", 37, 1, &[0], &[(4, all)]) < SLOW);
    host.open(2, "a.txt", &("ab".to_owned() + &"a ".repeat(500_000)));
    let one = selections([(0, 2)].into_iter());
    assert!(host.time("no occurrence in one long line", 37, 2, &[0], &[(4, one)]) < SLOW);
    assert!(host.time("the end of a long line", 38, 2, &numbers(&[0, usize::MAX]), &[]) < SLOW);
}

#[test]
fn editing_many_lines_holds_up_nobody() {
    let mut host = Host::start();
    // Many lines in each piece of the text, which must not be gone through again for each of them.
    let content = "a\r\n".repeat(100_000);
    host.open(1, "a.js", &content);
    let lines = selections([(0, content.len() - 6)].into_iter());
    let ready = [(8, vec![]), (4, lines)];
    host.ask(4, 1, &ready[1].1);
    for (what, action) in [("outdent", 1), ("move up", 3), ("move down", 4), ("duplicate", 5), ("delete", 6)] {
        assert!(host.time(&format!("{what} 100,000 lines"), 19, 1, &[action], &ready) < SLOW);
    }
}

#[test]
fn a_long_name_is_looked_for_in_what_is_no_utf_8() {
    let mut host = Host::start();
    let (name, large) = ("a".repeat(30_000), 1 << 20);
    let mut content = (name[1..].to_owned() + ";").repeat(large / name.len()).into_bytes();
    content.push(0xFF);
    for file in ["a.ps1", "a.go"] {
        let fields = [text(&name), text(file), number(content.len()).to_vec(), content.clone()].concat();
        assert!(host.time(&format!("scan {file} for a long name"), 20, 0, &fields, &[]) < SLOW);
    }
}
