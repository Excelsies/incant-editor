use incant_core::document::Document;
use incant_core::navigation::{
    Found, Outline, OutlineReader, Symbol, SymbolKind, is_same_at, name_at, name_to_ask, scan, uses,
};
use incant_core::syntax::{COLORED, Highlighter, Kind, fenced, for_file};
use incant_core::text::Text;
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
            let found: Vec<_> = outline
                .definitions(doc.text(), &highlighter, &name)
                .iter()
                .map(|&i| outline.symbols()[i].start)
                .collect();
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
    let cases: [(&str, &str, &str, &[usize]); 81] = [
        ("a.html", "<script>\nlet a = 1\n</script><type>x</type>", "type", &[29, 37]),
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
        ("a.sql", "select a from A where 'a' = \"a\" and [A] = \"A b\"", "a", &[7, 14, 37]),
        ("a.sql", "select \"\", a from \"\".b", "\"\"", &[]),
    ];
    for (file, source, name, expected) in cases {
        let (doc, highlighter) = open(file, source);
        let found: Vec<_> = uses(doc.text(), &highlighter, name).iter().map(|u| u.start).collect();
        assert_eq!(found, expected, "{name} in {file}: {source}");
        assert_eq!(scan(source, for_file(file), name, 0, usize::MAX), found_when_open(file, source, name));
    }
}

/// Asked for the first name in braces, the others are its uses and nothing else is. `‹total›` is none.
#[test]
fn a_modifier_on_a_line_of_its_own_is_no_use() {
    let source = "fun f(data: Int) {\n  data\n  class A\n  data.b()\n}";
    let (doc, highlighter) = open("a.kt", source);
    let found: Vec<_> = uses(doc.text(), &highlighter, "data").iter().map(|u| u.start).collect();
    assert_eq!(found, [6, source.rfind("data").unwrap()]);
}

#[test]
fn names_in_double_quotes_of_sql_count_in_a_file_that_shows_that_it_has_them() {
    let deep = format!("select {{total}}, \"{{total}}\";\n{}select a.\"b\"", "select 1;\n".repeat(5000));
    let names =
        "select {total}, \"{total}\" from a where \"{total}\" in (\"{total}\", 'total') order by \"{total}\";\n";
    let strings = "select {total}, \"‹total›\" from a where \"‹total›\" in (\"‹total›\", 'total');\n";
    // Where no string can stand.
    let evidence = [
        "select a.\"b\"",
        "select \"b\".c",
        "select \"b\".* from a",
        "select \"b\".[c]",
        "select \"b%c\".\"d\"",
        "select \"b\".\"c%d\"",
        "select [b].\"c\"",
        "select 1 from a join \"b\" using (c)",
        "select 1 into \"b\" from a",
        "update \"b\" set c = 1",
        "update a set \"b\" = 1",
        "update s.a b set \"c\" = e'It\\'s'",
        "update \"b\" set c = 'C:\\', d = 'e'",
        "drop table \"b\"",
        "create temp table if not exists \"b\" (c int)",
        "create table a (b int references \"c\")",
        "create table a (\"b\" int)",
        "create table a (b int default 1, -- (\n c decimal(1, 2) not null, /* ) */\n \"d\" int)",
        "create table a (b int references c, \"d\" int)",
        "create or replace table s.a (b int,\n\n \"c\" int)",
        "create table [a] (\"b\" int)",
        "insert into a (\"b\") select 1",
        "INSERT INTO s.a (b, \"c\") SELECT 1",
        "create index on a (\"b\")",
        "create unique index if not exists i on s.a (b, \"c\")",
        "create function f() as $$ update \"b\" set c = 1 $$",
    ];
    let none = [
        "select 1 as \"b\" from \"c\"",
        "select f(\"b\"), (\"c\"), count(\"d\")",
        "insert into a values (\"b\", \"c\")",
        "insert into a (b) values (\"c\"),\n(\"d\", \"e\")",
        "insert into a (b, coalesce(\"c\", 1), f(1, \"d\")) values (1)",
        "insert into a partition (b) values (\"c\")",
        "insert into a (select \"b\", \"c\" from d)",
        "insert into a set b = \"c\"",
        "insert into openrowset(\"b\", \"c\")",
        "select insert(b, 1, 2, \"c\")",
        "create table a (b enum(\"c\", \"d\"), e text default \"f\", g text comment \"h\", check (e in (\"f\", \"g\")))",
        "create table a (select \"b\", \"c\")",
        "create table a as select \"b\", \"c\"",
        "create view a (\"b\")",
        "create trigger a on b (\"c\")",
        "alter table a modify b enum(\"c\", \"d\")",
        "alter table a change b c enum(\"d\", \"e\")",
        "alter table a add (b text default \"c\")",
        "drop table a\nraiserror(\"b\", 1, 1)",
        "truncate table a\nraiserror(\"b\", 1, 1)",
        "create table a\nraiserror(\"b\", 1, 1)",
        "create table a b (\"c\")",
        "create table a\nif (\"b\" = c) select 1",
        "create table a (b int;\nexec c 1, \"d\"",
        "alter table a (\"b\")",
        "drop index a on b (\"c\")",
        "insert into a (b) (\"c\")",
        "fetch a into b (\"c\")",
        "set \"b\" = 1",
        "set names \"b\"",
        "select 1 from a join b\nset \"c\" = 1",
        "select 1 from a for update\nset \"b\" = 1",
        "create trigger a before update on b for each row set \"c\" = 1",
        "select 1 # see \"b\".",
        "select 1 # see .\"b\"",
        "update \"b\" set c = 'It\\'s b\\'s'",
        "if update(\"b\") select 1",
        "if update = \"b\" select 1",
        "update b\"c\" set d = 1",
        "select trim(both \"b\" from \"c\")",
        "select a is distinct from \"b\"",
        "load data infile \"a\" into table b fields terminated by \"c\" (d)",
        "select 'a join ' \"b\", 1. \"c\"",
        "select 1 -- join\n\"b\"",
        "'\nupdate ' \"b\"",
        // The names of MySQL.
        "select `b`; update \"c\" set d = 1; select a.\"b\"",
        "update \"c\" set d = 1;\nselect a.\"b\";\nselect `b`",
    ];
    let more = [
        // Case matters between double quotes, unless all letters are small or all are capital.
        "create table a (\"Total\" int, {total} int); select a.\"Total\", {TOTAL}, a.\"{total}\", \"{TOTAL}\" from a",
        "create table a (\"{Total}\" int, total int); select a.\"{Total}\", total, \"TOTAL\", Total from a",
        "create table a (\"{total}\" int); select {Total}, \"TOTAL\", a.\"Total\", [{TOTAL}] from a",
        "select {total} from a.\"{total}\" -- `b`",
        "select `{Total}`, {total}, `{TOTAL}` from \"total\"",
        "select {Total}\"b\", {total}, a.\"Total\" from a",
        "select a.\"b\"{Total}, {total}, \"Total\" from a",
        "select \"b, c\"{total}, {total}\"b, c\", \"‹total›\"",
        "select {total}, \"‹total›\" -- a.\"b\"",
        "select {total}, \"‹total›\", 'a.\"b\"'",
        &deep,
    ];
    let cases = evidence.iter().flat_map(|place| [format!("{names}{place}"), format!("{place};\n{names}")]);
    let cases =
        cases.chain(none.iter().flat_map(|place| [format!("{strings}{place}"), format!("{place};\n{strings}")]));
    let cases = cases.chain(more.iter().map(|&marked| marked.to_owned()));
    for marked in cases {
        for (file, around) in [("a.sql", ("", "")), ("a.md", ("# total\n\n> ```sql\n", "\n> ```\n\ntotal\n"))] {
            let marked = if file == "a.md" { format!("> {}", marked.replace('\n', "\n> ")) } else { marked.clone() };
            let (mut source, mut places, mut strings) = (around.0.to_owned(), Vec::new(), Vec::new());
            for c in marked.chars() {
                match c {
                    '{' => places.push(source.len()),
                    '‹' => strings.push(source.len()),
                    '}' | '›' => {}
                    _ => source.push(c),
                }
            }
            source.push_str(around.1);
            let (doc, highlighter) = open(file, &source);
            let at = |at: usize| name_at(doc.text(), &highlighter, at + 1);
            let name = name_to_ask(doc.text(), &highlighter, at(places[0]).unwrap());
            let found = |all: Vec<usize>| assert_eq!(all, places, "{name} in {source}");
            found(uses(doc.text(), &highlighter, &name).iter().map(|u| u.start).collect());
            found(scan(&source, for_file(file), &name, 0, usize::MAX).iter().map(|f| f.start).collect());
            for string in strings {
                assert_eq!(at(string), None, "at {string} in {source}");
            }
        }
    }
    // A statement ends with its block of code.
    let (doc, highlighter) = open("a.md", "```sql\ncreate table a (b int\n```\n```sql\ntotal, \"total\"\n```\n");
    assert_eq!(uses(doc.text(), &highlighter, "total").len(), 1);
    // A place that somebody else gives may be in the middle of a word.
    let (doc, highlighter) = open("a.sql", "select →total→");
    assert!(is_same_at(doc.text(), &highlighter, 10, "TOTAL"));
}

#[test]
fn an_edit_may_show_that_sql_has_names_in_double_quotes() {
    let (mut doc, mut highlighter) = open("a.sql", "select total, \"total\";\n");
    let mut count = |text: &str| {
        highlighter.edited(&doc.insert(text, 0));
        highlighter.advance(doc.text(), usize::MAX);
        uses(doc.text(), &highlighter, "total").len()
    };
    assert_eq!((count("a;"), count("join \"b\";"), count("`c`;")), (1, 2, 1));
}

#[test]
fn code_in_dollar_quotes_shows_what_sql_has_in_double_quotes() {
    for (body, count) in [
        ("do $a$ begin select 1 join \"b\"; end $a$;", 2),
        ("do $a$\nbegin\n  select 1 join \"b\";\nend\n$a$;", 2),
        ("do $a$ do $b$ update \"b\" set c = 1; $b$; $a$;", 2),
        // A string, and one for MySQL.
        ("select $$ select 1 join \"b\" $$;", 1),
        ("do $a$ begin select 1 join \"b\"; select `c`; end $a$;", 1),
    ] {
        let source = format!("{body}\nselect total, \"total\";\n");
        let (doc, highlighter) = open("a.sql", &source);
        assert_eq!(uses(doc.text(), &highlighter, "total").len(), count, "{body}");
        assert_eq!(scan(&source, for_file("a.sql"), "total", 0, usize::MAX).len(), count, "{body}");
    }
}

#[test]
fn the_start_of_sql_shows_what_it_has_in_double_quotes() {
    const MIB: usize = 1024 * 1024;
    let start = "select total, \"total\"; -- ";
    // The limit is in the middle of a letter or of the name.
    for (gap, count) in [((MIB - start.len()) / 2 - 20, 2), ((MIB - start.len()) / 2, 1), (MIB / 2, 1)] {
        for lead in ["", "a"] {
            let source = [start, lead, &"é".repeat(gap), "\njoin \"b\""].concat();
            let (doc, highlighter) = open("a.sql", &source);
            assert_eq!(uses(doc.text(), &highlighter, "total").len(), count, "{gap}");
            assert_eq!(scan(&source, for_file("a.sql"), "total", 0, usize::MAX).len(), count, "{gap}");
        }
    }
}

/// Reading a line tells whether a keyword in it may stand for a name, and only a mark that it sees may settle that.
#[test]
fn a_keyword_of_a_script_is_a_name_however_far_the_mark_behind_it() {
    let lines = [
        ("a = { delete‸: 1 }", 6),
        ("class A { delete‸(b) { } }", 10),
        ("class A { delete‸<B>(b) { } }", 10),
        ("class A { delete‸?(b): C }", 10),
        ("x = <List<{ delete‸: A }> />", 12),
        ("x = <List<{ delete‸?: A }> />", 12),
    ];
    let long = [" ".repeat(1990), " ".repeat(2010), "\t".repeat(4100)];
    let gaps =
        ["", " ", "\t ", "\u{b}", "\u{c}", "\r", " \u{c} \r\t"].into_iter().chain(long.iter().map(String::as_str));
    for (gap, (line, start)) in gaps.flat_map(|gap| lines.map(|line| (gap, line))) {
        let source = line.replace('‸', gap);
        let (doc, highlighter) = open("a.tsx", &source);
        let found: Vec<_> = uses(doc.text(), &highlighter, "delete").iter().map(|u| u.start).collect();
        assert_eq!(found, [start], "{line} with {} bytes: {gap:.9?}", gap.len());
        let closed = scan(&source, for_file("a.tsx"), "delete", 0, usize::MAX);
        assert_eq!(closed, found_when_open("a.tsx", &source, "delete"), "{line} with {} bytes", gap.len());
    }
}

#[test]
fn a_name_asked_for_in_double_quotes_is_also_found_without_them() {
    let source = "select Total from a;\nselect a.\"total\" from b;\n";
    let (doc, highlighter) = open("a.sql", source);
    let open: Vec<_> = uses(doc.text(), &highlighter, "\"total\"").iter().map(|u| u.start).collect();
    assert_eq!(open, [7, source.rfind("total").unwrap()]);
    let closed = scan(source, for_file("a.sql"), "\"total\"", 0, usize::MAX);
    assert_eq!(closed.iter().map(|f| f.start).collect::<Vec<_>>(), open);
}

#[test]
fn names_in_double_quotes_are_the_same_in_a_file_that_is_not_open() {
    let lines = [
        "insert into t (",
        "\"total\",",
        "\"total\", b,",
        ") values (",
        ")",
        ");",
        "create table t (",
        "  \"total\" int,",
        "select f(\"total\", a.\"total\")",
        "from \"total\"",
        "-- (",
        "/* a",
        "*/",
        "'",
        "\"Total\"",
        "total",
        "Total",
        "(",
        "x ('",
        "do $a$ begin",
        "$a$;",
        "select $$ join \"b\"",
        "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
    ];
    let mut random = 7_u64;
    let mut next = |limit: usize| {
        random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (random >> 33) as usize % limit
    };
    let mut quoted = 0;
    for round in 0..60 {
        let count = if round % 2 == 0 { 40 } else { 1500 };
        let mut source: String = (0..count).map(|_| lines[next(lines.len())].to_owned() + "\n").collect();
        if round % 8 == 0 {
            let start = next(count);
            source.insert_str(source.match_indices('\n').nth(start).unwrap().0, " `b`");
        }
        for name in ["total", "Total", "\"Total\""] {
            let (doc, highlighter) = open("a.sql", &source);
            let open: Vec<_> = uses(doc.text(), &highlighter, name).iter().map(|u| u.start).collect();
            let closed: Vec<_> =
                scan(&source, for_file("a.sql"), name, 0, usize::MAX).iter().map(|f| f.start).collect();
            assert_eq!(open, closed, "{name} in round {round}: {source}");
            quoted += open.iter().filter(|&&at| source[..at].ends_with('"')).count();
            for &at in open.iter().take(20) {
                assert!(name_at(doc.text(), &highlighter, at).is_some(), "{name} at {at} in round {round}");
            }
        }
    }
    assert!(quoted > 1000, "{quoted}");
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
        ("a.sql", "select 1 union \"a\" b;\nselect 1 union c;\nunion\nd\ncreate table e (f int);\n", "Type e\n"),
        ("a.c", "union a { int b; };\n", "Type a\n Member b\n"),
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

/// The outline of a text, with its names as they stand there.
fn outline_of(file: &str, source: &str) -> String {
    let (doc, highlighter) = open(file, source);
    shown(&Outline::read(doc.text(), &highlighter), source)
}

#[test]
fn a_declared_name_that_may_be_a_keyword_has_a_color_and_uses() {
    let kotlin = "abstract actual annotation by catch companion constructor crossinline data delegate dynamic enum \
                  expect external field file final finally get import infix init inline inner internal lateinit \
                  noinline open operator out override private protected public reified sealed set suspend tailrec \
                  value vararg where";
    let of_kotlin =
        ["val # = 1\n", "var a = 1; val #: Int = a\n", "fun #() {}\n", "fun a(#: Int) = 1\n", "class A(val #: Int)\n"];
    let groovy = "as def in trait record permits sealed get set new";
    let of_groovy = ["def # = 1\n", "int #(int a) { a }\n", "class A { def # }\n", "def a(#) { 1 }\n"];
    let mut declared = 0;
    for (file, words, places) in [("a.kt", kotlin, &of_kotlin[..]), ("a.groovy", groovy, &of_groovy[..])] {
        let language = for_file(file);
        for (word, place) in words.split_whitespace().flat_map(|word| places.iter().map(move |place| (word, place))) {
            let source = place.replace('#', word);
            let text = Text::new(&source);
            let mut colors = Highlighter::new(language, &text);
            colors.advance(&text, usize::MAX);
            let outline = Outline::read(&text, &colors);
            let at = place.find('#').unwrap()..place.find('#').unwrap() + word.len();
            if !outline.symbols().iter().any(|symbol| (symbol.start..symbol.end) == at) {
                continue;
            }
            declared += 1;
            let mut tokens = Vec::new();
            colors.colors(0, source.lines().next().unwrap(), &mut tokens);
            let own = tokens.iter().find(|token| (token.start as usize..token.end as usize) == at).unwrap();
            assert_ne!(own.kind, Kind::Keyword, "{source}");
            assert!(uses(&text, &colors, word).iter().any(|found| (found.start..found.end) == at), "{source}");
            assert_eq!(name_at(&text, &colors, at.start), Some(at), "{source}");
        }
    }
    assert!(declared > 180, "{declared}");
}

#[test]
fn elements_are_listed_by_what_names_them() {
    let cases = [
        // Of several names an element has one, and what is inside of a listed one is deeper.
        ("a.html", "<div id=a name=b><p><i id='c'></i></div><p name=d id=e>", "Variable a\n Variable c\nVariable e\n"),
        ("a.xml", "<a id='b' name='c'><d name=\"e f\"/></a><g ID=' h '/>", "Variable b\n Variable e f\nVariable h\n"),
        ("a.xsd", "<xs:element id='a' name='b'/><element name='c' id='d'/>", "Variable b\nVariable c\n"),
        // What stands in the file is the name.
        ("a.xml", "<a id='b&amp;c'/><a id=''/><a id=' '/><a id/><a/>", "Variable b&amp;c\n"),
        (
            "a.xml",
            "<a\n  id = 'b'\n  c='d'>\n<e id=\n'f'/>\n<g id='hh\ni'/><g id='\ni'/><j id='k'/></a>",
            "Variable b\n Variable k\n",
        ),
        (
            "a.xml",
            "<li id='a' xml:id='b'><li id='c'/></li><p id='d'><p id='e'/></p>",
            "Variable a\n Variable c\nVariable d\n Variable e\n",
        ),
        // Case matters in XML only.
        ("a.html", "<P ID=a><P Id=B></p><DIV id=c></Div><p id=d>", "Variable a\nVariable B\nVariable c\nVariable d\n"),
        ("a.xml", "<p id='a'><P id='b'></P></P></p><p id='c'/>", "Variable a\n Variable b\nVariable c\n"),
        // None of these is an element.
        (
            "a.xml",
            "<?a id='b'?><!DOCTYPE a [<!ENTITY c name='d'>]><!-- <a id='e'> --><![CDATA[<a id='f'>]]><a b=\"<c id='g'>\"/>",
            "",
        ),
        (
            "a.html",
            "<script>a.id='b';\nd='<p id=\"c\">';</script><style>a{}</style><script id=e></script>",
            "Variable e\n",
        ),
        ("a.html", "<meta name='a'><param name='b'><meta id='c'>", ""),
        (
            "a.xsl",
            "<x:call-template name='a'><x:with-param name='b'/></x:call-template><include name='c'/><exclude name='d'/>",
            "",
        ),
        // What stands in these is text.
        (
            "a.html",
            "<title><b id=a></title><TEXTAREA id=b><b id=c>&lt;<!-- --></b></textarea><b id=d></b><iframe><b id=e></iframe>",
            "Variable b\nVariable d\n",
        ),
        ("a.html", "<svg id=a><title><b id=b></title></svg><title/><b id=c>", "Variable a\nVariable c\n"),
        ("a.xml", "<title><b id='a'/></title>", "Variable a\n"),
        // Resources of Android have their kind in front of their name.
        (
            "a.xml",
            "<a id='@+id/b'/><a id='@c.d:e_1/b'/><a id='@/b'/><a id='@f-g/b'/>",
            "Variable b\nVariable b\nVariable @/b\nVariable @f-g/b\n",
        ),
        ("a.html", "<a id='@+id/b'></a>", "Variable @+id/b\n"),
        ("a.vue", "<a :id='b' v-bind:id='c' @name='d' [id]='e' data-id='f'/>", ""),
        // Kinds.
        (
            "a.xml",
            "<x:complexType name='a'/><target name='b'/><x:attribute name='c'/><include name='d'/><param name='e'/>",
            "Type a\nFunction b\nMember c\nVariable e\n",
        ),
    ];
    for (file, source, expected) in cases {
        assert_eq!(outline_of(file, source), expected, "{file}: {source}");
    }
}

#[test]
fn elements_without_an_end_tag_do_not_go_deeper() {
    let cases = [
        ("<ul id=a><li id=b>x<li id=c><ul><li id=d><li id=e></ul><li id=f></ul><p id=g>", "a, b, c,  d,  e, f,g"),
        ("<p id=a><p id=b><b><p id=c><div id=d><p id=e></div><td><p id=f><table><td><p id=g>", "a,b,c,d, e,f,g"),
        ("<br id=a><img id=b><input id=c><hr id=d/><p id=e>", "a,b,c,d,e"),
        (
            "<table id=a><tr id=b><td id=c><td id=d><tr id=e><th id=f><table><tr id=g></table><tr id=h></table><p id=i>",
            "a, b,  c,  d, e,  f,   g, h,i",
        ),
        ("<table><thead id=a><tr id=b><tbody id=c><tr id=d></table><p id=e>", "a, b,c, d,e"),
        ("<dl><dt id=a><dd id=b><dt id=c></dl><p id=d>", "a,b,c,d"),
        (
            "<select id=a><option id=b><option id=c><optgroup id=d><option id=e><optgroup id=f></select>",
            "a, b, c, d,  e, f",
        ),
        // Without a start, and closed by what is around.
        ("</div></p><p id=a></div></b><b id=b></p><p id=c>", "a, b,c"),
        ("<div id=a><i id=b><i><div></div></div><p id=c></i><p id=d>", "a, b,c,d"),
        ("<x-a id=a><x-a id=b></x-a></x-a><x-a id=c /><x-b id=d>", "a, b,c,d"),
        ("<h1 id=a><h2 id=b></h2><p id=c><h1 id=d><b id=e><h2 id=f>", "a,b,c,d, e,  f"),
        ("<p id=a><li id=b></li><p id=c><dt id=d></dt><p id=e><dd id=f>", "a,b,c,d,e,f"),
        ("<p id=a><button id=b><p id=c></button><i id=d></p><p id=e>", "a, b,  c, d,e"),
        ("<wbr id=a><p id=b>", "a,b"),
        ("<table id=a><colgroup id=b><tr id=c><td id=d></table>", "a, b, c,  d"),
        ("<ruby id=a><rt id=b><rp id=c><rt id=d></ruby><rp id=e><i id=f>", "a, b, c, d,e, f"),
        ("<b id=a / ><i id=c>", "a, c"),
    ];
    for (source, expected) in cases {
        let (doc, highlighter) = open("a.html", source);
        let outline = Outline::read(doc.text(), &highlighter);
        let line = |s: &Symbol| " ".repeat(s.depth) + &source[s.start..s.end];
        let found: Vec<_> = outline.symbols().iter().map(line).collect();
        // An empty attribute without quotes takes the slash in.
        let expected: Vec<_> = expected.split(',').collect();
        assert_eq!(found.iter().map(|name| name.trim_end_matches('/')).collect::<Vec<_>>(), expected, "{source}");
    }
}

#[test]
fn headings_are_listed_by_their_text() {
    let cases = [
        ("a.html", "<h1>A b</h1><H2 class=c> C\n d </H2><h3></h3><h4>&nbsp;</h4><h7>e</h7>", "Module A b\nModule C\n"),
        (
            "a.html",
            "<h1><a name=a></a><b><!-- <x> --> T <i>u</i> v</b> <!-- w --></h1>w",
            "Variable a\nModule T <i>u</i> v\n",
        ),
        (
            "a.html",
            "<div id=a><h2 id=b>&nbsp;T&nbsp;\n</h2><p id=c></div>",
            "Variable a\n Variable b\n  Module T\n Variable c\n",
        ),
        ("a.html", "<div><h1>A</div>b<h1>C<h2>D</h2>", "Module A\nModule C\nModule D\n"),
        (
            "a.html",
            "<h1><script>let a = 1 > 2;</script>B</h1><h1><!-- c --></h1><h1>D --></h1>",
            "Module B\nModule D -->\n",
        ),
        ("a.xml", "<h1>a</h1><key>b</key><id>c</id>", ""),
        ("a.html", "<h2><a href='#x'>T</a> u</h2><h2><a>V</a></h2>", "Module T</a> u\nModule V\n"),
        // One that has no end yet.
        ("a.html", "<h1>A</h1><h2>B <i>c", "Module A\nModule B <i>c\n"),
        ("a.html", "<h1>A <b\n", "Module A\n"),
        ("a.html", "<h1>A</h1 <b>c", "Module A\n"),
        ("a.html", "<h1><script>a", ""),
        // The end of a heading ends one of any level.
        ("a.html", "<h2>A</h1>x<h1>B</h3>y</h1></h2><h4>D</H4>", "Module A\nModule B\nModule D\n"),
        (
            "pom.xml",
            "<project><artifactId>app</artifactId><dependency>\n<artifactId>\n lib </artifactId></dependency><profile>\
             <id>ci</id></profile><execution><id>x</id></execution><repository><id>r</id></repository></project>",
            "Module app\nModule lib\nModule ci\nModule x\n",
        ),
    ];
    for (file, source, expected) in cases {
        assert_eq!(outline_of(file, source), expected, "{file}: {source}");
    }
}

/// What a value holds, and what an attribute is called, is no name of the code on the page.
#[test]
fn a_new_name_in_the_code_of_a_page_leaves_its_elements_alone() {
    let source = |name: &str| {
        format!(
            "<!DOCTYPE content><meta content='content' name=content>\n<p id='content'\ncontent='1'></p content>\n\
             <a href='#content' content></a><style>[{name}] {{ {name}: 0 }}</style>\n\
             <script>a.{name} = {name};\nb.{name}; '<i content=1>';</script><i content for=content>"
        )
    };
    let html = source("content");
    let (doc, highlighter) = open("a.html", &html);
    let found = scan(&html, for_file("a.html"), "content", 0, usize::MAX);
    assert_eq!(found, found_when_open("a.html", &html, "content"));
    let mut text = html.clone();
    found.iter().rev().for_each(|place| text.replace_range(place.start..place.end, "new"));
    assert_eq!(text, source("new"));
    for at in 0..html.len() {
        let name = name_at(doc.text(), &highlighter, at).filter(|name| &html[name.clone()] == "content");
        assert!(name.is_none_or(|name| found.iter().any(|place| place.start == name.start)), "{at}");
    }
    let xml = "<?a content='1'?><a content='content' id='content'\ncontent='1'/><b ref='content'/>";
    assert_eq!(scan(xml, for_file("a.xml"), "content", 0, usize::MAX), []);
    let (doc, highlighter) = open("a.xml", xml);
    assert!((0..xml.len()).all(|at| name_at(doc.text(), &highlighter, at).is_none()));
}

/// Whatever stands in markup, a file that is not open has the uses of one that is, and small steps give the outline of
/// large ones.
#[test]
fn random_markup_is_read_in_one_way() {
    #[rustfmt::skip]
    let pieces = [
        "<p", "<a", "<h1", "<li", "<b", "<td", "<i", "<div", "</p", "</a", "</h1", "</li>", "</div>", "</b>", "<table>",
        "</table>", "<script", "</script", "<style>", "</style>", ">", ">", ">", "/>", "=", " id=", " name=", " ID=", " href=", " ref=", " for=", " type=", " a:b=", "\"a\"",
        "'b'", "a", "\"#a\"", "'#b'", "\"a b\"", "'x:a, b '", "\"@id/a\"", "'url(#a) url(#b)'", "\"", "'", "\n", "\r\n",
        " ", "a", "b", "&nbsp;", "<!--", "-->", "<![CDATA[", "]]>", "<?a ", "?>", "<!a ", "let a = '<b>';", "{", "}", "é",
    ];
    let mut random = 7u64;
    let mut below = |limit: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % limit as u64) as usize
    };
    let (mut declared, mut used) = (0, 0);
    for round in 0..3000 {
        let mut source = String::new();
        for _ in 0..below(40) {
            // A whole tag, or anything.
            let (tag, attribute, value) = (pieces[below(8)], pieces[25 + below(7)], pieces[33 + below(11)]);
            match below(3) {
                0 => source.push_str(pieces[below(pieces.len())]),
                _ => source.extend([tag, attribute, value, ">"]),
            }
        }
        let file = ["a.html", "a.xml"][round % 2];
        let (doc, highlighter) = open(file, &source);
        let whole = Outline::read(doc.text(), &highlighter);
        let mut reader = OutlineReader::new(doc.text(), &highlighter);
        while !reader.advance(doc.text(), &highlighter, 1) {}
        assert_eq!(reader.finish().symbols(), whole.symbols(), "{file}: {source:?}");
        assert!(whole.symbols().is_sorted_by_key(|s| s.start), "{file}: {source:?}");
        declared += whole.symbols().len();
        for name in ["a", "b", "a b", "id"] {
            let found = scan(&source, for_file(file), name, 0, usize::MAX);
            assert_eq!(found, found_when_open(file, &source, name), "{name:?} in {file}: {source:?}");
            used += found.len();
            for place in found {
                let word = place.start..place.end;
                assert_eq!(name_at(doc.text(), &highlighter, place.start), Some(word), "{file}: {source:?}");
            }
        }
    }
    assert!(declared > 5_000 && used > 100, "{declared} declared, {used} used");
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
        ("a.html", "<p id=a>"),
        ("a.html", "<b id=a>\n"),
        ("a.html", "<table><td><p id=a>"),
        ("a.html", "<ul><li>"),
        ("a.html", "</b><i>"),
        ("a.html", "<h1>a "),
        ("a.html", "<h1>a<!-- "),
        ("a.html", "<p for='a a' "),
        ("a.html", "<h1>&nbsp;a&nbsp;</b>"),
        ("a.html", "<script></script id=a>"),
        ("a.xml", "<a id='a'/>"),
        ("a.xml", "<a id='a' "),
        ("a.xml", " a='url(#"),
        ("a.xml", "url(#a) "),
        ("a.xml", "<a:a"),
        ("a.xml", "<artifactId>a"),
    ];
    for (file, piece) in pieces {
        let read = |(doc, highlighter): &mut (Document, Highlighter)| drop(Outline::read(doc.text(), highlighter));
        clock::grows(&format!("{file}: {piece:?}"), 16_000, |n| open(file, &piece.repeat(n)), read);
        let look = |source: &mut String| drop(scan(source, for_file(file), "a", 0, usize::MAX));
        clock::grows(&format!("{file}: a in {piece:?}"), 16_000, |n| piece.repeat(n), look);
    }
}

#[test]
fn many_elements_of_different_names_do_not_take_long() {
    let ready = |n: usize| {
        let names: String = (0..n).map(|i| format!("<a{i}>")).collect();
        open("a.xml", &(names + &"<b><c></b>".repeat(n)))
    };
    clock::grows("elements in many others", 8_000, ready, |(doc, highlighter)| {
        drop(Outline::read(doc.text(), highlighter));
    });
}

#[test]
fn many_properties_declared_as_parameters_do_not_take_long() {
    let ready = |n: usize| {
        let class = "class A { function __construct(private int $size) { f($size); } }\n";
        let source = "<?php\n".to_owned() + &class.repeat(n);
        let (doc, highlighter) = open("a.php", &source);
        let outline = Outline::read(doc.text(), &highlighter);
        (doc, highlighter, outline, source.rfind("$size").unwrap())
    };
    clock::grows("follow a parameter that is a property", 8_000, ready, |(doc, highlighter, outline, at)| {
        assert_eq!(outline.definitions(doc.text(), highlighter, &(*at..*at + 5)).len(), 1);
    });
}

#[test]
fn many_parameters_of_classes_do_not_take_long() {
    for (what, class) in [("nested", "class A(a: Int) { "), ("together", "class A(a: Int) { val b = a }\n")] {
        let ready = |n: usize| {
            let source = class.repeat(n) + "class A(a: Int, a: Int) { val b = a }";
            let (doc, highlighter) = open("a.kt", &source);
            let outline = Outline::read(doc.text(), &highlighter);
            (doc, highlighter, outline, source.rfind('a').unwrap())
        };
        clock::grows(&format!("follow a parameter of classes {what}"), 8_000, ready, |(doc, colors, outline, at)| {
            assert_eq!(outline.definitions(doc.text(), colors, &(*at..*at + 1)).len(), 1);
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

/// A `>` at the start of a line is a mark only as often as there are quotes around the code; behind that it compares.
#[test]
fn a_mark_that_compares_is_no_quote() {
    let read = |file: &str, before: &str, line: &str, name: &str| {
        let source = format!("{before}{line}\n");
        let (doc, colors) = open(file, &source);
        let own = source.len() - line.len() - 1;
        let found: Vec<_> = uses(doc.text(), &colors, name).iter().map(|found| found.start - own).collect();
        let scanned = scan(&source, for_file(file), name, 0, usize::MAX);
        assert_eq!(scanned.iter().map(|found| found.start - own).collect::<Vec<_>>(), found, "{source:?}");
        let (mut tokens, number) = (Vec::new(), doc.text().line_count() - 2);
        colors.colors(number, &doc.text().line(number), &mut tokens);
        let start = own - doc.text().line_start(number);
        let tokens = tokens.iter().filter(|token| token.start as usize >= start);
        (found, tokens.map(|token| (token.start as usize - start, token.kind)).collect::<Vec<_>>())
    };
    for (word, name, line) in [("kt", "companion", "companion "), ("py", "match", "match x:")] {
        for compares in [">", "> ", "> >"] {
            let line = format!("{compares}{line}");
            let expected = read(&format!("a.{word}"), "", &line, name);
            assert_eq!(expected.0, [compares.len()], "{line}");
            for (fence, marks) in [("```", ""), ("> ```", "> "), ("> - > ~~~", "> > "), (">> ```", ">>")] {
                let before = format!("{fence}{word}\n{marks}");
                assert_eq!(read("a.md", &before, &line, name), expected, "{line} behind {before:?}");
            }
            // Of more than two quotes it is not known how many there are.
            let (found, _) = read("a.md", &format!("> > > ```{word}\n> > > "), &line, name);
            assert_eq!(found, [], "{line}");
        }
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
