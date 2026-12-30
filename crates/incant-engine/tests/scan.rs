//! Finding uses in files that are not open. INCANT_ENGINE names another program to hold to the same behavior.

use std::io::{Read, Write};
use std::process::{Command, Stdio};

fn string(value: &[u8]) -> Vec<u8> {
    [&(value.len() as u32).to_le_bytes()[..], value].concat()
}

/// Sends every file at once and gives each reply after its request number.
fn scan(name: &str, files: &[(&str, &[u8])]) -> Vec<Vec<u8>> {
    let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
    let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
    let mut engine = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut input = engine.stdin.take().unwrap();
    for (file, content) in files {
        let fields = [string(name.as_bytes()), string(file.as_bytes()), string(content)].concat();
        let body = [&1u32.to_le_bytes()[..], &[20], &0u32.to_le_bytes(), &fields].concat();
        input.write_all(&string(&body)).unwrap();
    }
    drop(input);
    let (mut output, mut replies) = (Vec::new(), Vec::new());
    engine.stdout.take().unwrap().read_to_end(&mut output).unwrap();
    assert!(engine.wait().unwrap().success());
    let mut rest = &output[..];
    while !rest.is_empty() {
        let length = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        replies.push(rest[8..4 + length].to_vec());
        rest = &rest[4 + length..];
    }
    replies
}

/// Line and kind of every place.
fn places(reply: &[u8]) -> Vec<(u32, u8)> {
    let number = |at: usize| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap());
    assert_eq!(reply[..2], [3, 1]);
    let mut at = 6 + number(2) as usize;
    let count = number(at);
    at += 4;
    let read = (0..count).map(|_| {
        let place = (number(at + 8), reply[at + 16]);
        at += 21 + number(at + 17) as usize;
        place
    });
    let read = read.collect();
    assert_eq!(at, reply.len());
    read
}

#[test]
fn declarations_and_uses_are_told_apart_and_text_is_left_out() {
    let java = b"class A {\n  int total() { return 1; } // total\n  String s = \"total\" + total() + subtotal;\n}";
    let python = b"from a import total\nprint(total)\n";
    let replies = scan("total", &[("A.java", java), ("b.py", python), ("c.py", b"totals = 1"), ("d.md", b"total")]);
    let found: Vec<_> = replies.iter().map(|r| places(r)).collect();
    assert_eq!(found, [vec![(1, 2), (2, 255)], vec![(0, 6), (1, 255)], vec![], vec![]]);
}

#[test]
fn a_script_is_read_in_the_language_of_its_first_line() {
    let script = b"#!/usr/bin/env python3\ndef total(): pass # total\n";
    assert_eq!(places(&scan("total", &[("bin/run", script)])[0]), [(1, 2)]);
}

#[test]
fn markup_is_searched_as_what_it_starts_with() {
    let of = |name: &str, content: &str| scan("total", &[(name, content.as_bytes())]).remove(0);
    let page = "<html><script>let total = 1 // total\n</script>";
    assert_eq!([places(&of("a.old", page)), places(&of("a", &page[6..]))], [vec![(0, 255)], vec![(0, 255); 2]]);
    let xml = "<?xml version='1.0'?><total a='total'/><!-- total -->";
    assert_eq!(places(&of("a.old", xml)), places(&of("a.xml", xml)));
}

/// A byte order mark is not a part of the line, of which only so much is looked at.
#[test]
fn a_mark_does_not_change_the_language() {
    let script = |mark: &str, length: usize| {
        let line = format!("#!{}/python3\n", "/".repeat(length - 10));
        format!("{mark}{line}def foo(): pass\n# foo\nfoo()\n").into_bytes()
    };
    for (mark, length) in [("", 255), ("\u{FEFF}", 254), ("\u{FEFF}", 255), ("\u{FEFF}\u{FEFF}", 251)] {
        let found = scan("foo", &[("run", &script(mark, length))]);
        assert_eq!(places(&found[0]), [(1, 2), (3, 255)], "{length} bytes behind {mark:?}");
    }
}

#[test]
fn a_header_is_searched_as_what_it_holds() {
    let (c, cpp) = ("struct a { int new; };\nint b = c->new;\n", "class a { int b = new int; };\n");
    let found = scan("new", &[("a.h", c.as_bytes()), ("b.h", cpp.as_bytes())]);
    assert_eq!([places(&found[0]), places(&found[1])], [vec![(0, 5), (1, 255)], vec![]]);
}

#[test]
fn a_file_that_is_not_text_is_an_error_and_the_next_is_read() {
    // UTF-8 and older text in one, a zero, and a byte that no text has.
    let files: [&[u8]; 4] = [b"a = 10\0", "é a\0".as_bytes(), b"a \x01\xFF", b"a = 1"];
    let replies = scan("a", &files.map(|content| ("a.py", content)));
    assert_eq!([0, 1, 2].map(|i| replies[i][0]), [0, 0, 0]);
    assert_eq!(places(&replies[3]), [(0, 3)]);
}

#[test]
fn a_file_without_the_name_does_not_have_to_be_text() {
    let replies = scan("total", &[("a.py", b"tota \x01\xFF l"), ("b.py", b"total \x01\xFF")]);
    assert_eq!(places(&replies[0]), []);
    assert_eq!(replies[1][0], 0);
}

/// Start, end and text of the first place.
fn first(reply: &[u8]) -> (u32, u32, String) {
    let number = |at: usize| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap());
    let at = 10 + number(2) as usize;
    let line = &reply[at + 21..at + 21 + number(at + 17) as usize];
    (number(at), number(at + 4), String::from_utf8(line.to_vec()).unwrap())
}

#[test]
fn older_texts_are_searched_as_they_open() {
    let latin = b"# Stra\xDFe und Gr\xF6\xDFe f\xFCr alle\r\ntotal = 1 # \xFC\r\n";
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let script = wide("\u{FEFF}#!/usr/bin/env python3\ntotal = 1 # total\n");
    let files = [("a.py", &latin[..]), ("run", &script), ("b.py", "\u{FEFF}total = 1".as_bytes())];
    let replies = scan("total", &files);
    replies.iter().for_each(|reply| assert_eq!(places(reply).len(), 1));
    // Places are those of the text in UTF-8, without a byte order mark.
    let start = "# Straße und Größe für alle\r\n".len() as u32;
    assert_eq!(first(&replies[0]), (start, start + 5, "total = 1 # ü".to_owned()));
    assert_eq!(first(&replies[1]), (23, 28, "total = 1 # total".to_owned()));
    assert_eq!(first(&replies[2]), (0, 5, "total = 1".to_owned()));
    // A name that is not ASCII has other bytes in each encoding.
    let names = b"gr\xF6\xDFe = 1 # Stra\xDFe und Gr\xF6\xDFe f\xFCr alle\n";
    assert_eq!(places(&scan("größe", &[("a.py", names)])[0]), [(0, 3)]);
    // Those of the encoding that a file names are its own, whatever they look like.
    let names = b"# coding: koi8-r\ngr\xF6\xDFe = 1 # Stra\xDFe und Gr\xF6\xDFe f\xFCr alle\n";
    let found = scan("größe", &[("a.py", names)]).remove(0);
    assert_eq!((places(&found), places(&scan("grЖъe", &[("a.py", names)])[0])), (vec![], vec![(1, 3)]));
}

/// The start and kind of each place in a reply, and what follows them.
type Reply = (Vec<(u32, u8)>, Vec<u8>);

/// Sends requests with a document open and gives the reply to each, none for an error.
fn ask(file: &str, content: &str, requests: &[(u8, Vec<u8>)]) -> Vec<Option<Reply>> {
    let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
    let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
    let mut engine = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut input = engine.stdin.take().unwrap();
    let frame = |request: usize, operation: u8, fields: &[u8]| {
        string(&[&(request as u32).to_le_bytes()[..], &[operation], &1u32.to_le_bytes(), fields].concat())
    };
    let mut frames = frame(1000, 1, &[string(file.as_bytes()), string(content.as_bytes())].concat());
    requests.iter().enumerate().for_each(|(i, (operation, fields))| frames.extend(frame(i, *operation, fields)));
    // Large replies have to be read while requests are still written.
    let writing = std::thread::spawn(move || input.write_all(&frames).unwrap());
    let mut output = Vec::new();
    engine.stdout.take().unwrap().read_to_end(&mut output).unwrap();
    writing.join().unwrap();
    assert!(engine.wait().unwrap().success());
    let (mut rest, mut found) = (&output[..], vec![None; requests.len()]);
    while !rest.is_empty() {
        let number = |at: usize| u32::from_le_bytes(rest[at..at + 4].try_into().unwrap()) as usize;
        let (length, request) = (number(0), number(4));
        if let Some(found) = found.get_mut(request) {
            *found = (rest[8] == 3).then(|| {
                let mut at = 14 + number(10);
                let count = number(at);
                at += 4;
                let mut places = Vec::new();
                for _ in 0..count {
                    places.push((number(at) as u32, rest[at + 16]));
                    at += 21 + number(at + 17);
                }
                (places, rest[at..4 + length].to_vec())
            });
        }
        rest = &rest[4 + length..];
    }
    found
}

/// More than one reply holds: a host asks again from behind the last place.
#[test]
fn very_many_places_come_in_several_replies() {
    let number = |n: u32| n.to_le_bytes().to_vec();
    for (count, last) in [(9_999u32, 0), (10_000, 0), (10_001, 1), (25_000, 1)] {
        // Each line declares the name, so that all operations give the same places.
        let text = "let abc;\n".repeat(count as usize);
        let file = [string(b"abc"), string(b"a.ts"), string(text.as_bytes())].concat();
        // The position is in a name that is declared there, for which `follow` gives the uses.
        for (operation, fields) in [(20, file), (10, number(4)), (11, number(4)), (12, Vec::new())] {
            let from = |from: u32| (operation, [&fields[..], &number(from)].concat());
            let requests = [(operation, fields.clone()), from(0), from(4), from(5), from(90_000)];
            // One after another, as a later one takes the place of one that waits.
            let replies = requests.map(|request| ask("a.ts", &text, &[request]).remove(0).unwrap()).into_iter();
            let start = |(places, more): Reply| (places.iter().map(|place| place.0).collect::<Vec<_>>(), more);
            let replies: Vec<_> = replies.map(start).collect();
            let all: Vec<u32> = (0..count).map(|i| i * 9 + 4).collect();
            let first = &all[..count.min(10_000) as usize];
            let of = |at: usize| (&replies[at].0[..], &replies[at].1[..]);
            assert_eq!(of(0), (first, &[][..]), "operation {operation}: a host that does not ask is told nothing new");
            assert_eq!(of(1), (first, &[last][..]), "operation {operation}, {count} places");
            assert_eq!(of(2), of(1), "operation {operation}: the first place is one from its start on");
            let next = &all[1..count.min(10_001) as usize];
            assert_eq!(
                of(3),
                (next, &[u8::from(count > 10_001)][..]),
                "operation {operation}, {count} from the second"
            );
            let rest = &all[all.len().min(10_000)..count.min(20_000) as usize];
            assert_eq!(of(4), (rest, &[u8::from(count > 20_000)][..]), "operation {operation}, {count} from the next");
        }
    }
}

#[test]
fn declarations_that_are_followed_start_where_a_host_says() {
    let follow =
        |from: u32| ask("a.ts", "let abc;\nabc;\n", &[(10, [9u32, from].map(u32::to_le_bytes).concat())]).remove(0);
    assert_eq!(follow(0), Some((vec![(4, 3)], vec![0])));
    assert_eq!(follow(5), Some((vec![], vec![0])));
}

#[test]
fn a_later_reply_knows_what_is_declared() {
    let text = "abc();\n".repeat(10_000) + "let abc;\nabc();\n";
    let fields = |from: &[u8]| [&string(b"abc"), &string(b"a.ts"), &string(text.as_bytes()), from].concat();
    let replies = ask("a.ts", "", &[(20, fields(&70_000u32.to_le_bytes())), (20, fields(&[0, 0]))]);
    assert_eq!(replies, [Some((vec![(70_004, 3), (70_009, 255)], vec![0])), None], "and a cut place is refused");
}

#[test]
fn a_long_line_is_told_by_its_start() {
    let line = "x".repeat(399) + "é total\r\n";
    let replies = scan("total", &[("a.py", line.as_bytes()), ("b.py", b"total\r")]);
    assert_eq!(first(&replies[0]), (402, 407, "x".repeat(399)));
    assert_eq!(first(&replies[1]).2, "total\r");
}

#[test]
fn an_empty_name_is_used_nowhere() {
    let replies = scan("", &[("a.py", b"a = 1"), ("a.py", b"\xFF = 1"), ("a.py", b"\x01\0\x02\xFF")]);
    replies.iter().for_each(|reply| assert_eq!(places(reply), []));
}

#[test]
fn names_in_any_case_are_found_in_what_is_no_utf_8_too() {
    let script = b"function Get-Size { '\xE9' }\nget-size";
    let replies = scan("GET-SIZE", &[("a.ps1", script), ("a.psm1", b"get-size"), ("a.sh", script)]);
    let found: Vec<_> = replies.iter().map(|reply| places(reply)).collect();
    assert_eq!(found, [vec![(0, 2), (1, 255)], vec![(0, 255)], vec![]]);
    let batch = b":Size \xE9\r\ncall :SIZE & goto size";
    let replies = scan("size", &[("a.bat", batch), ("a.CMD", b":SIZE")]);
    let found: Vec<_> = replies.iter().map(|reply| places(reply)).collect();
    assert_eq!(found, [vec![(0, 2), (1, 255), (1, 255)], vec![(0, 2)]]);
    // What a file holds may say its language, or that of a part of it.
    let run = [b"#!/usr/bin/pwsh\n", &script[..]].concat();
    let page = [b"```ps1\n", &script[..], b"\n```\nget-size\n```sh\nget-size\n```"].concat();
    let found: Vec<_> = scan("GET-SIZE", &[("run", &run), ("a.md", &page)]).iter().map(|r| places(r)).collect();
    assert_eq!(found, [vec![(1, 2), (2, 255)], vec![(1, 255), (2, 255)]]);
}
