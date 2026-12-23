use incant_core::document::Document;
use incant_core::navigation::{Outline, OutlineReader, Symbol, SymbolKind, name_at, uses};
use incant_core::syntax::{Highlighter, for_file};
use std::collections::HashMap;
use std::time::Instant;

fn open(file: &str, source: &str) -> (Document, Highlighter) {
    let doc = Document::open(source.as_bytes()).unwrap();
    let mut highlighter = Highlighter::new(for_file(file), doc.text());
    while !highlighter.advance(doc.text(), 1000) {}
    (doc, highlighter)
}

/// Where a name stands, and the numbers of the declarations it may mean.
type Reference = (usize, Vec<u32>);

/// Splits the marks from the source: declarations by number, and references with the numbers they may mean.
fn unmark(marked: &str) -> (String, HashMap<u32, usize>, Vec<Reference>) {
    let (mut source, mut declared, mut referring) = (String::new(), HashMap::new(), Vec::new());
    let mut rest = marked;
    while let Some((before, after)) = rest.split_once('⟦') {
        source.push_str(before);
        let (mark, after) = after.split_once('⟧').unwrap();
        match mark.strip_prefix('?') {
            Some(list) => {
                let targets = list.split(',').filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
                referring.push((source.len(), targets));
            }
            None => assert!(declared.insert(mark.parse().unwrap(), source.len()).is_none()),
        }
        rest = after;
    }
    source.push_str(rest);
    (source, declared, referring)
}

#[test]
fn conformance() {
    let data = include_str!("../../../conformance/navigation.txt");
    let (mut cases, mut wrong) = (0, Vec::new());
    for case in data.split("\n=== ").skip(1) {
        let (head, marked) = case.split_once('\n').unwrap();
        let (source, declared, referring) = unmark(marked);
        let (doc, highlighter) = open(head.split(' ').next().unwrap(), &source);
        let outline = Outline::read(doc.text(), &highlighter);
        let show = |at: usize| {
            format!("{}:{:?}", doc.text().line_of(at) + 1, &source[at..(at + 14).min(source.len())].split('\n').next())
        };
        let mut at_all: Vec<_> = declared.iter().map(|(n, at)| (*at, vec![*n])).collect();
        at_all.extend(referring);
        for (at, targets) in at_all {
            let Some(name) = name_at(doc.text(), &highlighter, at) else {
                wrong.push(format!("{head}: no name at {}", show(at)));
                continue;
            };
            let mut expected: Vec<_> = targets.iter().map(|n| declared[n]).collect();
            expected.sort_unstable();
            let found: Vec<_> =
                outline.definitions(doc.text(), &name).iter().map(|&i| outline.symbols()[i].start).collect();
            if found != expected {
                let list = |all: &[usize]| all.iter().map(|&a| show(a)).collect::<Vec<_>>().join(" ");
                wrong.push(format!("{head}: {} means [{}], not [{}]", show(at), list(&expected), list(&found)));
            }
        }
        cases += 1;
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    assert!(cases >= 12, "only {cases} cases were found");
}

#[test]
fn uses_leave_out_comments_strings_and_longer_names() {
    let (doc, highlighter) = open("a.ts", "let id = 1; // id\nf(id, `id ${id}`, idle);\r\nx.id");
    let found: Vec<_> = uses(doc.text(), &highlighter, "id").iter().map(|u| (u.line, u.start)).collect();
    assert_eq!(found, [(0, 4), (1, 20), (1, 30), (2, 46)]);
}

#[test]
fn a_name_is_found_at_both_of_its_ends_and_not_in_a_comment() {
    let (doc, highlighter) = open("a.ts", "ab(cd) // ef");
    let name = |at| name_at(doc.text(), &highlighter, at);
    assert_eq!((name(0), name(2), name(3), name(5)), (Some(0..2), Some(0..2), Some(3..5), Some(3..5)));
    assert_eq!((name(6), name(10)), (None, None));
}

#[test]
fn keywords_that_lead_a_statement_are_no_names() {
    let cases = [
        ("a.py", "match (a):"),
        ("a.py", "case [a, b]:"),
        ("a.py", "type X = int"),
        ("a.kt", "data class A"),
        ("a.kt", "open fun f()"),
        ("a.ts", "type A = B"),
        ("a.ts", "async function f() {}"),
        ("a.ts", "delete a.b"),
        ("a.java", "record A(int a) {}"),
        ("a.cs", "get;"),
        ("a.cs", "async Task F() {}"),
    ];
    for (file, source) in cases {
        let (doc, highlighter) = open(file, source);
        assert_eq!(name_at(doc.text(), &highlighter, 0), None, "{file}: {source}");
    }
}

/// The names an outline shows, indented by how deep they are.
fn shown(outline: &Outline, source: &str) -> String {
    let shown = outline.symbols().iter().filter(|s| s.kind != SymbolKind::Parameter);
    let line = |s: &Symbol| format!("{}{:?} {}\n", " ".repeat(s.depth), s.kind, &source[s.start..s.end]);
    shown.map(line).collect()
}

#[test]
fn an_outline_shows_kinds_and_depths() {
    let cpp = "using namespace std::chrono;\nusing F = void(int a, int b);\nnamespace {\nstruct A { int x; };\nvoid f(A a) { int y; }\n}\nextern \"C\" {\nint g();\n}\nnamespace n {\nint z;\n}\n";
    let js = "const o = {\n  a: { b: 1 },\n  c(d) { let e = 1; },\n};\nlist.forEach(v => { let w = v; });\nlet p: T = { q: 1 };\n";
    let cases = [
        (
            "a.cpp",
            cpp,
            "Import chrono\nType F\nType A\n Member x\nFunction f\n Variable y\nFunction g\nModule n\n Variable z\n",
        ),
        ("a.ts", js, "Variable o\n Member a\n  Member b\n Function c\n  Variable e\nVariable w\nVariable p\n"),
    ];
    for (file, source, expected) in cases {
        let (doc, highlighter) = open(file, source);
        assert_eq!(shown(&Outline::read(doc.text(), &highlighter), source), expected, "{file}");
    }
}

#[test]
fn small_steps_give_the_same_outline() {
    let data = include_str!("../../../conformance/navigation.txt");
    for case in data.split("\n=== ").skip(1) {
        let (head, marked) = case.split_once('\n').unwrap();
        let (source, ..) = unmark(marked);
        let (doc, highlighter) = open(head.split(' ').next().unwrap(), &source);
        let whole = Outline::read(doc.text(), &highlighter);
        let mut reader = OutlineReader::new(doc.text(), &highlighter);
        let mut steps = 1;
        while !reader.advance(doc.text(), &highlighter, 1) {
            steps += 1;
        }
        let stepped = reader.finish();
        assert!(steps > source.lines().count(), "{head}: {steps} steps");
        let places = |o: &Outline| o.symbols().iter().map(|s| (s.start, s.end, s.line, s.depth)).collect::<Vec<_>>();
        assert_eq!(places(&stepped), places(&whole), "{head}");
        assert_eq!(shown(&stepped, &source), shown(&whole, &source), "{head}");
    }
}

/// Twice the input may take about twice the time; a walk to the end for each declaration takes four times.
#[test]
fn time_grows_with_the_input_and_not_with_its_square() {
    let pieces = [
        ("a.js", "fn a("),
        ("a.js", "function a(){var b=1,c=2;}"),
        ("a.js", ")=>\n"),
        ("a.js", "a=(b=>"),
        ("a.js", "{a:"),
        ("a.ts", "f(a,<b,c,"),
        ("a.rs", "fn a("),
        ("a.rs", "let ("),
        ("a.rs", "|a"),
        ("a.py", "lambda a:"),
        ("a.py", "a,"),
        ("a.kt", "{ a ->"),
        ("a.go", "func("),
        ("a.js", "(]"),
        ("a.cpp", "a::b<"),
        ("a.cpp", "*&"),
        ("a.java", "int a, b"),
        ("a.php", "<?php foreach(["),
        ("a.sh", "export a "),
    ];
    let time = |file: &str, source: &str| {
        let (doc, highlighter) = open(file, source);
        let read = || {
            let start = Instant::now();
            assert!(Outline::read(doc.text(), &highlighter).symbols().len() <= source.len());
            start.elapsed().as_secs_f64()
        };
        (0..3).map(|_| read()).fold(f64::MAX, f64::min)
    };
    for (file, piece) in pieces {
        let once = time(file, &piece.repeat(8_000));
        let four = time(file, &piece.repeat(32_000));
        assert!(four < once * 9.0 + 0.02, "{file}: {piece:?} took {once} s, and {four} s for four times as much");
    }
}
