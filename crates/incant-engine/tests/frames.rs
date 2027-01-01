//! Plays recorded conversations to the real program, which has to answer with the same bytes. INCANT_ENGINE names another
//! program to hold to them.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

/// The requests and replies of a file in `conformance/`, each with its title: whether the host sends it, and its bytes.
fn frames(file: &str) -> Vec<(String, bool, Vec<u8>)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance").join(file);
    let all = std::fs::read_to_string(path).unwrap();
    let frames = all.split("\n=== ").skip(1).map(|frame| {
        let (title, body) = frame.split_once('\n').unwrap();
        // Bytes come first in a line, and what they mean after them.
        let hex = body.lines().flat_map(|line| line.get(..48).unwrap_or(line).split_whitespace());
        let bytes = hex.map(|byte| u8::from_str_radix(byte, 16).unwrap()).collect();
        (title.to_owned(), title.starts_with("request"), bytes)
    });
    frames.collect()
}

fn play(file: &str) {
    let program = std::env::var("INCANT_ENGINE").unwrap_or(env!("CARGO_BIN_EXE_incant-engine").to_owned());
    let mut engine = Command::new(program).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut input, mut output) = (engine.stdin.take().unwrap(), engine.stdout.take().unwrap());
    let frames = frames(file);
    assert!(frames.len() > 10, "{file} has no frames");
    for (title, asks, bytes) in frames {
        if asks {
            input.write_all(&bytes).unwrap();
            continue;
        }
        let mut reply = vec![0; 4];
        output.read_exact(&mut reply).unwrap();
        reply.resize(4 + u32::from_le_bytes(reply[..4].try_into().unwrap()) as usize, 0);
        output.read_exact(&mut reply[4..]).unwrap();
        assert_eq!(reply, bytes, "{file}: {title}");
    }
    drop(input);
    let mut rest = Vec::new();
    output.read_to_end(&mut rest).unwrap();
    assert!(rest.is_empty() && engine.wait().unwrap().success(), "{file}: more than was recorded");
}

#[test]
fn a_document_is_laid_out() {
    play("frames.txt");
}

/// What a host gets that never asks for a layout.
#[test]
fn a_document_is_edited() {
    play("answers.txt");
}

#[test]
fn files_are_gone_through_by_type() {
    play("types.txt");
}

#[test]
fn a_file_comes_and_goes_in_parts() {
    play("files.txt");
}
