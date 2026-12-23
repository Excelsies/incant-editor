use incant_core::document::{Document, Selection, Unit};
use incant_core::syntax::{Highlighter, Kind, Lexer, State, Token, for_file, languages};
use incant_core::text::Text;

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
        out.extend(shown.map(|t| format!("{:?}:{}", t.kind, &line[t.start as usize..t.end as usize])));
    }
    out
}

fn check(file: &str, source: &str, expected: &[&str]) {
    assert_eq!(read(file, source), expected, "{file}: {source}");
}

#[test]
fn java() {
    check(
        "A.java",
        "@Override public int size(Foo f) { return f.count + MAX_N; } // end",
        &[
            "Annotation:@Override",
            "Keyword:public",
            "Type:int",
            "Function:size",
            "Type:Foo",
            "Name:f",
            "Keyword:return",
            "Name:f",
            "Property:count",
            "Constant:MAX_N",
            "Comment:// end",
        ],
    );
    check(
        "A.java",
        "/* a\n b */ x = \"\"\"\n  \"q\" \\t\n\"\"\";",
        &["Comment:/* a", "Comment: b */", "Name:x", "String:\"\"\"", "String:  \"q\" ", "Escape:\\t", "String:\"\"\""],
    );
}

#[test]
fn kotlin_code_inside_strings_and_nested_comments() {
    check(
        "A.kt",
        "val s = \"a ${if (x) \"b\" else y} c\" /* /* */ still */ z",
        &[
            "Keyword:val",
            "Name:s",
            "String:\"a ",
            "Keyword:if",
            "Name:x",
            "String:\"b\"",
            "Keyword:else",
            "Name:y",
            "String: c\"",
            "Comment:/* /* */ still */",
            "Name:z",
        ],
    );
}

#[test]
fn typescript_templates_and_regular_expressions() {
    check(
        "a.ts",
        "const r = /[/\"]+/g; const q = a / b / c;",
        &["Keyword:const", "Name:r", "String:/[/\"]+/g", "Keyword:const", "Name:q", "Name:a", "Name:b", "Name:c"],
    );
    check(
        "a.ts",
        "`a ${ {b: `${c}`}.b }\n d`; x.type = null",
        &[
            "String:`a ",
            "Name:b",
            "String:`",
            "Name:c",
            "String:`",
            "Property:b",
            "String: d`",
            "Name:x",
            "Property:type",
            "Constant:null",
        ],
    );
}

#[test]
fn python_prefixes_and_triple_quotes() {
    check(
        "a.py",
        "def f(): return rf'\\d{n}' + b\"\\x\" + '{n}'",
        &[
            "Keyword:def",
            "Function:f",
            "Keyword:return",
            "String:rf'\\d",
            "Name:n",
            "String:'",
            "String:b\"",
            "Escape:\\x",
            "String:\"",
            "String:'{n}'",
        ],
    );
    check(
        "a.py",
        "\"\"\"doc\n# no\n\"\"\" # yes",
        &["String:\"\"\"doc", "String:# no", "String:\"\"\"", "Comment:# yes"],
    );
}

#[test]
fn rust_lifetimes_and_raw_strings() {
    check(
        "a.rs",
        "fn f<'a>(c: char) { c == 'a' || c == '\\''; r#\"a\"b\"# }",
        &[
            "Keyword:fn",
            "Name:f",
            "Annotation:'a",
            "Name:c",
            "Type:char",
            "Name:c",
            "String:'a'",
            "Name:c",
            "String:'",
            "Escape:\\'",
            "String:'",
            "String:r#\"a\"b\"#",
        ],
    );
}

#[test]
fn cpp_directives_and_raw_strings() {
    check(
        "a.cpp",
        "  #include <map>\nauto s = R\"x(a)\" \n)x\"; int n = 1'000;",
        &[
            "Directive:#include",
            "Name:map",
            "Type:auto",
            "Name:s",
            "String:R\"x(a)\" ",
            "String:)x\"",
            "Type:int",
            "Name:n",
            "Number:1'000",
        ],
    );
}

#[test]
fn sql_ignores_case_and_doubles_quotes() {
    check(
        "a.sql",
        "Select 'it''s' FROM t -- c",
        &["Keyword:Select", "String:'it''s'", "Keyword:FROM", "Name:t", "Comment:-- c"],
    );
}

#[test]
fn shell_comments_need_a_blank_before_them() {
    check("a.sh", "echo ${#a} b#c # d", &["Name:echo", "Name:a", "Name:b", "Name:c", "Comment:# d"]);
    check("a.py", "f()# c", &["Function:f", "Comment:# c"]);
}

#[test]
fn a_string_left_open_ends_with_its_line() {
    check("a.java", "x = \"abc\ny", &["Name:x", "String:\"abc", "Name:y"]);
    check("a.c", "x = \"abc\\\ny\"", &["Name:x", "String:\"abc", "Escape:\\", "String:y\""]);
}

#[test]
fn file_names_choose_the_language() {
    for (file, language) in [
        ("src/Main.KT", "Kotlin"),
        ("Dockerfile", "Dockerfile"),
        ("a/meson.build", "Meson"),
        ("x.tsx", "TypeScript"),
        ("noextension", "Plain Text"),
        ("CMakeLists.txt", "CMake"),
        ("notes.txt", "Plain Text"),
    ] {
        assert_eq!(for_file(file).name, language, "{file}");
    }
}

/// Tokens stay in order, inside the line, on character boundaries, and leave out only blanks.
#[test]
fn every_language_covers_any_text() {
    let pieces = [
        "\"", "'", "`", "\"\"\"", "'''", "/*", "*/", "//", "#", "--", "--[[", "]]", "${", "{", "}", "\\", "R\"x(",
        ")x\"", "r#\"", "\"#", "f'", "$$", "@\"", "/", "é", "日", "word", "Type", "12.5e-3", " ", "\t", "(", ")", "'a",
        "@x", "=",
    ];
    let mut random = Random(77);
    for language in languages() {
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
                assert!(line[end..from].trim().is_empty(), "{} skipped text in {line:?}", language.name);
                assert!(line.is_char_boundary(from) && line.is_char_boundary(to), "{} {line:?}", language.name);
                end = to;
            }
            assert!(line[end..].trim().is_empty(), "{} skipped the end of {line:?}", language.name);
        }
    }
}

#[test]
fn colors_after_edits_equal_colors_from_scratch() {
    let pieces = ["/*", "*/", "`", "${", "}", "\"", "\n", "\n", "a ", "x\ny\n", "// c\n", "'", "\r\n"];
    for seed in 1..=60 {
        let mut random = Random(seed * 0x1234_5677);
        let source: String = (0..400).map(|_| pieces[random.below(pieces.len())]).collect();
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let language = for_file("a.ts");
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
                edits.into_iter().for_each(|e| highlighter.edited(e));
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
