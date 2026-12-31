//! What the engine keeps in memory, as Linux counts it. The limits leave room for the allocator.
#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};

struct Engine(Child);

fn string(value: &[u8]) -> Vec<u8> {
    [&(value.len() as u32).to_le_bytes()[..], value].concat()
}

impl Engine {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
        // As docs/protocol.md asks of a host.
        let release = "glibc.malloc.mmap_threshold=131072:glibc.malloc.trim_threshold=131072:glibc.malloc.arena_max=1";
        command.env("GLIBC_TUNABLES", release);
        Self(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap())
    }

    /// The reply to one request, which must not be an error, after any rows sent before it.
    fn ask(&mut self, operation: u8, document: u32, fields: &[u8]) -> Vec<u8> {
        let reply = self.answer(operation, document, fields);
        assert_ne!(reply[4], 0, "{}", String::from_utf8_lossy(&reply[9..]));
        reply
    }

    fn answer(&mut self, operation: u8, document: u32, fields: &[u8]) -> Vec<u8> {
        let body = [&7u32.to_le_bytes()[..], &[operation], &document.to_le_bytes(), fields].concat();
        self.0.stdin.as_mut().unwrap().write_all(&string(&body)).unwrap();
        loop {
            let output = self.0.stdout.as_mut().unwrap();
            let mut length = [0; 4];
            output.read_exact(&mut length).unwrap();
            let mut reply = vec![0; u32::from_le_bytes(length) as usize];
            output.read_exact(&mut reply).unwrap();
            if reply[..4] == 7u32.to_le_bytes() {
                return reply;
            }
        }
    }

    fn open(&mut self, document: u32, name: &str, content: &[u8]) {
        self.ask(1, document, &[string(name.as_bytes()), string(content)].concat());
        self.ask(3, document, &[0u32.to_le_bytes(), 60u32.to_le_bytes()].concat());
    }

    /// KiB in use: at the moment (`VmRSS`), of it all but the program itself (`RssAnon`), or the most so far (`VmHWM`).
    fn memory(&self, which: &str) -> usize {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.0.id())).unwrap();
        let line = status.lines().find(|l| l.starts_with(which)).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn an_outline_takes_a_few_times_the_file_and_nothing_stays_behind() {
    let line = "    public int size(Foo foo) { return foo.count + 12; } // end\n";
    let file = line.repeat(8 * 1024 * 1024 / line.len());
    let mut engine = Engine::start();
    engine.open(1, "A.java", file.as_bytes());
    let (open, kib) = (engine.memory("VmRSS"), file.len() / 1024);
    assert!(open < kib * 3 / 2 + 4096, "{open} KiB for an open file of {kib}");
    engine.ask(12, 1, &[]);
    // A reply is freed after it is sent; the next answer comes later than that.
    engine.ask(3, 1, &[0; 8]);
    let (peak, after) = (engine.memory("VmHWM"), engine.memory("VmRSS"));
    assert!(peak < open + kib * 11, "{peak} KiB at most for a file of {kib}");
    assert!(after < open + 1024, "{after} KiB after the outline, {open} before");
}

#[test]
fn typing_with_many_cursors_and_undo_steps_stays_small() {
    let mut engine = Engine::start();
    engine.open(1, "a.txt", "some text on a line\n".repeat(1000).as_bytes());
    let before = engine.memory("RssAnon");
    for _ in 0..5000 {
        engine.ask(5, 1, &string(b"k"));
    }
    let typed = engine.memory("RssAnon");
    println!("typing: {} KiB", typed - before);
    assert!(typed < before + 200, "{before} KiB before typing, {typed} after");
    let cursors = (0..1000u32).flat_map(|i| [5000 + i * 20; 2]).flat_map(u32::to_le_bytes);
    engine.ask(4, 1, &[1000u32.to_le_bytes().to_vec(), cursors.collect()].concat());
    for i in 0..300 {
        // Erasing ends the step of typing, so there are many steps.
        if i % 2 == 0 {
            engine.ask(5, 1, &string(b"k"))
        } else {
            engine.ask(7, 1, &[0, 0])
        };
    }
    let many = engine.memory("RssAnon");
    println!("many cursors: {} KiB", many - typed);
    assert!(many < typed + 14 * 1024, "{typed} KiB before many cursors, {many} after");
}

#[test]
fn small_documents_are_cheap() {
    let mut engine = Engine::start();
    engine.open(0, "a.md", b"hi");
    let before = engine.memory("RssAnon");
    for i in 1..=20 {
        engine.open(i, "a.md", b"hi");
    }
    let each = (engine.memory("RssAnon") - before) / 20;
    println!("a small document: {each} KiB");
    assert!(each < 30, "{each} KiB for each small Markdown document");
}

fn cursors(places: impl Iterator<Item = u32>) -> Vec<u8> {
    let places: Vec<u8> = places.flat_map(|at| [at; 2]).flat_map(u32::to_le_bytes).collect();
    [&(places.len() as u32 / 8).to_le_bytes()[..], &places].concat()
}

#[test]
fn a_long_run_of_typing_with_many_cursors_is_one_small_step() {
    let mut engine = Engine::start();
    engine.open(1, "a.txt", "some text on a line\n".repeat(1000).as_bytes());
    engine.ask(4, 1, &cursors((0..1000).map(|i| i * 20)));
    let before = engine.memory("VmRSS");
    for _ in 0..200 {
        engine.ask(5, 1, &string(b"k"));
    }
    let after = engine.memory("VmRSS");
    assert!(after < before + 3 * 1024, "{before} KiB before typing, {after} after");
}

#[test]
fn erasing_until_cursors_meet_one_after_another_stays_small() {
    let mut engine = Engine::start();
    engine.open(1, "a.txt", ("x".repeat(99) + "\n").repeat(5100).as_bytes());
    engine.ask(4, 1, &cursors((1..1000).map(|i| i * (i + 1) / 2)));
    let before = engine.memory("VmRSS");
    for _ in 0..700 {
        engine.ask(7, 1, &[0, 0]);
    }
    let after = engine.memory("VmRSS");
    assert!(after < before + 14 * 1024, "{before} KiB before erasing, {after} after");
}

#[test]
fn a_host_that_does_not_read_is_held_up_and_nothing_is_lost() {
    let mut engine = Engine::start();
    engine.open(1, "a.txt", b"");
    let mut input = engine.0.stdin.take().unwrap();
    let body = [&7u32.to_le_bytes()[..], &[5], &1u32.to_le_bytes(), &string(&[b'x'; 50_000])].concat();
    let request = string(&body);
    let writer = std::thread::spawn(move || (0..600).for_each(|_| input.write_all(&request).unwrap()));
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(!writer.is_finished());
    assert!(engine.memory("VmRSS") < 20 * 1024, "{} KiB while nobody reads", engine.memory("VmRSS"));
    let mut replies = 0;
    let output = engine.0.stdout.as_mut().unwrap();
    let mut length = [0; 4];
    while output.read_exact(&mut length).is_ok() {
        let mut reply = vec![0; u32::from_le_bytes(length) as usize];
        output.read_exact(&mut reply).unwrap();
        replies += usize::from(reply[..4] == 7u32.to_le_bytes() && reply[4] == 2);
    }
    writer.join().unwrap();
    assert_eq!(replies, 600);
}

#[test]
fn tidying_many_lines_takes_little_for_each() {
    for last in ["", "a"] {
        let file = "  \n".repeat(8 * 1024 * 1024 / 3) + last;
        let mut engine = Engine::start();
        engine.open(1, "a.txt", file.as_bytes());
        let (open, kib) = (engine.memory("VmRSS"), file.len() / 1024);
        engine.ask(44, 1, &[3]);
        let peak = engine.memory("VmHWM");
        assert!(peak < open + kib * 14, "{peak} KiB at most, and {open} before, for a file of {kib}");
    }
}

#[test]
fn settings_that_are_too_large_are_not_copied() {
    let mut engine = Engine::start();
    engine.open(1, "a.txt", b"");
    let kib = 32 * 1024;
    let open = engine.memory("VmRSS");
    // None of it is UTF-8, so that it would become three times as long.
    let one = [&1u32.to_le_bytes()[..], &string(b"a"), &string(&vec![0xFF; kib * 1024])].concat();
    assert_eq!(engine.answer(45, 1, &one)[4], 0);
    // Files without anything in them, as many as fit.
    let many = [string(b""), string(b"")].concat().repeat(kib * 1024 / 8);
    let many = [&(kib as u32 * 1024 / 8).to_le_bytes()[..], &many].concat();
    assert_eq!(engine.answer(45, 1, &many)[4], 0);
    let peak = engine.memory("VmHWM");
    assert!(peak < open + kib * 3 / 2, "{peak} KiB at most, and {open} before, for a request of {kib}");
}

#[test]
fn lines_that_do_not_fit_are_not_copied() {
    let mut engine = Engine::start();
    let kib = 80 * 1024;
    engine.open(1, "a.txt", b"a\n");
    engine.open(2, "b.txt", &b"words of a line\n".repeat(kib * 1024 / 16));
    // From here on, as opening took room of its own.
    std::fs::write(format!("/proc/{}/clear_refs", engine.0.id()), "5").unwrap();
    let before = engine.memory("VmRSS") + kib / 2;
    let all = kib as u32 * 64;
    let fields: Vec<u8> = [2, 0, all, 0, 1].into_iter().flat_map(u32::to_le_bytes).collect();
    let reply = engine.answer(43, 1, &fields);
    assert_eq!(String::from_utf8_lossy(&reply[9..reply.len() - 1]), "the document would grow too large");
    let peak = engine.memory("VmHWM");
    assert!(peak <= before, "{peak} KiB at most, and {before} before, for {kib} that do not fit");
}

#[test]
fn a_replacement_that_grows_too_large_stops_early() {
    let mut engine = Engine::start();
    engine.open(1, "a.txt", "a\n".repeat(400).as_bytes());
    let open = engine.memory("VmRSS");
    let mib = 1024 * 1024;
    let new = string(&vec![b'x'; mib]);
    let starts: Vec<u8> = [400].into_iter().chain((0..400).map(|i| 2 * i)).flat_map(u32::to_le_bytes).collect();
    let places = [&string(b"a")[..], &new, &starts].concat();
    let all = [&string(b"a")[..], &[1], &new, &[0]].concat();
    // 400 MiB in all, of which 64 are the most.
    for (operation, fields) in [(41, places), (28, all)] {
        let reply = engine.answer(operation, 1, &fields);
        assert_eq!(String::from_utf8_lossy(&reply[9..reply.len() - 1]), "the new text would be too large");
    }
    let peak = engine.memory("VmHWM");
    assert!(peak < open + 200 * 1024, "{peak} KiB at most, and {open} before");
}

#[test]
fn a_document_at_its_largest_does_not_grow() {
    let mut engine = Engine::start();
    let line = [&[b'.'; 1022][..], b"a\n"].concat();
    let mut content = line.repeat(256 * 1024);
    content.truncate(content.len() - 2);
    // One byte is left.
    engine.open(1, "a.txt", &[&content[..], b"a"].concat());
    let change = |new: &[u8]| [&string(b"a")[..], &string(new), &1u32.to_le_bytes(), &1022u32.to_le_bytes()].concat();
    let mut refused = |operation: u8, fields: &[u8], why: &str| {
        let reply = engine.answer(operation, 1, fields);
        let said = if reply[4] == 0 { String::from_utf8_lossy(&reply[9..reply.len() - 1]) } else { "".into() };
        assert_eq!(said, why, "operation {operation}");
    };
    let (new_text, document) = ("the new text would be too large", "the document would grow too large");
    refused(41, &change(b"abc"), new_text);
    refused(41, &change(b"ab"), "");
    // None is.
    refused(41, &change(b"ab"), new_text);
    refused(44, &[2], document);
    refused(41, &change(b"b"), "");
    refused(8, &[], "");
    refused(8, &[], "");
    refused(44, &[2], "");
}

/// What an edit adds counts, not the size of the document, and with it the file can still be opened again.
#[test]
fn a_large_document_takes_edits_that_fit() {
    let mib = 1024 * 1024;
    let said = |reply: Vec<u8>| {
        if reply[4] == 0 { String::from_utf8_lossy(&reply[9..reply.len() - 1]).into_owned() } else { "".into() }
    };
    let too_large = "the document would grow too large";
    // As few lines as there can be, so that this takes little.
    let content = |size: usize, start: &[u8]| {
        let mut content = vec![b'.'; size];
        content[..start.len()].copy_from_slice(start);
        content
    };
    let select = |anchor: u32, head: u32| [1, anchor, head].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
    let mut engine = Engine::start();
    engine.open(1, "a.txt", &content(65 * mib, b"a line\n"));
    assert_eq!(said(engine.answer(19, 1, &[5])), "", "a short line of a large document");
    engine.ask(4, 1, &select(20, 20));
    assert_eq!(said(engine.answer(19, 1, &[5])), too_large, "a line of 65 MiB");
    engine.ask(2, 1, &[]);
    // The mark at the start is not in the text, but in the file.
    for (mark, start) in [(0, &b"  {}\n"[..]), (3, b"\xEF\xBB\xBF  {}\n")] {
        engine.open(1, "a.js", &content(256 * mib - 1, start));
        engine.ask(4, 1, &select(2, 2));
        assert_eq!(said(engine.answer(6, 1, &[])), too_large, "a line break behind blanks");
        engine.ask(4, 1, &select(0, 0));
        let mut refused = |operation: u8, fields: &[u8], what: &str| {
            assert_eq!(said(engine.answer(operation, 1, fields)), too_large, "{what}, {mark}");
        };
        refused(19, &[0], "indent");
        refused(19, &[2], "comment");
        refused(19, &[5], "duplicate");
        refused(27, &string(b"("), "a bracket and its partner");
        refused(5, &string(b"ab"), "two letters");
        engine.ask(4, 1, &select(3, 3));
        assert_eq!(said(engine.answer(27, 1, &string(b"\n"))), too_large, "enter in brackets");
        engine.ask(5, 1, &string(b"a"));
        assert_eq!(said(engine.answer(5, 1, &string(b"a"))), too_large, "nothing is left, {mark}");
        // What goes away makes room.
        engine.ask(4, 1, &select(2, 4));
        for operation in [5, 27, 40] {
            assert_eq!(said(engine.answer(operation, 1, &string(b"xy"))), "", "operation {operation}, {mark}");
            engine.ask(8, 1, &[]);
        }
        let saved = engine.ask(13, 1, &[]);
        assert_eq!(saved.len(), 5 + 4 + 4 + 256 * mib);
        engine.ask(2, 1, &[]);
    }
}

/// A file over 256 MiB comes and goes in parts, and is edited like others but for what takes all of it at once.
#[test]
fn a_file_may_be_larger_than_a_request() {
    let mib = 1024 * 1024;
    let part = [&vec![b'.'; mib - 1][..], b"\n"].concat();
    let count = 300;
    let mut engine = Engine::start();
    let start = [string(b"a.txt"), string(b""), ((count * mib) as u32).to_le_bytes().to_vec(), string(&part)].concat();
    assert_eq!(engine.ask(49, 1, &start)[4], 5);
    for i in 1..count {
        assert_eq!(engine.ask(50, 1, &string(&part))[4], if i + 1 < count { 5 } else { 18 });
    }
    let (open, peak) = (engine.memory("VmRSS"), engine.memory("VmHWM"));
    assert!(peak < count * 1024 + 12 * 1024, "{open} KiB, {peak} at most for a file of {count} MiB");
    let select = |anchor: usize, head: usize| {
        [1, anchor, head].into_iter().flat_map(|n| (n as u32).to_le_bytes()).collect::<Vec<_>>()
    };
    let refused = |engine: &mut Engine, operation: u8, fields: &[u8], message: &str| {
        let reply = engine.answer(operation, 1, fields);
        assert_eq!((reply[4], String::from_utf8_lossy(&reply[9..reply.len() - 1])), (0, message.into()), "{operation}");
    };
    engine.open(2, "b.txt", b"b");
    engine.ask(3, 1, &[0; 8]);
    engine.ask(5, 1, &string(b"x"));
    let document = "the document is too large for this";
    refused(&mut engine, 23, &string(b"x"), document);
    refused(&mut engine, 26, &[], document);
    refused(&mut engine, 36, &string(b"x"), document);
    refused(&mut engine, 22, &[], document);
    refused(&mut engine, 44, &[1], document);
    refused(&mut engine, 34, &[2, 0, 0, 0, 0], document);
    assert_eq!(engine.answer(34, 2, &[1, 0, 0, 0, 0])[4], 0, "as the older one");
    refused(&mut engine, 13, &[], "the file has to be saved in parts");
    refused(&mut engine, 21, &[], "the file has to be saved in parts");
    engine.ask(4, 1, &select(0, 257 * mib));
    let selection = "too much is selected for this";
    refused(&mut engine, 17, &[], selection);
    refused(&mut engine, 19, &[1], selection);
    engine.ask(4, 1, &select(0, mib));
    assert_eq!(engine.ask(17, 1, &[]).len(), 5 + 1 + 4 + mib);
    engine.ask(4, 1, &select(mib, mib));
    assert_eq!(engine.ask(17, 1, &[]).len(), 5 + 1 + 4 + mib + 1, "a line, with the letter typed");
    engine.ask(19, 1, &[1]);
    // Of many cursors on one line it counts once.
    let cursors = (0..300u32).flat_map(|at| [at; 2]);
    let cursors: Vec<u8> = std::iter::once(300).chain(cursors).flat_map(u32::to_le_bytes).collect();
    engine.ask(4, 1, &cursors);
    engine.ask(17, 1, &[]);
    let places = [string(b"."), string(b","), [1u32, 9].iter().flat_map(|n| n.to_le_bytes()).collect()].concat();
    engine.ask(41, 1, &places);
    let most = engine.memory("VmHWM");
    assert!(most < peak + 8 * 1024, "{most} KiB at most, {peak} for opening");
}

/// A log that grew takes what came, whatever its size, and time in proportion to it.
#[test]
fn a_log_over_256_mib_is_reloaded_in_parts() {
    let mib = 1024 * 1024;
    let part = [&b"a line of a log\n".repeat(mib / 16 - 1)[..], b"one that ends ..\n"].concat();
    let count = 300;
    let mut engine = Engine::start();
    (0..count).for_each(|i| send_part(&mut engine, 1, "a.log", &part, count, i == 0));
    engine.ask(3, 1, &[0; 8]);
    let end = (count * part.len()) as u32;
    engine.ask(4, 1, &[1, end, end].map(u32::to_le_bytes).concat());
    let open = engine.memory("VmRSS");
    let grown = count + 3;
    let length = ((grown * part.len()) as u32).to_le_bytes();
    let reload = |engine: &mut Engine| {
        engine.ask(54, 1, &[length.to_vec(), string(&part)].concat());
        (1..grown).for_each(|i| assert_eq!(engine.ask(50, 1, &string(&part))[4], if i + 1 < grown { 5 } else { 2 }));
    };
    reload(&mut engine);
    let most = engine.memory("VmHWM");
    println!("limit: a log that grew {}%", (most - open) * 100 / (24 * 1024));
    assert!(most < open + 24 * 1024, "{open} KiB, {most} at most");
    // The same file again changes nothing, and what is saved is the file.
    reload(&mut engine);
    assert!(engine.memory("VmHWM") < most + 2048);
    engine.ask(8, 1, &[]);
    let refused = engine.answer(8, 1, &[]);
    assert_eq!(refused[4], 2, "nothing is left to undo");
    // What is given up goes back.
    engine.ask(54, 1, &[length.to_vec(), string(b"another line")].concat());
    (0..40).for_each(|_| drop(engine.ask(50, 1, &string(&part))));
    let held = engine.memory("RssAnon");
    engine.ask(55, 1, &[]);
    if GIVES_BACK {
        gives_back(&engine, held - 30 * 1024, "a reload that was given up");
    }
    // One that was opened at once may be as large from then on.
    engine.ask(2, 1, &[]);
    engine.open(1, "a.log", &part);
    reload(&mut engine);
    engine.ask(5, 1, &string(b"x"));
}

#[test]
fn a_line_that_is_too_large_is_not_copied() {
    let part = vec![b'.'; 1024 * 1024];
    let mut engine = Engine::start();
    let count = 257;
    let length = (count * part.len()) as u32;
    let start = [string(b"a.txt"), string(b""), length.to_le_bytes().to_vec(), string(&part)].concat();
    engine.ask(49, 1, &start);
    (1..count).for_each(|_| drop(engine.ask(50, 1, &string(&part))));
    for operation in [17, 19] {
        let reply = engine.answer(operation, 1, &[5]);
        assert_eq!(String::from_utf8_lossy(&reply[9..reply.len() - 1]), "too much is selected for this", "{operation}");
    }
}

/// Whether the engine can have memory given back. Elsewhere it is up to the allocator.
const GIVES_BACK: bool = cfg!(target_env = "gnu");

/// Waits until at most so many KiB are in use: memory goes back when nothing was asked for a second.
fn gives_back(engine: &Engine, most: usize, what: &str) {
    let mut left = usize::MAX;
    for _ in 0..3000 {
        left = engine.memory("RssAnon");
        if left < most {
            println!("limit: {what} {}%", left * 100 / most);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{left} KiB are left of {what}, {most} at most");
}

/// Begins a document of so many parts, or goes on with it.
fn send_part(engine: &mut Engine, document: u32, name: &str, part: &[u8], parts: usize, is_first: bool) {
    let length = ((parts * part.len()) as u32).to_le_bytes().to_vec();
    let start = if is_first { [string(name.as_bytes()), string(b""), length].concat() } else { Vec::new() };
    engine.ask(if is_first { 49 } else { 50 }, document, &[start, string(part)].concat());
}

/// Neither what is made after a large text nor what is beside its pieces keeps the memory of it.
#[test]
fn a_closed_document_gives_its_memory_back() {
    if !GIVES_BACK {
        return;
    }
    // 1 MiB; a text of 40 of them.
    let part = b"some words in a line\n".repeat(50_000);
    for name in ["a.txt", "a.rs"] {
        let mut engine = Engine::start();
        (0..40).for_each(|i| send_part(&mut engine, 1, name, &part, 40, i == 0));
        engine.ask(3, 1, &[0; 8]);
        (2..102).for_each(|document| engine.open(document, "b.rs", &b"fn main() {}\n".repeat(5000)));
        let open = engine.memory("RssAnon");
        engine.ask(2, 1, &[]);
        // What is asked right after it does not make the engine forget it.
        engine.ask(30, 0, &[]);
        gives_back(&engine, open - 35 * 1024, &format!("{name} beside others"));
        (2..102).for_each(|document| drop(engine.ask(2, document, &[])));
        gives_back(&engine, 1536, "all");
        // It goes on as before.
        engine.open(1, name, &part);
    }
    let mut engine = Engine::start();
    (0..80).for_each(|i| send_part(&mut engine, 1 + i % 2, "a.txt", &part[..part.len() / 2], 40, i < 2));
    let open = engine.memory("RssAnon");
    engine.ask(2, 1, &[]);
    gives_back(&engine, open - 12 * 1024, "one of two whose parts came by turns");
}

/// The same for one that does not open: its host gives it up, or a part is refused.
#[test]
fn a_document_that_does_not_open_gives_its_memory_back() {
    if !GIVES_BACK {
        return;
    }
    let part = b"some words in a line\n".repeat(50_000);
    for operation in [2, 50] {
        let mut engine = Engine::start();
        for i in 0..39 {
            send_part(&mut engine, 1, "a.txt", &part, 40, i == 0);
            engine.open(2 + i, "b.rs", &b"fn main() {}\n".repeat(500));
        }
        let open = engine.memory("RssAnon");
        // This part is longer than what is left.
        engine.answer(operation, 1, &if operation == 2 { Vec::new() } else { string(&part.repeat(2)) });
        gives_back(&engine, open - 35 * 1024, "a document that was given up");
    }
}

/// A document that stays open gives back what it no longer has.
#[test]
fn a_replaced_text_gives_its_memory_back() {
    if !GIVES_BACK {
        return;
    }
    let mut engine = Engine::start();
    engine.open(1, "a.log", &b"some words in a line\n".repeat(2_000_000));
    let open = engine.memory("RssAnon");
    engine.ask(23, 1, &string(&b"fn main() {}\n".repeat(1500)));
    engine.ask(3, 1, &[0; 8]);
    // The text before is the last undo step, which is always kept, until the next one.
    for _ in 0..2 {
        engine.ask(5, 1, &string(b"x"));
        engine.ask(7, 1, &[0, 0]);
    }
    gives_back(&engine, open - 35 * 1024, "a text that was replaced");
}

/// The text before stays as the undo step, and the one after is that of the document.
#[test]
fn a_replaced_text_is_kept_once() {
    if !GIVES_BACK {
        return;
    }
    let mib = 1024 * 1024;
    let old = b"some words in a line\n".repeat(40 * mib / 21);
    let new = b"and others in another one\n".repeat(40 * mib / 26);
    let all = [1, 0, old.len() as u32].map(u32::to_le_bytes).concat();
    for (operation, name) in [(23, "replace all"), (36, "reload"), (5, "paste")] {
        let mut engine = Engine::start();
        engine.open(1, "a.txt", &old);
        engine.ask(4, 1, &all);
        let open = engine.memory("RssAnon");
        engine.ask(operation, 1, &string(&new));
        gives_back(&engine, open + 48 * 1024, name);
        for _ in 0..2 {
            engine.ask(8, 1, &[]);
            gives_back(&engine, open + 48 * 1024, "undo");
            engine.ask(9, 1, &[]);
            gives_back(&engine, open + 48 * 1024, "redo");
        }
        assert!(engine.ask(21, 1, &[])[13..] == new[..], "{name}");
    }
    // What was pasted between other text is only there.
    let mut engine = Engine::start();
    engine.open(1, "a.txt", b"short");
    let open = engine.memory("RssAnon");
    engine.ask(5, 1, &string(&new));
    gives_back(&engine, open + 48 * 1024, "a text that was put in");
}

/// Once the memory went back, the engine sleeps until it is asked something.
#[test]
fn an_engine_with_nothing_to_do_does_not_wake_up() {
    let mut engine = Engine::start();
    engine.open(1, "a.rs", b"fn main() {}\n");
    let wakes = |engine: &Engine| engine.memory("voluntary_ctxt_switches");
    let mut before = wakes(&engine);
    // It wakes once more to give the memory back, on a busy machine later than after a second.
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(2500));
        let now = wakes(&engine);
        if now == before {
            return;
        }
        before = now;
    }
    panic!("the engine goes on waking up");
}

#[test]
fn a_file_much_larger_than_its_text_is_saved_in_parts_only() {
    let mut engine = Engine::start();
    // Four bytes for each character: the last piece of the text goes over what fits, and then one before it.
    engine.open(1, "a.txt", &vec![b'.'; 64 * 1024 * 1024 + 1000]);
    engine.ask(52, 1, &[string(b"UTF-32LE"), vec![0]].concat());
    for _ in 0..2 {
        let reply = engine.answer(13, 1, &[]);
        assert_eq!(String::from_utf8_lossy(&reply[9..reply.len() - 1]), "the file has to be saved in parts");
        engine.ask(5, 1, &string(&[b'.'; 100_000]));
    }
}

#[test]
fn a_file_much_smaller_than_its_text_is_not_taken_over() {
    let mut engine = Engine::start();
    engine.open(1, "a.txt", b"x");
    engine.ask(52, 1, &[string(b"windows-1252"), vec![0]].concat());
    let reply = engine.answer(36, 1, &string(&vec![0x80; 86 * 1024 * 1024]));
    assert_eq!(String::from_utf8_lossy(&reply[9..reply.len() - 1]), "the file is too large");
    assert_eq!(engine.ask(21, 1, &[])[9..], string(b"x"));
    // What is opened in parts may be larger.
    engine.ask(49, 2, &[string(b"a.txt"), string(b"windows-1252"), 1u32.to_le_bytes().to_vec(), string(b"x")].concat());
    engine.ask(36, 2, &string(&vec![0x80; 86 * 1024 * 1024]));
}

#[test]
fn a_file_that_is_too_large_is_not_searched() {
    let mut engine = Engine::start();
    let mut refused = |content: &[u8]| {
        let reply = engine.answer(20, 1, &[string("é".as_bytes()), string(b"a.txt"), string(content)].concat());
        assert_eq!(String::from_utf8_lossy(&reply[9..reply.len() - 1]), "the file is too large");
    };
    refused(&vec![b'a'; 256 * 1024 * 1024 + 1]);
    // In UTF-16, two bytes for a character that takes three in UTF-8.
    refused(&[b"\xFF\xFE", &b"\xE5\x65".repeat(86 * 1024 * 1024)[..]].concat());
}

/// A name that is only in comments needs no words of the text.
#[test]
fn searching_takes_little_more_than_the_file() {
    let content = "a(b,c);\n".repeat(4 << 20) + "/* foo */\n";
    let mut engine = Engine::start();
    let reply = engine.ask(20, 1, &[string(b"foo"), string(b"a.ts"), string(content.as_bytes())].concat());
    assert_eq!(reply[reply.len() - 4..], [0; 4]);
    let peak = engine.memory("VmHWM");
    assert!(peak < 32 * 1024 + 48 * 1024, "{peak} KiB for 32 MiB");
}

/// A text without colors has nothing to remember for each of its lines.
#[test]
fn lines_of_plain_text_take_nothing() {
    let lines = 4_000_000;
    let mut engine = Engine::start();
    engine.open(1, "a.txt", "\n".repeat(lines).as_bytes());
    engine.ask(3, 1, &[0; 8]);
    let open = engine.memory("RssAnon");
    assert!(open < 2 * lines / 1024 + 2048, "{open} KiB for {lines} lines");
}

/// A layout is a byte for each line, or one that is counted next to the one that is shown two.
#[test]
fn a_layout_takes_a_byte_for_each_line() {
    let mut engine = Engine::start();
    let lines = 3_000_000;
    engine.open(1, "a.txt", "a line\n".repeat(lines).as_bytes());
    let lay_out = |number: u32, width: u32| {
        [number, width, 4, 0, 0, 60, 0, 0].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>()
    };
    // What the first replies need stays with the process.
    engine.ask(46, 1, &lay_out(1, 0));
    let before = engine.memory("RssAnon");
    let laid_out = |engine: &mut Engine, number: u32, width: u32| {
        engine.ask(46, 1, &lay_out(number, width));
        // The next request that waits for all reading is answered after the layout is counted.
        engine.ask(18, 1, &[&string(b"nothing")[..], &[0]].concat());
        engine.ask(47, 1, &[&[0][..], &[0; 8], &60u32.to_le_bytes()].concat());
    };
    laid_out(&mut engine, 1, 20);
    let after = engine.memory("RssAnon");
    println!("{before} KiB, laid out {after} KiB");
    assert!(after < before + lines / 1024 + 512, "{before} KiB before the layout, {after} after");
    (2..9).for_each(|number| laid_out(&mut engine, number, 20 + number));
    let again = engine.memory("RssAnon");
    assert!(again < after + 200, "{after} KiB with one layout, {again} after others");
    engine.ask(46, 1, &lay_out(1, 0));
    let ended = engine.memory("RssAnon");
    assert!(ended < before + 200, "{before} KiB before layouts, {ended} after");
}

/// A file of an invented project, of about the size that files have: `count` members, a third of them with a name that
/// no other file has.
fn typed_file(file: usize, count: usize) -> String {
    let mut text = format!("package a.b{};\n\nimport a.b{}.Type{};\n\n", file % 500, file % 499, file / 2);
    text += &format!("public class Type{file} extends Type{} {{\n", file / 2);
    for member in 0..count {
        let name =
            if member % 3 == 0 { format!("own{file}x{member}") } else { format!("size{}", (file + member) % 9000) };
        let body = "        // What a method does takes up most of a file.\n        this.call(size, \"text\", 12);\n"
            .repeat(4);
        text +=
            &format!("    public Type{} {name}(int a, String b) {{\n{body}    }}\n\n", (file * 7 + member) % 20_000);
    }
    text + "}\n"
}

#[test]
fn an_index_of_types_is_small_and_leaves_nothing_behind() {
    let mut engine = Engine::start();
    engine.open(0, "A.java", b"class A { }");
    let before = engine.memory("RssAnon");
    let give = |engine: &mut Engine, file: usize, text: &str| {
        engine.ask(56, file as u32, &[string(b"Type.java"), string(text.as_bytes())].concat())
    };
    let fill = |engine: &mut Engine| {
        (0..20_000).for_each(|file| _ = give(engine, file, &typed_file(file, 17)));
        engine.memory("RssAnon") - before
    };
    let once = fill(&mut engine);
    let twice = fill(&mut engine);
    println!("20,000 files: {once} KiB, given twice {twice} KiB");
    assert!(once < 26 * 1024, "{once} KiB for 20,000 files with 340,000 members");
    assert!(twice < once * 11 / 10 + 512, "{once} KiB once, and {twice} given twice");
    // One of them many times, each time with other names.
    let change = |engine: &mut Engine, count: usize| {
        (0..count).for_each(|i| _ = give(engine, 5, &typed_file(20_000 + i, 170)));
        engine.memory("RssAnon") - before
    };
    let (few, many) = (change(&mut engine, 500), change(&mut engine, 3000));
    println!("one file changed 500 times: {few} KiB, 3000 times more {many} KiB");
    assert!(few < twice + 1024 && many < few + 256, "{twice} KiB, and {few} and {many} after changes of one file");
    engine.ask(58, 0, &[]);
    // What is free goes back when nothing was asked for a second.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let after = engine.memory("RssAnon");
    assert!(after < before + 1024, "{before} KiB before, and {after} when all is forgotten");
}

#[test]
fn a_large_file_of_types_takes_a_few_times_its_size() {
    let line = "    public int size(Foo foo) { return foo.count + 12; } // end\n";
    let file = format!("class A {{\n{}}}\n", line.repeat(2_000_000 / line.len()));
    let (mut engine, kib) = (Engine::start(), file.len() / 1024);
    engine.open(0, "A.java", b"class A { }");
    let before = engine.memory("VmRSS");
    engine.ask(56, 1, &[string(b"A.java"), string(file.as_bytes())].concat());
    let peak = engine.memory("VmHWM") - before;
    // The names are the same ones; each method is kept.
    let after = engine.memory("VmRSS") - before;
    println!("{kib} KiB: {peak} KiB at most, {after} KiB after");
    assert!(peak < kib * 9, "{peak} KiB at most for a file of {kib}");
    assert!(after < kib * 2 / 3 + 1024, "{after} KiB after a file of {kib}");
}

#[test]
fn an_index_comes_and_goes_with_little_beside_it() {
    let mut engine = Engine::start();
    for file in 0..20_000 {
        engine.ask(56, file as u32, &[string(b"Type.java"), string(typed_file(file, 17).as_bytes())].concat());
    }
    let measured_from = |engine: &Engine| {
        std::fs::write(format!("/proc/{}/clear_refs", engine.0.id()), "5").unwrap();
        engine.memory("VmRSS")
    };
    let before = measured_from(&engine);
    let mut bytes = Vec::new();
    engine.0.stdin.as_mut().unwrap().write_all(&string(&[&7u32.to_le_bytes()[..], &[59], &[0; 4]].concat())).unwrap();
    loop {
        let (mut length, output) = ([0; 4], engine.0.stdout.as_mut().unwrap());
        output.read_exact(&mut length).unwrap();
        let mut reply = vec![0; u32::from_le_bytes(length) as usize];
        output.read_exact(&mut reply).unwrap();
        bytes.extend(&reply[14..]);
        if reply[9] == 0 {
            break;
        }
    }
    let writing = engine.memory("VmHWM") - before;
    let mut other = Engine::start();
    other.open(0, "A.java", b"class A { }");
    let start = measured_from(&other);
    let mut parts = bytes.chunks(1 << 20);
    other.ask(60, 0, &[&(bytes.len() as u32).to_le_bytes()[..], &string(parts.next().unwrap())].concat());
    parts.for_each(|part| _ = other.ask(61, 0, &string(part)));
    let (peak, after) = (other.memory("VmHWM") - start, other.memory("VmRSS") - start);
    println!("{} KiB: {writing} KiB more to write, {peak} KiB to read, {after} KiB after", bytes.len() / 1024);
    assert!(writing < 6 * 1024, "{writing} KiB to write {}", bytes.len() / 1024);
    assert!(peak < bytes.len() / 1024 * 5 / 4 + 8 * 1024, "{peak} KiB to read {}", bytes.len() / 1024);
    // Counts and lengths of what does not come take nothing.
    let line = bytes.iter().position(|&b| b == b'\n').unwrap() + 1;
    let huge = [&u32::MAX.to_le_bytes()[..], &string(&[&bytes[..line], &[0xFF; 8]].concat())].concat();
    let before = measured_from(&engine);
    engine.ask(60, 0, &huge);
    assert!(engine.memory("VmHWM") < before + 1024, "{} KiB for nothing", engine.memory("VmHWM") - before);
}

/// A host may give files faster than they are read.
#[test]
fn files_that_wait_to_be_read_have_a_limit() {
    let mut engine = Engine::start();
    engine.open(0, "A.java", b"class A { }");
    let before = engine.memory("VmRSS");
    let file = format!("class A {{\n{}}}\n", "    int size(Foo foo) { return foo.count + 12; }\n".repeat(38_000));
    let give = [&7u32.to_le_bytes()[..], &[56], &[0; 4], &string(b"A.java"), &string(file.as_bytes())].concat();
    (0..120).for_each(|_| engine.0.stdin.as_mut().unwrap().write_all(&string(&give)).unwrap());
    let peak = (engine.memory("VmHWM") - before) / 1024;
    println!("{peak} MiB for {} MiB that wait", 120 * file.len() / 1024 / 1024);
    assert!(peak < 90, "{peak} MiB");
}
