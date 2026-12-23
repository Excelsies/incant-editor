use incant_core::document::Document;
use incant_core::navigation::{Outline, name_at, uses};
use incant_core::syntax::{Highlighter, for_file};
use std::collections::HashMap;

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
