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
fn a_file_that_is_not_text_is_an_error_and_the_next_is_read() {
    let replies = scan("a", &[("a.py", b"a\xFF"), ("b.py", b"a\0"), ("c.py", b"a = 1")]);
    assert_eq!((replies[0][0], replies[1][0]), (0, 0));
    assert_eq!(places(&replies[2]), [(0, 3)]);
}

#[test]
fn an_empty_name_is_used_nowhere() {
    assert_eq!(places(&scan("", &[("a.py", b"a = 1")])[0]), []);
}
