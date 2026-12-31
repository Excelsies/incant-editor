//! A number for all sources of this crate, for `build.rs` and the test that holds it to its word.

use std::path::Path;
use std::{fs, io};

/// The files in a folder and those below it: the path of each from there on, with slashes, and its bytes.
pub fn read(folder: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let (path, name) = {
            let entry = entry?;
            (entry.path(), entry.file_name().to_string_lossy().into_owned())
        };
        if path.is_dir() {
            files.extend(read(&path)?.into_iter().map(|(below, bytes)| (format!("{name}/{below}"), bytes)));
        } else {
            files.push((name, fs::read(&path)?));
        }
    }
    files.sort();
    Ok(files)
}

/// Another number with every change of a name or a byte, and with other letters in Rust's own tables.
pub fn number(files: &[(String, Vec<u8>)]) -> u64 {
    let (major, minor, update) = char::UNICODE_VERSION;
    let mut number = 0xCBF2_9CE4_8422_2325;
    let mut add = |bytes: &[u8]| {
        for &byte in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            number = (number ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
        }
    };
    add(&[major, minor, update]);
    for (name, bytes) in files {
        add(name.as_bytes());
        add(bytes);
    }
    number
}
