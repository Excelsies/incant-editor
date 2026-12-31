//! Files that come and go in parts, in any encoding, and what files are, asked of the real program.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};

struct Host(Child);

/// The fields of a reply, read one after another.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn byte(&mut self) -> u8 {
        self.0.split_off_first().copied().unwrap()
    }

    fn number(&mut self) -> usize {
        let (own, rest) = self.0.split_at(4);
        self.0 = rest;
        u32::from_le_bytes(own.try_into().unwrap()) as usize
    }

    fn bytes(&mut self) -> &'a [u8] {
        let length = self.number();
        let (own, rest) = self.0.split_at(length);
        self.0 = rest;
        own
    }

    fn text(&mut self) -> &'a str {
        std::str::from_utf8(self.bytes()).unwrap()
    }

    fn texts(&mut self) -> Vec<&'a str> {
        (0..self.number()).map(|_| self.text()).collect()
    }
}

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_le_bytes()
}

fn bytes(value: &[u8]) -> Vec<u8> {
    [&number(value.len())[..], value].concat()
}

fn text(value: &str) -> Vec<u8> {
    bytes(value.as_bytes())
}

/// The first part of a file, of so many bytes in all.
fn first(name: &str, encoding: &str, length: usize, part: &[u8]) -> Vec<u8> {
    [text(name), text(encoding), number(length).to_vec(), bytes(part)].concat()
}

const DONE: u8 = 5;
const NO_SAVE: usize = u32::MAX as usize;

impl Host {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
        let faults = command.env("INCANT_FAULT", "1").stdin(Stdio::piped()).stdout(Stdio::piped());
        Self(faults.stderr(Stdio::null()).spawn().unwrap())
    }

    fn send(&mut self, request: usize, operation: u8, document: usize, fields: &[u8]) {
        let body = [&number(request)[..], &[operation], &number(document), fields].concat();
        self.0.stdin.as_mut().unwrap().write_all(&bytes(&body)).unwrap();
    }

    fn receive(&mut self) -> (usize, u8, Vec<u8>) {
        let mut length = [0; 4];
        let output = self.0.stdout.as_mut().unwrap();
        output.read_exact(&mut length).unwrap();
        let mut body = vec![0; u32::from_le_bytes(length) as usize];
        output.read_exact(&mut body).unwrap();
        (Fields(&body).number(), body[4], body[5..].to_vec())
    }

    /// The kind of the reply and what follows it.
    fn ask(&mut self, operation: u8, document: usize, fields: &[u8]) -> (u8, Vec<u8>) {
        self.send(7, operation, document, fields);
        loop {
            let (request, kind, reply) = self.receive();
            if request == 7 {
                return (kind, reply);
            }
        }
    }

    /// The message, its reason, and what follows that.
    fn error(&mut self, operation: u8, document: usize, fields: &[u8]) -> (String, u8, Vec<u8>) {
        let (kind, reply) = self.ask(operation, document, fields);
        assert_eq!(kind, 0, "operation {operation} is refused");
        let mut fields = Fields(&reply);
        (fields.text().to_owned(), fields.byte(), fields.0.to_vec())
    }

    /// Opens a file in parts of so many bytes, and gives its language, line break, encoding and byte order mark.
    fn open(
        &mut self,
        document: usize,
        name: &str,
        encoding: &str,
        file: &[u8],
        size: usize,
    ) -> (String, u8, String, u8) {
        let mut parts = file.chunks(size);
        let mut reply = self.ask(49, document, &first(name, encoding, file.len(), parts.next().unwrap_or_default()));
        for part in parts {
            assert_eq!(reply, (DONE, vec![]), "a part");
            reply = self.ask(50, document, &bytes(part));
        }
        assert_eq!(reply.0, 18, "{}", reply.1.escape_ascii());
        let mut fields = Fields(&reply.1);
        let opened = (fields.text().to_owned(), fields.byte(), fields.text().to_owned(), fields.byte());
        assert!(fields.0.is_empty());
        opened
    }

    /// The save number and the bytes of the file, and in how many parts they came.
    fn save(&mut self, document: usize, how: u8) -> (usize, Vec<u8>, usize) {
        self.send(9, 51, document, &[how]);
        // One that waits is answered behind the last part.
        self.send(10, 30, 0, &[]);
        let (mut file, mut count) = (Vec::new(), 0);
        loop {
            let (request, kind, reply) = self.receive();
            if request == 0 {
                continue;
            }
            assert_eq!((request, kind), (9, 19));
            let mut fields = Fields(&reply);
            let (save, more) = (fields.number(), fields.byte());
            let part = fields.bytes();
            assert!(part.len() < 1_200_000 && (more == 0 || part.len() >= 1 << 20), "a part of {}", part.len());
            file.extend(part);
            count += 1;
            if more == 0 {
                while self.receive().0 != 10 {}
                return (save, file, count);
            }
        }
    }

    /// The encoding, whether there is a byte order mark, and whether the document is modified.
    fn encoding(&mut self, document: usize, name: &str, has_mark: bool) -> (String, u8, u8) {
        let (kind, reply) = self.ask(52, document, &[text(name), vec![u8::from(has_mark)]].concat());
        assert_eq!(kind, 20, "{}", reply.escape_ascii());
        let mut fields = Fields(&reply);
        (fields.text().to_owned(), fields.byte(), fields.byte())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

fn utf_16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn a_file_comes_and_goes_in_parts() {
    let mut host = Host::start();
    let file = "#!/bin/sh\necho 'naïve €'\n".repeat(200_000).into_bytes();
    assert_eq!(host.open(1, "a", "", &file, 1 << 20), ("Shell".into(), 0, "UTF-8".into(), 0));
    let (save, saved, count) = host.save(1, 0);
    assert!(saved == file && save == 0 && count == 6, "{save}, {count} parts");
    // It is a document like any other.
    assert_eq!(host.ask(5, 1, &text("x")).0, 2);
    let (save, saved, _) = host.save(1, 0);
    assert!(save == 1 && saved == [b"x", &file[..]].concat());
    assert_eq!(host.encoding(1, "", false).2, 1, "modified");
    host.ask(14, 1, &number(save));
    assert_eq!(host.encoding(1, "", false).2, 0, "saved");
    // The same as at once, and a rescue counts as no save.
    let (kind, reply) = host.ask(13, 1, &[]);
    assert!(kind == 4 && Fields(&reply[4..]).bytes() == saved);
    let (save, rescued, _) = host.save(1, 1);
    assert!(save == NO_SAVE && rescued == saved);
    // Without text there is one part all the same.
    assert_eq!(host.open(2, "b.rs", "", b"", 9), ("Rust".into(), 0, "UTF-8".into(), 0));
    assert_eq!(host.save(2, 0), (0, vec![], 1));
}

#[test]
fn a_document_the_engine_failed_on_is_rescued_in_parts() {
    let mut host = Host::start();
    let content = "word\r\n".repeat(300_000);
    let file = [b"\xFF\xFE".to_vec(), utf_16(&content)].concat();
    assert_eq!(host.open(1, "a.txt", "", &file, 1 << 20), ("Plain Text".into(), 1, "UTF-16LE".into(), 1));
    let broken = "the engine failed on this document; it can only be rescued or closed";
    assert_eq!(host.error(255, 1, &[]).0, broken);
    assert_eq!(
        (host.error(51, 1, &[0]).0, host.error(52, 1, &[text(""), vec![0]].concat()).0),
        (broken.into(), broken.into())
    );
    // In UTF-8, whatever the file is in.
    let (save, rescued, count) = host.save(1, 1);
    assert!(save == NO_SAVE && rescued == content.as_bytes() && count == 2);
    assert_eq!(host.ask(2, 1, &[]).0, DONE);
}

#[test]
fn parts_that_make_no_file_open_none() {
    let mut host = Host::start();
    let refused = |(message, reason, rest): (String, u8, Vec<u8>)| {
        assert_eq!((reason, rest), (0, vec![]), "{message}");
        message
    };
    let none = "no parts are due for this document";
    assert_eq!(refused(host.error(50, 1, &bytes(b"a"))), none);
    assert_eq!(refused(host.error(49, 1, &first("a", "latin", 1, b"a"))), "no such encoding");
    assert_eq!(refused(host.error(49, 1, &first("a", "", (1 << 30) + 1, b"a"))), "the file is too large");
    assert_eq!(refused(host.error(49, 1, &first("a", "", 1, b"ab"))), "the parts are longer than the file");
    assert_eq!(host.ask(49, 1, &first("a", "UTF-8", 3, b"a")), (DONE, vec![]));
    // It is taken, and no document yet.
    assert_eq!(refused(host.error(49, 1, &first("a", "", 1, b"a"))), "this document number is in use");
    assert_eq!(refused(host.error(1, 1, &[text("a"), text("a")].concat())), "this document number is in use");
    assert_eq!(refused(host.error(5, 1, &text("a"))), "no such document");
    assert_eq!(refused(host.error(50, 1, &bytes(b"\xFFb"))), "not UTF-8 text (byte 1)");
    // A part that is refused is the end of it, and so is `close`.
    assert_eq!(refused(host.error(50, 1, &bytes(b"a"))), none);
    host.ask(49, 1, &first("a", "", 3, b"a"));
    assert_eq!(host.ask(2, 1, &[]), (DONE, vec![]));
    assert_eq!(refused(host.error(50, 1, &bytes(b"ab"))), none);
    host.ask(49, 1, &first("a", "", 1 << 30, b"a"));
    assert_eq!(refused(host.error(50, 1, &[9, 0])), "the request ends early");
    assert_eq!(refused(host.error(50, 1, &bytes(b"ab"))), none);
    assert_eq!(refused(host.error(49, 1, &first("a", "Shift_JIS", 2, b"\x81\xFF"))), "not Shift_JIS text (byte 0)");
    let other = "Shift_JIS has other bytes for this text";
    assert_eq!(refused(host.error(49, 1, &first("a", "Shift_JIS", 2, b"\x87\x9C"))), other);
    assert_eq!(refused(host.error(49, 1, &first("a", "", 3, b"a\0b"))), "not a text file (zero byte at 1)");
    assert_eq!(refused(host.error(49, 1, &first("a", "", 3, b"\x01\xFFb"))), "not a text file");
    // Frames cut anywhere are refused, and leave the number free.
    let whole = first("a", "", 1, b"a");
    for length in 0..whole.len() {
        assert_eq!(refused(host.error(49, 1, &whole[..length])), "the request ends early");
    }
    host.open(1, "a", "", b"a", 1);
    assert_eq!(refused(host.error(50, 1, &bytes(b"b"))), none);
    assert_eq!(refused(host.error(51, 1, &[2])), "no such way to save");
    assert_eq!(refused(host.error(51, 2, &[0])), "no such document");
}

/// The first part of a file that is read again, of so many bytes in all.
fn again(length: usize, part: &[u8]) -> Vec<u8> {
    [number(length).to_vec(), bytes(part)].concat()
}

const ROWS: u8 = 2;
const CHANGED: (&str, u8) = ("the text changed", 2);

#[test]
fn a_file_is_reloaded_in_parts() {
    let mut host = Host::start();
    let line = "a line of a log, ünd another one\n";
    let old = line.repeat(100_000);
    let new = old.replacen("another", "yet another", 1) + &line.repeat(30_000);
    host.open(1, "a.log", "", old.as_bytes(), 1 << 20);
    host.ask(3, 1, &[number(100_000), number(9)].concat());
    let end = number(old.len());
    host.ask(4, 1, &[number(1), end, end].concat());
    let size = 700_001;
    assert_eq!(host.ask(54, 1, &again(new.len(), &new.as_bytes()[..size])), (DONE, vec![]));
    for part in new.as_bytes()[size..].chunks(size) {
        // Whatever leaves the text alone is answered as before.
        assert_eq!(host.ask(3, 1, &[number(100_000), number(9)].concat()).0, ROWS);
        assert_eq!(host.ask(17, 1, &[]).0, 6);
        assert!(host.save(1, 0).1 == old.as_bytes());
        assert_eq!(host.ask(4, 1, &[number(1), end, end].concat()).0, ROWS);
        // Another file may come at the same time.
        host.open(2, "b", "", b"ab", 1);
        host.ask(2, 2, &[]);
        let is_last = part.as_ptr_range().end == new.as_bytes().as_ptr_range().end;
        assert_eq!(host.ask(50, 1, &bytes(part)).0, if is_last { ROWS } else { DONE });
    }
    assert!(host.save(1, 0).1 == new.as_bytes());
    assert_eq!(host.encoding(1, "", false).2, 0, "saved");
    // The cursor stays on the empty last line.
    host.ask(5, 1, &text("x"));
    assert!(host.save(1, 0).1 == [&new[..], "x"].concat().into_bytes());
    host.ask(8, 1, &[]);
    host.ask(8, 1, &[]);
    assert!(host.save(1, 0).1 == old.as_bytes());
    host.ask(9, 1, &[]);
    assert!(host.save(1, 0).1 == new.as_bytes());
    // One part is enough for a small file, and an empty one has an empty part.
    assert_eq!(host.ask(54, 1, &again(0, b"")).0, ROWS);
    assert_eq!(host.save(1, 0).1, b"");
}

#[test]
fn a_reload_in_parts_ends_with_a_part_that_is_refused_or_another_text() {
    let mut host = Host::start();
    let refused = |(message, reason, rest): (String, u8, Vec<u8>)| {
        assert_eq!((reason, rest), (0, vec![]), "{message}");
        message
    };
    let none = "no parts are due for this document";
    assert_eq!(refused(host.error(54, 1, &again(1, b"a"))), "no such document");
    host.open(1, "a", "UTF-8", b"a file\n", 9);
    assert_eq!(refused(host.error(50, 1, &bytes(b"a"))), none);
    assert_eq!(host.ask(55, 1, &[]), (DONE, vec![]), "there may be none");
    assert_eq!(refused(host.error(54, 1, &again((1 << 30) + 1, b"a"))), "the file is too large");
    assert_eq!(refused(host.error(54, 1, &again(1, b"ab"))), "the parts are longer than the file");
    assert_eq!(refused(host.error(54, 1, &again(3, b"a\xFFb"))), "not UTF-8 text (byte 1)");
    let begin = again(9, b"other");
    for (operation, fields, message) in [
        (50, bytes(b"12345"), "the parts are longer than the file"),
        (50, bytes(b" \xFFab"), "not UTF-8 text (byte 6)"),
        (50, bytes(b"\0abc"), "not a text file (zero byte at 5)"),
        (50, vec![9, 0], "the request ends early"),
        (54, vec![9, 0], "the request ends early"),
        (54, again((1 << 30) + 1, b"a"), "the file is too large"),
    ] {
        assert_eq!(host.ask(54, 1, &begin), (DONE, vec![]));
        assert_eq!(refused(host.error(operation, 1, &fields)), message);
        assert_eq!(refused(host.error(50, 1, &bytes(b"a"))), none, "after {message}");
        assert_eq!(host.save(1, 0).1, b"a file\n");
    }
    // It is given up, or another one takes its place.
    host.ask(54, 1, &begin);
    assert_eq!(host.ask(55, 1, &[]), (DONE, vec![]));
    assert_eq!(refused(host.error(50, 1, &bytes(b" one"))), none);
    host.ask(54, 1, &begin);
    host.ask(54, 1, &again(4, b"new"));
    assert_eq!(host.ask(50, 1, &bytes(b"\n")).0, ROWS);
    assert_eq!(host.save(1, 0).1, b"new\n");
    // Whatever changes the document is the end of it, also when that is undone. This is told once.
    let encoding = [text("UTF-16LE"), vec![0]].concat();
    let edits = [(5, text("x")), (8, vec![]), (9, vec![]), (36, bytes(b"y")), (54, again(1, b"z")), (52, encoding)];
    for (operation, fields) in edits {
        host.ask(54, 1, &begin);
        assert_ne!(host.ask(operation, 1, &fields).0, 0, "{operation}");
        let part = host.error(50, 1, &bytes(b" one"));
        let told = if operation == 54 { (none, 0) } else { CHANGED };
        assert_eq!((part.0.as_str(), part.1), told, "{operation}");
        assert_eq!(refused(host.error(50, 1, &bytes(b" one"))), none);
    }
    host.open(3, "a", "", b"one\n", 9);
    host.ask(5, 3, &text("x"));
    host.ask(54, 3, &begin);
    host.ask(8, 3, &[]);
    host.ask(9, 3, &[]);
    assert_eq!(host.error(50, 3, &bytes(b" one")).0, CHANGED.0);
    // A failure and `close` end it, too.
    host.ask(54, 3, &begin);
    let broken = host.error(255, 3, &[]).0;
    assert_eq!(host.error(50, 3, &bytes(b" one")).0, broken);
    host.ask(2, 3, &[]);
    host.open(3, "a", "", b"one\n", 9);
    assert_eq!(refused(host.error(50, 3, &bytes(b" one"))), none);
}

#[test]
fn a_file_is_written_in_its_encoding() {
    let mut host = Host::start();
    let file = b"Der M\xFCller k\xE4me gern fr\xFCher, aber die Stra\xDFe ist gesperrt.\r\n";
    assert_eq!(host.open(1, "a.md", "", file, 10), ("Markdown".into(), 1, "windows-1252".into(), 0));
    assert_eq!(host.save(1, 0).1, file);
    let (_, content) = host.ask(13, 1, &[]);
    assert_eq!(Fields(&content[4..]).bytes(), file, "at once");
    let (_, content) = host.ask(21, 1, &[]);
    assert!(Fields(&content[4..]).text().starts_with("Der Müller"), "a copy in UTF-8");
    // A character that it lacks is told with its place, and nothing is saved.
    host.ask(4, 1, &[number(1), number(5), number(5)].concat());
    host.ask(5, 1, &text("日"));
    let lacks = ("windows-1252 has no character U+65E5 (line 1, byte 5)".to_owned(), 5, number(5).to_vec());
    assert_eq!(host.error(51, 1, &[0]), lacks);
    assert_eq!(host.error(13, 1, &[]), lacks);
    assert_eq!(host.encoding(1, "", false), ("windows-1252".into(), 0, 1));
    // Another encoding may have it. Names count in any case, and undo takes the change back.
    assert_eq!(host.encoding(1, "utf-16be", true), ("UTF-16BE".into(), 1, 1));
    let saved = host.save(1, 0).1;
    assert!(saved.starts_with(b"\xFE\xFF\0D\0e") && saved.len() == 2 + 2 * (file.len() + 1));
    host.ask(8, 1, &[]);
    host.ask(8, 1, &[]);
    assert_eq!(host.encoding(1, "", false), ("windows-1252".into(), 0, 0));
    assert_eq!(
        host.error(52, 1, &[text("ISO-8859-5"), vec![0]].concat()).0,
        "ISO-8859-5 has no character U+00FC (line 1, byte 5)"
    );
    assert_eq!(host.error(52, 1, &[text("Latin"), vec![0]].concat()).0, "no such encoding");
    assert_eq!(host.encoding(1, "", false), ("windows-1252".into(), 0, 0));
    // What another program wrote is read in the same encoding.
    host.ask(36, 1, &bytes(b"Fr\xFCher\r\n"));
    let (_, content) = host.ask(21, 1, &[]);
    assert_eq!(Fields(&content[4..]).text(), "Früher\r\n");
    assert_eq!(host.encoding(1, "", false).2, 0);
}

#[test]
fn a_file_of_ascii_alone_is_in_the_encoding_that_it_names() {
    let mut host = Host::start();
    let file = b"# coding: latin-1\nsize = 1\n";
    // Before the last part nobody knows.
    assert_eq!(host.open(1, "a.py", "", file, 5), ("Python".into(), 0, "windows-1252".into(), 0));
    host.ask(4, 1, &[number(1), number(18), number(22)].concat());
    host.ask(5, 1, &text("größe"));
    let saved = b"# coding: latin-1\ngr\xF6\xDFe = 1\n";
    assert_eq!(host.save(1, 0).1, saved);
    // A reload stays in it, and what is not open is found in it.
    host.ask(36, 1, &bytes(file));
    assert_eq!(host.encoding(1, "", false), ("windows-1252".into(), 0, 0));
    let scanned = |host: &mut Host, content: &[u8]| {
        let (kind, reply) = host.ask(20, 0, &[text("größe"), text("a.py"), bytes(content)].concat());
        assert_eq!(kind, 3);
        Fields(&reply[5 + "größe".len()..]).number()
    };
    assert_eq!((scanned(&mut host, saved), scanned(&mut host, file)), (1, 0));
    host.ask(4, 1, &[number(1), number(18), number(22)].concat());
    host.ask(5, 1, &text("日"));
    assert_eq!(host.error(13, 1, &[]).1, 5);
    // `open` takes text, which is saved as UTF-8.
    host.ask(1, 2, &[text("a.py"), bytes(file)].concat());
    assert_eq!(host.encoding(2, "", false).0, "UTF-8");
    // `rewrite` gives a file in ASCII, or none.
    let change = |new: &str, file: &[u8]| {
        [&text("size")[..], &text(new), &number(1), &number(18), &bytes(file), &text("a.py")].concat()
    };
    let (kind, reply) = host.ask(42, 0, &change("width", file));
    assert_eq!((kind, &reply[8..]), (4, &b"# coding: latin-1\nwidth = 1\n"[..]));
    let refused = "the file says that it is in windows-1252: it has to be opened in parts";
    assert_eq!(host.error(42, 0, &change("größe", file)), (refused.to_owned(), 6, vec![]));
    assert_eq!(host.error(42, 0, &change("größe", saved)), ("not UTF-8 text (byte 20)".to_owned(), 6, vec![]));
    for other in ["# coding: utf-8  \nsize = 1\n", "# coding: utf-16 \nsize = 1\n", "# coding: latin-1\nsize = 'é'"] {
        let (kind, reply) = host.ask(42, 0, &change("größe", other.as_bytes()));
        assert_eq!((kind, &reply[8..]), (4, other.replace("size", "größe").as_bytes()));
    }
}

/// Places count in the text, whatever bytes the file has for it.
#[test]
fn names_in_values_are_found_in_the_encoding_that_a_page_names() {
    let mut host = Host::start();
    let page = |charset: &str| format!("<meta charset={charset}>\n<i id='Имя'><a href='#Имя'>\n");
    let xml = "<?xml version='1.0' encoding='koi8-r'?>\n<a id='Имя'/><b idref='Имя'/>\n".to_owned();
    // Those of Cyrillic in both encodings.
    let bytes_in = |text: &str, letters: [u8; 3]| -> Vec<u8> {
        text.chars().map(|c| "Имя".chars().position(|own| own == c).map_or(c as u32 as u8, |at| letters[at])).collect()
    };
    let (windows, koi) = ([0xC8, 0xEC, 0xFF], [0xE9, 0xCD, 0xD1]);
    let files = [
        ("a.html", page("windows-1251"), "windows-1251", windows),
        ("a.html", page("koi8-r"), "KOI8-R", koi),
        ("a.xml", xml, "KOI8-R", koi),
    ];
    for (document, (name, text, encoding, letters)) in files.into_iter().enumerate() {
        let file = bytes_in(&text, letters);
        assert_eq!(host.open(document, name, "", &file, 7).2, encoding);
        let places: Vec<_> = text.match_indices("Имя").map(|(at, _)| at).collect();
        for &at in &places {
            let (kind, reply) = host.ask(62, document, &[&number(at)[..], &[1]].concat());
            assert_eq!(kind, 3, "{name} in {encoding}");
            let mut fields = Fields(&reply);
            assert_eq!((fields.byte(), fields.text(), fields.number()), (1, "Имя", 2));
            for &place in &places {
                assert_eq!((fields.number(), fields.number()), (place, place + "Имя".len()));
                // Both are in the second line, and only the first one declares it.
                let (line, _, kind) = (fields.number(), fields.number(), fields.byte());
                assert_eq!((line, kind == 255), (1, place != places[0]));
                fields.text();
            }
        }
        // A new name goes to both, and into the file in its encoding.
        assert_eq!(host.save(document, 0).1, file);
    }
}

/// Another program may write a file of ASCII anew in UTF-8, whatever its first line goes on to say.
#[test]
fn a_reload_finds_the_encoding_that_no_letter_has_shown() {
    let mut host = Host::start();
    let old = [&b"# coding: latin-1\n"[..], &b"size = 1\n".repeat(10_000)].concat();
    let new = [&old[..], "é".as_bytes()].concat();
    let again = |host: &mut Host, file: &[u8]| {
        let (first, last) = file.split_at(70_000);
        assert_eq!(host.ask(54, 1, &[&number(file.len())[..], &bytes(first)].concat()).0, 5);
        assert_eq!(host.ask(50, 1, &bytes(last)).0, ROWS);
    };
    host.open(1, "a.py", "", &old, 50_000);
    for in_parts in [true, false] {
        // An empty name only asks.
        assert_eq!(host.encoding(1, "", false).0, "windows-1252");
        if in_parts {
            again(&mut host, &new)
        } else {
            _ = host.ask(36, 1, &bytes(&new))
        }
        assert_eq!(host.encoding(1, "", false), ("UTF-8".into(), 0, 0));
        host.ask(4, 1, &[number(1), number(0), number(0)].concat());
        host.ask(5, 1, &text("ü"));
        assert_eq!(host.save(1, 0).1, ["ü".as_bytes(), &new].concat());
        host.ask(8, 1, &[]);
        host.ask(8, 1, &[]);
    }
    // Once a letter was saved, the file shows it.
    host.ask(5, 1, &text("ü"));
    let (kind, saved) = host.ask(13, 1, &[]);
    assert_eq!(kind, 4);
    host.ask(14, 1, &saved[..4]);
    again(&mut host, &new);
    assert_eq!(host.encoding(1, "", false), ("windows-1252".into(), 0, 0));
}

#[test]
fn a_host_asks_what_a_file_is() {
    let mut host = Host::start();
    let mut ask = |start: &[u8]| {
        let (kind, reply) = host.ask(48, 0, &[bytes(start), vec![1]].concat());
        assert_eq!(kind, 21);
        let mut fields = Fields(&reply);
        let what = (fields.byte(), fields.text().to_owned(), fields.number(), fields.number());
        let encodings = fields.texts().join(" ");
        assert!(fields.0.is_empty());
        (what.0, what.1, what.2, what.3, encodings)
    };
    assert_eq!(ask(b"GIF89a\x40\x01\xC8\0\0"), (1, "image/gif".into(), 320, 200, String::new()));
    assert_eq!(ask(b"%PDF-1.7"), (2, "application/pdf".into(), 0, 0, String::new()));
    assert_eq!(ask(b"\x01\x02\0\xFF"), (8, "application/octet-stream".into(), 0, 0, String::new()));
    assert_eq!(ask(b"plain"), (0, "text/plain".into(), 0, 0, "UTF-8".into()));
    let numbers: Vec<_> =
        [&b"ID3\0"[..], b"\0\0\0\0ftypisom", b"\x1F\x8B", b"wOFF\0", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"]
            .iter()
            .map(|start| ask(start).0)
            .collect();
    assert_eq!(numbers, [3, 4, 5, 6, 7]);
    // As much as tells it, and no more, so that a host need not wait.
    let far = |length: usize| [&vec![b'a'; length][..], b"\xFC"].concat();
    assert_ne!(ask(&far((1 << 20) - 1)).4, "UTF-8");
    assert_eq!(ask(&far(1 << 20)).4, "UTF-8");
    // Which may end inside of a character.
    assert_eq!(ask(&["a", &"é".repeat(1 << 19)].concat().into_bytes()).4, "UTF-8");
    let likely = ask(b"Der M\xFCller k\xE4me gern").4;
    assert!(likely.starts_with("windows-1252 "), "{likely}");
    let named = ask(b"<?xml version='1.0' encoding='KOI8-R'?><a>Der M\xFCller k\xE4me gern</a>").4;
    assert!(named.starts_with("KOI8-R windows-1252 "), "{named}");
    // Every name in the list is one that a file opens in.
    let (kind, reply) = host.ask(53, 0, &[]);
    let all = Fields(&reply).texts();
    assert!(kind == 22 && all.len() == 45 && all[0] == "UTF-8" && all.contains(&"IBM437"), "{all:?}");
    for (i, name) in all.iter().enumerate() {
        assert_eq!(host.open(i, "a", name, b"", 1).2, **name);
    }
}

/// Where the places of a reply are: start, end and line.
fn places(reply: &(u8, Vec<u8>)) -> Vec<[usize; 3]> {
    assert_eq!(reply.0, 3, "{}", reply.1.escape_ascii());
    let mut fields = Fields(&reply.1);
    fields.byte();
    fields.text();
    let mut places = Vec::new();
    for _ in 0..fields.number() {
        places.push([fields.number(), fields.number(), fields.number()]);
        fields.number();
        fields.byte();
        fields.text();
    }
    places
}

/// `scan` of a file whose encoding the host says finds what `uses` finds in the document opened with it.
#[test]
fn a_file_is_searched_in_the_encoding_that_is_given() {
    let mut host = Host::start();
    let (_, all) = host.ask(53, 0, &[]);
    let names =
        ["größe", "șir", "размер", "μέγεθος", "サイズ", "尺寸", "크기", "ขนาด", "גודל", "حجم", "dydžis", "ħobż", "ŵy"];
    for encoding in Fields(&all).texts() {
        let mut count = 0;
        for name in names {
            let line = format!("int {name} = size; // {name}\n\t{name} = {name} + size;\n");
            host.ask(1, 1, &[text("a.java"), text(&line.repeat(20))].concat());
            let (kind, _) = host.ask(52, 1, &[&text(encoding)[..], &[0]].concat());
            let file = host.save(1, 0).1;
            host.ask(2, 1, &[]);
            if kind == 0 {
                continue;
            }
            count += 1;
            host.open(1, "a.java", encoding, &file, 1000);
            for (name, uses, at) in [(name, 60, 4), ("size", 40, 4 + name.len() + 3)] {
                let own = places(&host.ask(11, 1, &number(at)));
                assert_eq!(own.len(), uses, "{encoding}: {name}");
                let scan =
                    |given: &str| [text(name), text("a.java"), bytes(&file), number(0).to_vec(), text(given)].concat();
                assert_eq!(places(&host.ask(20, 0, &scan(encoding))), own, "{encoding}: {name}");
                assert_eq!(places(&host.ask(20, 0, &scan(&encoding.to_lowercase()))), own, "{encoding}: {name}");
                // An empty one leaves it to the engine, as none does.
                let old = scan("");
                assert_eq!(host.ask(20, 0, &old), host.ask(20, 0, &old[..old.len() - 4]), "{encoding}: {name}");
            }
            host.ask(2, 1, &[]);
        }
        assert!(count > 0 && (count == names.len() || !encoding.starts_with("UTF")), "{encoding}: {count} names");
    }
}

#[test]
fn what_an_encoding_cannot_be_is_refused_when_it_is_given() {
    let mut host = Host::start();
    let scan = |name: &str, file: &[u8], given: &str| {
        [text(name), text("a.java"), bytes(file), number(0).to_vec(), text(given)].concat()
    };
    let as_opened =
        |host: &mut Host, file: &[u8], given: &str| host.error(49, 5, &first("a", given, file.len(), file)).0;
    assert_eq!(as_opened(&mut host, b"a", "no-such"), host.error(20, 0, &scan("a", b"a", "no-such")).0);
    let give = |file: &[u8], given: &str| [text("A.java"), bytes(file), text(given)].concat();
    assert_eq!(as_opened(&mut host, b"a", "no-such"), host.error(56, 1, &give(b"a", "no-such")).0);
    // Without the encoding, the first two have no `total`, and the last one is another text.
    for (file, given) in [
        (&b"size \xFF\xFE"[..], "UTF-8"),
        (b"size \xFF", "windows-874"),
        (b"size", "UTF-32LE"),
        (b"a\xE4", "Shift_JIS"),
    ] {
        let refused = as_opened(&mut host, file, given);
        assert_eq!(host.error(20, 0, &scan("total", file, given)).0, refused, "{given}");
        assert_eq!(host.error(56, 1, &give(file, given)).0, refused, "{given}");
    }
}

/// By type as well: files of the index and those that are searched, with names that other bytes would hide.
#[test]
fn the_index_reads_a_file_in_the_encoding_that_is_given() {
    let mut host = Host::start();
    let old = |text: &str| text.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect::<Vec<u8>>();
    let utf_16 = |text: &str| text.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
    let shelf = "class Shelf { int größe; }";
    let used = "class Use { int a(Shelf b) { return b.größe; } }";
    let at = used.find("größe").unwrap();
    for (encoding, shelf, file) in [("ISO-8859-1", old(shelf), old(used)), ("utf-16be", utf_16(shelf), utf_16(used))] {
        assert_eq!(host.ask(56, 3, &[text("Shelf.java"), bytes(&shelf), text(encoding)].concat()), (DONE, vec![]));
        assert_eq!(host.ask(1, 5, &[text("Use.java"), text(used)].concat()).0, 1);
        let (kind, reply) = host.ask(10, 5, &[number(at), number(0), number(NO_SAVE)].concat());
        let mut fields = Fields(&reply);
        assert_eq!((kind, fields.text(), fields.byte(), fields.number()), (23, "größe", 1, 1));
        assert_eq!((fields.number(), fields.number()), (3, 18));
        (0..2).for_each(|_| _ = fields.number());
        (0..2).for_each(|_| _ = fields.byte());
        let mark = fields.number();
        host.ask(2, 5, &[]);
        let of = [number(3), number(mark), number(NO_SAVE)].concat();
        let fields = [text(""), text("Use.java"), bytes(&file), number(0).to_vec(), text(encoding), of].concat();
        let reply = host.ask(20, 0, &fields);
        assert_eq!(places(&reply), [[at, at + "größe".len(), 0]], "{encoding}");
        // It is sure, and there is nothing more to tell.
        assert!(reply.1.ends_with(&[1, 0]), "{encoding}");
    }
}
