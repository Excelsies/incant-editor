//! Gives the source files of a project to the index of types and reports time and memory. Usage: types [NUMBER], with
//! the files on standard input, each as its name, a zero byte, its content and a zero byte. With a number, so many names
//! in the files are asked about as well.

use incant_core::navigation::{CodeReader, Knowledge, TypeIndex, TypeReader, has_types};
use incant_core::syntax::{Language, for_file};
use std::io::Read;
use std::time::Instant;

/// Memory in use, in KiB.
fn memory() -> usize {
    let all = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = all.lines().find_map(|line| line.strip_prefix("RssAnon:"));
    line.and_then(|line| line.trim().split(' ').next()?.parse().ok()).unwrap_or(0)
}

fn main() {
    let questions: usize = std::env::args().nth(1).map_or(0, |n| n.parse().expect("a number"));
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).expect("input");
    let input = String::from_utf8_lossy(&input).into_owned();
    let mut files: Vec<(&str, &'static Language, &str)> = Vec::new();
    let mut parts = input.split('\0');
    while let (Some(name), Some(content)) = (parts.next(), parts.next()) {
        files.push((name, for_file(name), content));
    }
    files.retain(|file| has_types(file.1));
    let bytes: usize = files.iter().map(|file| file.2.len()).sum();
    println!("{} files, {:.1} MiB", files.len(), bytes as f64 / 1048576.0);

    let mut index = TypeIndex::new();
    let before = memory();
    for round in ["given", "given again"] {
        let start = Instant::now();
        let mut slowest = (0.0, "");
        for (number, &(name, language, text)) in files.iter().enumerate() {
            let one = Instant::now();
            assert!(index.give(number as u32, name, language, text), "{name}");
            let took = one.elapsed().as_secs_f64();
            if took > slowest.0 {
                slowest = (took, name);
            }
        }
        let seconds = start.elapsed().as_secs_f64();
        println!("{round}: {seconds:.2} s, {} KiB, slowest file {:.1} ms", memory() - before, slowest.0 * 1e3);
    }
    println!("{:?}", index.sizes());

    let (mut read, mut put) = (0.0, 0.0);
    let mut other = TypeIndex::new();
    for (number, &(name, language, text)) in files.iter().enumerate() {
        let start = Instant::now();
        let mut reader = TypeReader::new(name, language, text).expect("a file");
        while !reader.advance(text, usize::MAX) {}
        read += start.elapsed().as_secs_f64();
        let start = Instant::now();
        other.put(number as u32, reader, [0; 8]);
        put += start.elapsed().as_secs_f64();
    }
    println!("reading {read:.2} s, taking in {put:.2} s");
    drop(other);

    let (mut asked, mut known, mut outside, mut seconds, mut longest) = (0, 0, 0, 0.0, 0.0f64);
    let mut random = 7u64;
    for _ in 0..questions {
        random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let number = (random >> 33) as usize % files.len();
        let (name, language, text) = files[number];
        // The next name behind a dot.
        let from = (random >> 13) as usize % text.len().max(1);
        let Some(dot) = text.bytes().skip(from).position(|b| b == b'.') else { continue };
        let at = from + dot + 1;
        let length = text[at..].find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(0);
        if length == 0 {
            continue;
        }
        let start = Instant::now();
        let Some(code) = CodeReader::of(name, language, text) else { continue };
        let answer = index.ask(&code, number as u32, at..at + length);
        let took = start.elapsed().as_secs_f64();
        (seconds, longest) = (seconds + took, longest.max(took));
        asked += 1;
        known += usize::from(answer.knowledge == Knowledge::Known);
        outside += usize::from(answer.knowledge == Knowledge::Outside);
    }
    if asked > 0 {
        let each = seconds / f64::from(asked) * 1e3;
        println!("{asked} asked, {known} known, {outside} outside; {each:.2} ms each, {:.1} ms at most", longest * 1e3);
    }
}
