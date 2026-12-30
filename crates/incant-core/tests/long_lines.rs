//! Lines of many thousand bytes are read in parts, which gives the colors of reading them at once.

use incant_core::brackets::{Partner, REACH, bracket_at};
use incant_core::complete::complete;
use incant_core::document::{Document, Selection, Unit};
use incant_core::lines::LineAction;
use incant_core::syntax::{COLORED, Highlighter, Kind, Language, Lexer, State, Token, for_file, languages};
use incant_core::text::{Text, floor_char_boundary};
use std::ops::Range;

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

/// What opens, closes and goes on in some language, one behind a blank each.
const PIECES: &str = r##"" ' ` """ ''' /* */ // # -- --[[ ]] ${ { } \ R"x( )x" r#" "# f' f"{ $$ $a$ @" / /[ ]/ <?php ?> $a #[ é 日
word Type if class 12.5e-3 ( ) 'a @x = < </a <a <script> </script> <style> </style> <style > <!-- --> <title> </title> <xmp> </xmp> <script><!-- &amp; ``` ```js [a](b)
** * _a_ + - \\ \" \' \` ~r/ ~S( ? : #{ %{ $( $ qw( s{ m, <<A <<~'A' A =pod =cut __END__ @' '@ r'--( )--' [a| |] {- -}
{-# . , ; <a> <A.b /> </a> => r#a format!( {a :>b$} \( `a` #" "${ $a->b {$a [ ] | a: b= ! as as do $b$ language delimiter
%a% %%i ^ & && ( ) set "` echo "` `" from [a] [b] "c" E' for in if a:{b = /a \/ $/ /$ $a.b $$ "a= /a > rem """" ''''' $" $@" @$" $$""" """" {{ }} {{{"##;

/// A line of about `length` bytes. Most start with something that is open in it to its end or for long, and many hold only
/// a few pieces: with all of them, one that ends the line comes soon.
fn line(random: &mut Random, lengths: [usize; 3]) -> String {
    let length = lengths[random.below(3)];
    let all: Vec<_> = PIECES.split_whitespace().collect();
    let some: Vec<_> = (0..1 + random.below(9)).map(|_| all[random.below(all.len())]).collect();
    let blanks = random.below(4);
    let mut line = String::new();
    if random.below(2) == 0 {
        line.push_str(all[random.below(all.len())]);
    }
    while line.len() < length {
        line.push_str(some[random.below(some.len())]);
        if random.below(4) < blanks {
            line.push(' ');
        }
        // A long token, which a part does not end in.
        if random.below(2000) == 0 {
            line.push_str(&"long ".repeat(random.below(4000)));
        }
    }
    line
}

/// The tokens that have a part in `range`.
fn within(range: &Range<usize>, tokens: &[Token]) -> Vec<Token> {
    let is_in = |t: &&Token| range.end.min(t.end as usize) > range.start.max(t.start as usize);
    tokens.iter().filter(is_in).copied().collect()
}

/// Cuts the first and the last token to `range`, as a row does.
fn cut(range: &Range<usize>, mut tokens: Vec<Token>) -> Vec<Token> {
    for token in &mut tokens {
        token.start = token.start.max(range.start as u32);
        token.end = token.end.min(range.end as u32);
    }
    tokens
}

fn window(random: &mut Random, length: usize) -> Range<usize> {
    let from = random.below(length + 10);
    let most = [3, 300, 30_000][random.below(3)];
    from..from + random.below(most)
}

/// Holds the colors of lines to those of a lexer that reads each at once, from the first to the last.
fn check(colors: &mut Highlighter, text: &Text, language: &'static Language, random: &mut Random) {
    let (lexer, mut state) = (Lexer::new(language), State::default());
    let (mut whole, mut part) = (Vec::new(), Vec::new());
    for number in 0..text.line_count() {
        let body = text.line(number);
        assert_eq!(colors.start(number), state, "{} line {number}", language.name);
        state = lexer.line(&body, state, &mut whole);
        if body.len() <= 8_192 {
            colors.colors(number, &body, &mut whole);
        }
        // The first place is somewhere behind 8 KiB, where reading goes on.
        let boundary = |at: usize| floor_char_boundary(&body, at);
        let near = (8_192..8_216).map(|at| boundary(at)..boundary(at + 20));
        let windows: Vec<_> = (0..12).map(|_| window(random, body.len())).chain(near).collect();
        for range in windows {
            let known = colors.read_in(number, &body, range.clone(), &mut usize::MAX.clone(), &mut part);
            assert!(known, "{} line {number}", language.name);
            assert_eq!(
                cut(&range, part.clone()),
                cut(&range, within(&range, &whole)),
                "{} line {number}, {range:?}: {body:.300}",
                language.name
            );
        }
    }
}

#[test]
fn parts_of_a_line_have_the_colors_of_all_of_it() {
    for (number, language) in languages().iter().enumerate() {
        let mut random = Random(number as u64 * 77 + 5);
        for _ in 0..25 {
            let lines: Vec<_> = (0..3).map(|_| line(&mut random, [100, 9_000, 40_000])).collect();
            let text = Text::new(&lines.join("\n"));
            let mut colors = Highlighter::new(language, &text);
            // Some of the last line is read before it is known how that starts.
            colors.read_in(2, &lines[2], window(&mut random, lines[2].len()), &mut 1_000_000, &mut Vec::new());
            while !colors.advance(&text, 1 + random.below(300)) {}
            check(&mut colors, &text, language, &mut random);
        }
    }
}

/// What is open for a whole line is little of what lines of random pieces hold.
#[test]
fn a_part_goes_by_what_its_line_starts_with() {
    let shapes = [
        ("a.yaml", "[", "a b, c "),
        ("a.yaml", "- {k: ", "'a' b, "),
        ("a.yaml", "    - k: ", "a #b "),
        ("a.js", "`${(", "`a` + b "),
        ("a.js", "x = <a>", "b {c} "),
        ("a.html", "<script>", "a /b/ `c` "),
        ("a.html", "<a b='", "c &amp; "),
        ("a.html", "<style>", "a { b: #fff } "),
        ("a.html", "<!--", "a <b> "),
        ("a.php", "<?php \"", "$a {$b->c} "),
        ("a.md", "> - ", "*a* `b` "),
        ("a.kt", "\"", "${a(\"b\")} c "),
        ("a.sql", "'", "a ''b'' "),
        ("a.sql", "as $$ ", "select 'a $b$' -- "),
        ("a.sql", "do $a$ ", "select $$b$$, 'c', $b$c$b$; "),
        ("a.sql", "", "do $a$ select 1, 'b' $a$; "),
        ("a.sql", "do $a$ do $b$ ", "as $c$ select 'd' $c$ /* e */ "),
        ("a.sql", "do $a$ as $b$ ", "'c' $b$ $a$ do $a$ as $b$ "),
        ("a.sql", "", "as $a$ as $b$ 'c' $a$ d $b$ e "),
        ("a.sql", "x ", "delimiter $ $$b$$ "),
        ("a.sql", "delimiter $$ ", "a$$ $$ 'b' "),
        ("a.sql", "as ", "/* b */ "),
        ("a.bat", "echo ", "if a 12 %b% nul "),
        ("a.bat", "a ", "if a 12 %b% nul "),
        ("a.bat", "for %%i in (", "a 12 \"b\" on "),
        ("a.bat", "for ", "a in 12 b "),
        ("a.bat", "((( ", "set a=b) & if 1==1 echo 2 ( "),
        ("a.bat", "", "(echo 1) & a 2 ^& c > nul "),
        ("a.bat", "set /a ", "1+a, "),
        ("a.bat", "set \"a=", "b %c% "),
        ("a.bat", "rem ", "a & b "),
        ("a.xml", "<?xml version='1.0'?>", "<a b='1'>c &lt; 2</a>"),
        ("a.xml", "", "<a><b/></a><!-- c --><d/>"),
        ("a.xml", "<a><![CDATA[", "b ]] <c> "),
        ("a.sh", "\"", "$(a \"b\") "),
        ("a.css", "/*", "a: b; "),
        ("a.js", "", "a = /b/ / c / d; "),
        ("a.js", "", "a = /[b "),
        ("a.c", "#include ", "<a.h> \"b\" "),
        ("a.diff", "+", "a \"b\" "),
        ("a.txt", "", "size(1) of 2.5 words, "),
    ];
    let mut random = Random(99);
    for (file, start, piece) in shapes {
        let line = format!("{start}{}", piece.repeat(60_000 / piece.len()));
        let text = Text::new(&format!("{line}\n{line}\n```js\n{line}\n"));
        let mut colors = Highlighter::new(for_file(file), &text);
        while !colors.advance(&text, 200) {}
        check(&mut colors, &text, for_file(file), &mut random);
    }
}

/// Code in a document has a state of its own, and starts behind the mark of a quote.
#[test]
fn a_part_of_code_in_a_document_goes_by_that() {
    let shapes = [
        ("sql", "do $a$ ", "select 'a', $b$c$b$; "),
        ("sql", "", "do $a$ as $b$ 'c' $b$ $a$ 'd' "),
        ("sql", "x ", "delimiter $ $$b$$ "),
        ("sql", "delimiter $$ ", "a$$ $$ 'b' "),
        ("bat", "echo ", "if a 12 %b% nul "),
        ("bat", "for %%i in (", "a 12 \"b\" on "),
        ("bat", "", "(echo 1) & a 2 ^& c > nul "),
        ("js", "`${(", "`a` + b "),
    ];
    let mut random = Random(17);
    for (language, start, piece) in shapes {
        let line = format!("{start}{}", piece.repeat(40_000 / piece.len()));
        for quote in ["", "> "] {
            let text = Text::new(&format!("{quote}```{language}\n{quote}{line}\n{quote}{line}\n{quote}```\na\n"));
            let mut colors = Highlighter::new(for_file("a.md"), &text);
            while !colors.advance(&text, 200) {}
            check(&mut colors, &text, for_file("a.md"), &mut random);
            let mut tokens = Vec::new();
            colors.tokens(1, &text.line(1), &mut tokens);
            assert!(tokens.len() > 4_000, "{quote}{language} {start}");
        }
    }
}

/// Tables and front matter go on below a long line as below any other.
#[test]
fn what_a_long_line_of_markdown_is_part_of_goes_on() {
    let shapes = [("| a |\n| --- |\n| ", " |\n| *b |\n| c* |\n"), ("---\na: ", "\nb: *b\nc: c*\n---\n")];
    for (above, below) in shapes {
        let read = |length: usize| {
            let (text, colors) = colored("a.md", &format!("{above}{}{below}", "x ".repeat(length)));
            let tokens = |number: usize| {
                let mut tokens = Vec::new();
                colors.tokens(number, &text.line(number), &mut tokens);
                tokens
            };
            (0..text.line_count()).filter(|&n| text.line(n).len() < 100).map(tokens).collect::<Vec<_>>()
        };
        assert_eq!(read(300), read(9_000), "{above}");
    }
}

/// Places are found again when lines come and go above them, also with several edits at once.
#[test]
fn places_move_with_their_lines() {
    let long = |piece: &str| piece.repeat(20_000 / piece.len());
    let lines = [
        "x",
        &long("größe12345678 = 'words'; "),
        "y",
        &long("`others` + 1234; "),
        "z",
        &long("/pattern/ + \"text\"; "),
        &long("é1234567890123(2); "),
    ];
    let source = lines.join("\n");
    let place = |line: usize| lines[..line].iter().map(|line| line.len() + 1).sum::<usize>();
    let mut random = Random(5);
    // Lines that each get a line break, or lose the one behind them.
    for cursors in [vec![0], vec![0, 2], vec![2, 4], vec![0, 2, 4], vec![4]] {
        for (file, erase) in [("a.js", false), ("a.js", true), ("a.txt", false), ("a.txt", true)] {
            let mut doc = Document::open(source.as_bytes()).unwrap();
            let mut colors = Highlighter::new(for_file(file), doc.text());
            colors.advance(doc.text(), usize::MAX);
            check(&mut colors, doc.text(), for_file(file), &mut random);
            doc.select(&cursors.iter().map(|&line| Selection::cursor(place(line))).collect::<Vec<_>>());
            for back in [false, true] {
                let edits = match (back, erase) {
                    (true, _) => doc.undo(),
                    (_, true) => doc.edit_touched_lines(LineAction::Delete, usize::MAX, 0).unwrap(),
                    (_, false) => doc.insert("\n", 0),
                };
                colors.edited(&edits);
                colors.advance(doc.text(), usize::MAX);
                check(&mut colors, doc.text(), for_file(file), &mut random);
            }
        }
    }
}

/// A partner that was not looked at is not known, rather than none or that of another bracket.
#[test]
fn a_bracket_whose_partner_is_not_seen_is_not_called_single() {
    let partner = |source: &str, at: usize| {
        let (text, colors) = colored("a.js", source);
        bracket_at(&text, &colors, at).unwrap().1
    };
    let around = |length: usize| {
        let source = format!("({})\n", "a ".repeat(length));
        (partner(&source, 0), partner(&source, source.len() - 2))
    };
    assert_eq!(around(10_000), (Partner::At(20_001), Partner::At(0)));
    assert_eq!(around(200_000), (Partner::Unknown, Partner::Unknown));
    // The one on the line is behind the colors, so the one below it belongs to another.
    let start = "a ".repeat(COLORED / 2 - 1000);
    let source = format!("{start}({})\n)\n", " b".repeat(2000));
    assert_eq!(partner(&source, start.len()), Partner::Unknown);
}

/// Whatever an edit changes, no place in a long line is taken for one of the text before it.
#[test]
fn parts_follow_edits() {
    let names =
        ["a.js", "a.tsx", "a.kt", "a.html", "a.md", "a.sql", "a.yaml", "a.css", "a.php", "a.sh", "a.bat", "a.xml"];
    let pieces: Vec<_> = PIECES.split_whitespace().chain(["\n", "\n", " ", "x\ny\n"]).collect();
    for seed in 1..=60 {
        let mut random = Random(seed * 0x1234_5677);
        let language = for_file(names[seed as usize % names.len()]);
        let lines: Vec<_> = (0..6).map(|_| line(&mut random, [10, 9_000, 20_000])).collect();
        let mut doc = Document::open(lines.join("\n").as_bytes()).unwrap();
        let mut colors = Highlighter::new(language, doc.text());
        for _ in 0..25 {
            let len = doc.text().len() + 1;
            let cursors: Vec<_> = (0..1 + random.below(4)).map(|_| Selection::cursor(random.below(len))).collect();
            doc.select(&cursors);
            let edits = match random.below(6) {
                0 => doc.undo(),
                1 => doc.redo(),
                2 => doc.erase_backward(Unit::Word, 0),
                3 => doc.edit_touched_lines(LineAction::MoveDown, usize::MAX, 0).unwrap(),
                _ => doc.insert(pieces[random.below(pieces.len())], 0),
            };
            colors.edited(&edits);
            // Rows are shown before all is read, and the reading has often not finished when the next edit comes.
            let number = random.below(doc.text().line_count());
            let body = doc.text().line(number);
            colors.read_in(number, &body, window(&mut random, body.len()), &mut 100_000, &mut Vec::new());
            colors.advance(doc.text(), random.below(400));
            if random.below(4) == 0 {
                while !colors.advance(doc.text(), 100) {}
                check(&mut colors, doc.text(), language, &mut random);
            }
        }
    }
}

fn colored(file: &str, source: &str) -> (Text, Highlighter) {
    let text = Text::new(source);
    let mut colors = Highlighter::new(for_file(file), &text);
    colors.advance(&text, usize::MAX);
    (text, colors)
}

#[test]
fn a_long_line_is_read_in_slices() {
    let text = Text::new(&("x + ".repeat(200_000) + "/*\na\n"));
    let mut colors = Highlighter::new(for_file("a.js"), &text);
    let slices = (1..).find(|_| colors.advance(&text, 500)).unwrap();
    assert!((8..=20).contains(&slices), "{slices}");
    assert!(colors.start(1).is_open());
    // Code that is read up to a mark far behind it, and commands.
    for (file, start, end) in [
        ("a.sql", "do $a$ do $b$ ", "$b$ $a$ /*\na\n"),
        ("a.sql", "do $a$ do $b$ ", "/*\na\n"),
        ("a.bat", "echo ", "& (\na\n"),
    ] {
        let source = format!("{start}{}{end}", "x + ".repeat(200_000));
        let text = Text::new(&source);
        let mut colors = Highlighter::new(for_file(file), &text);
        let slices = (1..).find(|_| colors.advance(&text, 500)).unwrap();
        assert!((8..=20).contains(&slices), "{file} {start}: {slices}");
        assert_eq!(colors.start(1), Lexer::new(for_file(file)).skim(&text.line(0), State::default()));
        assert_ne!(colors.start(1), State::default());
    }
}

/// Rows far along many lines wait for each other, also where no line needs the one above it.
#[test]
fn a_row_reads_its_line_only_as_far_as_it_may() {
    for file in ["a.js", "a.log"] {
        let line = "some words; ".repeat(20_000);
        let mut colors = Highlighter::new(for_file(file), &Text::new(&line));
        let (mut tokens, mut left) = (Vec::new(), line.len() - 1000);
        assert!(colors.read_in(0, &line, 0..100, &mut left, &mut tokens), "{file}");
        assert!((190_000..line.len() - 1000).contains(&left), "{file}: {left}");
        assert!(!colors.read_in(0, &line, line.len() - 100..line.len(), &mut 100_000, &mut tokens), "{file}");
        assert!(tokens.is_empty(), "{file}");
        assert!(colors.read_in(0, &line, line.len() - 100..line.len(), &mut line.len().clone(), &mut tokens));
        assert!(!tokens.is_empty(), "{file}");
        // Nothing is in a part without any bytes, also inside a word.
        for at in [1, line.len() - 4] {
            assert!(colors.read_in(0, &line, at..at, &mut 0, &mut tokens) && tokens.is_empty(), "{file}");
        }
        // It is known now.
        assert!(colors.read_in(0, &line, line.len() - 200..line.len(), &mut 0, &mut tokens), "{file}");
    }
}

/// Slashes that start none do not use up what may be read to find a pattern far along the line.
#[test]
fn a_pattern_behind_many_slashes_is_one() {
    let line = ("x = /[".to_owned() + &"a ".repeat(1100)).repeat(40) + "; y = /b+/;";
    let mut tokens = Vec::new();
    Lexer::new(for_file("a.js")).line(&line, State::default(), &mut tokens);
    let at = line.len() - "/b+/;".len();
    assert!(tokens.iter().any(|t| (t.start as usize, t.kind) == (at, Kind::String)), "{:?}", tokens.last_chunk::<4>());
}

/// The first mebibyte of a line has colors, and what is open there is open below.
#[test]
fn colors_end_far_along_a_line() {
    for (more, is_open) in [(2, true), (0, false)] {
        let source = " ".repeat(COLORED - more) + "/*\n x";
        let (text, _) = colored("a.js", &source);
        let mut colors = Highlighter::new(for_file("a.js"), &text);
        colors.advance(&text, usize::MAX);
        assert_eq!(colors.start(1).is_open(), is_open, "{more}");
    }
}

/// What costs most for its length, on a line and at its end.
#[test]
fn any_long_line_takes_time_in_proportion() {
    let shapes = [
        ("a.js", "", "("),
        ("a.js", "", "\""),
        ("a.js", "", "'a"),
        ("a.js", "", "/["),
        ("a.js", "", "=/"),
        ("a.js", "", "\\"),
        ("a.js", "\"", "\\"),
        ("a.js", "", "<"),
        ("a.js", "", "=<a>("),
        ("a.js", "", "a"),
        ("a.js", "`", "${"),
        ("a.js", "", " "),
        ("a.html", "", "<"),
        ("a.html", "", "<a "),
        ("a.html", "", "<script>"),
        ("a.html", "<a b='", "&"),
        ("a.css", "", "a:"),
        ("a.css", "", ":/a"),
        ("a.css", "", ":{a"),
        ("a.css", "", "#fff"),
        ("a.md", "", "*"),
        ("a.md", "", "*a "),
        ("a.md", "", "["),
        ("a.md", "", "`a``"),
        ("a.md", "", "<a"),
        ("a.md", "", "> "),
        ("a.yaml", "", "[{\""),
        ("a.yaml", "", "a: "),
        ("a.sql", "", "'"),
        ("a.sql", "", "$a$"),
        ("a.sql", "", "$"),
        ("a.sql", "", "$a"),
        ("a.sql", "", "a$$ "),
        ("a.sql", "", "do $$ "),
        ("a.sql", "", "as $a$ $b$ do $c$ "),
        ("a.sql", "do $a$ do $b$ do $c$ ", "$d$ "),
        ("a.sql", "do $a$ do $b$ do $c$ ", "as $d$ $d$ "),
        ("a.bat", "", "%"),
        ("a.bat", "", "%a:"),
        ("a.bat", "", "%%~nx"),
        ("a.bat", "", "!a"),
        ("a.bat", "", "\""),
        ("a.bat", "\"", "%a% "),
        ("a.bat", "", "^"),
        ("a.bat", "", "if not a==b "),
        ("a.bat", "", "set a & "),
        ("a.bat", "", "set a "),
        ("a.bat", "", "set /a (a+=1 & "),
        ("a.bat", "", "(set a "),
        ("a.bat", "", "for %%i in ("),
        ("a.bat", "", ".\\"),
        ("a.bat", "", "<a"),
        ("a.bat", "echo ", "a "),
        ("a.xml", "", "<a/>"),
        ("a.xml", "", "<?xml "),
        ("a.kt", "\"", "${\""),
        ("a.hs", "", "[a|"),
        ("a.sh", "", "<<a"),
        ("a.swift", "", "#"),
    ];
    for (file, start, piece) in shapes {
        let ready = |n: usize| {
            let text = Text::new(&format!("{start}{}", piece.repeat(n / piece.len())));
            (Highlighter::new(for_file(file), &text), text)
        };
        clock::grows(&format!("{file} {start}{piece}"), COLORED / 2, ready, |(colors, text)| {
            let body = text.line(0);
            let near = body.len() - 100..body.len();
            assert!(colors.read_in(0, &body, near, &mut usize::MAX.clone(), &mut Vec::new()));
        });
    }
    // All of it, slice by slice, where each looks for the mark that ends the code.
    let ready = |n: usize| {
        let text = Text::new(&format!("do $a$ do $b$ do $c$ do $d$ {}\n\n", "a + ".repeat(n / 4)));
        (Highlighter::new(for_file("a.sql"), &text), text)
    };
    clock::grows(
        "slices of code between dollars",
        COLORED / 2,
        ready,
        |(colors, text)| {
            while !colors.advance(text, 500) {}
        },
    );
    // Blanks before what may be a directive.
    for file in ["a.c", "a.cs", "a.hs"] {
        let ready = |n: usize| colored(file, &(" ".repeat(n / 2) + &"#a ".repeat(n / 6)));
        clock::grows(&format!("{file} blanks"), COLORED / 2, ready, |(text, colors)| {
            colors.tokens(0, &text.line(0), &mut Vec::new());
        });
    }
}

#[test]
fn a_key_at_many_cursors_in_a_long_line() {
    for (what, line) in [("a word", "a"), ("brackets", "()"), ("quotes", "\"\" "), ("blanks", " ")] {
        for key in ["(", ")", "\"", "\n"] {
            let ready = |n: usize| {
                let line = line.repeat(COLORED / line.len()) + "\n";
                let mut doc = Document::open(line.as_bytes()).unwrap();
                doc.select(&(0..n).map(|i| Selection::cursor(i * (COLORED / n))).collect::<Vec<_>>());
                let mut colors = Highlighter::new(for_file("a.py"), doc.text());
                colors.advance(doc.text(), usize::MAX);
                (doc, colors)
            };
            clock::grows(&format!("{key:?} in {what}"), 5_000, ready, |(doc, colors)| {
                doc.type_text(key, colors, usize::MAX, 0).unwrap();
            });
        }
    }
    // One in each of many such lines.
    let ready = |n: usize| {
        let line = "a ".repeat(COLORED / 4) + "\n";
        let mut doc = Document::open(line.repeat(n).as_bytes()).unwrap();
        doc.select(&(1..=n).map(|i| Selection::cursor(i * line.len() - 1)).collect::<Vec<_>>());
        let mut colors = Highlighter::new(for_file("a.js"), doc.text());
        colors.advance(doc.text(), usize::MAX);
        (doc, colors)
    };
    clock::grows("a bracket in many lines", 20, ready, |(doc, colors)| {
        doc.type_text("(", colors, usize::MAX, 0).unwrap();
    });
}

#[test]
fn keys_far_along_a_line_put_in_what_they_do_at_its_start() {
    let typed = |file: &str, source: &str, at: usize, key: &str| {
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let (_, colors) = colored(file, source);
        doc.select(&[Selection::cursor(at)]);
        doc.type_text(key, &colors, usize::MAX, 0).unwrap();
        let grown = doc.text().len() - source.len();
        doc.text().slice(at..at + grown)
    };
    let (above, call) = ("f(1);\n", "f(\"a b\", [name]); ");
    let count = COLORED / call.len();
    let source = format!("{above}{}\ng(2);\n", call.repeat(count));
    for at in [0, 1, 10, 500, 2_000, 27_000, count - 1].map(|count| above.len() + count * call.len()) {
        // In the string, and behind the comma.
        assert_eq!(typed("a.js", &source, at + 4, "("), "(", "{at}");
        assert_eq!(typed("a.js", &source, at + 4, "\""), "\"", "{at}");
        assert_eq!(typed("a.js", &source, at + 8, "("), "()", "{at}");
        assert_eq!(typed("a.js", &source, at + 8, "\""), "\"\"", "{at}");
    }
    // At every place of a piece, also behind an escape in a string.
    for (file, piece) in [("a.html", "<a b=c d='&amp; e'>f</a> "), ("a.yaml", "{a: \"\\n b\", c: 'd'}, ")] {
        let line = |count: usize| format!("[{}\n", piece.repeat(count));
        for at in 1..=piece.len() {
            for key in ["\"", "'", "("] {
                let far = typed(file, &line(3_000), 2_000 * piece.len() + at, key);
                assert_eq!(far, typed(file, &line(3), piece.len() + at, key), "{file} {at} {key}");
            }
        }
    }
    let indented = format!("    {}{{\n", "a ".repeat(30_000));
    assert_eq!(typed("a.js", &indented, indented.len() - 1, "\n"), "\n        ");
    // Behind the part that has colors a key puts in itself, and a new line keeps the indentation.
    let longer = format!("    {}", "a ".repeat(COLORED / 2));
    assert_eq!(typed("a.js", &longer, longer.len(), "("), "(");
    assert_eq!(typed("a.js", &longer, longer.len(), "\n"), "\n    ");
}

#[test]
fn a_bracket_in_a_long_line_has_the_partner_that_all_of_it_shows() {
    let pieces = ["(", ")", "[", "]", "{", "}", "\"(\"", "'", "/*)*/", "a", " ", ";", "a ".repeat(300).leak()];
    let mut found = 0;
    for seed in 1..=60 {
        let mut random = Random(seed * 0x77_1235);
        let mut source = String::new();
        for _ in 0..3 {
            let length = random.below(40_000);
            let end = source.len() + length;
            while source.len() < end {
                source.push_str(pieces[random.below(pieces.len())]);
            }
            source.push('\n');
        }
        let (text, colors) = colored("a.js", &source);
        // Every bracket that counts, with its place.
        let (mut all, mut tokens, mut at) = (Vec::new(), Vec::new(), 0);
        for number in 0..text.line_count() {
            let body = text.line(number);
            colors.tokens(number, &body, &mut tokens);
            for token in tokens.iter().filter(|t| !matches!(t.kind, Kind::String | Kind::Comment | Kind::Escape)) {
                let range = token.start as usize..token.end as usize;
                let marks = body[range.clone()].char_indices().filter(|(_, c)| "()[]{}".contains(*c));
                all.extend(marks.map(|(i, c)| (at + range.start + i, c)));
            }
            at += body.len() + 1;
        }
        for _ in 0..60 {
            let Some(&(at, own)) = all.get(random.below(all.len())) else { break };
            let mark = "()[]{}".find(own).unwrap();
            let other = "()[]{}".as_bytes()[mark ^ 1] as char;
            let mut depth = 0;
            let mut is_partner = |&&(_, c): &&(usize, char)| {
                depth += i32::from(c == own) - i32::from(c == other);
                depth == 0
            };
            let partner = if mark % 2 == 0 {
                all.iter().filter(|b| b.0 >= at).find(&mut is_partner)
            } else {
                all.iter().rev().filter(|b| b.0 <= at).find(&mut is_partner)
            };
            let got = bracket_at(&text, &colors, at).unwrap();
            assert_eq!(got.0, at);
            match (got.1, partner) {
                (Partner::At(place), Some(partner)) => {
                    assert_eq!(place, partner.0, "seed {seed}, {at}");
                    found += 1;
                }
                (Partner::None, None) => {}
                (Partner::Unknown, Some(partner)) => {
                    assert!(partner.0.abs_diff(at) > REACH / 4, "seed {seed}, {at} and {partner:?}");
                }
                (Partner::Unknown, None) => {}
                (got, wanted) => panic!("seed {seed}: {got:?} and not {wanted:?} at {at}"),
            }
        }
    }
    assert!(found > 1000, "{found}");
}

#[test]
fn a_name_goes_in_at_cursors_far_apart_on_a_line() {
    // In a string the mark is none of the name.
    let put = |between: usize| {
        let source = format!("this.#si; {}'#si'; f('#si');\n", "x + 1; ".repeat(between));
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let (_, colors) = colored("a.js", &source);
        doc.select(&source.match_indices("si").map(|(at, _)| Selection::cursor(at + 2)).collect::<Vec<_>>());
        doc.put_name("size", &colors, usize::MAX, 0).unwrap();
        let text = doc.text().slice(0..doc.text().len());
        text.replace("x + 1; ", "")
    };
    assert_eq!(put(1), "this.size; '#size'; f('#size');\n");
    assert_eq!(put(30_000), put(1));
}

#[test]
fn names_around_a_place_far_along_a_line_are_given() {
    let line =
        "let early = 1; ".to_owned() + &"x + 'other' + y; ".repeat(50_000) + "let nearby = 2; nea; let nearer = 3;\n";
    let (text, colors) = colored("a.js", &line);
    let at = line.find("nea;").unwrap() + 3;
    let names: Vec<_> = complete(&text, &colors, at).names.into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["nearer", "nearby"]);
    // In a string those of its words, and none far away.
    let at = line.rfind("oth").unwrap() + 3;
    let names: Vec<_> = complete(&text, &colors, at).names.into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["other"]);
}
