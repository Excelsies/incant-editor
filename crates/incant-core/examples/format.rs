//! Formats every file under a folder that has a formatter, in memory, and checks that nothing but blanks without a
//! meaning changes, that a second time changes nothing, and that undo gives back the file. Usage: format FOLDER

#[path = "../tests/support/meaning.rs"]
mod meaning;

use incant_core::document::Document;
use incant_core::syntax::for_file;
use meaning::meaning;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Default)]
struct Total {
    files: usize,
    bytes: usize,
    seconds: f64,
    unchanged: usize,
    refused: BTreeMap<String, (usize, String)>,
}

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).expect("a folder"));
    let mut totals: BTreeMap<&str, Total> = BTreeMap::new();
    let (mut folders, mut broken) = (vec![root.clone()], 0);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let (path, kind) = (entry.path(), entry.file_type());
            if kind.as_ref().is_ok_and(|k| k.is_dir()) {
                folders.push(path);
                continue;
            }
            let language = for_file(&path.to_string_lossy()).name;
            if !kind.is_ok_and(|k| k.is_file()) || !["JSON", "XML", "CSS", "SCSS"].contains(&language) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let Ok(mut doc) = Document::open(&bytes) else { continue };
            let name = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().into_owned();
            let total = totals.entry(language).or_default();
            total.files += 1;
            total.bytes += bytes.len();
            let start = Instant::now();
            let done = doc.format(language, usize::MAX, 0);
            total.seconds += start.elapsed().as_secs_f64();
            let edits = match done {
                Ok(edits) => edits,
                Err(message) => {
                    let why = message.split_once(": ").map_or(message.as_str(), |(_, why)| why);
                    total.refused.entry(why.to_owned()).or_insert((0, format!("{name}, {message}"))).0 += 1;
                    continue;
                }
            };
            let written = |doc: &Document| doc.file_pieces().collect::<String>();
            let (before, after) = (String::from_utf8_lossy(&bytes), written(&doc));
            let mut wrong = Vec::new();
            let (old, new) = (meaning(language, &before), meaning(language, &after));
            if old != new {
                let at = (0..old.len()).find(|&i| old.get(i) != new.get(i)).unwrap_or(old.len());
                println!("{:?} became {:?}", old.get(at), new.get(at));
                wrong.push("changes more than blanks");
            }
            if doc.format(language, usize::MAX, 0) != Ok(Vec::new()) {
                wrong.push("changes the second time");
            }
            total.unchanged += usize::from(edits.is_empty());
            if !edits.is_empty() {
                doc.undo();
            }
            if written(&doc) != before {
                wrong.push("is not what it was after undo");
            }
            broken += wrong.len();
            wrong.iter().for_each(|what| println!("{name} {what}"));
        }
    }
    for (language, t) in &totals {
        let speed = t.seconds * 1e3 / (t.bytes as f64 / 1e6);
        println!(
            "{language}: {} files, {} KiB, {speed:.1} ms per MB, {} already formatted",
            t.files,
            t.bytes / 1024,
            t.unchanged
        );
        t.refused.iter().for_each(|(why, (count, first))| println!("    {count} refused: {why} (first: {first})"));
    }
    assert_eq!(broken, 0, "files that break a rule");
}
