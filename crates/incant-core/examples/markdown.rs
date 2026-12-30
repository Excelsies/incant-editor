//! Reads the blocks of every Markdown file under a folder and reports speed, memory and failures.
//! Usage: markdown FOLDER

use incant_core::document::Document;
use incant_core::markdown::{Content, Markdown};
use incant_core::text::floor_char_boundary;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn visit(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.to_string_lossy().to_ascii_lowercase();
        match entry.file_type() {
            Ok(t) if t.is_dir() => visit(&path, found),
            Ok(t) if t.is_file() && [".md", ".markdown", ".mdx"].iter().any(|e| name.ends_with(e)) => found.push(path),
            _ => {}
        }
    }
}

/// Reads the blocks with a line in `lines` and what is in each.
fn read(doc: &Document, lines: std::ops::Range<usize>) -> Option<Markdown> {
    let mut read = Markdown::read(doc.text(), lines, true)?;
    let mut content = Content::default();
    (0..read.blocks.len()).for_each(|i| read.content(i, &mut content));
    Some(read)
}

/// The most memory the process has held since the last [`forget_peak`], in KiB.
fn peak() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
    line.and_then(|l| l.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

fn forget_peak() {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
}

/// Reads `lines` a few times; gives the fastest in milliseconds, and the memory it took in KiB.
fn measure(doc: &Document, lines: std::ops::Range<usize>) -> (f64, usize) {
    forget_peak();
    let before = peak();
    let mut fastest = f64::MAX;
    let mut memory = 0;
    for turn in 0..9 {
        let start = Instant::now();
        let read = read(doc, lines.clone());
        fastest = fastest.min(start.elapsed().as_secs_f64() * 1e3);
        assert!(read.is_some());
        if turn == 0 {
            memory = peak() - before;
        }
    }
    (fastest, memory)
}

fn main() {
    let root = std::env::args().nth(1).expect("a folder");
    let mut files = Vec::new();
    visit(Path::new(&root), &mut files);
    files.sort();
    // A megabyte of what the files hold.
    let mut sample = String::new();
    for path in &files {
        if let Ok(text) = std::fs::read_to_string(path)
            && sample.len() < 1_000_000
            && text.len() < 200_000
        {
            sample.push_str(&text);
            sample.push_str("\n\n");
        }
    }
    sample.truncate(floor_char_boundary(&sample, 1_000_000));
    let doc = Document::open(sample.as_bytes()).expect("it is text");
    let count = doc.text().line_count();
    for (name, lines) in [("60 lines in the middle", count / 2..count / 2 + 60), ("all of it", 0..count)] {
        let (time, memory) = measure(&doc, lines);
        println!("sample of {} bytes, {name}: {time:.2} ms, {memory} KiB more at the peak", sample.len());
    }
    let (mut bytes, mut seconds, mut blocks, mut refused, mut failed) = (0, 0.0, 0, 0, 0);
    let mut slowest = (0.0, String::new());
    for path in &files {
        let name = path.to_string_lossy().trim_start_matches(&root).to_owned();
        let Ok(Ok(doc)) = std::fs::read(path).map(|content| Document::open(&content)) else {
            refused += 1;
            continue;
        };
        let start = Instant::now();
        let read = std::panic::catch_unwind(AssertUnwindSafe(|| read(&doc, 0..usize::MAX)));
        let took = start.elapsed().as_secs_f64();
        let Ok(Some(read)) = read else {
            failed += 1;
            println!("failed: {name}");
            continue;
        };
        let mut line = 0;
        for block in &read.blocks {
            assert!(block.first >= line && block.first <= block.last, "{name}: blocks out of order at line {line}");
            line = block.first;
        }
        bytes += doc.text().len();
        seconds += took;
        blocks += read.blocks.len();
        if took > slowest.0 {
            slowest = (took, format!("{name} ({} KiB)", doc.text().len() / 1024));
        }
    }
    println!("{} files, {} KiB, {blocks} blocks, {failed} failed, {refused} not text", files.len(), bytes / 1024);
    println!("{:.1} ms per MB; slowest {:.1} ms {}", seconds * 1e3 / (bytes as f64 / 1e6), slowest.0 * 1e3, slowest.1);
}
