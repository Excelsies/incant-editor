use incant_core::document::{Document, LineEdit, Selection, Unit};
use incant_core::syntax::{
    Grammar, Highlighter, JUDGED, Kind, Lexer, State, Token, fenced, for_content, for_fence, for_file, languages,
};
use incant_core::text::Text;

#[path = "support/clock.rs"]
mod clock;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

/// Tokens as `kind:text`, punctuation and operators left out, lines joined.
fn read(file: &str, source: &str) -> Vec<String> {
    let lexer = Lexer::new(for_file(file));
    let (mut state, mut tokens, mut out) = (State::default(), Vec::new(), Vec::new());
    for line in source.split('\n') {
        state = lexer.line(line, state, &mut tokens);
        let shown = tokens.iter().filter(|t| !matches!(t.kind, Kind::Punctuation | Kind::Operator));
        out.extend(shown.map(|t| format!("{:?} {}", t.kind, &line[t.start as usize..t.end as usize])));
    }
    out
}

/// The cases are data, so that any implementation of the engine can be held to them.
#[test]
fn conformance() {
    let data = include_str!("../../../conformance/syntax.txt");
    let mut count = 0;
    for case in data.split("\n=== ").skip(1) {
        let (head, body) = case.split_once('\n').unwrap();
        let (source, expected) = body.split_once("\n---\n").unwrap();
        let expected: Vec<_> = expected.trim_end_matches('\n').lines().collect();
        let file = head.split(' ').next().unwrap();
        assert_eq!(read(file, source), expected, "{head}: {source}");
        count += 1;
    }
    assert!(count >= 25, "only {count} cases were found");
}

#[test]
fn file_names_choose_the_language() {
    for (file, language) in [
        ("src/Main.KT", "Kotlin"),
        ("a.h", "C++"),
        ("Dockerfile", "Dockerfile"),
        ("a/meson.build", "Meson"),
        ("src/main.sg", "Sigil"),
        ("x.tsx", "TypeScript"),
        ("x.ts", "TypeScript"),
        ("noextension", "Plain Text"),
        ("CMakeLists.txt", "CMake"),
        ("notes.txt", "Plain Text"),
        ("lib/a.dart", "Dart"),
        ("build.zig.zon", "Zig"),
        ("mix.lock", "Elixir"),
        ("Main.hs", "Haskell"),
        ("a.R", "R"),
        (".Rprofile", "R"),
        ("a.pm", "Perl"),
        ("a.psd1", "PowerShell"),
        ("prod.auto.tfvars", "Terraform"),
        (".terraform.lock.hcl", "Terraform"),
        ("a.proto", "Protobuf"),
    ] {
        assert_eq!(for_file(file).name, language, "{file}");
    }
}

#[test]
fn code_blocks_go_by_names_and_extensions() {
    let of = |word: &str| for_fence(word).and_then(|at| fenced().nth(at)).map(|l| l.name);
    for (words, language) in [
        ("ps1 pwsh powershell PowerShell", "PowerShell"),
        ("tf hcl terraform", "Terraform"),
        ("proto protobuf", "Protobuf"),
        ("hs haskell", "Haskell"),
        ("ex exs elixir", "Elixir"),
        ("pl perl", "Perl"),
        ("r R", "R"),
        ("dart", "Dart"),
        ("zig", "Zig"),
        ("ts tsx typescript", "TypeScript"),
        ("console zsh sh", "Shell"),
    ] {
        words.split(' ').for_each(|word| assert_eq!(of(word), Some(language), "{word}"));
    }
    assert_eq!(of("unknown"), None);
    // A line's state holds the place of one in a byte, and the last value stands for none.
    assert!(fenced().count() < 255);
}

#[test]
fn a_header_is_c_or_cpp_by_what_is_in_it() {
    let c = [
        "int a(void);",
        "// class A {};\n/* namespace b { */\nint c;\nconst char *d = \"std::e\";",
        "#ifdef __cplusplus\nextern \"C\" {\n#endif\nint a(void);\n#ifdef __cplusplus\n}\n#endif",
        "struct a *class, *new; int class UNUSED; int private : 3; int delete(int this, int operator);",
        "struct a {\n  int template;\n  unsigned\n  private : 2;\n};",
        "#include <stdio.h>\n#include \"a\"\n#define A(b) class b {}\nint c;",
        "[[gnu::packed]] struct a { int b : 3; }; int c = d ? e : f;",
        "enum a { b }; struct c d = { .e = 1 }; void f(struct g h[static 2]);",
        "int a = namespace; f(namespace {});",
        "int a[] = { [0] = delete, [1] = delete };\nint b = delete + 1;",
        "#include <sys/types>\nint a;",
    ];
    let cpp = [
        "",
        "// only words",
        "#pragma once\n#define A 1",
        "# include <vector>\nint a;",
        "int a;\nclass B;",
        "int a;\nnamespace b {\n}",
        "namespace\n{ int a; }\nnamespace { }",
        "template <typename T> struct A {};",
        "struct A { int b;\npublic:\n  int c; };",
        "using a = int;",
        "using namespace a;",
        "struct A {\n  virtual void b(); };",
        "struct A {\n  explicit A(int); };",
        "struct A : B {};",
        "enum class A { B };",
        "std::string a();",
        "int a = static_cast<int>(b);",
        "struct A { A() = default; };",
        "void a() noexcept;",
        "int a(void);\n#ifdef __cplusplus\nclass B {};\n#endif",
    ];
    let of = |name: &str, content: &str| for_content(name, content.as_bytes()).name;
    c.iter().for_each(|text| assert_eq!(of("a/b.h", text), "C", "{text}"));
    cpp.iter().for_each(|text| assert_eq!(of("a/b.h", text), "C++", "{text}"));
    // Other names say it.
    assert_eq!([of("a.H", c[0]), of("a.hpp", c[0]), of("a.c", cpp[3])], ["C++", "C++", "C"]);
}

#[test]
fn a_header_is_judged_by_its_start() {
    let line = "int a_name_of_some_length(void);\n";
    let after = |lines: usize| format!("{}class A {{}};\n", line.repeat(lines));
    let of = |text: &str| for_content("a.h", text.as_bytes()).name;
    let fits = JUDGED / line.len();
    assert_eq!([of(&after(fits - 1)), of(&after(fits + 1))], ["C++", "C"]);
    // A character cut in two is no harm.
    assert_eq!(of(&format!("int a; //{}\u{2028}", " ".repeat(JUDGED - 10))), "C");
}

#[test]
fn a_script_is_known_by_its_interpreter() {
    for (line, language) in [
        ("#!/bin/sh", "Shell"),
        ("#! /usr/bin/env bash", "Shell"),
        ("#!/usr/local/bin/bash-5.2 -eu", "Shell"),
        ("#!/bin/zsh -f", "Shell"),
        ("#!/usr/bin/fish", "Fish"),
        ("#!/usr/bin/python", "Python"),
        ("#!/usr/bin/env python3.12", "Python"),
        ("#!/usr/bin/env -S python3 -u", "Python"),
        ("#!/usr/bin/env -Spython3 -u", "Python"),
        ("#!/usr/bin/env -S uv run --script", "Python"),
        ("#!/usr/bin/env -i -u HOME A=1 python3", "Python"),
        ("#!/usr/bin/env node", "JavaScript"),
        ("#!/usr/bin/env -S deno run --allow-net", "TypeScript"),
        ("#!/usr/bin/env ts-node", "TypeScript"),
        ("#!/usr/bin/env bun", "TypeScript"),
        ("#!/usr/bin/env ruby", "Ruby"),
        ("#!/usr/bin/perl -w", "Perl"),
        ("#!/usr/bin/php8.3", "PHP"),
        ("#!/usr/bin/env lua5.4", "Lua"),
        ("#!/usr/bin/env Rscript", "R"),
        ("#!/usr/bin/env elixir", "Elixir"),
        ("#!/usr/bin/env pwsh", "PowerShell"),
        ("#!/usr/bin/env runhaskell", "Haskell"),
        ("#!/usr/bin/env groovy", "Groovy"),
        ("#!/usr/bin/make -f", "Makefile"),
        ("#!C:\\Python\\python.exe", "Python"),
        ("\u{feff}#!/bin/sh", "Shell"),
        ("#!/home/zoë/bin/python3", "Python"),
        ("#!/usr/bin/env", "Plain Text"),
        ("#!/usr/bin/env -u", "Plain Text"),
        ("#!", "Plain Text"),
        ("#!/usr/bin/awk -f", "Plain Text"),
        (" #!/bin/sh", "Plain Text"),
        ("# /bin/sh", "Plain Text"),
        ("", "Plain Text"),
    ] {
        for end in ["", "\n", "\r\nexit 1\n", "\r"] {
            assert_eq!(for_content("bin/run", (line.to_owned() + end).as_bytes()).name, language, "{line:?}");
        }
    }
    let shell = b"#!/bin/sh\n";
    for (file, language) in
        [("a.py", "Python"), ("a.txt", "Plain Text"), ("Makefile", "Makefile"), ("a.unknown", "Shell"), ("", "Shell")]
    {
        assert_eq!(for_content(file, shell).name, language, "{file}");
    }
}

#[test]
fn a_long_or_broken_first_line_is_looked_at_only_in_part() {
    let far = format!("#!{}/bin/sh", " ".repeat(300));
    assert_eq!(for_content("a", far.as_bytes()).name, "Plain Text");
    // The limit cuts the last character.
    let cut = format!("#!/bin/sh {}", "é".repeat(5000));
    assert_eq!(for_content("a", cut.as_bytes()).name, "Shell");
    assert_eq!(for_content("a", b"#!/\xFF/python3 \xFE\n").name, "Python");
    assert_eq!(for_content("a", b"#!\xFF\xFE\0").name, "Plain Text");
}

/// Tokens stay in order, inside the line, on character boundaries, and leave out only blanks.
#[test]
fn every_language_covers_any_text() {
    let pieces = [
        "\"",
        "'",
        "`",
        "\"\"\"",
        "'''",
        "/*",
        "*/",
        "//",
        "#",
        "--",
        "--[[",
        "]]",
        "${",
        "{",
        "}",
        "\\",
        "R\"x(",
        ")x\"",
        "r#\"",
        "\"#",
        "f'",
        "$$",
        "@\"",
        "/",
        "<?php ",
        "?>",
        "$a",
        "#[",
        "é",
        "日",
        "word",
        "Type",
        "12.5e-3",
        " ",
        "\t",
        "(",
        ")",
        "'a",
        "@x",
        "=",
        "<",
        "</a",
        "<script>",
        "</script>",
        "<style ",
        ">",
        "<!--",
        "-->",
        "&amp;",
        "```",
        "```js",
        "- ",
        "a: ",
        "|",
        "[a](b)",
        "**",
        "+",
        "\\\\",
        "~r/",
        "~S(",
        "?",
        ":",
        "#{",
        "%{",
        "$(",
        "$",
        "`",
        "qw(",
        "s{",
        "m,",
        "<<A",
        "<<~'A B'",
        "A B",
        "A",
        "=pod",
        "=cut",
        "__END__",
        "@'",
        "'@",
        "r'--(",
        ")--'",
        "[a|",
        "|]",
        "{-",
        "-}",
        "{-#",
        ".",
        "<a>",
        "<A.b ",
        "/>",
        "</a>",
        "=> <",
        "r#a",
        "format!(",
        "{a",
        ":>b$}",
        "\\(",
        "`a`",
        "#\"",
    ];
    let mut random = Random(77);
    for language in languages() {
        // Running text has no token.
        let document = matches!(language.grammar, Grammar::Markup | Grammar::Markdown | Grammar::Diff)
            || language.tagged
            || language.elements;
        let lexer = Lexer::new(language);
        let (mut state, mut tokens) = (State::default(), Vec::<Token>::new());
        for _ in 0..4000 {
            let line: String = (0..random.below(14)).map(|_| pieces[random.below(pieces.len())]).collect();
            let skimmed = lexer.skim(&line, state);
            state = lexer.line(&line, state, &mut tokens);
            assert_eq!(skimmed, state);
            let mut end = 0;
            for t in &tokens {
                let (from, to) = (t.start as usize, t.end as usize);
                assert!(from >= end && to > from && to <= line.len(), "{} {line:?} {tokens:?}", language.name);
                assert!(document || line[end..from].trim().is_empty(), "{} skipped text in {line:?}", language.name);
                assert!(line.is_char_boundary(from) && line.is_char_boundary(to), "{} {line:?}", language.name);
                end = to;
            }
            assert!(document || line[end..].trim().is_empty(), "{} skipped the end of {line:?}", language.name);
        }
    }
}

#[test]
fn colors_after_edits_equal_colors_from_scratch() {
    edits_in("a.ts", &["/*", "*/", "`", "${", "}", "\"", "\n", "\n", "a ", "x\ny\n", "// c\n", "'", "\r\n"], 60);
}

#[test]
fn a_string_of_swift_has_63_signs_at_most() {
    for signs in [63, 64] {
        let string = format!("{}\"a \" b\"{0}", "#".repeat(63));
        let found = read("a.swift", &format!("{}{string} + c", "#".repeat(signs - 63)));
        assert!(found.ends_with(&[format!("String {string}"), "Name c".to_owned()]), "{signs}: {found:?}");
    }
}

#[test]
fn elements_leave_room_for_a_string_in_their_code() {
    for depth in 1..8 {
        let open = "(<a>isn't {";
        let source = format!("{}`it}}s`{} + b;", open.repeat(depth), "}</a>)".repeat(depth));
        let found = read("a.jsx", &source);
        assert!(found.contains(&"String `it}s`".to_owned()), "{depth}: {found:?}");
        let names = found.iter().filter(|token| *token == "Name a").count();
        assert!(names == 2 * depth && found.ends_with(&["Name b".to_owned()]), "{depth}: {found:?}");
    }
}

#[test]
fn a_string_with_code_is_read_in_the_deepest_element() {
    for (depth, braces) in (1..12).flat_map(|depth| (0..6).map(move |braces| (depth, braces))) {
        // Where the element has no room, its text is code, but the strings in it are read.
        let fits = depth <= if braces > 3 { 4 } else { 7 };
        let text = if fits { "isn't" } else { "" };
        let open = format!("(<i><a>{{{}", "{".repeat(braces)).repeat(depth - 1);
        let close = format!("{}}}</a></i>)", "}".repeat(braces)).repeat(depth - 1);
        for line in [" ", "\n"] {
            let inner = format!("<a b={{`c ${{d['e']}} f`}}>{text}</a>{line}");
            let found = read("a.jsx", &format!("{open}{inner}{close}{line}+ g"));
            let context = format!("{depth} with {braces}: {found:?}");
            let string = ["String `c ", "Name d", "String 'e'", "String  f`"].map(str::to_owned);
            assert!(found.windows(4).any(|part| part == string), "{context}");
            assert!(found.ends_with(&["Name g".to_owned()]) && !found.contains(&"Name isn".to_owned()), "{context}");
        }
    }
}

#[test]
fn elements_have_less_room_in_the_code_of_documents() {
    let deepest = |file: &str, start: &str, inside: usize| {
        let reads = |depth: &usize| {
            let open = format!("(<a>{}{{", "<p>".repeat(inside)).repeat(depth - 1);
            let close = format!("}}{}</a>)", "</p>".repeat(inside)).repeat(depth - 1);
            let found = read(file, &format!("{start}{open}<a>isn't {{`b${{c}}`}}</a>{close} + d"));
            found.windows(2).any(|part| part == ["String `b", "Name c"]) && found.last().unwrap() == "Name d"
        };
        (1..12).take_while(reads).count()
    };
    for (file, start, plain) in [("a.jsx", "", 7), ("a.html", "<script>", 5), ("a.md", "```jsx\n", 3)] {
        // With more than eight open elements, each depth takes a place of its own.
        let found = [0, 7, 8].map(|inside| deepest(file, start, inside));
        assert_eq!(found, [plain, plain, plain / 2 + 1], "{file}");
    }
}

#[test]
fn an_element_before_a_bracket_has_an_end_tag_near() {
    for (blanks, is_element) in [(900, true), (1100, false)] {
        let found = read("a.tsx", &format!("a = <B>(it's{}</B>; c", " ".repeat(blanks)));
        assert_eq!(found.ends_with(&["Name c".to_owned()]), is_element, "{found:?}");
    }
}

#[test]
fn a_string_without_an_end_leaves_the_elements_around_it_open() {
    for depth in 1..8 {
        let (open, close) = ("(<a>{".repeat(depth), "}isn't</a>)".repeat(depth));
        let found = read("a.jsx", &format!("{open}\"b\n{close} + c"));
        assert!(found.ends_with(&["Name c".to_owned()]), "{depth}: {found:?}");
    }
}

#[test]
fn braces_in_an_element_are_counted_as_far_as_they_fit() {
    for depth in [3, 4, 15, 16, 60, 300] {
        let source = format!("(<a>{{{}'it}}s'{}}}</a>)\nlet b = \"it's\";", "{".repeat(depth), "}".repeat(depth));
        let found = read("a.jsx", &source);
        let after = ["Keyword let", "Name b", "String \"it's\""];
        assert!(found.contains(&"String 'it}s'".to_owned()) && found.ends_with(&after.map(str::to_owned)), "{found:?}");
    }
}

#[test]
fn colors_of_elements_after_edits_equal_colors_from_scratch() {
    let pieces = [
        "(<a>", "</a>", "<b c", "/>", ">", "{", "}", "\"", "'", "\n", "\n", "(<A>\n", "</A>\n", "`${", "/*", "*/",
        "it ",
    ];
    edits_in("a.tsx", &pieces, 60);
    edits_in("a.jsx", &pieces, 20);
}

#[test]
fn colors_of_documents_after_edits_equal_colors_from_scratch() {
    edits_in(
        "a.html",
        &["<script>", "</script>\n", "<b ", ">", "\"", "/*", "*/", "`", "\n", "\n", "<!--", "-->", "x "],
        20,
    );
    edits_in("a.md", &["```js\n", "```\n", "~~~\n", "/*", "*/", "`", "\n", "\n", "<!--", "-->", "- x ", "> "], 20);
    edits_in("a.pl", &["<<A;", "\n", "\n", "A\n", "=pod\n", "=cut\n", "q{", "}", "s{", "\"", "$x ", "# "], 20);
    edits_in("a.ps1", &["@\"\n", "\"@\n", "$(", ")", "\"", "\n", "\n", "<#", "#>", "'", "$x "], 20);
    edits_in("a.yaml", &["a: |\n", "  ", "\n", "\n", "b: ", "- ", "\"", "'", "x"], 20);
}

fn edits_in(file: &str, pieces: &[&str], seeds: u64) {
    for seed in 1..=seeds {
        let mut random = Random(seed * 0x1234_5677);
        let source: String = (0..400).map(|_| pieces[random.below(pieces.len())]).collect();
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let language = for_file(file);
        let mut highlighter = Highlighter::new(language, doc.text());
        for _ in 0..80 {
            for _ in 0..1 + random.below(3) {
                let len = doc.text().len() + 1;
                let cursors: Vec<_> = (0..1 + random.below(3)).map(|_| Selection::cursor(random.below(len))).collect();
                doc.select(&cursors);
                let edits = match random.below(5) {
                    0 => doc.undo(),
                    1 => doc.redo(),
                    2 => doc.erase_backward(Unit::Line, 0),
                    3 => doc.erase_forward(Unit::Word, 0),
                    _ => doc.insert(pieces[random.below(pieces.len())], 0),
                };
                highlighter.edited(&edits);
                // Often the reading has not finished when the next edit comes.
                highlighter.advance(doc.text(), random.below(40));
            }
            if random.below(3) == 0 {
                while !highlighter.advance(doc.text(), 64) {}
                same_as_fresh(&highlighter, doc.text());
            }
        }
    }
}

fn same_as_fresh(highlighter: &Highlighter, text: &Text) {
    let mut fresh = Highlighter::new(highlighter.language(), text);
    while !fresh.advance(text, 1000) {}
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for line in 0..text.line_count() {
        let body = text.line(line);
        highlighter.tokens(line, &body, &mut a);
        fresh.tokens(line, &body, &mut b);
        assert_eq!(a, b, "line {line}: {body:?}");
    }
}

/// Each took seconds to minutes when it was read once for every mark. The limit is far above what a busy machine needs.
#[test]
fn a_long_line_of_opening_marks_is_read_once() {
    let hostile = [
        ("a.md", "["),
        ("a.md", "<a"),
        ("a.md", "> - "),
        ("a.md", "*a `"),
        ("a.md", "``` "),
        ("a.js", "/["),
        ("a.rs", "format!("),
        ("a.kt", "a`"),
        ("a.swift", "\"\\("),
        ("a.swift", "#\""),
        ("a.swift", "#"),
        ("a.fish", "\"$("),
        ("a.js", "=<a>("),
        ("a.js", "<a"),
        ("a.js", "=<a<"),
        ("a.js", "=<a b={"),
        ("a.js", "<a>{<b "),
        ("a.css", "#fff "),
        ("a.css", "a:b"),
        ("a.html", "<a &"),
        ("a.html", "<script>"),
        ("a.yaml", "[{\""),
        ("a.sh", "\"$("),
        ("a.hs", "[x|"),
        ("a.hs", "{-#"),
        ("a.hs", "'\\"),
        ("a.hs", "-+"),
        ("a.R", "r\"("),
        ("a.R", "r\"(\" "),
        ("a.R", ")---"),
        ("a.zig", "@\"\\"),
        ("a.ex", "~s(#{"),
        ("a.pl", "s{"),
        ("a.pl", "<<\"\\"),
        ("a.pl", " y"),
        ("a.ps1", "\"$("),
        ("a.ps1", "@\" "),
        ("a.tf", "\"${"),
    ];
    for (file, piece) in hostile {
        let text = Text::new(&piece.repeat(300_000 / piece.len()));
        clock::within(
            &format!("{file} {piece}"),
            5000,
            || Highlighter::new(for_file(file), &text),
            |highlighter| {
                assert!(highlighter.advance(&text, usize::MAX));
                highlighter.tokens(0, &text.line(0), &mut Vec::new());
            },
        );
    }
}

/// Each slash may start a pattern, and none of them has an end.
#[test]
fn patterns_without_an_end_do_not_take_long() {
    let text = Text::new(&("[/".repeat(4000) + "\n").repeat(100));
    for file in ["a.js", "a.rb"] {
        let ready = || Highlighter::new(for_file(file), &text);
        clock::within(file, 400, ready, |highlighter| assert!(highlighter.advance(&text, usize::MAX)));
    }
}

#[test]
fn braces_in_a_long_string_do_not_take_long() {
    let rust = ["{", "{a:b", "{:a", "{a"].map(|piece| ("a.rs", "print!(\"", piece));
    for (file, start, piece) in rust.into_iter().chain([("a.php", "<?php \"", "{$a"), ("a.php", "<?php \"", "{$a->b")])
    {
        let ready = |n: usize| {
            let text = Text::new(&format!("{start}{}", piece.repeat(n / piece.len())));
            (Highlighter::new(for_file(file), &text), text)
        };
        clock::grows(piece, 45_000, ready, |(highlighter, text)| {
            highlighter.tokens(0, &text.line(0), &mut Vec::new());
        });
    }
}

#[test]
fn long_lines_count_as_many() {
    let text = Text::new(&("x ".repeat(30_000) + "\n").repeat(20));
    let mut highlighter = Highlighter::new(for_file("a.js"), &text);
    assert!(!highlighter.advance(&text, 500));
    assert!(highlighter.is_known(1) && !highlighter.is_known(3));
}

#[test]
fn colors_follow_changes_that_overlap_when_they_come_together() {
    let mut doc = Document::open("a\nb /*\nc */\nd\ne\nf\n".as_bytes()).unwrap();
    let mut colors = Highlighter::new(for_file("a.c"), doc.text());
    colors.advance(doc.text(), usize::MAX);
    let mut edits = doc.replace(vec![(4..4, "1\n2 /*\n3\n4 */\n".to_owned())], 0);
    let inside = doc.text().line_start(3);
    edits.extend(doc.replace(vec![(inside..inside, "x\ny\n".to_owned())], 5000));
    let mut check = |doc: &Document, edits: Vec<LineEdit>| {
        colors.edited(&edits);
        colors.advance(doc.text(), usize::MAX);
        let mut fresh = Highlighter::new(for_file("a.c"), doc.text());
        fresh.advance(doc.text(), usize::MAX);
        for line in 0..doc.text().line_count() {
            let (mut got, mut want) = (Vec::new(), Vec::new());
            colors.tokens(line, &doc.text().line(line), &mut got);
            fresh.tokens(line, &doc.text().line(line), &mut want);
            assert_eq!(got, want, "line {line}");
        }
    };
    check(&doc, edits);
    // The later change is taken back first, and the one around it takes away the lines it was on.
    let mut edits = doc.undo();
    edits.extend(doc.undo());
    check(&doc, edits);
}
