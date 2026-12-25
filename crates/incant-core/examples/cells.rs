//! Compares the cells of every character with the data of Unicode, and prints a number the tests hold the tables to.
//! Usage: cells FOLDER, which holds EastAsianWidth.txt, UnicodeData.txt, PropList.txt, emoji-data.txt and
//! emoji-variation-sequences.txt from <https://www.unicode.org/Public/18.0.0/ucd/>. When a character differs, it prints
//! the ranges the tables should have.

use incant_core::cells;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The code points of `line` in a file of properties, and its other fields.
fn fields(line: &str) -> Option<(std::ops::RangeInclusive<u32>, Vec<&str>)> {
    let line = line.split('#').next()?;
    let (points, rest) = line.split_once(';')?;
    let mut ends = points.split_whitespace().next()?.split("..").map(|end| u32::from_str_radix(end, 16).ok());
    let first = ends.next()??;
    Some((first..=ends.next().flatten().unwrap_or(first), rest.split(';').map(str::trim).collect()))
}

fn ranges(points: &BTreeSet<u32>) -> Vec<(u32, u32)> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for &point in points {
        match ranges.last_mut() {
            Some(last) if last.1 + 1 == point => last.1 = point,
            _ => ranges.push((point, point)),
        }
    }
    ranges
}

fn main() {
    let folder = PathBuf::from(std::env::args().nth(1).expect("a folder"));
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    let with = |name: &str, values: &[&str]| -> BTreeSet<u32> {
        let text = read(name);
        let lines = text.lines().filter_map(fields).filter(|(_, rest)| values.contains(&rest[0]));
        lines.flat_map(|(points, _)| points).collect()
    };
    let mut wide = with("EastAsianWidth.txt", &["W", "F"]);
    // What the file says of code points without a character.
    for (first, last) in [(0x3400, 0x4DBF), (0x4E00, 0x9FFF), (0xF900, 0xFAFF), (0x20000, 0x2FFFD), (0x30000, 0x3FFFD)]
    {
        wide.extend(first..=last);
    }
    wide.extend(with("emoji-data.txt", &["Emoji_Presentation"]));
    let around = with("PropList.txt", &["Prepended_Concatenation_Mark"]);
    let characters = read("UnicodeData.txt");
    let (mut none, mut first) = (BTreeSet::new(), 0);
    for line in characters.lines() {
        let (point, rest) = fields(line).expect("a character");
        let (point, name, category) = (*point.start(), rest[0], rest[1]);
        if name.ends_with("First>") {
            first = point;
        }
        let points = if name.ends_with("Last>") { first..=point } else { point..=point };
        if matches!(category, "Mn" | "Me") || category == "Cf" && point != 0xAD && !around.contains(&point) {
            none.extend(points);
        }
    }
    none.extend((0x1160..=0x11FF).chain(0xD7B0..=0xD7FF));
    assert!(wide.len() > 180_000 && none.len() > 2000, "the files hold too little: {} {}", wide.len(), none.len());

    let mut wrong = 0;
    for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
        let point = c as u32;
        let expected = if none.contains(&point) { 0 } else { 1 + usize::from(wide.contains(&point)) };
        if cells::of(c) != expected {
            wrong += 1;
        }
    }
    let mut emoji = BTreeSet::new();
    for line in read("emoji-variation-sequences.txt").lines() {
        let Some((sequence, _)) = line.split_once(';').filter(|(s, _)| s.trim().ends_with("FE0F")) else { continue };
        let point = u32::from_str_radix(sequence.split_whitespace().next().expect("a code point"), 16);
        let base = char::from_u32(point.expect("a number")).expect("a character");
        let whole = if base.is_ascii() { format!("{base}\u{FE0F}\u{20E3}") } else { format!("{base}\u{FE0F}") };
        emoji.insert(base);
        if cells::next(&whole, 0) != (whole.len(), 2) {
            println!("{whole} takes {:?}", cells::next(&whole, 0));
            wrong += 1;
        }
    }
    assert!(emoji.len() > 300, "only {} sequences were found", emoji.len());
    for c in (' '..=char::MAX).filter(|c| !emoji.contains(c) && !matches!(c, '\u{200D}')) {
        if cells::next(&format!("{c}\u{FE0F}"), 0).1 != cells::of(c) {
            println!("{c} becomes an emoji, though it is not listed");
            wrong += 1;
        }
    }
    if wrong > 0 {
        let one = emoji.iter().map(|&c| c as u32).filter(|c| *c > 0x7F && !wide.contains(c)).collect();
        println!("no cell: {:X?}\ntwo cells: {:X?}\nemoji: {:X?}", ranges(&none), ranges(&wide), ranges(&one));
        panic!("{wrong} characters differ from the data");
    }
    println!("all characters agree with the data; their number is {:#x}", cells::fingerprint());
}
