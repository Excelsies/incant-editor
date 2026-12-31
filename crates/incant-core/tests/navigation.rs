use incant_core::document::Document;
use incant_core::navigation::{Found, Outline, OutlineReader, Symbol, SymbolKind, name_at, scan, uses};
use incant_core::syntax::{COLORED, Highlighter, fenced, for_file};
use std::collections::HashMap;

#[path = "support/clock.rs"]
mod clock;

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

/// What `scan` is to find: the uses in a document, its lines and what its outline says of each.
fn found_when_open(file: &str, source: &str, name: &str) -> Vec<Found> {
    let (doc, highlighter) = open(file, source);
    let (text, outline) = (doc.text(), Outline::read(doc.text(), &highlighter));
    let kinds: HashMap<_, _> = outline.symbols().iter().map(|s| ((s.start, s.end), s.kind)).collect();
    let around = |line: usize| text.line_start(line)..text.line_start(line) + text.line(line).len();
    let found = uses(text, &highlighter, name).into_iter();
    found
        .map(|u| Found {
            start: u.start,
            end: u.end,
            line: u.line,
            around: around(u.line),
            declares: kinds.get(&(u.start, u.end)).copied(),
        })
        .collect()
}

#[test]
fn a_file_that_is_not_open_has_the_same_uses() {
    let data = include_str!("../../../conformance/navigation.txt");
    let (mut names, mut declared) = (0, 0);
    for case in data.split("\n=== ").skip(1) {
        let (head, marked) = case.split_once('\n').unwrap();
        let (file, source) = (head.split(' ').next().unwrap(), unmark(marked).0);
        let cut: String = source.chars().take(source.chars().count() * 2 / 3).collect();
        let long = format!("{}{}", "x".repeat(99_990), source.replace('\n', " "));
        let more = [source.replace('\n', "\r\n"), cut, source.replacen('\n', "\r", 2) + "\r", long];
        let mut words: Vec<&str> = source.split(|c: char| !(c.is_alphanumeric() || "_$@-".contains(c))).collect();
        words.sort_unstable();
        words.dedup();
        for (i, text) in std::iter::once(&source).chain(&more).enumerate() {
            // The long line is read again for every name.
            for name in words.iter().step_by(if i == 4 { 16 } else { 1 }) {
                let found = scan(text, for_file(file), name, 0, usize::MAX);
                let expected = if name.is_empty() { Vec::new() } else { found_when_open(file, text, name) };
                assert_eq!(found, expected, "{name:?} in {head}, form {i}");
                let first = scan(text, for_file(file), name, 0, 1);
                assert_eq!(first[..], expected[..expected.len().min(1)], "the first {name:?} in {head}, form {i}");
                names += usize::from(!found.is_empty());
                declared += found.iter().filter(|f| f.declares.is_some()).count();
            }
        }
    }
    assert!(names > 2000 && declared > 1000, "{names} names, {declared} declarations");
}

/// Code in a document has the names it has in a file of its own.
#[test]
fn code_in_a_document_has_the_same_uses() {
    let data = include_str!("../../../conformance/navigation.txt");
    let mut names = 0;
    for case in data.split("\n=== ").skip(1) {
        let (head, marked) = case.split_once('\n').unwrap();
        let (file, source) = (head.split(' ').next().unwrap(), unmark(marked).0);
        let word = file.rsplit('.').next().unwrap();
        // A block of PHP starts without `<?php`, and what a header is depends on all of it.
        if source.contains("<?") || word == "h" || fenced().all(|l| !std::ptr::eq(l, for_file(file))) {
            continue;
        }
        let quoted: String = source.split_inclusive('\n').map(|line| format!("> {line}")).collect();
        let mut documents = vec![
            ("a.md", format!("a\n\n```{word}\n{source}\n```\n"), 3, 0),
            ("a.md", format!("a\n\n> ```{word}\n{quoted}\n> ```\n"), 3, 2),
        ];
        documents.extend((word == "js").then(|| ("a.vue", format!("<script>\n{source}\n</script>\n"), 1, 0)));
        let mut words: Vec<&str> = source.split(|c: char| !(c.is_alphanumeric() || "_$@-#".contains(c))).collect();
        words.sort_unstable();
        words.dedup();
        for (name, (page, text, lines, marks)) in words.iter().flat_map(|name| documents.iter().map(move |d| (name, d)))
        {
            let place = |f: &Found| (f.line, f.start - f.around.start, f.end - f.around.start);
            let own = scan(&source, for_file(file), name, 0, usize::MAX);
            let expected: Vec<_> = own.iter().map(place).map(|(l, a, b)| (l + lines, a + marks, b + marks)).collect();
            let found = scan(text, for_file(page), name, 0, usize::MAX);
            assert_eq!(found, found_when_open(page, text, name), "{name:?} in {head}, {page}");
            assert_eq!(found.iter().map(place).collect::<Vec<_>>(), expected, "{name:?} in {head}, {page}");
            names += usize::from(!found.is_empty());
        }
    }
    assert!(names > 1000, "{names} names");
}

#[test]
fn what_opens_far_into_a_line_is_not_seen_in_a_file_that_is_not_open_either() {
    for blanks in [COLORED - 10, COLORED + 10] {
        let source = " ".repeat(blanks) + "/* a\nint a;\n";
        let found = scan(&source, for_file("a.java"), "a", 0, usize::MAX);
        assert_eq!(found, found_when_open("a.java", &source, "a"));
        assert_eq!(found.len(), usize::from(blanks > COLORED));
    }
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
            format!("{}:{:?}", doc.text().line_of(at) + 1, source[at..(at + 14).min(source.len())].split('\n').next())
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
fn uses_go_by_what_the_language_takes_for_the_same_name() {
    let php = "<?php class A { private int $a = 1; function b($a) { return $this->a + $a + self::$a; } }";
    let ps = "function Get-A { }\nget-a; $b = 'Get-A' # GET-A\nGET-A $B";
    let ex = "defmodule A do\n  @doc \"a\"\n  @a 1\n  def b(a), do: a + @a\nend\n";
    let swift =
        "@main struct A { static func main() { }\n@objc func objc() {}\n@Row var a: Row { get { 1 } set(v) { } } }";
    let kotlin = "fun get(i: Int) = 1\nval x: Int get() = 1\n get() = get(1)\n get(): Int { return get(2) }\n";
    let accessors = "class A {\n var a = 1\n  set(v) { }\n var b = 1\n  private set\n var c = 1\n  @B set(v: Int) = f(v)\n  internal inline get() = 1 }";
    let java = "@interface Old {}\n@Old class A { @b.Old @Oldest int old; } // @Old\n";
    let cases: [(&str, &str, &str, &[usize]); 79] = [
        ("a.groovy", "class A { def \"b c\"() { 'b c'; b c } }", "b c", &[15]),
        ("a.java", java, "Old", &[11, 19, 36]),
        ("a.java", java, "@Old", &[]),
        ("a.java", java, "interface", &[]),
        ("a.kt", "@file:A @get:A @field:A(get) @[A B] val x: A", "A", &[6, 13, 22, 31, 43]),
        ("a.kt", "@file:A @get:A @field:A(get) @[A B] val x: A", "get", &[24]),
        ("a.kt", "class get { fun f() = this@get::class }", "get", &[6, 27]),
        ("a.kt", "val f: suspend () -> Int = suspend { 1 }; fun suspend() = 1", "suspend", &[46]),
        ("a.py", "@a.b\n@b\ndef a(): return b@a", "a", &[1, 12, 26]),
        ("a.css", "@media print { media { top: 0 } }", "media", &[15]),
        ("a.zig", "const import = @import(1);", "import", &[6]),
        ("a.php", php, "a", &[29, 67, 83]),
        ("a.php", php, "$a", &[47, 71]),
        ("a.php", "<?php class A { public $a { get { $b = 1; return $b; } } }", "$b", &[34, 49]),
        ("a.ps1", ps, "Get-A", &[9, 19, 47]),
        ("a.ps1", ps, "b", &[27, 54]),
        ("a.ex", ex, "@a", &[28, 53]),
        ("a.ex", ex, "a", &[41, 49]),
        ("a.ex", ex, "@doc", &[]),
        ("a.sql", "select a from A", "a", &[7]),
        ("a.swift", swift, "main", &[29]),
        ("a.swift", swift, "objc", &[51]),
        ("a.swift", swift, "Row", &[62, 73]),
        ("a.swift", swift, "get", &[]),
        ("a.kt", kotlin, "get", &[4, 50, 78]),
        ("a.kt", kotlin, "set", &[]),
        ("a.kt", accessors, "set", &[]),
        ("a.kt", accessors, "get", &[]),
        ("a.kt", "get(1); a.set(b) { c }; set(1) { 2 }; if (get() == 1) { }", "get", &[0, 42]),
        ("a.kt", "get(1); a.set(b) { c }; set(1) { 2 }; if (get() == 1) { }", "set", &[10, 24]),
        ("a.php", "<?php class A { public $a { get => 1; set($v) { set($v); } } }", "set", &[48]),
        ("a.cs", "void f(string @string, int @a) { @string = a; }", "@string", &[14, 33]),
        ("a.cs", "void f(string @string, int @a) { @string = a; }", "string", &[7]),
        ("a.java", "class A { Object o = a.new B(); }", "new", &[]),
        ("a.java", "int permits = 1; a = permits\n + 2;", "permits", &[4, 21]),
        ("a.cs", "@ string a;", "string", &[2]),
        ("a.kt", "get(1) { get() }\n", "get", &[0, 9]),
        ("a.kt", "@A get.b(); c = get", "get", &[3, 16]),
        ("a.kt", "fun <T> get(): T {", "get", &[8]),
        ("a.kt", "val a: List<B> get() = 1", "get", &[]),
        ("a.kt", "a(b ||\n get() == c)", "get", &[8]),
        ("a.swift", "protocol A { var a: B { get set }; var c: D { get }; func get(); func set() }", "get", &[58]),
        ("a.swift", "protocol A { var a: B { get set }; var c: D { get }; func get(); func set() }", "set", &[70]),
        ("a.swift", "a.get { }; b = set { }; get { }", "get", &[2]),
        ("a.swift", "a.get { }; b = set { }; get { }", "set", &[15]),
        ("a.kt", "@name:Mark class Y; val name = 1", "name", &[1, 24]),
        ("a.kt", "val a = @get:B 1; val b = get", "get", &[26]),
        ("a.groovy", "def a() { if (b > \"a\") { a() } }", "a", &[4, 25]),
        ("a.ex", "@doc \"a\"\ndef doc, do: doc()\n", "doc", &[13, 22]),
        ("a.ts", "class A { delete(id) { return a.delete(id); } static if(a): B { if (a) { } } }", "delete", &[10, 32]),
        ("a.ts", "class A { delete(id) { return a.delete(id); } static if(a): B { if (a) { } } }", "if", &[53]),
        ("a.ts", "interface A { return?(a): b; delete(c): void; for?: d }", "return", &[14]),
        ("a.ts", "interface A { return?(a): b; delete(c): void; for?: d }", "delete", &[29]),
        ("a.ts", "interface A { return?(a): b; delete(c): void; for?: d }", "for", &[46]),
        (
            "a.js",
            "delete (a);\nreturn (b)\nx = b ? delete (a) : c;\nif (a) { }\nwhile (a) {\n} catch (e) {\n  for (a) {\n return (a): b => c;\nx = async function (a) {",
            "delete",
            &[],
        ),
        (
            "a.js",
            "delete (a);\nreturn (b)\nx = b ? delete (a) : c;\nif (a) { }\nwhile (a) {\n} catch (e) {\n  for (a) {\n return (a): b => c;\nx = async function (a) {",
            "return",
            &[],
        ),
        (
            "a.js",
            "delete (a);\nreturn (b)\nx = b ? delete (a) : c;\nif (a) { }\nwhile (a) {\n} catch (e) {\n  for (a) {\n return (a): b => c;\nx = async function (a) {",
            "if",
            &[],
        ),
        (
            "a.js",
            "delete (a);\nreturn (b)\nx = b ? delete (a) : c;\nif (a) { }\nwhile (a) {\n} catch (e) {\n  for (a) {\n return (a): b => c;\nx = async function (a) {",
            "while",
            &[],
        ),
        (
            "a.js",
            "delete (a);\nreturn (b)\nx = b ? delete (a) : c;\nif (a) { }\nwhile (a) {\n} catch (e) {\n  for (a) {\n return (a): b => c;\nx = async function (a) {",
            "catch",
            &[],
        ),
        (
            "a.js",
            "delete (a);\nreturn (b)\nx = b ? delete (a) : c;\nif (a) { }\nwhile (a) {\n} catch (e) {\n  for (a) {\n return (a): b => c;\nx = async function (a) {",
            "for",
            &[],
        ),
        (
            "a.js",
            "delete (a);\nreturn (b)\nx = b ? delete (a) : c;\nif (a) { }\nwhile (a) {\n} catch (e) {\n  for (a) {\n return (a): b => c;\nx = async function (a) {",
            "function",
            &[],
        ),
        ("a.ts", "class A {\n  delete(\n a) { }\n  private catch(\n b) { } }", "delete", &[12]),
        ("a.ts", "class A {\n  delete(\n a) { }\n  private catch(\n b) { } }", "catch", &[38]),
        (
            "a.swift",
            "class A { private(set) var a: B { get }\n var b: C\n {\n get\n {\n a }\n set\n {\n } } }\nf(set)",
            "set",
            &[83],
        ),
        (
            "a.swift",
            "class A { private(set) var a: B { get }\n var b: C\n {\n get\n {\n a }\n set\n {\n } } }\nf(set)",
            "get",
            &[],
        ),
        (
            "a.php",
            "<?php class A { public private(set) int $a { get; set; } public $b { final get; } function get() { $a->get; } }",
            "set",
            &[],
        ),
        (
            "a.php",
            "<?php class A { public private(set) int $a { get; set; } public $b { final get; } function get() { $a->get; } }",
            "get",
            &[91, 103],
        ),
        (
            "a.kt",
            "val a: T? get() = 1\nvar b = 1\n private set // c\n private set /* c */\nval c = a.get()\nval d = a ?: get()",
            "set",
            &[],
        ),
        (
            "a.kt",
            "val a: T? get() = 1\nvar b = 1\n private set // c\n private set /* c */\nval c = a.get()\nval d = a ?: get()",
            "get",
            &[79, 98],
        ),
        ("a.groovy", "x = permits a", "permits", &[4]),
        ("a.groovy", "x.record Foo(1)", "record", &[2]),
        ("a.groovy", "x.record Foo(1)", "Foo", &[9]),
        (
            "a.ts",
            "abstract class A { abstract delete(id); static catch(e) { } @B in(a) { } @B() in(a) { this ? a : b } }\nswitch (a) {\ncase (a): b;\nx = a ? (a) in (b) : c;",
            "delete",
            &[28],
        ),
        (
            "a.ts",
            "abstract class A { abstract delete(id); static catch(e) { } @B in(a) { } @B() in(a) { this ? a : b } }\nswitch (a) {\ncase (a): b;\nx = a ? (a) in (b) : c;",
            "catch",
            &[47],
        ),
        (
            "a.ts",
            "abstract class A { abstract delete(id); static catch(e) { } @B in(a) { } @B() in(a) { this ? a : b } }\nswitch (a) {\ncase (a): b;\nx = a ? (a) in (b) : c;",
            "in",
            &[63, 78],
        ),
        (
            "a.ts",
            "abstract class A { abstract delete(id); static catch(e) { } @B in(a) { } @B() in(a) { this ? a : b } }\nswitch (a) {\ncase (a): b;\nx = a ? (a) in (b) : c;",
            "this",
            &[],
        ),
        (
            "a.ts",
            "abstract class A { abstract delete(id); static catch(e) { } @B in(a) { } @B() in(a) { this ? a : b } }\nswitch (a) {\ncase (a): b;\nx = a ? (a) in (b) : c;",
            "case",
            &[],
        ),
        ("a.swift", "var a: B { get\n set { } }", "get", &[]),
        ("a.cs", "@String a; String b;", "String", &[1, 11]),
    ];
    for (file, source, name, expected) in cases {
        let (doc, highlighter) = open(file, source);
        let found: Vec<_> = uses(doc.text(), &highlighter, name).iter().map(|u| u.start).collect();
        assert_eq!(found, expected, "{name} in {file}: {source}");
        assert_eq!(scan(source, for_file(file), name, 0, usize::MAX), found_when_open(file, source, name));
    }
}

#[test]
fn a_name_is_found_at_both_of_its_ends_and_not_in_a_comment() {
    let (doc, highlighter) = open("a.ts", "ab(cd) // ef");
    let name = |at| name_at(doc.text(), &highlighter, at);
    assert_eq!((name(0), name(2), name(3), name(5)), (Some(0..2), Some(0..2), Some(3..5), Some(3..5)));
    assert_eq!((name(6), name(10)), (None, None));
}

#[test]
fn a_name_is_found_on_both_sides_of_its_mark() {
    let cases = [
        ("a.js", "a.", "#size", "#size"),
        ("a.ex", "a + ", "@limit", "@limit"),
        ("a.rs", "a + ", "r#type", "r#type"),
        ("a.kt", "a + ", "`is empty`", "`is empty`"),
        ("a.css", "a ", ".size", ".size"),
        ("a.php", "<?php a::", "$size", "size"),
        ("a.php", "<?php class A { private int ", "$size", "size"),
        ("a.php", "<?php ", "$size", "$size"),
        ("a.md", "```php\na::", "$size", "size"),
        ("a.md", "> ```php\n> a::", "$size", "size"),
        ("a.ts", "a = b\n > ", "type", "type"),
        ("a.java", "a ", "@Old", "Old"),
        ("a.kt", "this", "@Old", "Old"),
        ("a.md", "> ```py\n> ", "@old", "old"),
    ];
    for (file, before, written, name) in cases {
        let source = format!("{before}{written} ");
        let (doc, highlighter) = open(file, &source);
        for at in before.len()..=before.len() + written.len() {
            let found = name_at(doc.text(), &highlighter, at).map(|range| &source[range]);
            assert_eq!(found, Some(name), "{file}: {written} at {}", at - before.len());
        }
        let found = name_at(doc.text(), &highlighter, before.len() - 1).map(|range| &source[range]);
        assert_ne!(found, Some(name), "{file}: {written} in front of what is before it");
    }
    // Here the mark does not belong to the name behind it.
    for (file, source) in [("a.zig", "a = +@mark;"), ("a.php", "<?php +@mark();")] {
        let (doc, highlighter) = open(file, source);
        assert_eq!(name_at(doc.text(), &highlighter, source.find('@').unwrap()), None, "{source}");
    }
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

/// Every form that declares something in one of the languages, with a word in the place of the name.
const FORMS: [&str; 29] = [
    "int W = 1;",
    "Row W;",
    "Row? W = 1;",
    "x = LIMIT ? W : 1;",
    "x = a ? W : b;",
    "def W = 1",
    "val W = 1",
    "let W = 1;",
    "let (W, a) = b;",
    "const W = 1, b = 2;",
    "var a = 1, W = 2;",
    "W = 1",
    "W := 1",
    "W <- 1",
    "W, a = 1, 2",
    "f(int a, Row W) { }",
    "class A { Row W; int W() { } }",
    "fn f(W: u8) { }",
    "fun f(W: Int) { }",
    "func f(W int) { }",
    "def f(W): pass",
    "function f(W) { }",
    "class W { }",
    "enum A { b, W }",
    "for (W in a) { }",
    "for (Row W : a) { }",
    "x = W => 1;",
    "x = (W, b) -> 1;",
    "a { W -> 1 }",
];

#[test]
fn a_word_that_cannot_be_a_name_is_never_declared() {
    let never = [
        ("a.java", "null true false int long void class if new return"),
        ("a.kt", "null true false class if return"),
        ("a.groovy", "null true false int void class if new"),
        ("a.cs", "null true false int string object void class if"),
        ("a.c", "int void struct if"),
        ("a.cpp", "nullptr true false int bool void class wchar_t if"),
        ("a.js", "null true false if class"),
        ("a.ts", "null true false if class"),
        ("a.py", "None True False if class"),
        ("a.go", "if func"),
        ("a.rs", "true false Self if fn"),
        ("a.sg", "yea nay null Self This"),
        ("a.php", "null true false if"),
        ("a.swift", "nil true false if"),
        ("a.dart", "null true false void if"),
        ("a.lua", "nil true false if"),
        ("a.rb", "nil true false if"),
        ("a.R", "NULL TRUE NA if"),
        ("a.ex", "nil true false"),
        ("a.zig", "if const"),
        ("a.sql", "null table"),
    ];
    let declared = |file: &str, form: &str, word: &str| {
        let head = if file == "a.php" { "<?php " } else { "" };
        let source = format!("{head}{}", form.replace('W', word));
        let (doc, highlighter) = open(file, &source);
        let outline = Outline::read(doc.text(), &highlighter);
        outline.symbols().iter().any(|s| &source[s.start..s.end] == word)
    };
    let mut wrong = Vec::new();
    for (file, words) in never {
        let tried = words.split(' ').flat_map(|word| FORMS.map(|form| (form, word)));
        // What belongs to a type may have any name in some languages.
        let has_free_members = matches!(file, "a.js" | "a.ts" | "a.php");
        let tried = tried.filter(|(form, _)| !has_free_members || !form.contains(" A {"));
        // So may a method of Ruby.
        let tried = tried.filter(|(form, _)| file != "a.rb" || !form.starts_with("def W"));
        let taken = tried.filter(|(form, word)| declared(file, form, word));
        wrong.extend(taken.map(|(form, word)| format!("{file}: {form:?} declares {word}")));
        // The forms are those of the language.
        let own = FORMS.iter().filter(|form| declared(file, form, "size")).count();
        assert!(own >= if file == "a.sql" { 0 } else { 2 }, "{file}: {own} forms");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let names = [
        ("a.kt", "for (W in a) { }", "it"),
        ("a.kt", "a { W -> 1 }", "it"),
        ("a.groovy", "for (W in a) { }", "it"),
        ("a.ts", "const W = 1", "string"),
        ("a.ts", "interface A { W: string }", "null"),
        ("a.js", "const a = { W: 1 }", "true"),
        ("a.py", "W = 1", "list"),
        ("a.go", "W := 1", "string"),
        ("a.c", "typedef enum { true, W } bool;", "false"),
        ("a.c", "typedef unsigned W;", "size_t"),
        ("a.zig", "const A = enum { a, W };", "null"),
        ("a.go", "func f(W int) { }", "nil"),
        ("a.go", "W := 1", "iota"),
        ("a.go", "var W = 2", "true"),
        ("a.c", "int W = 1;", "nullptr"),
        ("a.rb", "def W; end", "true"),
        ("a.rb", "class A\n  def W?; end\nend", "nil"),
        ("a.php", "function W() {}", "null"),
        ("a.glsl", "float W = 1.0;", "uint"),
        ("a.py", "W = 1", "self"),
        ("a.py", "W = 1", "cls"),
        ("a.sh", "W() { :; }", "true"),
        ("a.fish", "function W; end", "true"),
        ("a.cs", "void f(int W, int a) { }", "@string"),
        ("a.cs", "class A { int W; }", "@class"),
        ("a.php", "class A { function W() {} }", "null"),
        ("a.proto", "message A { string W = 1; }", "string"),
    ];
    for (file, form, word) in names {
        assert!(declared(file, form, word), "{file}: {form:?} does not declare {word}");
    }
}

/// What each text declares stands behind a `§`, parameters included, and nothing else is declared.
#[test]
fn only_declarations_are_in_the_outline() {
    let cases = [
        ("a.rs", "let ref mut §x = 1;"),
        // `new` behind a dot makes an object of a class inside another.
        ("a.java", "class §A { void §f() { x = attr.new Info(1, 2); } Inner §i = outer.new Inner(2) { int §x; }; }"),
        ("a.groovy", "class §A { def §i = outer.new Inner(2) { int §x }\n def §f() { a.b.new Info(1) } }"),
        // Records, and functions without a body.
        (
            "a.groovy",
            "record §Rec(int §a, String §b) { int §c() { d = a } }\nrecord 1\nrecord rows(1)\nadd { record Rec }\nadd record, 2",
        ),
        (
            "a.groovy",
            "abstract class §A {\n abstract void §a(int §n)\n Row §b\n static { int §q = 1 }\n def §c()\n {}\n}",
        ),
        ("a.groovy", "class §A\n extends B\n{\n void §a() throws\n X\n { int §d }\n int §e }"),
        ("a.groovy", "sealed interface §A permits B, C { int §c() }\ndef §permits = 1\nadd permits, 1"),
        // A type that goes on in the next line.
        (
            "a.java",
            "sealed interface §A\n permits\n B,\n a.C { int §x = 1; }\nsealed class §D permits\n E,\n F {}\nint §permits;",
        ),
        ("a.kt", "fun <T> (() -> T).§ext(§a: Int) = 1\nval ((Int) -> Int)?.§prop: Int = 1\nfun (Int).§foo() {}"),
        ("a.kt", "val §x = fun (§a: Int) { }\nval (§b, §c) = d"),
        ("a.c", "#error does not fit in type int\n# warning int a;\n#error int b(int c) {\nint §d;\n#define §E int\n"),
        ("a.cs", "class §A {\n#region int a; and (more\nint §b;\n#endregion int c;\n}"),
        ("a.js", "const §f = (§p = { §m: 1 }, §q) => p.m;"),
        // What only looks like the brace of a class, a constructor or an accessor.
        ("a.java", "class §A { Object §o = new Foo { int §q; void §m() {} }; int[] §a = new int { b }; }"),
        ("a.kt", "var §x = 1\n private set(§v) { f(v) }\nfun §f(§a: Int) {\n g()\n set(a) { val §b = 1 }\n}"),
        ("a.kt", "enum class §E(val §x: Int) { §X(1, run { val §q = 1 }), §Y(2) { val §z = 1 } }"),
        ("a.kt", "class §A {\n val §k = a as\n  get(1) { val §i = 1 }\n val §l = b in\n  set(v) { val §j = 1 }\n}"),
        (
            "a.kt",
            "class §Q\n private constructor(§a: Int) { val §x = 1 }\nclass §R {\n fun §f(): Int\n constructor(§b: Int)\n}",
        ),
        ("a.kt", "class §Y(@field:B §b: Int, @A : B, val §z: Int)"),
        (
            "a.groovy",
            "class §A {\n def §f() { new A(1) }\n def §g = new A(2) { }\n static A §h = b.A(x)\n §A(int §z) { }\n}",
        ),
        ("a.groovy", "void §f(int §a, String §b = 1) { }\n§a = 1\na = 2"),
        ("a.groovy", "def \"a\"\ndef \"§b\"() { }\nx > \"c\""),
        ("a.cs", "class §K(int §a) { int §b; void §F() { x = operator (a, b * c); } }"),
        ("a.cpp", "void §f(int §a) { operator<<(out, a * b); x.operator()(a & b); }\nbool operator<(A §a, A §b) { }"),
        ("a.php", "<?php use function P\\§ff; use const P\\§CC; function §f() { }"),
        ("a.dart", "void §f() { final (a, b); final (§c, §d) = e; }"),
        ("a.swift", "struct §A { init(§b: Int) { super.init(c: b) } }"),
        // Braces in the head of a class or a function are types.
        ("a.ts", "class §A<T = {}> { §m() {} }\nclass §B<T extends { a: 1 }> extends C<{ b: 1 }> { §n() {} }"),
        (
            "a.cpp",
            "template <int §N = 4>\nclass §A { int §a; };\ntemplate <int §N = 4>\nint §f(int §b) { int §c = 1; }",
        ),
        (
            "a.ts",
            "class §A<T = \"a\"> { §m() {} }\nclass §B<T = 'a'> extends C<T> { §n() {} }\ntype §D<T = 'a'> = C & { §c: 1 }",
        ),
        ("a.ts", "function §f(§a): \"b\" | \"c\" {\n  if (a) { g(); }\n  return a;\n}\nconst §c = { §d: 1 };"),
        ("a.ts", "type §A =\n | { §a: 1 }\n | { b: 2 }\nconst §c = { §d: 1 }\ntype §B<T = { §a: 1 }> = C<{ §b: 1 }>"),
        (
            "a.groovy",
            "class §A {\n def §x = foo(take coffee)\n def §y = (b c)\n def §z = [(b c)]\n @X((b c)) int §d\n}\nFoo \"x\" bar\nFoo 1 bar\n",
        ),
        ("a.groovy", "x.record Foo(1)\nx.permits a\nx?.record Foo<A>(1)\nx.trait Foo\nx.enum Foo\n"),
        (
            "a.ts",
            "class §A {\n §delete(§id: string): void { let §x = 1; }\n §with<T>(§a) { }\n §if(§c) { f(); }\n §for(§b) { }\n §catch(§e) { }\n static §return(§v) { }\n async §delete(§a) { }\n get §in() { }\n *§do() { }\n @B() §throw(§e) { }\n §p = 1\n §m() { }\n §q: \"a\"\n §switch(§a) { }\n §new(§a) { }\n §n() { } §import(§a) { }\n §in(§a) { }\n}",
        ),
        (
            "a.ts",
            "interface §I {\n §delete(§id: string): void;\n §delete?(id: string): \"a\"\n §m(): 1\n §for?: string;\n §return?(v: T): R;\n new (a: string): I;\n §catch(§f: () => void): P;\n §if(§a): b\n §function(§a): b\n §class(§a): b\n §z: string }\nclass §B { §c() { } }",
        ),
        (
            "a.ts",
            "class §A {\n §p = typeof (a) as b;\n §q = new (B)();\n §r =\n  new (C)()\n §s = a\n  in (b)\n §t = import(\"a\")\n §u = async function (§a) { let §b = 1; }\n §m() { if (a) { } for (;;) { } delete (a); return (b) }\n}",
        ),
        (
            "a.ts",
            "abstract class §A {\n abstract §delete(§id: string): void\n private §with(\n  §a: string,\n  §b: string\n ) { let §c = 1; }\n §delete(\n  §a: string\n ) { }\n}",
        ),
        (
            "a.ts",
            "interface §A<T = {}> { §r: T extends Foo ? 1 : 2 }\nclass §C {\n §x: T extends string ? 1 : 2;\n §y: T extends\n  Foo ? 1 : 2;\n readonly §z?: D; static §w!: E }",
        ),
        ("a.ts", "class §A<T extends () => { a: 1 }> { §m() {} }"),
        ("a.ts", "class §A { static §function(§a) { }\n @B §for(§b)\n { }\n @B() §if(§c)\n { } }"),
        (
            "a.ts",
            "type §A = B | C\nexport const §f = () => {\n  for (const §a of b) { }\n  if (a) { }\n  delete (a.b)\n}",
        ),
        (
            "a.ts",
            "class §A { static \"a\"(b) { }\n §m() { } }\ntype §B<F> = { §d: F extends abstract new (...§args: any) => any ? F : 1; §delete(§a): b }\ny = class { §if(§a) { } }",
        ),
        ("a.ts", "function §f(§a): { b: 1 } { let §c = a; }\nclass §H { §x(§a): A | { b: 1 } { let §y = a } }"),
    ];
    let mut wrong = Vec::new();
    for (file, marked) in cases {
        let parts: Vec<&str> = marked.split('§').collect();
        let ends = parts.iter().scan(0, |end, part| {
            *end += part.len();
            Some(*end)
        });
        let expected: Vec<usize> = ends.take(parts.len() - 1).collect();
        let source = parts.concat();
        let (doc, highlighter) = open(file, &source);
        let outline = Outline::read(doc.text(), &highlighter);
        let found: Vec<usize> = outline.symbols().iter().map(|s| s.start).collect();
        let mut shown = source.clone();
        found.iter().rev().for_each(|&at| shown.insert(at, '§'));
        wrong.extend((found != expected).then(|| format!("{file}\n{marked}\nis read as\n{shown}\n")));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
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
    let java = "class A {\n <T> T[] all(T[] a) {}\n Map<Row, Map<Row, B, C>, D> b = new M<Row, Cell, Part>(), E;\n Check d = (int x, Row y) -> x;\n void f(Object o) { switch (o) { case Row r -> r.g(); } }\n}";
    let cases = [
        (
            "a.cpp",
            cpp,
            "Import chrono\nType F\nType A\n Member x\nFunction f\n Variable y\nFunction g\nModule n\n Variable z\n",
        ),
        (
            "a.groovy",
            "def \"a b\"() {}\ndef \"c ${d}\"() {}\ndef \"\"() {}\ndef 'e\\'f'() {}\nvoid \"g\"() {}\ndef h = \"i\"\ndef \"\"\"j\"\"\"() {}\n",
            "Function a b\nFunction e\\'f\nFunction g\nVariable h\n",
        ),
        (
            "b.groovy",
            "a = 1\na = 2\nif (a > b) { c = 3 }\nd == 1\ne =~ f\nclosure { Row g, Row h -> i }\nstatic j() { k = 1 }\nRow l\nl = m\nf(n: 1,\no = 2)\n",
            "Variable a\nFunction j\nVariable l\n",
        ),
        ("a.java", java, "Type A\n Function all\n Member b\n Member E\n Member d\n Function f\n"),
        ("a.groovy", "void f() { run(1) { int a = 1 } }", "Function f\n Variable a\n"),
        ("b.java", "class A { Object o = new Foo { int a; }; }", "Type A\n Member o\n Variable a\n"),
        ("b.kt", "enum class E(a: Int) { X(1, run { val b = 1 }) }", "Type E\n Member X\n Variable b\n"),
        ("a.cs", "class A(int a) { int b; }\nrecord B(int c);", "Type A\n Member b\nType B\nMember c\n"),
        ("a.cpp", "struct A { std::function<int(int x)> f = g(1, (int y)); };", "Type A\n Member f\n"),
        (
            "a.kt",
            "class O {\n class I\n constructor(x: Int) { val y = x }\n val z = 1\n}",
            "Type O\n Type I\n  Member y\n Member z\n",
        ),
        ("a.ts", js, "Variable o\n Member a\n  Member b\n Function c\n  Variable e\nVariable w\nVariable p\n"),
    ];
    let css = "@import url(a.css);\n/* a */ .a:not(.b, .c) > p,\na[href=\"b,c\"],\n.d\n  .e /* e */ {}\n@media print {\n  .f { color: red }\n}\n@font-face { }\n@keyframes g { from { top: 0 } to { top: 2px } 50%, 60% { top: 1px } }\n:root{--h:1}p{}@keyframes{}{.z{}}";
    let scss = "$a: 1;\n.b { @include c(1px) { .d { top: 0 } } @if $a { &:hover { top: 1px } } font: { size: 1px } }\n.e-#{$a} .f { width: calc(1px + #{$a}); .g & { top: 0 } }\n%l .m { } @mixin h { p { top: 0 } }\n";
    let less = ".a() { @r: { top: 0 }; .b-@{c} { top: 0 } }\n.d; .e(@f; @g: 1) when (@f) { .h(1; 2); .i { top: 0 } }\n";
    let tf = "locals {\n  a = { b = 1 }\n}\nterraform {\n  backend \"c\" {}\n  required_providers { d = {} }\n}\nresource \"e\" \"f\" {\n  lifecycle { }\n  provisioner \"g\" { h = 1 }\n}\nvariable \"i j\" {}\nk = { l = 1 }\n\"m\" {}\nn = \"o\" { }\noutput \"\" { }\np q r s {}\nt u v w x {}\n";
    let hs = "infixl 5 +++\na :: Int\na = 1\n{-# INLINE a #-}\nb x\n  | x = c\n  where c = 1\ndata D = E\nb = 2\nx +++ y = x\nf <$> g\nh == i = j\nk (l) [m] = \"\"\nn 1 'a' = 2\no @p q = 1\ntype r :~: s = t\nu\nv w = 1\npattern P x = y\nclass F where\n  z :: Eq a => G\ntype H = Eq a => I\ndata J\nk :: Eq a => K\n";
    let more = [
        ("a.R", "a <- \\(x) x\nb <- function(y) y\nc <- 1\n", "Function a\nFunction b\nVariable c\n"),
        (
            "a.css",
            css,
            "Type .a:not(.b, .c) > p\nType a[href=\"b,c\"]\nType .d\nModule @media print\n Type .f\nModule @font-face\nFunction g\nType :root\nType p\nModule @keyframes\nType .z\n",
        ),
        (
            "a.scss",
            scss,
            "Type .b\n Type .d\n Type &:hover\nType .e-#{$a} .f\n Type .g &\nType %l .m\nFunction h\n Type p\n",
        ),
        ("a.less", less, "Type .a()\n Type .b-@{c}\nType .e(@f; @g: 1) when (@f)\n Type .i\n"),
        ("a.tf", tf, "Module locals\n Member a\nModule terraform\n Type c\nType f\n Type g\nType s\n"),
        (
            "a.hs",
            hs,
            "Function a\nFunction b\nType D\nFunction b\nFunction k\nFunction n\nFunction o\nFunction v\nType F\nType H\nType J\nFunction k\n",
        ),
    ];
    let sh = "read -d , a\nread -n1 -t 5 -rp \"b c\" d _ e\nread -a f -u $g h\nIFS=, read i\nwhile IFS=: J='k l' read -r m; do n; done\n\
              o=1 p read q\nmapfile -t -O 1 -C r -c 2 s\ngetopts tu:v w\ngetopts hvx h1\nread -p -a j1\ngetopts :x y \"$@\"\nz=; read b1\nread -du c1\n\
              J=\"\\\" x\" read d1\nJ='\\' read e1\nJ=a\\ b read f1\necho a='b c' read g1\nJ='\\' b read g1\nread -cn k1\nread -ln l1\n";
    let fish = "set -gx \"$a[1]\" (b c)\nset -e d\nset -l --query e\nset -Ux f g\nset $h i\nset --erase j\nset k[1] l\nread -P m -l n o\n\
                read --prompt-str p q\nread -d , -a r\nread -u s\nset -- t\nset -l -- u v\nset \"$a[1]\" -- w\n";
    let ex = "@a 5\n@b - 1\n@c -> 1\n@d-1\n@e [1]\nwith <<f::8, g::binary-size(f), h::size(i)-unit(8)>> <- j,\n<<k::size(k)>> <- l, {<<m, n::8>>, o} <- p, do: 1\n\
              case q do\n  <<r::8>> <> s -> 1\nend\nfor <<t, u::8>> <- v, do: 1\n";
    let more = more.into_iter().chain([
        (
            "a.sh",
            sh,
            "Variable a\nVariable d\nVariable e\nVariable f\nVariable h\nVariable IFS\nVariable i\nVariable m\nVariable o\nVariable s\nVariable w\nVariable h1\nVariable j1\nVariable y\nVariable z\nVariable b1\nVariable c1\nVariable J\nVariable d1\nVariable J\nVariable e1\nVariable J\nVariable f1\nVariable J\nVariable k1\nVariable l1\n",
        ),
        ("a.fish", fish, "Variable f\nVariable k\nVariable n\nVariable o\nVariable q\nVariable r\nVariable s\nVariable t\nVariable u\n"),
        (
            "a.ex",
            ex,
            "Variable @a\nVariable @e\nVariable f\nVariable g\nVariable h\nVariable k\nVariable m\nVariable n\nVariable o\nVariable r\nVariable s\nVariable t\nVariable u\n",
        ),
    ]);
    for (file, source, expected) in cases.into_iter().chain(more) {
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
        ("a.tsx", "=<a>{"),
        ("a.tsx", "=<a b={a=><c d="),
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
        ("a.css", "a,"),
        ("a.css", "a{"),
        ("a.css", "a(b{"),
        ("a.scss", "#{a}"),
        ("a.scss", "}a{b"),
        ("a.tf", "\"a\" "),
        ("a.tf", "a \"a\" {\n"),
        ("a.hs", "a (\n"),
        ("a.hs", "a ("),
        ("a.hs", "a,"),
        ("a.hs", "\na b"),
        ("a.ex", "a ->"),
        ("a.ex", "a ->\n"),
        ("a.ex", "with a <- "),
        ("a.ex", "<<a::b>> <- "),
        ("a.ex", "::a "),
        ("a.sh", "a=b read c "),
        ("a.sh", "read -d "),
        ("a.fish", "set \"$a\" b "),
        ("a.hs", "\na, b ::"),
        ("a.ex", "case a do\n"),
        ("a.ex", "\n@a a"),
        ("a.php", "<?php private $a,"),
        ("a.ps1", "$a = A;"),
        ("a.R", "\\(a)"),
        ("a.dart", "f((a) {"),
        ("a.dart", "((int a) {}"),
        ("a.zig", "error{a}"),
        ("a.sh", "read a "),
        ("a.fish", "set -a "),
        ("a.java", "new A() {"),
        ("a.java", "enum A { @A("),
        ("a.java", "@A.a.a "),
        ("a.java", "a<b,"),
        ("a.java", "int A, "),
        ("a.java", "a instanceof A.A<A>.A[] a "),
        ("a.java", "a[]"),
        ("a.groovy", "def \"a\"() {"),
        ("a.groovy", "A \"a\\\""),
        ("a.groovy", "a = 1\n"),
        ("a.groovy", "A a\n"),
        ("a.kt", "class A(a: A"),
        ("a.kt", "class A(a: A)\n"),
        ("a.kt", "object : A {"),
        ("a.kt", "@A private\n"),
        ("a.kt", "class A { get() = a\n"),
        ("a.cpp", "= [](int a) {"),
        ("a.cpp", "(a operator("),
        ("a.cs", "foreach (A a in "),
        ("a.swift", "struct A { init(a: A, "),
        ("a.java", "var "),
        ("a.kt", "val "),
        ("a.kt", "for "),
        ("a.js", "let "),
        ("a.go", "const "),
        ("a.swift", "var "),
        ("a.rs", "let mut "),
        ("a.dart", "import a, "),
        ("a.ex", "alias a "),
        ("a.ts", "class A<T={"),
        ("a.ts", "class A<T,"),
        ("a.ts", "function a():{"),
        ("a.js", "=({a:1},"),
        ("a.js", "({a:1})=>"),
        ("a.groovy", "abstract void a()\n"),
        ("a.cs", "@string "),
        ("a.kt", "fun (A)."),
        ("a.kt", "class A { set(a) {"),
    ];
    for (file, piece) in pieces {
        let read = |(doc, highlighter): &mut (Document, Highlighter)| drop(Outline::read(doc.text(), highlighter));
        clock::grows(&format!("{file}: {piece:?}"), 16_000, |n| open(file, &piece.repeat(n)), read);
        let look = |source: &mut String| drop(scan(source, for_file(file), "a", 0, usize::MAX));
        clock::grows(&format!("{file}: a in {piece:?}"), 16_000, |n| piece.repeat(n), look);
    }
}

#[test]
fn many_properties_declared_as_parameters_do_not_take_long() {
    let ready = |n: usize| {
        let class = "class A { function __construct(private int $size) { f($size); } }\n";
        let source = "<?php\n".to_owned() + &class.repeat(n);
        let (doc, highlighter) = open("a.php", &source);
        let outline = Outline::read(doc.text(), &highlighter);
        (doc, outline, source.rfind("$size").unwrap())
    };
    clock::grows("follow a parameter that is a property", 8_000, ready, |(doc, outline, at)| {
        assert_eq!(outline.definitions(doc.text(), &(*at..*at + 5)).len(), 1);
    });
}

#[test]
fn many_parameters_of_classes_do_not_take_long() {
    for (what, class) in [("nested", "class A(a: Int) { "), ("together", "class A(a: Int) { val b = a }\n")] {
        let ready = |n: usize| {
            let source = class.repeat(n) + "class A(a: Int, a: Int) { val b = a }";
            let (doc, highlighter) = open("a.kt", &source);
            let outline = Outline::read(doc.text(), &highlighter);
            (doc, outline, source.rfind('a').unwrap())
        };
        clock::grows(&format!("follow a parameter of classes {what}"), 8_000, ready, |(doc, outline, at)| {
            assert_eq!(outline.definitions(doc.text(), &(*at..*at + 1)).len(), 1);
        });
    }
}

#[test]
fn looking_for_a_long_name_among_short_lines_does_not_take_long() {
    let short_lines = |n: usize| (";\n".repeat(n) + &"a".repeat(n), "a".repeat(n));
    let one_line = |n: usize| ("a".repeat(n - 1) + ";" + &"a".repeat(n), "a".repeat(n));
    let sources: [fn(usize) -> (String, String); 2] = [short_lines, one_line];
    for (file, source) in ["a.go", "a.ps1"].into_iter().flat_map(|file| sources.map(|source| (file, source))) {
        let opened = |n: usize| (open(file, &source(n).0), source(n).1);
        let look = |((doc, highlighter), name): &mut ((Document, Highlighter), String)| {
            assert_eq!(uses(doc.text(), highlighter, name).len(), 1);
        };
        clock::grows(&format!("{file}: uses"), 16_000, opened, look);
        let look = |(source, name): &mut (String, String)| {
            assert_eq!(scan(source, for_file(file), name, 0, usize::MAX).len(), 1);
        };
        clock::grows(&format!("{file}: scan"), 16_000, source, look);
    }
}

/// Where nothing is declared, a line without the name only says how the next one starts.
#[test]
fn a_comment_goes_on_over_lines_without_the_name() {
    let source = "/* a\n b\n foo */\nfoo { }\n";
    let found = scan(source, for_file("a.nix"), "foo", 0, usize::MAX);
    assert_eq!(found, found_when_open("a.nix", source, "foo"));
    assert_eq!(found.iter().map(|found| found.line).collect::<Vec<_>>(), [3]);
    for blanks in [COLORED - 10, COLORED + 10] {
        let source = " ".repeat(blanks) + "/* a\nfoo { }\n";
        let found = scan(&source, for_file("a.nix"), "foo", 0, usize::MAX);
        assert_eq!(found, found_when_open("a.nix", &source, "foo"));
        assert_eq!(found.len(), usize::from(blanks > COLORED));
    }
}

/// What is behind a long text without uses is read a second time, and as it is behind a short one.
#[test]
fn all_languages_are_read_the_same_far_into_a_text() {
    let blanks = (" ".repeat(1000) + "\n").repeat(1100);
    let data = include_str!("../../../conformance/navigation.txt");
    let mut declared = 0;
    for case in data.split("\n=== ").skip(1) {
        let (head, marked) = case.split_once('\n').unwrap();
        let file = head.split(' ').next().unwrap();
        let source = blanks.clone() + &unmark(marked).0;
        let mut names: Vec<&str> = source[blanks.len()..].split(|c: char| !c.is_alphanumeric()).collect();
        names.sort_unstable();
        names.dedup();
        for name in names.into_iter().filter(|name| !name.is_empty()).step_by(4) {
            let found = scan(&source, for_file(file), name, 0, usize::MAX);
            assert_eq!(found, found_when_open(file, &source, name), "{name:?} in {head}");
            declared += found.iter().filter(|found| found.declares.is_some()).count();
        }
    }
    assert!(declared > 100, "{declared}");
}

/// The words before the first use are not kept for ever, and a use far in is declared all the same.
#[test]
fn a_use_far_into_a_text_is_known() {
    let line = "/* foo */ let other = 1;\n";
    for count in [(1 << 20) / line.len() - 1, (1 << 20) / line.len() + 1, 100_000] {
        let source = "class Bar {\n".to_owned() + &line.repeat(count) + "foo() {}\n}\nfoo;";
        let found = scan(&source, for_file("a.ts"), "foo", 0, usize::MAX);
        assert!(found == found_when_open("a.ts", &source, "foo") && found.len() == 2, "{count} lines in front");
        assert_eq!(found[0].declares, Some(SymbolKind::Function));
    }
}

/// Parameters are found when the name they belong to is, behind functions in their default values.
#[test]
fn many_parameters_behind_a_function_are_in_order() {
    let more: String = (0..100).map(|i| format!(", p{i}")).collect();
    let source = format!("function foo(a = (b) => b{more}) {{ return p99; }}\n");
    for name in ["foo", "b", "p0", "p99"] {
        let found = scan(&source, for_file("a.js"), name, 0, usize::MAX);
        assert_eq!(found, found_when_open("a.js", &source, name));
    }
}

/// Only code has names: the text of a document is none, whatever color it has.
#[test]
fn text_of_markdown_has_no_names() {
    let code = "\n\n```js\nlet guide = 1;\nguide\n```\n> ```js\n> guide\nguide\n";
    let around = [
        ("", ""),
        ("*", "*"),
        ("_", "_"),
        ("**", "**"),
        ("~~", "~~"),
        ("`", "`"),
        ("[", "](x)"),
        ("# ", ""),
        ("- [", "]"),
        ("<b>", "</b>"),
        ("`", "\n`"),
        ("**", "\n**"),
        ("[", "\n][x]"),
        ("*", "\nb*"),
    ];
    for (open, close) in around {
        for words in ["guide", "a guide", "a\nguide", "guide\nb", "a\nguide\nb"] {
            let source = format!("{open}{words}{close}{code}");
            let (doc, colors) = open_file(&source);
            let start = source.len() - code.len();
            for at in 0..start {
                assert_eq!(name_at(doc.text(), &colors, at), None, "{at} in {source:?}");
            }
            let places: Vec<_> = uses(doc.text(), &colors, "guide").iter().map(|u| u.start - start).collect();
            assert_eq!(places, [12, 23, 43], "{source:?}");
            assert_eq!(name_at(doc.text(), &colors, start + 24), Some(start + 23..start + 28));
            let found = scan(&source, for_file("a.md"), "guide", 0, usize::MAX);
            assert_eq!(found.iter().map(|f| f.start - start).collect::<Vec<_>>(), places, "{source:?}");
            let whole = source[..start].lines().next().unwrap();
            assert_eq!(uses(doc.text(), &colors, whole).len(), if whole == "guide" { 3 } else { 0 }, "{source:?}");
            let found = scan(&source, for_file("a.md"), whole, 0, usize::MAX);
            assert_eq!(found.len(), if whole == "guide" { 3 } else { 0 }, "{source:?}");
        }
    }
}

fn open_file(source: &str) -> (Document, Highlighter) {
    open("a.md", source)
}
