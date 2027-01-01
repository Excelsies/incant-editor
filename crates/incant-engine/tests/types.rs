//! Going by type: the index that a host fills, and `follow`, `uses` and `scan` that ask it.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};

mod support {
    pub mod worked;
}

struct Engine(Child);

/// No file of the index.
const DOCUMENT: u32 = u32::MAX;

fn string(value: &[u8]) -> Vec<u8> {
    [&(value.len() as u32).to_le_bytes()[..], value].concat()
}

fn numbers(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

/// Reads the fields of a reply.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn byte(&mut self) -> u8 {
        let byte = self.0[0];
        self.0 = &self.0[1..];
        byte
    }

    fn number(&mut self) -> u32 {
        let (number, rest) = self.0.split_at(4);
        self.0 = rest;
        u32::from_le_bytes(number.try_into().unwrap())
    }

    fn text(&mut self) -> String {
        let length = self.number() as usize;
        let (text, rest) = self.0.split_at(length);
        self.0 = rest;
        String::from_utf8(text.to_vec()).unwrap()
    }
}

/// The reply to `follow` by type.
#[derive(Debug, PartialEq)]
struct Followed {
    name: String,
    what: u8,
    /// File, line, kind and whether it is sure.
    places: Vec<(u32, u32, u8, u8)>,
    more: u8,
    others: Vec<String>,
}

/// The places of a reply to `follow` by type: file, start and mark.
fn marks(reply: &[u8]) -> Vec<(u32, u32, u32)> {
    assert_eq!(reply[4], 23, "{}", String::from_utf8_lossy(reply));
    let mut fields = Fields(&reply[5..]);
    fields.text();
    fields.byte();
    let mut places = Vec::new();
    for _ in 0..fields.number() {
        let (file, start) = (fields.number(), fields.number());
        (0..2).for_each(|_| _ = fields.number());
        (0..2).for_each(|_| _ = fields.byte());
        places.push((file, start, fields.number()));
    }
    places
}

/// The first place of a reply to `follow` by type: its file and where it starts.
fn first(reply: &[u8]) -> (u32, u32) {
    let place = marks(reply)[0];
    (place.0, place.1)
}

fn followed(reply: &[u8]) -> Followed {
    assert_eq!(reply[4], 23, "{}", String::from_utf8_lossy(reply));
    let mut fields = Fields(&reply[5..]);
    let (name, what, count) = (fields.text(), fields.byte(), fields.number());
    let mut places = Vec::new();
    for _ in 0..count {
        let (file, _, _) = (fields.number(), fields.number(), fields.number());
        places.push((file, fields.number(), fields.byte(), fields.byte()));
        // The mark.
        fields.number();
    }
    let more = fields.byte();
    let others = (0..fields.number()).map(|_| fields.text()).collect();
    assert!(fields.0.is_empty());
    Followed { name, what, places, more, others }
}

/// Lines of the uses in a reply, each with what it declares and with its verdict: 1 when it means the declaration, 2 when
/// it means another one, 0 when it is not known; then whether there are more.
fn uses(reply: &[u8]) -> (Vec<(u32, u8, u8)>, u8) {
    assert_eq!(reply[4..6], [3, 1], "{}", String::from_utf8_lossy(reply));
    let mut fields = Fields(&reply[6..]);
    fields.text();
    let mut lines = Vec::new();
    for _ in 0..fields.number() {
        (0..2).for_each(|_| _ = fields.number());
        let line = fields.number();
        fields.number();
        lines.push((line, fields.byte()));
        fields.text();
    }
    let more = fields.byte();
    assert_eq!(fields.number() as usize, lines.len());
    let found = lines.into_iter().map(|(line, kind)| (line, kind, fields.byte())).collect();
    fields.byte();
    assert!(fields.0.is_empty());
    (found, more)
}

/// What a reply with uses says of the declaration.
fn notes(reply: &[u8]) -> u8 {
    uses(reply);
    reply[reply.len() - 1]
}

impl Engine {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
        Self(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap())
    }

    /// One that was given files, whose numbers are their places in the list.
    fn with(files: &[(&str, &str)]) -> Self {
        let mut engine = Self::start();
        for (file, (name, text)) in (0..).zip(files) {
            assert_eq!(engine.give(file, name, text.as_bytes())[4], 5, "{name}");
        }
        engine
    }

    fn send(&mut self, request: u32, operation: u8, number: u32, fields: &[u8]) {
        let body = [&request.to_le_bytes()[..], &[operation], &number.to_le_bytes(), fields].concat();
        self.0.stdin.as_mut().unwrap().write_all(&string(&body)).unwrap();
    }

    fn receive(&mut self) -> Vec<u8> {
        let output = self.0.stdout.as_mut().unwrap();
        let mut length = [0; 4];
        output.read_exact(&mut length).unwrap();
        let mut reply = vec![0; u32::from_le_bytes(length) as usize];
        output.read_exact(&mut reply).unwrap();
        reply
    }

    fn ask(&mut self, operation: u8, number: u32, fields: &[u8]) -> Vec<u8> {
        self.send(7, operation, number, fields);
        self.receive()
    }

    fn give(&mut self, file: u32, name: &str, content: &[u8]) -> Vec<u8> {
        self.ask(56, file, &[string(name.as_bytes()), string(content)].concat())
    }

    fn open(&mut self, document: u32, name: &str, text: &str) {
        let reply = self.ask(1, document, &[string(name.as_bytes()), string(text.as_bytes())].concat());
        assert_eq!(reply[4], 1);
    }

    /// Follows the first `name` of a document from a place on, which is not in the index.
    fn follow(&mut self, text: &str, name: &str, first: u32) -> Vec<u8> {
        self.ask(10, 1, &numbers(&[text.find(name).unwrap() as u32, first, DOCUMENT]))
    }

    /// What to ask for the uses of a declaration with, which starts at a place of a file of the index.
    fn mark(&mut self, file: u32, (name, text): (&str, &str), start: u32) -> (u32, u32) {
        self.open(1000, name, text);
        let reply = self.ask(10, 1000, &numbers(&[start, 0, file]));
        self.ask(2, 1000, &[]);
        let marks = marks(&reply);
        let own = marks.iter().find(|place| (place.0, place.1) == (DOCUMENT, start)).expect("a declaration");
        assert!(own.2 != 0);
        (file, own.2)
    }

    fn scan(&mut self, name: &str, text: &[u8], of: (u32, u32), own: u32) -> Vec<u8> {
        let fields = [
            string(b""),
            string(name.as_bytes()),
            string(text),
            numbers(&[0]),
            string(b""),
            numbers(&[of.0, of.1, own]),
        ]
        .concat();
        self.ask(20, 0, &fields)
    }
}

impl Engine {
    /// The bytes of the index, and in how many parts they came.
    fn written(&mut self) -> (Vec<u8>, usize) {
        self.send(9, 59, 0, &[]);
        let (mut bytes, mut count) = (Vec::new(), 0);
        loop {
            let reply = self.receive();
            assert_eq!(reply[..9], [9, 0, 0, 0, 19, 255, 255, 255, 255]);
            let mut fields = Fields(&reply[9..]);
            let more = fields.byte();
            assert!(fields.number() as usize == fields.0.len() && fields.0.len() < 1_100_000);
            bytes.extend(fields.0);
            count += 1;
            if more == 0 {
                return (bytes, count);
            }
        }
    }

    /// Sends the bytes of an index in parts, and gives the last reply.
    fn read_back(&mut self, bytes: &[u8], size: usize) -> Vec<u8> {
        let mut parts = bytes.chunks(size);
        let first = parts.next().unwrap_or_default();
        let mut reply = self.ask(60, 0, &[numbers(&[bytes.len() as u32]), string(first)].concat());
        for part in parts {
            assert_eq!(reply[4..], [5], "{}", String::from_utf8_lossy(&reply));
            reply = self.ask(61, 0, &string(part));
        }
        reply
    }
}

/// The files of an index that was read back, each with its stamp.
fn stamps(reply: &[u8]) -> Vec<(u32, [u8; 8])> {
    assert_eq!(reply[4], 24, "{}", String::from_utf8_lossy(reply));
    let mut fields = Fields(&reply[5..]);
    let stamps = (0..fields.number()).map(|_| (fields.number(), std::array::from_fn(|_| fields.byte()))).collect();
    assert!(fields.0.is_empty());
    stamps
}

/// The message of an error and its reason.
fn refused(reply: &[u8]) -> (String, u8) {
    (message(reply), reply[reply.len() - 1])
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn message(reply: &[u8]) -> String {
    assert_eq!(reply[4], 0, "{reply:?}");
    Fields(&reply[5..]).text()
}

const SHELF: (&str, &str) = ("Shelf.java", "public class Shelf {\n    public int size() { return 1; }\n}\n");
const CRATE: (&str, &str) =
    ("Crate.java", "public class Crate {\n    int count;\n    public int size() { return 2; }\n}\n");

#[test]
fn follow_goes_by_type_when_it_is_asked_to() {
    let mut engine = Engine::with(&[SHELF, CRATE]);
    let text = "class Use {\n    int a(Shelf shelf, Object b) { return shelf.size() + b.c().size() + b.length(); }\n    int size;\n}\n";
    engine.open(1, "Use.java", text);
    let reply = followed(&engine.follow(text, "size", 0));
    let others = vec![];
    assert_eq!(reply, Followed { name: "size".to_owned(), what: 1, places: vec![(0, 1, 2, 1)], more: 0, others });
    // What stands before the dot is not known: all by that name, those of the document first.
    let all = [(DOCUMENT, 2, 5, 0), (0, 1, 2, 0), (1, 2, 2, 0)];
    let reply = followed(&engine.follow(text, "size() + b.length", 0));
    assert_eq!((reply.what, &reply.places[..], reply.more), (0, &all[..], 0));
    let reply = followed(&engine.follow(text, "size() + b.length", 2));
    assert_eq!((reply.what, &reply.places[..]), (0, &all[2..]));
    // It is not of the project.
    let reply = followed(&engine.follow(text, "length", 0));
    assert_eq!((reply.what, reply.places), (2, vec![]));
    let reply = followed(&engine.follow(text, "Object", 0));
    assert_eq!((reply.what, reply.places), (2, vec![]));
    // A parameter of the document itself.
    let reply = followed(&engine.follow(text, "shelf.", 0));
    assert_eq!((reply.what, reply.places), (1, vec![(DOCUMENT, 1, 4, 1)]));
    assert_eq!(message(&engine.follow(text, " + b.c", 0)), "there is no name here");
    assert_eq!(message(&engine.ask(10, 1, &numbers(&[9999, 0, DOCUMENT]))), "no such position");
}

#[test]
fn without_the_field_or_an_index_all_goes_by_name() {
    let text = "class Use {\n    int size;\n    int a(Shelf shelf) { return shelf.size(); }\n}\n";
    let at = text.rfind("size").unwrap() as u32;
    let mut plain = Engine::start();
    plain.open(1, "Use.java", text);
    let old = plain.ask(10, 1, &numbers(&[at]));
    let paged = plain.ask(10, 1, &numbers(&[at, 0]));
    assert_eq!((old[4], paged[4]), (3, 3));
    // Without an index.
    assert_eq!(plain.ask(10, 1, &numbers(&[at, 0, DOCUMENT])), paged);
    let mut engine = Engine::with(&[SHELF]);
    engine.open(1, "Use.java", text);
    assert_eq!(engine.ask(10, 1, &numbers(&[at])), old);
    assert_eq!(engine.ask(10, 1, &numbers(&[at, 0])), paged);
    assert_eq!(followed(&engine.ask(10, 1, &numbers(&[at, 0, DOCUMENT]))).places, [(0, 1, 2, 1)]);
    // Once all is forgotten, and in another language.
    assert_eq!(engine.ask(58, 0, &[])[4], 5);
    assert_eq!(engine.ask(10, 1, &numbers(&[at, 0, DOCUMENT])), paged);
    let mut engine = Engine::with(&[SHELF]);
    engine.open(1, "use.py", "size = 1\nprint(size)\n");
    assert_eq!(engine.ask(10, 1, &numbers(&[15, 0, DOCUMENT]))[4..6], [3, 0]);
}

#[test]
fn a_file_is_replaced_and_taken_away() {
    let mut engine = Engine::with(&[SHELF, CRATE]);
    let text = "class Use { int a(Shelf shelf) { return shelf.size(); } }";
    engine.open(1, "Use.java", text);
    engine.give(0, "Shelf.java", b"public class Shelf { }\n// size\n");
    // The other one is by name only.
    assert_eq!(followed(&engine.follow(text, "size", 0)).what, 0);
    engine.give(0, "Shelf.java", b"\n\n\npublic class Shelf { int size() { return 1; } }\n");
    assert_eq!(followed(&engine.follow(text, "size", 0)).places, [(0, 3, 2, 1)]);
    assert_eq!(engine.ask(57, 0, &[])[4], 5);
    let reply = followed(&engine.follow(text, "size", 0));
    // The file may be one that the host could not give.
    assert_eq!((reply.what, reply.places), (0, vec![(1, 2, 2, 0)]));
    // One that is not there is as well.
    assert_eq!(engine.ask(57, 99, &[])[4], 5);
}

#[test]
fn a_file_that_cannot_be_read_is_an_error_and_the_others_stay() {
    let mut engine = Engine::with(&[SHELF, CRATE]);
    let text = "class Use { int a(Shelf shelf, Crate crate) { return shelf.size() + crate.size(); } }";
    engine.open(1, "Use.java", text);
    assert!(message(&engine.give(0, "Shelf.java", b"class A { \0 }")).contains("not a text file"));
    assert_eq!(followed(&engine.follow(text, "size() +", 0)).what, 0);
    assert_eq!(followed(&engine.follow(text, "size(); }", 0)).places, [(1, 2, 2, 1)]);
    assert_eq!(message(&engine.give(1, "crate.py", b"a = 1")), "the index does not read files of this language");
    let large = vec![b' '; 32 * 1024 * 1024];
    engine.give(0, "Shelf.java", SHELF.1.as_bytes());
    assert_eq!(message(&engine.give(1, "Crate.java", &large)), "the file is too large");
    assert_eq!(followed(&engine.follow(text, "size() +", 0)).places, [(0, 1, 2, 1)]);
}

#[test]
fn text_in_another_encoding_is_read_as_it_opens() {
    let wide: Vec<u8> = "\u{FEFF}class Größe {\n int size;\n}".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut engine = Engine::start();
    assert_eq!(engine.give(3, "A.java", &wide)[4], 5);
    let text = "class Use { int a(Größe b) { return b.size; } }";
    engine.open(1, "Use.java", text);
    assert_eq!(followed(&engine.follow(text, "size", 0)).places, [(3, 1, 5, 1)]);
    // The uses in it as well.
    let size = marks(&engine.follow(text, "size", 0))[0];
    assert_eq!(uses(&engine.scan("A.java", &wide, (3, size.2), 3)), (vec![(1, 5, 1)], 0));
}

#[test]
fn scan_by_type_tells_of_each_use_whether_it_means_the_declaration() {
    let mut engine = Engine::with(&[SHELF, CRATE]);
    let text = "class Use {\n int a(Shelf a) {\n  return a.size();\n }\n int b(Crate b) {\n  return b.size();\n }\n int c(Object c) {\n  return c.d().size();\n }\n}\n";
    let size = engine.mark(0, SHELF, at(SHELF.1, "size"));
    let found = vec![(2, 255, 1), (5, 255, 2), (8, 255, 0)];
    assert_eq!(uses(&engine.scan("Use.java", text.as_bytes(), size, DOCUMENT)), (found, 0));
    // Its own file, by its number, and that of the other one.
    assert_eq!(uses(&engine.scan(SHELF.0, SHELF.1.as_bytes(), size, 0)), (vec![(1, 2, 1)], 0));
    assert_eq!(uses(&engine.scan(CRATE.0, CRATE.1.as_bytes(), size, 1)), (vec![(2, 2, 2)], 0));
    // Files that the index does not read have all of them, without being sure.
    assert_eq!(uses(&engine.scan("use.py", b"a.size()\n", size, DOCUMENT)), (vec![(0, 255, 0)], 0));
    // Without its name, a file does not have to be text.
    assert_eq!(uses(&engine.scan("a.java", b"length \x01\xFF", size, DOCUMENT)), (vec![], 0));
    assert_eq!(engine.scan("a.java", b"size \x01\xFF", size, DOCUMENT)[4], 0);
    assert_eq!(refused(&engine.scan("Use.java", text.as_bytes(), (0, 3), DOCUMENT)).1, 8);
    let nothing = message(&engine.scan("Use.java", text.as_bytes(), (0, 0), DOCUMENT));
    assert_eq!(nothing, "the index knows of no declaration there");
    assert_eq!(message(&engine.scan("Use.java", text.as_bytes(), (9, size.1), DOCUMENT)), nothing);
}

#[test]
fn a_getter_and_its_property_are_found_from_either_side() {
    let java = ("A.java", "class A { int getSize() { return 1; } void setSize(int a) { } }");
    let kotlin = ("B.kt", "class B(var size: Int) { fun use(a: A) = a.size + a.getSize() + size }");
    let mut engine = Engine::with(&[java, kotlin]);
    engine.open(1, "Use.kt", "fun use(a: A) = a.size");
    let reply = engine.follow("fun use(a: A) = a.size", "size", 0);
    assert_eq!(first(&reply), (0, java.1.find("getSize").unwrap() as u32));
    assert!(followed(&reply).others.contains(&"getSize".to_owned()));
    let of = marks(&reply)[0];
    let found = uses(&engine.scan(kotlin.0, kotlin.1.as_bytes(), (0, of.2), 1)).0;
    assert_eq!(found, [(0, 5, 2), (0, 255, 1), (0, 255, 1), (0, 255, 2)]);
    let size = engine.mark(1, kotlin, at(kotlin.1, "size"));
    let text = "class Use { int a(A a, B b) { return a.getSize() +\n b.getSize(); } }";
    assert_eq!(uses(&engine.scan("Use.java", text.as_bytes(), size, DOCUMENT)).0, [(0, 255, 2), (1, 255, 1)]);
}

#[test]
fn the_uses_of_an_open_document_go_by_type_as_well() {
    let mut engine = Engine::with(&[SHELF, CRATE]);
    let text = "class Use {\n int a(Shelf a) { return a.size(); }\n int b(Crate b) { return b.size(); }\n}\n";
    engine.open(1, "Use.java", text);
    let of = [0, 0, 0, engine.mark(0, SHELF, at(SHELF.1, "size")).1, DOCUMENT];
    assert_eq!(uses(&engine.ask(11, 1, &numbers(&of))), (vec![(1, 255, 1), (2, 255, 2)], 0));
    // Without the declaration they go by name.
    assert_eq!(engine.ask(11, 1, &numbers(&[text.find("size").unwrap() as u32]))[4..6], [3, 1]);
    assert_eq!(
        message(&engine.ask(11, 1, &numbers(&[0, 0, 5, 5, DOCUMENT]))),
        "the index knows of no declaration there"
    );
}

#[test]
fn more_uses_than_a_reply_holds_come_with_the_next_ones() {
    let mut engine = Engine::with(&[SHELF, CRATE]);
    let line = " void a(Shelf s, Crate c) { s.size(); c.size(); }\n";
    let text = format!("class Use {{\n{}}}\n", line.repeat(12_000));
    let size = engine.mark(0, SHELF, at(SHELF.1, "size")).1;
    let ask = |engine: &mut Engine, from: u32| {
        let fields = [
            string(b""),
            string(b"Use.java"),
            string(text.as_bytes()),
            numbers(&[from]),
            string(b""),
            numbers(&[0, size, DOCUMENT]),
        ]
        .concat();
        engine.ask(20, 0, &fields)
    };
    let reply = ask(&mut engine, 0);
    let (found, more) = uses(&reply);
    assert_eq!((found.len(), &found[9_998..], more), (10_000, &[(5_000, 255, 1), (5_000, 255, 2)][..], 1));
    let next = text.match_indices("c.size").nth(4_999).unwrap().0 as u32 + 3;
    let (found, more) = uses(&ask(&mut engine, next));
    assert_eq!((found.len(), found[0], more), (10_000, (5_001, 255, 1), 1));
    let next = text.match_indices("c.size").nth(9_999).unwrap().0 as u32 + 3;
    let (found, more) = uses(&ask(&mut engine, next));
    assert_eq!((found.len(), more), (4_000, 0));
}

#[test]
fn uses_that_are_not_told_apart_in_time_are_in_the_list() {
    const COUNT: usize = 3_000;
    let open: String = (0..500).map(|i| format!("class A{i} {{ ")).collect();
    let text = format!("{open}\nfun size() = 1\nfun a() {{\n{}}}{}", "size()\n".repeat(COUNT), "}".repeat(500));
    let file = ("A.kt", &text[..]);
    let mut engine = Engine::with(&[file]);
    let size = engine.mark(0, file, at(&text, "size"));
    let mut found = Vec::new();
    let is_soon = support::worked::is_within(6_000.0, || {
        let ask = |engine: &mut Engine| uses(&engine.scan(file.0, text.as_bytes(), size, 0)).0;
        let (took, reply) = support::worked::time(&mut engine, |engine| &engine.0, ask);
        found = reply;
        took
    });
    let verdicts: Vec<_> = found.iter().map(|place| place.2).collect();
    let known = verdicts.iter().take_while(|&&verdict| verdict == 1).count();
    assert_eq!((found.len(), is_soon), (COUNT + 1, true));
    assert!(known > 100 && known < COUNT && verdicts[known..].iter().all(|&verdict| verdict == 0), "{known}");
}

#[test]
fn an_older_host_is_told_what_the_engine_can_do() {
    let mut engine = Engine::start();
    let reply = engine.ask(30, 0, &[]);
    let mut fields = Fields(&reply[5..]);
    fields.text();
    let operations: Vec<u8> = (0..fields.number()).map(|_| fields.byte()).collect();
    assert!([56, 57, 58, 59, 60, 61].iter().all(|operation| operations.contains(operation)));
    let languages: Vec<_> = (0..fields.number()).map(|_| (fields.text(), fields.byte())).collect();
    let by_type: Vec<_> = languages.iter().filter(|l| l.1 & 4 != 0).map(|l| &l.0[..]).collect();
    assert_eq!(by_type, ["Java", "Kotlin", "Groovy"]);
}

/// A question that comes behind a file is answered with it, however large that is, and others do not wait for it.
#[test]
fn a_large_file_is_read_in_its_turn_while_other_requests_are_answered() {
    let mut engine = Engine::start();
    let text = "class Use { int a(Shelf shelf) { return shelf.size(); } }";
    engine.open(1, "Use.java", text);
    let large = format!(
        "public class Shelf {{\n{}int size() {{ return 1; }}\n}}\n",
        "  int a(int b) { return b; }\n".repeat(60_000)
    );
    engine.send(100, 56, 0, &[string(b"Shelf.java"), string(large.as_bytes())].concat());
    engine.send(101, 56, 1, &[string(CRATE.0.as_bytes()), string(CRATE.1.as_bytes())].concat());
    engine.send(102, 10, 1, &numbers(&[text.find("size").unwrap() as u32, 0, DOCUMENT]));
    engine.send(103, 25, 1, &numbers(&[0]));
    let replies: Vec<_> = (0..4).map(|_| engine.receive()).collect();
    let order: Vec<_> = replies.iter().map(|reply| u32::from_le_bytes(reply[..4].try_into().unwrap())).collect();
    assert_eq!(order, [103, 100, 101, 102]);
    assert_eq!(followed(&replies[3]).places, [(0, 60_001, 2, 1)]);
}

#[test]
fn closing_a_document_answers_what_it_was_asked() {
    let mut engine = Engine::with(&[SHELF]);
    let text = format!("class Use {{ Shelf a; {} }}", "int b() { return 1; }\n".repeat(20_000));
    engine.open(1, "Use.java", &text);
    engine.send(100, 10, 1, &numbers(&[12, 0, DOCUMENT]));
    engine.send(101, 2, 1, &[]);
    assert_eq!(engine.receive()[..5], [101, 0, 0, 0, 5]);
    assert_eq!(message(&engine.receive()), "the document was closed");
}

/// The longest that the engine works on one of the worst questions.
#[test]
fn names_that_take_very_long_use_up_the_time_for_a_file() {
    let text = format!("class A{{def a\ndef b(){{{}{}}}}}", "(".repeat(100_000), ")->a".repeat(100_000));
    let file = ("A.groovy", &text[..]);
    let mut engine = Engine::with(&[file]);
    let own = engine.mark(0, file, at(&text, "a\n"));
    let is_soon = support::worked::is_within(1_200.0, || {
        let ask = |engine: &mut Engine| uses(&engine.scan(file.0, text.as_bytes(), own, 0)).0;
        let (took, found) = support::worked::time(&mut engine, |engine| &engine.0, ask);
        assert_eq!((found.len(), found.last().map(|place| place.2)), (10_000, Some(0)));
        took
    });
    assert!(is_soon);
}

#[test]
fn a_million_small_files_and_the_hardest_questions_leave_time_for_others() {
    // As many as a test may take; what each one costs does not go up with their number.
    let count = 100_000;
    let mut engine = Engine::start();
    let time = |engine: &mut Engine, ask: &dyn Fn(&mut Engine) -> Vec<u8>| {
        support::worked::time(engine, |engine| &engine.0, ask)
    };
    let fill = |engine: &mut Engine, from: u32, to: u32| {
        for file in from..to {
            engine.give(file, "A.java", format!("class A{file} extends A{} {{ void a() {{ }} }}", file / 2).as_bytes());
        }
        Vec::new()
    };
    let (once, _) = time(&mut engine, &|engine| fill(engine, 0, count / 2));
    let (twice, _) = time(&mut engine, &|engine| fill(engine, count / 2, count));
    assert!(twice < once * 2.0 + 100.0, "{once} ms for the first half and {twice} ms for the second");
    let text = "class Use { void a(A7 b, Object c) { b.a(); c.b().a(); } }";
    engine.open(1, "Use.java", text);
    let known = followed(&engine.follow(text, "a(); c", 0));
    assert_eq!((known.what, known.places), (1, vec![(7, 0, 2, 1)]));
    let all = followed(&engine.follow(text, "a(); } }", 0));
    assert_eq!((all.what, all.places.len(), all.more), (0, 10_000, 1));
    let last = followed(&engine.follow(text, "a(); } }", 100_000));
    assert_eq!((last.places, last.more), (vec![(99_999, 0, 2, 0)], 0));
    let own = marks(&engine.follow(text, "a(); c", 0))[0];
    let found = uses(&engine.scan("Use.java", text.as_bytes(), (7, own.2), DOCUMENT));
    assert_eq!(found.0, [(0, 2, 2), (0, 255, 1), (0, 255, 0)]);
}

#[test]
fn uses_go_by_the_index_as_it_is_now() {
    let above = ("Base.java", "interface Base { int size(); }");
    let own = ("A.java", "class A { public int size() { return 1; } }");
    let mut engine = Engine::with(&[above, own]);
    let size = engine.mark(1, own, at(own.1, "size"));
    let text = "class Use { int a(Base b) { return b.size(); } }";
    let scan = |engine: &mut Engine| uses(&engine.scan("Use.java", text.as_bytes(), size, DOCUMENT)).0;
    assert_eq!(scan(&mut engine), [(0, 255, 2)]);
    engine.give(2, "B.java", b"class B extends A implements Base { }");
    assert_eq!(scan(&mut engine), [(0, 255, 0)]);
    engine.ask(57, 2, &[]);
    assert_eq!(scan(&mut engine), [(0, 255, 2)]);
}

#[test]
fn an_index_is_written_and_read_back_by_another_engine() {
    let mut engine = Engine::with(&[SHELF]);
    let fields = [string(CRATE.0.as_bytes()), string(CRATE.1.as_bytes()), string(b""), b"12345678".to_vec()].concat();
    assert_eq!(engine.ask(56, 9, &fields)[4], 5);
    let (bytes, count) = engine.written();
    assert_eq!(count, 1);
    for size in [1, 100, usize::MAX] {
        let mut other = Engine::with(&[CRATE, SHELF]);
        assert_eq!(stamps(&other.read_back(&bytes, size)), [(0, [0; 8]), (9, *b"12345678")]);
        assert_eq!(other.written().0, bytes);
        let text = "class Use { int a(Crate a, Shelf b) { return a.size() + b.size(); } }";
        for engine in [&mut engine, &mut other] {
            engine.open(1, "Use.java", text);
            assert_eq!(followed(&engine.follow(text, "size() +", 0)).places, [(9, 2, 2, 1)]);
            assert_eq!(followed(&engine.follow(text, "size(); }", 0)).places, [(0, 1, 2, 1)]);
            engine.ask(2, 1, &[]);
        }
    }
    // One without files as well.
    engine.ask(58, 0, &[]);
    let (bytes, _) = engine.written();
    assert_eq!(stamps(&engine.read_back(&bytes, 5)), []);
}

#[test]
fn an_index_that_does_not_fit_is_refused_and_none_is_left() {
    let mut engine = Engine::with(&[SHELF]);
    let (bytes, _) = engine.written();
    let line = bytes.iter().position(|&b| b == b'\n').unwrap();
    let (mut older, mut damaged) = (bytes.clone(), bytes.clone());
    older[line - 1] ^= 1;
    damaged[line + 20] ^= 1;
    let is_empty = |engine: &mut Engine| {
        stamps(&{
            let (bytes, _) = engine.written();
            engine.read_back(&bytes, 1000)
        })
        .is_empty()
    };
    let other = ("another version of the engine wrote this index".to_owned(), 7);
    let broken = ("the bytes of the index are damaged".to_owned(), 7);
    for (bytes, why) in
        [(&older[..], &other), (&damaged, &broken), (&bytes[..bytes.len() - 1], &broken), (b"", &broken)]
    {
        engine.give(0, SHELF.0, SHELF.1.as_bytes());
        assert_eq!(&refused(&engine.read_back(bytes, usize::MAX)), why);
        assert_eq!(refused(&engine.ask(61, 0, &string(b"a"))), ("no parts of an index are due".to_owned(), 0));
        assert!(is_empty(&mut engine));
    }
    // One that is given up, by a request of its own or by one that changes the index.
    let first = [numbers(&[bytes.len() as u32]), string(&bytes[..50])].concat();
    for give_up in [57, 58, 59] {
        engine.give(0, SHELF.0, SHELF.1.as_bytes());
        assert_eq!(engine.ask(60, 0, &first)[4], 5);
        engine.ask(give_up, 5, &[]);
        assert_eq!(engine.ask(61, 0, &string(&bytes[50..]))[4], 0);
        assert!(is_empty(&mut engine));
    }
    // While it comes, there is no index.
    engine.give(0, SHELF.0, SHELF.1.as_bytes());
    let text = "class Use { int a(Shelf a) { return a.size(); } }";
    engine.open(1, "Use.java", text);
    engine.ask(60, 0, &first);
    assert_eq!(engine.follow(text, "size", 0)[4], 3);
    assert_eq!(stamps(&engine.ask(61, 0, &string(&bytes[50..]))).len(), 1);
    assert_eq!(engine.follow(text, "size", 0)[4], 23);
    engine.ask(60, 0, &first);
    assert_eq!(refused(&engine.ask(61, 0, &string(&bytes))), ("the parts are longer than the file".to_owned(), 0));
}

#[test]
fn no_file_has_the_number_that_means_none() {
    let mut engine = Engine::start();
    assert_eq!(message(&engine.give(DOCUMENT, SHELF.0, SHELF.1.as_bytes())), "no file has this number");
    // A stamp has all of its bytes.
    let fields = [string(SHELF.0.as_bytes()), string(SHELF.1.as_bytes()), string(b""), vec![1; 7]].concat();
    assert_eq!(message(&engine.ask(56, 1, &fields)), "the request ends early");
}

/// A large index comes and goes in slices, with what is asked meanwhile answered between them.
#[test]
fn other_requests_are_answered_while_an_index_comes_and_goes() {
    let members = |file: usize| (0..200).map(|i| format!("int member{file}x{i};")).collect::<String>();
    let files: Vec<_> = (0..700).map(|i| ("A.java", format!("class A{i} {{ {} }}", members(i)))).collect();
    let files: Vec<_> = files.iter().map(|(name, text)| (*name, &text[..])).collect();
    let mut engine = Engine::with(&files);
    engine.open(1, "a.txt", "text");
    let view = numbers(&[0, 1]);
    engine.send(100, 59, 0, &[]);
    (0..3).for_each(|i| engine.send(200 + i, 3, 1, &view));
    let (mut bytes, mut order) = (Vec::new(), Vec::new());
    loop {
        let reply = engine.receive();
        order.push(u32::from_le_bytes(reply[..4].try_into().unwrap()));
        if reply[0] == 100 {
            bytes.extend(&reply[14..]);
            if reply[9] == 0 {
                break;
            }
        }
    }
    assert!(bytes.len() > 3_000_000 && order[..4].contains(&200), "{order:?} for {} bytes", bytes.len());
    while !order.contains(&202) {
        order.push(u32::from(engine.receive()[0]));
    }
    // All of it at once.
    engine.send(100, 60, 0, &[numbers(&[bytes.len() as u32]), string(&bytes)].concat());
    engine.send(101, 3, 1, &view);
    let replies = [engine.receive(), engine.receive()];
    assert_eq!((replies[0][0], replies[1][0]), (101, 100));
    assert_eq!(stamps(&replies[1]).len(), 700);
}

/// Where the uses in a reply start, each with its verdict.
fn starts(reply: &[u8]) -> Vec<(u32, u8)> {
    let mut fields = Fields(&reply[6..]);
    fields.text();
    let mut starts = Vec::new();
    for _ in 0..fields.number() {
        starts.push(fields.number());
        (0..3).for_each(|_| _ = fields.number());
        fields.byte();
        fields.text();
    }
    fields.byte();
    let count = fields.number() as usize;
    assert_eq!((reply[4], count), (3, starts.len()));
    starts.into_iter().map(|start| (start, fields.byte())).collect()
}

fn at(text: &str, name: &str) -> u32 {
    text.find(name).unwrap() as u32
}

/// A mark goes by what a declaration is, and the text around it may be another one than when the host was told of it.
#[test]
fn a_file_that_changed_since_is_read_again_by_itself() {
    let old = "class Pot { int size; int count; int all() { return size + count; } }";
    let new =
        "// A comment that moves all.\nclass Pot { int more; int size; int count; int all() { return size + count; } }";
    let use_of_it = "class Use { int a(Pot a) { return a.size + a.more; } }";
    let own = [(at(new, "size"), 1), (at(new, "size +"), 1)];
    // A file on the disk, and an open document that is not saved.
    for is_open in [false, true] {
        let mut engine = Engine::with(&[("Pot.java", old), ("Use.java", use_of_it)]);
        let size = engine.mark(0, ("Pot.java", old), at(old, "size"));
        let mut found = |of: (u32, u32)| {
            if is_open {
                engine.open(3, "Pot.java", new);
                let reply = engine.ask(11, 3, &numbers(&[at(new, "size"), 0, of.0, of.1, 0]));
                engine.ask(2, 3, &[]);
                return starts(&reply);
            }
            starts(&engine.scan("Pot.java", new.as_bytes(), of, 0))
        };
        assert_eq!(found(size), own);
        // The index has the new text now.
        assert_eq!(found(size), own);
        assert_eq!(engine.mark(0, ("Pot.java", new), at(new, "size")), size);
        let elsewhere = engine.scan("Use.java", use_of_it.as_bytes(), size, 1);
        assert_eq!(starts(&elsewhere), [(at(use_of_it, "size"), 1)]);
        engine.open(1, "Use.java", use_of_it);
        let reply = engine.ask(10, 1, &numbers(&[at(use_of_it, "more"), 0, 1]));
        assert_eq!(first(&reply), (0, at(new, "more")));
    }
}

/// There is none that is surely the same any more, whatever the host is told of meanwhile.
#[test]
fn a_declaration_that_is_gone_has_to_be_asked_for_again() {
    let old = "class Pot { int size; int count; }";
    let lost = ("the file changed; its declarations have to be asked for again".to_owned(), 8);
    let text = "class Use { int f(Pot a, Object b) { return a.count + a.size + b.c().size; } }";
    for new in [
        "class Pot { int many; int count; }",
        "class Jar { int size; int count; }",
        "class Pot { int size; int size; int count; }",
        "class Pot { int size() { return 1; } int count; }",
        "",
    ] {
        let mut engine = Engine::with(&[("Pot.java", old)]);
        let size = engine.mark(0, ("Pot.java", old), at(old, "size"));
        let count = engine.mark(0, ("Pot.java", old), at(old, "count"));
        assert_eq!(refused(&engine.scan("Pot.java", new.as_bytes(), size, 0)), lost, "{new}");
        engine.open(1, "Use.java", text);
        // Places in the file, of another name and of one that is not known.
        for name in ["count", "size", "size; }"] {
            engine.follow(text, name, 0);
            assert_eq!(refused(&engine.scan("Pot.java", new.as_bytes(), size, 0)), lost, "{new}");
            assert_eq!(refused(&engine.scan("Use.java", b"class Use { int size; }", size, DOCUMENT)), lost, "{new}");
        }
        // So it is for an index that is written and read back.
        let (bytes, _) = engine.written();
        stamps(&engine.read_back(&bytes, 1000));
        assert_eq!(refused(&engine.scan("Use.java", text.as_bytes(), size, DOCUMENT)), lost, "{new}");
        if new.contains("Pot") {
            let own = (at(new, "count"), 1);
            assert_eq!(starts(&engine.scan("Pot.java", new.as_bytes(), count, 0)), [own], "{new}");
        }
    }
}

/// Another declaration stands where one was, which is found where it is now.
#[test]
fn a_mark_does_not_go_by_the_place() {
    let old = "class A {\n int size() { return 1; }\n int area() { return 2; }\n}\n";
    let new = "class A {\n int area() { return 2; }\n int size() { return 1; }\n}\n";
    let text = "class U { int f(A a) { return a.size() + a.area(); } }";
    let mut engine = Engine::with(&[("A.java", old), ("B.java", "class B { int depth; }")]);
    let size = engine.mark(0, ("A.java", old), at(old, "size"));
    assert_eq!(at(old, "size"), at(new, "area"));
    let wanted = [(at(text, "size"), 1)];
    assert_eq!(starts(&engine.scan("U.java", text.as_bytes(), size, 2)), wanted);
    engine.give(0, "A.java", new.as_bytes());
    assert_eq!(starts(&engine.scan("U.java", text.as_bytes(), size, 2)), wanted);
    let (bytes, _) = engine.written();
    let mut other = Engine::start();
    stamps(&other.read_back(&bytes, 1000));
    assert_eq!(starts(&other.scan("U.java", text.as_bytes(), size, 2)), wanted);
    assert_eq!(starts(&other.scan("A.java", new.as_bytes(), size, 0)), [(at(new, "size"), 1)]);
}

/// Each place of a reply has its mark, also when they are in more declarations than are looked at in one go.
#[test]
fn every_place_that_is_told_of_has_its_mark() {
    let one = format!("class B {{ {} }}", "int size; int a;".repeat(20_000));
    let files: Vec<_> = (0..4).map(|_| ("B.java", &one[..])).chain([SHELF]).collect();
    let text = "class U { int f(Object o) { return o.b().size; } }";
    let mut engine = Engine::with(&files);
    engine.open(1, "U.java", text);
    let mut all = Vec::new();
    while all.len() % 10_000 == 0 {
        all.extend(marks(&engine.follow(text, "size", all.len() as u32)));
    }
    assert_eq!(all.len(), 80_001);
    assert!(all.iter().all(|place| place.2 != 0));
    let last = all[80_000];
    assert_eq!((last.0, last.1), (4, at(SHELF.1, "size")));
    assert_eq!(starts(&engine.scan(SHELF.0, SHELF.1.as_bytes(), (4, last.2), 4)), [(last.1, 1)]);
}

/// The marks are those of the file that a place is in, also when the one before it is in another file.
#[test]
fn a_mark_is_that_of_the_file_of_its_place() {
    let files = [("A.java", "class A { int a; int size; }"), ("B.java", "class B { int b; int size; }")];
    let text = "class U { int size; int f(Object o) { return o.b().size; } }";
    let mut engine = Engine::with(&[files[0], files[1], ("U.java", text)]);
    engine.open(1, "U.java", text);
    let places = marks(&engine.ask(10, 1, &numbers(&[at(text, "size; } }"), 0, 2])));
    assert_eq!(places.iter().map(|place| place.0).collect::<Vec<_>>(), [DOCUMENT, 0, 1]);
    for (&(file, start, mark), text) in places.iter().zip([text, files[0].1, files[1].1]) {
        let file = if file == DOCUMENT { 2 } else { file };
        let name = format!("{file}.java");
        assert!(starts(&engine.scan(&name, text.as_bytes(), (file, mark), file)).contains(&(start, 1)), "{file}");
    }
}

/// Where the uses in a reply start and end.
fn spans(reply: &[u8]) -> Vec<(u32, u32)> {
    uses(reply);
    let mut fields = Fields(&reply[6..]);
    fields.text();
    let mut spans = Vec::new();
    for _ in 0..fields.number() {
        spans.push((fields.number(), fields.number()));
        (0..2).for_each(|_| _ = fields.number());
        fields.byte();
        fields.text();
    }
    spans
}

/// Whatever is misread in the code, no use is missing: those by type are all that there are by the names that the
/// declaration goes by.
#[test]
fn the_uses_by_type_are_those_by_name() {
    let all = include_str!("../../incant-core/src/navigation/types/tests/forms.txt").strip_prefix("## ").unwrap();
    let mut count = 0;
    for form in all.split("\n## ") {
        let files: Vec<_> = form.split("\n# ").skip(1).map(|file| file.split_once('\n').unwrap()).collect();
        let mut engine = Engine::with(&files);
        let by_name = |engine: &mut Engine, (path, text): (&str, &str), name: &str| {
            let fields = [string(name.as_bytes()), string(path.as_bytes()), string(text.as_bytes()), numbers(&[0])];
            let reply = engine.ask(20, 0, &fields.concat());
            let mut fields = Fields(&reply[6..]);
            assert_eq!(fields.text(), name);
            let mut spans = Vec::new();
            for _ in 0..fields.number() {
                spans.push((fields.number(), fields.number()));
                (0..2).for_each(|_| _ = fields.number());
                fields.byte();
                fields.text();
            }
            spans
        };
        for (number, &(path, text)) in (0..).zip(&files) {
            engine.open(1, path, text);
            for (place, _) in text.match_indices("/*=") {
                let start = place + text[place..].find("*/").unwrap() + 2;
                let start = start + usize::from(text[start..].starts_with('@'));
                let end = text[start..]
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .map_or(text.len(), |end| start + end);
                let name = &text[start..end];
                let reply = engine.ask(10, 1, &numbers(&[start as u32, 0, number]));
                let own = marks(&reply).into_iter().find(|place| (place.0, place.1) == (DOCUMENT, start as u32));
                // What is declared in a function has no mark.
                let Some((_, _, mark)) = own.filter(|own| own.2 != 0) else { continue };
                for (other, &file) in (0..).zip(&files) {
                    let found = spans(&engine.scan(file.0, file.1.as_bytes(), (number, mark), other));
                    let mut names: Vec<_> = found
                        .iter()
                        .map(|place| file.1[place.0 as usize..place.1 as usize].trim_matches('`'))
                        .collect();
                    names.push(name);
                    names.sort_unstable();
                    names.dedup();
                    let mut wanted: Vec<_> = names.iter().flat_map(|name| by_name(&mut engine, file, name)).collect();
                    wanted.sort_unstable();
                    assert_eq!(found, wanted, "{name} of {path} in {}: {form}", file.0);
                    count += found.len();
                }
            }
            engine.ask(2, 1, &[]);
        }
    }
    assert!(count > 1000, "{count}");
}

/// Kotlin may write a name in backticks, which the bytes of the name alone do not show.
#[test]
fn names_in_backticks_are_among_the_uses() {
    let text = "fun f(a: Shelf) = a.size + a.`size` + a.getSize() + a.`getSize`()";
    let shelf = ("Shelf.java", "public class Shelf { public int getSize() { return 1; } }");
    let mut engine = Engine::with(&[shelf]);
    let size = engine.mark(0, shelf, at(shelf.1, "getSize"));
    let wanted = ["size + ", "`size`", "getSize() + ", "`getSize`"].map(|name| (at(text, name), 1));
    assert_eq!(starts(&engine.scan("a.kt", text.as_bytes(), size, DOCUMENT)), wanted);
}

/// Members in the texts of Groovy are there by name, and so they are by type.
#[test]
fn names_in_texts_of_groovy_are_among_the_uses() {
    let text = "def f(Shelf a) { \"$a.size\"; \"$a.next.size and ${a.size}\"; \"\"\"$a.size\"\"\"\n\
                 def b = /w $a.size/\n def c = $/c $a.size/$\n '$a.size' }";
    let shelf = ("Shelf.java", "public class Shelf { public int size; public Shelf next; }");
    let mut engine = Engine::with(&[shelf, ("a.groovy", text)]);
    let size = engine.mark(0, shelf, at(shelf.1, "size"));
    let wanted: Vec<_> = text.match_indices("size").map(|found| (found.0 as u32, 0)).collect();
    assert_eq!(starts(&engine.scan("a.groovy", text.as_bytes(), size, 1)), wanted[..6]);
}

/// What a rename has to know of a declaration beside its uses: 1 for one that something outside may declare or call
/// too, 2 for one that misses a file, 4 for one without a name of its own.
#[test]
fn a_reply_tells_what_the_uses_do_not_show() {
    let file = ("A.java", "public class A { public int size() { return 1; } }");
    for (name, text, of, wanted) in [
        ("B.java", "class B { int size() { return 1; } }", "size", 0),
        ("B.java", "class B implements AutoCloseable { public void close() { } }", "close", 1),
        ("B.java", "class B implements AutoCloseable { public void open() { } }", "open", 0),
        ("B.java", "import lib.C; class B extends C { public void open() { } }", "open", 1),
        ("B.java", "class B extends C { public void open() { } } class C implements Runnable { }", "open", 0),
        ("B.java", "class B extends C { public void run() { } } class C implements Runnable { }", "run", 1),
        ("B.java", "class B { public void run() { } } class C extends B implements Runnable { }", "run", 1),
        ("B.java", "class B { public String toString() { return null; } }", "toString", 1),
        ("B.java", "@interface B { int value(); }", "value", 1),
        ("B.java", "@interface B { int size(); }", "size", 0),
        ("B.java", "class B extends Gone { int open() { return 1; } }", "open", 2),
        ("B.java", "class B { B() { } }", "B() {", 4),
        ("B.kt", "class B : lib.C() { fun open() = 1 }", "open", 0),
        ("B.kt", "class B : lib.C() { override fun open() = 1 }", "open", 1),
        ("B.kt", "class B : lib.C() { override val open = 1 }", "open", 1),
        ("B.kt", "open class B { open fun run() = 1 }\nclass C : B(), Runnable", "run", 1),
        ("B.kt", "class B { operator fun plus(a: B) = a }", "plus", 1),
        ("B.kt", "class B { operator fun component12() = 1 }", "component12", 1),
        ("B.kt", "operator fun A.invoke() = 1", "invoke", 1),
        ("B.kt", "class B { companion object { val a = 1 } }", "object", 4),
        ("B.kt", "class B { companion object Foo }", "Foo", 0),
        ("B.groovy", "class B { B leftShift(int a) { this } }", "leftShift", 1),
        ("B.groovy", "class B { B open(int a) { this } }", "open", 0),
        // Kotlin and Groovy may call those of Java by a sign.
        ("B.java", "class B { public B plus(B a) { return a; } }", "plus", 0),
    ] {
        let mut engine = Engine::with(&[file, (name, text)]);
        // What has no name is only found where it is used.
        let use_of_it = "class Use { int f() { return B.Companion.a(); } }";
        let place = if of == "object" { (use_of_it, "Companion") } else { (text, of) };
        engine.open(1, if of == "object" { "Use.java" } else { name }, place.0);
        let reply = engine.ask(10, 1, &numbers(&[at(place.0, place.1), 0, if of == "object" { DOCUMENT } else { 1 }]));
        let own = marks(&reply).into_iter().find(|place| place.1 == at(text, of));
        let reply = engine.scan(name, text.as_bytes(), (1, own.expect("a declaration").2), 1);
        assert_eq!(notes(&reply), wanted, "{text}");
        let meant = uses(&reply).0.iter().filter(|own| own.2 == 1).count();
        assert_eq!(meant, usize::from(of != "object"), "{text}");
    }
    let plus = "class B { public B plus(B a) { return a; } }";
    let mut engine = Engine::with(&[("A.kt", "class A"), ("B.java", plus)]);
    let own = engine.mark(1, ("B.java", plus), at(plus, "plus"));
    assert_eq!(notes(&engine.scan("B.java", plus.as_bytes(), own, 1)), 1);
}

/// A use that would be known if no file were missing says so, and those that have nothing to do with it do not.
#[test]
fn a_reply_tells_when_a_missing_file_may_change_it() {
    let foo = ("p/Foo.java", "package p; public class Foo { public int size() { return 1; } }");
    let size = Engine::with(&[foo]).mark(0, foo, at(foo.1, "size"));
    let big = "package p; public class Big { public int size() { return 2; } }";
    for (text, sure, wanted) in [
        ("package p; class U { int f(Foo a) { return a.size(); } }", 1, 0),
        ("package p; class U { int f(Big a) { return a.size(); } }", 0, 2),
        ("package p; class U extends Big { int f() { return size(); } }", 0, 2),
        ("package q; import p.*; class U { int f(Big a) { return a.size(); } }", 0, 2),
        ("package q; import p.Big; class U { int f(Big a) { return a.size(); } }", 0, 2),
        ("package p; class U { int f(Object a) { return a.b().size(); } }", 0, 0),
    ] {
        let mut engine = Engine::with(&[foo]);
        let reply = engine.scan("U.java", text.as_bytes(), size, DOCUMENT);
        assert_eq!((uses(&reply).0, notes(&reply)), (vec![(0, 255, sure)], wanted), "{text}");
        // With the file there, it is surely another one.
        engine.give(1, "p/Big.java", big.as_bytes());
        let reply = engine.scan("U.java", text.as_bytes(), size, DOCUMENT);
        assert_eq!(notes(&reply), 0, "{text}");
        let wanted = if text.contains("Big") { 2 } else { sure };
        assert_eq!(uses(&reply).0, [(0, 255, wanted)], "{text}");
    }
    // What is sure all the same does not.
    let foo_below = ("p/Foo.java", "package p; public class Foo extends Big { public int size; }");
    let text = "package p; class U { int f(Foo a) { return a.size; } }";
    let mut engine = Engine::with(&[foo_below]);
    let field = engine.mark(0, foo_below, at(foo_below.1, "size"));
    let reply = engine.scan("U.java", text.as_bytes(), field, DOCUMENT);
    assert_eq!((uses(&reply).0, notes(&reply)), (vec![(0, 255, 1)], 0));
    // One that inherits from a type that is not there may be above or below any other.
    let below = ("p/V.java", "package p; class V extends Big { public int size() { return 1; } }");
    let mut engine = Engine::with(&[foo, below]);
    let reply = engine.scan(below.0, below.1.as_bytes(), size, 1);
    assert_eq!((uses(&reply).0, notes(&reply)), (vec![(0, 2, 0)], 2));
    for below in [
        "package q; class V extends p.Big { public int size() { return 1; } }",
        "package q; import p.Big; class V extends Big { public int size() { return 1; } }",
    ] {
        let mut engine = Engine::with(&[foo, ("q/V.java", below)]);
        assert_eq!(uses(&engine.scan("q/V.java", below.as_bytes(), size, 1)).0, [(0, 2, 0)], "{below}");
    }
    // A file that is refused counts as one that is not there.
    let mut engine = Engine::with(&[foo]);
    assert_eq!(engine.give(1, "p/Big.java", &[big.as_bytes(), &vec![b' '; 2 << 20]].concat())[4], 0);
    let text = "package p; class U { int f(Big a) { return a.size(); } }";
    assert_eq!(notes(&engine.scan("U.java", text.as_bytes(), size, DOCUMENT)), 2);
}

/// Questions and changes of the index go in the order in which they come.
#[test]
fn a_question_is_answered_by_the_index_as_it_was_when_it_came() {
    let text = format!("class Use {{ int a(Shelf a) {{ return a.size(); }}\n{} }}", "int b;\n".repeat(20_000));
    for change in [57, 58] {
        let mut engine = Engine::with(&[SHELF]);
        let size = engine.mark(0, SHELF, at(SHELF.1, "size"));
        engine.open(1, "Use.java", &text);
        let ask = numbers(&[at(&text, "size"), 0, DOCUMENT]);
        engine.send(100, 10, 1, &ask);
        engine.send(101, change, 0, &[]);
        engine.send(102, 56, 3, &[string(b"Other.java"), string(b"class Other { }")].concat());
        engine.send(103, 11, 1, &numbers(&[at(&text, "size"), 0, 0, size.1, DOCUMENT]));
        let replies: Vec<_> = (0..4).map(|_| engine.receive()).collect();
        let order: Vec<_> = replies.iter().map(|reply| reply[0]).collect();
        assert_eq!(order, [100, 101, 102, 103], "{change}");
        assert_eq!(followed(&replies[0]).places, [(0, 1, 2, 1)]);
        assert_eq!(message(&replies[3]), "the index knows of no declaration there");
    }
}

/// A large file, or many of them, hold up nothing that does not go by them.
#[test]
fn what_does_not_go_by_the_index_waits_for_no_file() {
    let mut engine = Engine::start();
    let text = "class Use { int size; int a() { return size; } }";
    engine.open(1, "Use.java", text);
    let large = format!("class Large {{\n{}}}\n", "  int a(int b) { return b; }\n".repeat(60_000));
    let give = [string(b"Large.java"), string(large.as_bytes())].concat();
    (0..4).for_each(|file| engine.send(100 + file, 56, file, &give));
    engine.send(110, 11, 1, &numbers(&[at(text, "size")]));
    engine.send(111, 10, 1, &numbers(&[at(text, "size;")]));
    let order: Vec<_> = (0..6).map(|_| engine.receive()[0]).collect();
    assert_eq!(order, [110, 111, 100, 101, 102, 103]);
}

/// Of several documents as well: what one question lets the index know of its document comes after the answer to those
/// before it.
#[test]
fn questions_of_several_documents_go_in_their_order() {
    let files = [("Top.java", "class Top { int size() { return 1; } }"), ("Mid.java", "class Mid extends Top { }")];
    let user = format!("class Use {{ int a(Mid a) {{\n{} return 1; }} }}", "a.size();\n".repeat(900));
    let own = "class Mid extends Top { int size() { return 2; } }";
    for (user_number, own_number) in [(1, 2), (2, 1)] {
        let mut engine = Engine::with(&files);
        engine.open(user_number, "Use.java", &user);
        engine.open(own_number, "Mid.java", own);
        engine.open(3, "Use.java", &user);
        let of = numbers(&[at(&user, "size"), 0, 0, engine.mark(0, files[0], at(files[0].1, "size")).1, DOCUMENT]);
        engine.send(100, 11, user_number, &of);
        engine.send(101, 10, own_number, &numbers(&[at(own, "size"), 0, 1]));
        engine.send(102, 11, 3, &of);
        engine.send(103, 11, own_number, &numbers(&[at(own, "size")]));
        let mut replies: Vec<_> = (0..4).map(|_| engine.receive()).collect();
        let by_name = replies.iter().position(|reply| reply[0] == 103).expect("an answer");
        replies.remove(by_name);
        let order: Vec<_> = replies.iter().map(|reply| reply[0]).collect();
        assert_eq!(order, [100, 101, 102], "{user_number}");
        let sure = |reply: &[u8]| uses(reply).0.iter().map(|place| place.2).collect::<Vec<_>>();
        assert!(sure(&replies[0]).iter().all(|&sure| sure == 1), "{user_number}");
        assert!(sure(&replies[2]).iter().all(|&sure| sure == 0), "{user_number}");
    }
}

/// A question that waits for a file is not answered before it, also when another one of the document is.
#[test]
fn a_question_waits_for_the_files_before_it() {
    let mut engine = Engine::start();
    let text = "class Use { int a(Large a) { return a.b; } }";
    engine.open(1, "Use.java", text);
    let large = format!("class Large {{\n  int b;\n{}}}\n", "  int a(int b) { return b; }\n".repeat(60_000));
    engine.send(100, 56, 0, &[string(b"Large.java"), string(large.as_bytes())].concat());
    engine.send(101, 10, 1, &numbers(&[at(text, "b;"), 0, DOCUMENT]));
    engine.send(102, 11, 1, &numbers(&[at(text, "b;")]));
    let replies: Vec<_> = (0..3).map(|_| engine.receive()).collect();
    assert_eq!(replies.iter().map(|reply| reply[0]).collect::<Vec<_>>(), [102, 100, 101]);
    assert_eq!(followed(&replies[2]).places.len(), 1);
}

/// What was known of a file is not true any more once its text is too large.
#[test]
fn a_text_that_got_too_large_takes_its_file_back() {
    let mut engine = Engine::with(&[SHELF]);
    let text = "class Use { int a(Shelf a) { return a.size(); } }";
    let size = engine.mark(0, SHELF, at(SHELF.1, "size"));
    assert_eq!(starts(&engine.scan("Use.java", text.as_bytes(), size, DOCUMENT)).len(), 1);
    let large = format!("{}{}", SHELF.1, "int b;\n".repeat(400_000));
    engine.scan("Shelf.java", large.as_bytes(), size, 0);
    assert_eq!(
        message(&engine.scan("Use.java", text.as_bytes(), size, DOCUMENT)),
        "the index knows of no declaration there"
    );
}
