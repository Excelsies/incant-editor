use incant_core::document::Document;
use incant_core::navigation::{
    Found, Outline, OutlineReader, Symbol, SymbolKind, is_same_at, name_at, name_to_ask, scan, uses,
};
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
    let cases: [(&str, &str, &str, &[usize]); 10] = [
        ("a.php", php, "a", &[29, 67, 83]),
        ("a.php", php, "$a", &[47, 71]),
        ("a.php", "<?php class A { public $a { get { $b = 1; return $b; } } }", "$b", &[34, 49]),
        ("a.ps1", ps, "Get-A", &[9, 19, 47]),
        ("a.ps1", ps, "b", &[27, 54]),
        ("a.ex", ex, "@a", &[28, 53]),
        ("a.ex", ex, "a", &[41, 49]),
        ("a.ex", ex, "@doc", &[]),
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
        (doc, highlighter, outline, source.rfind("$size").unwrap())
    };
    clock::grows("follow a parameter that is a property", 8_000, ready, |(doc, highlighter, outline, at)| {
        assert_eq!(outline.definitions(doc.text(), highlighter, &(*at..*at + 5)).len(), 1);
    });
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
