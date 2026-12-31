#[path = "support/meaning.rs"]
mod meaning;

use incant_core::document::{Document, LineEdit, Selection};
use incant_core::syntax::{Highlighter, for_file};
use meaning::meaning;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }

    fn of<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

fn written(doc: &Document) -> String {
    doc.file_pieces().collect()
}

fn blanks(random: &mut Random) -> &'static str {
    random.of(&["", "", "", " ", "  ", "\n", "\n  ", "\r\n", "\n\n\n", "\t", " \n    "])
}

fn json(random: &mut Random, depth: usize, out: &mut String) {
    let gap = |random: &mut Random, out: &mut String| {
        out.push_str(blanks(random));
        match random.below(14) {
            0 => out.push_str("/* é\n x */"),
            1 => out.push_str("// c [\"\n"),
            _ => {}
        }
        out.push_str(blanks(random));
    };
    gap(random, out);
    match random.below(if depth > 5 { 4 } else { 9 }) {
        0 => out.push_str(random.of(&["1", "-0.5e+3", "true", "null"])),
        1..=3 => out.push_str(random.of(&["\"a  b\"", "\"é\\\"{\"", "\"\"", "\"// no\""])),
        kind => {
            let object = kind < 7;
            out.push(if object { '{' } else { '[' });
            let count = random.below(5);
            for i in 0..count {
                if object {
                    gap(random, out);
                    out.push_str(random.of(&["\"k\"", "\"日本\"", "\"a:b\""]));
                    gap(random, out);
                    out.push(':');
                }
                json(random, depth + 1, out);
                if i + 1 < count || random.below(4) == 0 {
                    out.push(',');
                }
            }
            gap(random, out);
            out.push(if object { '}' } else { ']' });
        }
    }
    gap(random, out);
}

fn xml(random: &mut Random, depth: usize, out: &mut String) {
    let name = random.of(&["a", "b:c", "d-é", "a", "pre"]);
    out.push_str(&format!("<{name}"));
    for i in 0..random.below(3) {
        let blank = [" ", "  ", "\n   ", "\r\n\t"][random.below(4)];
        let value = random.of(&["\"1  2\"", "'>'", "\"\n x\""]);
        out.push_str(&format!("{blank}k{i}{}={}{value}", random.of(&["", " "]), random.of(&["", "\n"])));
    }
    out.push_str(random.of(&["", " ", "\n"]));
    if random.below(5) == 0 {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for _ in 0..random.below(if depth > 5 { 1 } else { 5 }) {
        out.push_str(blanks(random));
        match random.below(12) {
            0 => out.push_str("text é"),
            1 => out.push_str("<!-- c\n  <x> -->"),
            2 => out.push_str("<![CDATA[ <y> \n]]>"),
            3 => out.push_str("<?p  i?>"),
            _ => xml(random, depth + 1, out),
        }
    }
    out.push_str(blanks(random));
    out.push_str(&format!("</{name}{}>", random.of(&["", " "])));
}

const SELECTORS: [&str; 9] =
    ["a", ".b :hover", ".b:hover", "a > b", "a+b", "a , b", "[x = \"a, b\"]", "é:is( a,b )", "a\n,b"];
const VALUES: [&str; 11] = [
    "red",
    "1px  2px",
    "calc( 1px + 2px )",
    "url( a;b )",
    "url(\"x\")",
    "a,b",
    "\"x  y\"\n\"z\"",
    "/* é */ 1",
    "-1 -2",
    "f(a,\n g(b))",
    "\\, x",
];

fn css(random: &mut Random, depth: usize, scss: bool, out: &mut String) {
    let count = random.below(5) + usize::from(depth == 0);
    for i in 0..count {
        out.push_str(blanks(random));
        match random.below(12) {
            0 => out.push_str("/* c\n { */"),
            1 if scss => out.push_str("// c {\n"),
            2 if scss => out.push_str("$m:(a:1,\n b:( c:2 ),);"),
            3 => out.push_str("@import  \"x\";"),
            4 if depth > 0 => out.push_str("--x:  { a:b;c }  ;"),
            5..=7 if depth > 0 => {
                let colon = random.of(&[":", " : ", ":\n  "]);
                out.push_str(&format!("{}{colon}{}", random.of(&["color", "*zoom", "-é-b"]), random.of(&VALUES)));
                out.push_str(blanks(random));
                if scss && random.below(6) == 0 {
                    out.push_str(" // why\n");
                }
                // The last one needs no semicolon.
                if i + 1 == count {
                    return;
                }
                out.push(';');
            }
            _ if depth < 5 => {
                let selector = match random.below(6) {
                    0 => "@media (min-width:1px)  and (a>b)",
                    1 if scss => "&-x#{ $a }",
                    2 if scss => "@include f($a,$b)",
                    _ => random.of(&SELECTORS),
                };
                out.push_str(selector);
                out.push_str(blanks(random));
                out.push('{');
                css(random, depth + 1, scss, out);
                out.push_str(blanks(random));
                out.push('}');
            }
            _ => {}
        }
    }
}

fn sample(random: &mut Random, language: &str) -> String {
    let mut text = String::new();
    match language {
        "JSON" => json(random, 0, &mut text),
        "XML" => {
            text.push_str(random.of(&["", "<?xml version=\"1.0\"?>", "<!DOCTYPE a>", "<!-- x -->\n"]));
            for _ in 0..=random.below(3) {
                xml(random, 0, &mut text);
                text.push_str(blanks(random));
            }
        }
        _ => css(random, 0, language == "SCSS", &mut text),
    }
    text
}

fn cursors(random: &mut Random, len: usize) -> Vec<Selection> {
    (0..1 + random.below(5)).map(|_| Selection { anchor: random.below(len + 1), head: random.below(len + 1) }).collect()
}

/// The characters before `at` that are not blanks.
fn ordinal(text: &str, at: usize) -> usize {
    text[..at].chars().filter(|c| !c.is_whitespace()).count()
}

/// Colors that followed the edits are those of a text read afresh.
fn follow(colors: &mut Highlighter, edits: Vec<LineEdit>, doc: &Document, file: &str) {
    colors.edited(&edits);
    colors.advance(doc.text(), usize::MAX);
    let mut fresh = Highlighter::new(for_file(file), doc.text());
    fresh.advance(doc.text(), usize::MAX);
    let (mut lines, mut line, mut at) = (doc.text().lines_from(0), String::new(), 0);
    let (mut a, mut b) = (Vec::new(), Vec::new());
    while lines.next_into(&mut line) {
        colors.tokens(at, &line, &mut a);
        fresh.tokens(at, &line, &mut b);
        assert_eq!(a, b, "line {at}");
        at += 1;
    }
}

/// Formats and holds the result to every rule. False when the text was refused.
fn check(random: &mut Random, language: &str, file: &str, text: &str) -> bool {
    let mut doc = Document::open(text.as_bytes()).unwrap();
    let mut colors = Highlighter::new(for_file(file), doc.text());
    colors.advance(doc.text(), usize::MAX);
    doc.select(&cursors(random, text.len()));
    let before = doc.selections().to_vec();
    let edits = match doc.format(language, usize::MAX, 0) {
        Ok(edits) => edits,
        Err(message) => {
            assert!(message.starts_with("line "), "{message}");
            assert_eq!((written(&doc).as_str(), doc.is_modified()), (text, false));
            return false;
        }
    };
    let changed = !edits.is_empty();
    let after = written(&doc);
    let (old, new) = (meaning(language, text), meaning(language, &after));
    let differ = (0..old.len().max(new.len())).find(|&i| old.get(i) != new.get(i));
    assert!(differ.is_none(), "{:?}\n{:?}\n{text}", old.get(differ.unwrap_or(0)), new.get(differ.unwrap_or(0)));
    assert_eq!(text.ends_with('\n'), after.ends_with('\n'), "{text:?}\n{after:?}");
    // Selections whose ends met became one; the others are where they were among the characters that are not blanks.
    let (old, new) = (before.iter().map(|s| s.range()), doc.selections().iter().map(|s| s.range()));
    if doc.selections().len() == before.len() {
        for (old, new) in old.zip(new) {
            assert_eq!(ordinal(text, old.start), ordinal(&after, new.start), "{text:?}\n{after:?}");
            assert_eq!(ordinal(text, old.end), ordinal(&after, new.end), "{text:?}\n{after:?}");
        }
    }
    follow(&mut colors, edits, &doc, file);
    assert_eq!(
        doc.format(language, usize::MAX, 0),
        Ok(Vec::new()),
        "\n{text}\n--- became\n{after}\n--- then\n{doc}",
        doc = written(&doc)
    );
    if changed {
        let edits = doc.undo();
        follow(&mut colors, edits, &doc, file);
        assert_eq!(written(&doc), text);
        assert_eq!((doc.selections(), doc.is_modified()), (&before[..], false));
        doc.redo();
        assert_eq!(written(&doc), after);
    }
    true
}

fn random_texts(language: &str, file: &str) {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for round in 0..4000 {
        let text = sample(&mut random, language);
        assert!(check(&mut random, language, file, &text), "round {round} was refused:\n{text}");
    }
    // Damaged texts are refused, or still formatted by the rules.
    let (mut refused, mut taken) = (0, 0);
    for _ in 0..4000 {
        let mut text = sample(&mut random, language);
        for _ in 0..1 + random.below(3) {
            let mut at = random.below(text.len() + 1);
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            if random.below(2) == 0 {
                text.truncate(at);
            } else {
                text.insert_str(
                    at,
                    random.of(&["{", "}", "\"", "'", "<", ">", "/", "*", ",", ";", "(", "]", "\\", "\r"]),
                );
            }
        }
        if check(&mut random, language, file, &text) { taken += 1 } else { refused += 1 }
    }
    assert!(refused > 200 && taken > 200, "{refused} refused, {taken} taken");
}

#[test]
fn json_keeps_its_tokens_and_is_stable() {
    random_texts("JSON", "a.json");
}

#[test]
fn xml_keeps_its_text_and_is_stable() {
    random_texts("XML", "a.xml");
}

#[test]
fn css_keeps_its_tokens_and_is_stable() {
    random_texts("CSS", "a.css");
}

#[test]
fn scss_keeps_its_tokens_and_is_stable() {
    random_texts("SCSS", "a.scss");
}

fn lines(text: &str) -> Vec<&str> {
    text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).collect()
}

#[test]
fn replacing_all_gives_the_new_lines_and_is_undone_whole() {
    let mut random = Random(0xD134_2543_DE82_EF95);
    let words = ["a", "a", "b", "", "  c d", "é", "{", "}"];
    for _ in 0..6000 {
        let text = |random: &mut Random| {
            let mut text = String::new();
            for _ in 0..random.below(14) {
                text.push_str(random.of(&words));
                text.push_str(random.of(&["\n", "\r\n", "\n", " x\n"]));
            }
            text.push_str(random.of(&["", "", "end"]));
            text
        };
        let (old, new) = (text(&mut random), text(&mut random));
        let mut doc = Document::open(old.as_bytes()).unwrap();
        let mut colors = Highlighter::new(for_file("a.css"), doc.text());
        colors.advance(doc.text(), usize::MAX);
        doc.select(&cursors(&mut random, old.len()));
        let before = doc.selections().to_vec();
        let edits = doc.replace_all(&new, usize::MAX, 0).unwrap();
        let bare = !old.is_empty() && !old.ends_with('\n');
        let want = if bare { new.trim_end_matches(['\r', '\n']) } else { &new[..] };
        let after = written(&doc);
        assert_eq!(lines(&after), lines(want), "{old:?} to {new:?}");
        let changed = !edits.is_empty();
        assert_eq!(changed, lines(&old) != lines(&after));
        follow(&mut colors, edits, &doc, "a.css");
        // An empty text has no last line to go by.
        assert!(
            after.is_empty() || doc.replace_all(&new, usize::MAX, 0).unwrap().is_empty(),
            "{old:?} to {new:?} twice"
        );
        if changed {
            doc.undo();
            assert_eq!((written(&doc), doc.selections()), (old, &before[..]));
            doc.redo();
            assert_eq!(written(&doc), after);
        }
    }
}

#[test]
fn a_cursor_stays_in_its_word_when_lines_around_it_change() {
    let old = "import b\nimport a\n\nfoo('x',  bar)\n";
    let new = "import a;\nimport b;\n\nfoo(\n  \"x\",\n  bar,\n);\n";
    for word in ["foo", "x", "bar"] {
        let mut doc = Document::open(old.as_bytes()).unwrap();
        let start = old.find(word).unwrap();
        doc.select(&[Selection { anchor: start, head: start + word.len() }]);
        doc.replace_all(new, usize::MAX, 0).unwrap();
        let range = doc.selections()[0].range();
        assert_eq!(&written(&doc)[range], word);
    }
}

#[test]
fn a_byte_order_mark_stays_whatever_the_new_text_has() {
    for old in ["\u{FEFF}a: b\n", "a: b\n"] {
        for new in ["\u{FEFF}a: c\n", "a: c\n"] {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            doc.replace_all(new, usize::MAX, 0).unwrap();
            assert_eq!(written(&doc), old.replace('b', "c"));
        }
    }
}

#[test]
fn unrelated_large_texts_are_replaced_in_pieces_and_undone() {
    let mut random = Random(77);
    let mut text = |lines: usize, word: &str| {
        (0..lines).map(|i| format!("{word}é{i} {}\n", random.below(1000))).collect::<String>()
    };
    let one_line = "é, ".repeat(200_000);
    let texts = [text(40_000, "old"), text(39_000, "new"), text(10, "few"), one_line, String::new()];
    for old in &texts {
        for new in &texts {
            let mut doc = Document::open(old.as_bytes()).unwrap();
            doc.select(&[Selection::cursor(old.len() / 2)]);
            doc.replace_all(new, usize::MAX, 0).unwrap();
            let bare = !old.is_empty() && !old.ends_with('\n');
            assert!(written(&doc) == if bare { new.trim_end_matches('\n') } else { new });
            doc.undo();
            assert!(written(&doc) == *old);
        }
    }
}

#[test]
fn colors_follow_many_edits_at_once() {
    let part = |more: &str| format!("a {{\n{more}/* {}\n*/\nb: c;\n\n\n}}\n", "x".repeat(900));
    let old = part("").repeat(3000);
    let new = part("/* y\n*/\n").repeat(900) + &part("").repeat(2100);
    let mut doc = Document::open(old.as_bytes()).unwrap();
    let mut colors = Highlighter::new(for_file("a.css"), doc.text());
    colors.advance(doc.text(), usize::MAX);
    let edits = doc.replace_all(&new, usize::MAX, 0).unwrap();
    assert!(edits.len() > 100 && written(&doc) == new);
    follow(&mut colors, edits, &doc, "a.css");
    let edits = doc.undo();
    assert!(edits.len() > 100 && written(&doc) == old);
    follow(&mut colors, edits, &doc, "a.css");
}

#[test]
fn deep_nesting_is_refused_before_it_fills_the_memory() {
    for (language, open) in [("JSON", "["), ("XML", "<a>\n"), ("CSS", "a{"), ("SCSS", "a{")] {
        let mut doc = Document::open(open.repeat(300_000).as_bytes()).unwrap();
        let message = doc.format(language, 64 << 20, 0).unwrap_err();
        assert!(message.ends_with("too large"), "{language}: {message}");
    }
}

#[test]
fn a_text_grows_by_no_more_than_its_room() {
    let mut doc = Document::open(b"[1,\r\n2]\r\n").unwrap();
    // The new text, with the document's breaks, takes 4 bytes more.
    assert_eq!(doc.replace_all("[1,\n2,\n3]\n", 3, 0), None);
    assert_eq!((written(&doc).as_str(), doc.is_modified()), ("[1,\r\n2]\r\n", false));
    assert!(doc.replace_all("[1,\n2,\n3]\n", 4, 0).is_some());
    // The `\r` of the new text do not count where the document has none.
    let mut doc = Document::open(b"1\n").unwrap();
    assert!(doc.replace_all("1\r\n2\r\n", 2, 0).is_some());
    let mut doc = Document::open(b"[1,\n2]").unwrap();
    // Two more breaks and two indents of 4.
    assert!(doc.format("JSON", 9, 0).is_err());
    assert_eq!((written(&doc).as_str(), doc.is_modified()), ("[1,\n2]", false));
    assert!(doc.format("JSON", 10, 0).is_ok());
    assert_eq!(written(&doc), "[\n    1,\n    2\n]");
}

/// A pair that typing added is no longer stepped over once the text was replaced.
#[test]
fn replacing_all_forgets_the_partners_of_typing() {
    let mut doc = Document::open(b"\n").unwrap();
    let colors = Highlighter::new(for_file("a.json"), doc.text());
    doc.type_text("[", &colors, usize::MAX, 0).unwrap();
    assert_eq!(written(&doc), "[]\n");
    doc.replace_all("[]\n\n", usize::MAX, 0).unwrap();
    let colors = Highlighter::new(for_file("a.json"), doc.text());
    doc.type_text("]", &colors, usize::MAX, 0).unwrap();
    assert_eq!(written(&doc), "[]]\n\n");
}
