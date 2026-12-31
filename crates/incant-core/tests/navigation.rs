use incant_core::document::Document;
use incant_core::navigation::{Found, Outline, OutlineReader, Symbol, SymbolKind, name_at, scan, uses};
use incant_core::syntax::{Highlighter, fenced, for_file};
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
    for blanks in [99_990, 100_010] {
        let source = " ".repeat(blanks) + "/* a\nint a;\n";
        let found = scan(&source, for_file("a.java"), "a", 0, usize::MAX);
        assert_eq!(found, found_when_open("a.java", &source, "a"));
        assert_eq!(found.len(), usize::from(blanks > 100_000));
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
    let cases: [(&str, &str, &str, &[usize]); 9] = [
        ("a.php", php, "a", &[29, 67, 83]),
        ("a.php", php, "$a", &[47, 71]),
        ("a.php", "<?php class A { public $a { get { $b = 1; return $b; } } }", "$b", &[34, 49]),
        ("a.ps1", ps, "Get-A", &[9, 19, 47]),
        ("a.ps1", ps, "b", &[27, 54]),
        ("a.ex", ex, "@a", &[28, 53]),
        ("a.ex", ex, "a", &[41, 49]),
        ("a.ex", ex, "@doc", &[]),
        ("a.sql", "select a from A", "a", &[7]),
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

/// The outline of a text, with its names as they stand there.
fn outline_of(file: &str, source: &str) -> String {
    let (doc, highlighter) = open(file, source);
    shown(&Outline::read(doc.text(), &highlighter), source)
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
        ("a.html", "<svg id=a><title><b id=b></title></svg><title/><b id=c>", "Variable a\n Variable b\nVariable c\n"),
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
        (doc, outline, source.rfind("$size").unwrap())
    };
    clock::grows("follow a parameter that is a property", 8_000, ready, |(doc, outline, at)| {
        assert_eq!(outline.definitions(doc.text(), &(*at..*at + 5)).len(), 1);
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
    for blanks in [99_990, 100_010] {
        let source = " ".repeat(blanks) + "/* a\nfoo { }\n";
        let found = scan(&source, for_file("a.nix"), "foo", 0, usize::MAX);
        assert_eq!(found, found_when_open("a.nix", &source, "foo"));
        assert_eq!(found.len(), usize::from(blanks > 100_000));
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
