//! Reads every source file under a folder and reports speed, and what looks wrongly colored: files that end inside
//! a string or comment. Usage: corpus FOLDER

use incant_core::document::Document;
use incant_core::navigation::Outline;
use incant_core::syntax::{Highlighter, Lexer, State, for_file};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

#[derive(Default)]
struct Total {
    files: usize,
    bytes: usize,
    seconds: f64,
    outline_seconds: f64,
    symbols: usize,
    slowest: (f64, String),
    open: Vec<String>,
}

fn visit(dir: &Path, run: &mut impl FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        let skipped = ["node_modules", ".git", ".venv", "dist", "target", "build-release", "vendor"];
        match entry.file_type() {
            Ok(t) if t.is_dir() && !skipped.iter().any(|s| name == *s) => visit(&path, run),
            Ok(t) if t.is_file() => run(&path),
            _ => {}
        }
    }
}

fn main() {
    let root = std::env::args().nth(1).expect("a folder");
    let mut totals: BTreeMap<&str, Total> = BTreeMap::new();
    let mut refused = 0;
    let mut largest: Option<(usize, String)> = None;
    visit(Path::new(&root), &mut |path| {
        let name = path.to_string_lossy();
        let language = for_file(&name);
        if language.name == "Plain Text" {
            return;
        }
        let Ok(bytes) = std::fs::read(path) else { return };
        let Ok(doc) = Document::open(&bytes) else {
            refused += 1;
            return;
        };
        assert!(doc.file_pieces().flat_map(str::bytes).eq(bytes.iter().copied()), "{name} does not round trip");
        let lexer = Lexer::new(language);
        let (mut state, mut line, mut tokens) = (State::default(), String::new(), Vec::new());
        let start = Instant::now();
        let mut lines = doc.text().lines_from(0);
        while lines.next_into(&mut line) {
            state = lexer.line(&line, state, &mut tokens);
        }
        let total = totals.entry(language.name).or_default();
        total.seconds += start.elapsed().as_secs_f64();
        total.files += 1;
        total.bytes += bytes.len();
        let mut highlighter = Highlighter::new(language, doc.text());
        highlighter.advance(doc.text(), usize::MAX);
        let start = Instant::now();
        let outline = Outline::read(doc.text(), &highlighter);
        let seconds = start.elapsed().as_secs_f64();
        total.outline_seconds += seconds;
        total.symbols += outline.symbols().len();
        if seconds > total.slowest.0 {
            total.slowest = (seconds, format!("{} ({} KiB)", name.trim_start_matches(&root), bytes.len() / 1024));
        }
        if state != State::default() {
            total.open.push(name.trim_start_matches(&root).to_owned());
        }
        if largest.as_ref().is_none_or(|(size, _)| bytes.len() > *size) {
            largest = Some((bytes.len(), name.into_owned()));
        }
    });
    println!("language       files       KiB  color  outline  symbols  open   slowest outline");
    for (name, t) in &totals {
        let speed = |seconds: f64| seconds * 1e3 / (t.bytes as f64 / 1e6);
        let (color, outline) = (speed(t.seconds), speed(t.outline_seconds));
        let (slow, file) = (t.slowest.0 * 1e3, &t.slowest.1);
        let kib = t.bytes / 1024;
        println!(
            "{name:<12} {:>7} {kib:>9} {color:>6.1} {outline:>8.1} {:>8} {:>5}   {slow:.1} ms {file}",
            t.files,
            t.symbols,
            t.open.len()
        );
    }
    println!("speeds are in ms per MB");
    println!("not UTF-8 or binary: {refused}");
    if let Some((_, file)) = largest {
        keystrokes(&file);
    }
}

/// Types in the middle of `file` and times what each keystroke costs the engine, colors of a screen included.
fn keystrokes(file: &str) {
    let bytes = std::fs::read(file).expect("it was read before");
    let start = Instant::now();
    let mut doc = Document::open(&bytes).expect("it opened before");
    let mut highlighter = Highlighter::new(for_file(file), doc.text());
    let opened = start.elapsed().as_secs_f64() * 1e3;
    while !highlighter.advance(doc.text(), 100_000) {}
    let colored = start.elapsed().as_secs_f64() * 1e3;
    let middle = doc.text().line_count() / 2;
    doc.select(&[incant_core::document::Selection::cursor(doc.text().line_start(middle))]);
    let (mut times, mut line, mut tokens) = (Vec::new(), String::new(), Vec::new());
    for i in 0..2000 {
        let start = Instant::now();
        let edits = if i % 40 == 39 { doc.insert_line_break(i * 50) } else { doc.insert("k", i * 50) };
        edits.into_iter().for_each(|e| highlighter.edited(e));
        highlighter.advance(doc.text(), 200);
        let mut lines = doc.text().lines_from(middle.saturating_sub(30));
        for at in middle.saturating_sub(30)..middle + 30 {
            if lines.next_into(&mut line) {
                highlighter.tokens(at, &line, &mut tokens);
            }
        }
        times.push(start.elapsed().as_secs_f64() * 1e6);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "largest, {:.1} MB: open {opened:.1} ms, all colors {colored:.1} ms; keystroke p50 {:.0} us, p99 {:.0} us, max {:.0} us",
        bytes.len() as f64 / 1e6,
        times[1000],
        times[1980],
        times[1999]
    );
}
