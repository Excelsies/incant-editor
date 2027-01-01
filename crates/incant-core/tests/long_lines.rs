//! Lines of many thousand bytes are read in parts, which gives the colors of reading them at once.

use incant_core::brackets::{Partner, REACH, bracket_at};
use incant_core::complete::complete;
use incant_core::document::{Document, Selection, Unit};
use incant_core::lines::LineAction;
use incant_core::navigation::{Outline, ReferenceReader, name_at, scan, uses};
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
        ("a.php", "<?php \"", "$a $b "),
        ("a.cpp", "R\"(", "a ) b "),
        ("a.hs", "{-", "{- a -} b "),
        ("a.sh", "\"", "$a b "),
        ("a.rs", "r#\"", "a \" b "),
        ("a.nix", "''", "a ''' ${b} "),
        ("a.lua", "[[", "a ] b "),
        ("a.rb", "x = %q(", "(a) b "),
        ("a.pl", "q(", "(a) \\) b "),
        ("a.ex", "~s(", "a #{b} "),
        // So deep that code is not read any more, but its names are.
        ("a.js", "`${`${`${`${`${`${`${`", "many words "),
        ("a.kt", "\"${\"${\"${\"${\"${\"${\"${\"", "many words "),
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
        ("bat", "set /a a=", "(1 + b)*c - \"d) & 2\"+"),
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

/// What is looked at of a line ends somewhere, but no token ends there for that, and no character is cut.
#[test]
fn no_word_ends_where_nothing_more_is_looked_at() {
    let shapes = [
        ("a.sh", "cat <<", ""),
        ("a.sh", "cat <<-'", "'"),
        ("a.sh", "cat << \"a\"", ""),
        ("Dockerfile", "RUN a <<", ""),
        ("a.php", "<?php $a = <<<", ""),
        ("a.rb", "x = <<~", ""),
        ("a.rb", "x = %w[", "] / 2"),
        ("a.pl", "x = <<\"", "\""),
        ("a.pl", "$h{", "}"),
        ("a.tf", "a = <<", ""),
        ("a.sql", "do $", "$ x"),
        ("a.sql", "delimiter ", ""),
        ("a.kt", "`", "`"),
        ("a.swift", "a.`", "`()"),
        ("a.r", "`", "`"),
        ("a.zig", "@\"", "\""),
        ("a.hs", "[", "|"),
        ("a.hs", "{-#", "#-}"),
        ("a.ex", "~s(", ")"),
        ("a.ps1", "@\"", ""),
        ("a.ps1", "$a:", ""),
        ("a.bat", "goto ", ""),
        ("a.bat", ":", " a"),
        ("a.bat", "if defined ", " echo"),
        ("a.bat", "if not exist ", " echo"),
        ("a.bat", "set ", "=1"),
        ("a.bat", "set /a ", "+1"),
        ("a.bat", "echo %", "%"),
        ("a.html", "&", ";"),
        ("a.html", "<", ">"),
        ("a.tsx", "x = <", ">b</a>"),
        ("a.tsx", "x = <A<", ">>b</a>"),
        ("a.js", "x = /", "/"),
        ("a.py", "f\"{", "}\""),
        ("a.rs", "r#\"", "\"#"),
        ("a.css", "", ":b"),
        ("a.css", "a:", ","),
        ("a.yaml", "", " :"),
        ("a.md", "[", "](b)"),
        ("a.md", "*", "*"),
        ("a.md", "`", "`"),
        ("a.md", "```", ""),
        ("a.md", "```sh\ncat <<", ""),
        ("a.md", "<", ">"),
    ];
    let mut tokens = Vec::new();
    for (file, start, end) in shapes {
        let lexer = Lexer::new(for_file(file));
        for letter in ["x", "é", "日", "😀"] {
            for length in [190, 990, 1_990, 8_180, 65_530].into_iter().flat_map(|near| near..near + 20) {
                // Not every length can be had from letters of one size.
                let word = "x".repeat(length % letter.len()) + &letter.repeat(length / letter.len());
                let source = format!("{start}{word}{end}");
                let (first, line) = source.split_once('\n').unwrap_or(("", &source));
                let below = lexer.line(line, lexer.skim(first, State::default()), &mut tokens);
                let from = line.find(&word).unwrap() as u32;
                let within = from + 1..from + length as u32;
                let is_cut = |at: u32| within.contains(&at);
                assert!(!tokens.iter().any(|t| is_cut(t.start) || is_cut(t.end)), "{file} {start}{letter} {length}");
                lexer.line("a", below, &mut tokens);
            }
        }
    }
}

/// What only the end of the looking shows is no reason to take a mark for more than it is.
#[test]
fn a_mark_means_the_same_however_much_is_behind_it() {
    let shapes = [
        ("a.md", "`", "x", "`` b"),
        ("a.css", "a:", "b,", "c"),
        ("a.js", "x = <a", " ", ", b"),
        ("a.js", "x = <a", " ", "extends b>(c) => d"),
        ("a.bat", "echo on", " ", "x 12"),
        ("a.bat", "goto a", "b", "%c% d"),
        ("a.bat", "if defined a", "b", "%c% d"),
        ("a.ps1", "@\"", " ", "x\" $y"),
    ];
    for (file, start, filler, end) in shapes {
        let lexer = Lexer::new(for_file(file));
        let read = |length: usize| {
            let mut tokens = Vec::new();
            let line = format!("{start}{}{end}", filler.repeat(length / filler.len()));
            let below = lexer.line(&line, State::default(), &mut tokens);
            let kinds: Vec<_> = tokens.iter().map(|token| token.kind).collect();
            (
                below,
                kinds.iter().take(2).copied().collect::<Vec<_>>(),
                kinds.into_iter().rev().take(2).collect::<Vec<_>>(),
            )
        };
        let wanted = read(20);
        for length in [180, 980, 1_980].into_iter().flat_map(|near| near..near + 40) {
            assert_eq!(read(length), wanted, "{file} {start}{filler}{end} {length}");
        }
    }
}

/// The word that ends a text is known by a hash of 13 bits, and a word that is not read to its end is never taken for it.
#[test]
fn a_text_does_not_end_with_a_long_word() {
    let lexer = Lexer::new(for_file("a.sh"));
    let state = lexer.skim("cat <<A", State::default());
    let ends = |word: &str| lexer.skim(word, state) != state;
    assert!(ends("A"));
    assert!((0..60_000).any(|i| ends(&format!("b{i}"))));
    assert!(!(0..60_000).any(|i| ends(&format!("{}{i}", "b".repeat(2_000)))));
}

/// So a longer one opens none either: nothing would close it.
#[test]
fn a_long_word_opens_no_text() {
    let marks = [
        ("a.rb", "x = <<~", ""),
        ("a.rb", "x = <<-'", "'"),
        ("a.pl", "$x = <<", ""),
        ("a.pl", "$x = <<\"", "\""),
        ("a.php", "<?php $a = <<<", ""),
        ("a.php", "<?php $a = <<<'", "'"),
        ("a.tf", "a = <<", ""),
        ("a.tf", "a = <<-", ""),
        ("a.sh", "cat <<", ""),
        ("Dockerfile", "RUN a <<", ""),
    ];
    for (file, open, close) in marks {
        let lexer = Lexer::new(for_file(file));
        let above = lexer.skim(&open[..open.find("<<").unwrap()], State::default());
        for letter in ["a", "é", "日"] {
            for length in (1_980..2_020).chain([5, 4_000, 20_000]) {
                let word = letter.repeat(length / letter.len());
                let below = lexer.skim(&format!("{open}{word}{close}"), State::default());
                let is_open = below != above;
                assert_eq!(
                    is_open,
                    word.len() < 1_990 || is_open && word.len() <= 2_000,
                    "{file} {open} {}",
                    word.len()
                );
                assert!(!is_open || lexer.skim(&word, below) == above, "{file} {open} {}", word.len());
            }
        }
    }
}

/// Behind the word that ends a text in PHP, more blanks than are looked at may hide another word.
#[test]
fn a_text_goes_on_where_its_word_may() {
    let lexer = Lexer::new(for_file("a.php"));
    let text = lexer.skim("<?php $a = <<<A", State::default());
    for blanks in [0, 1, 1_990, 2_000, 2_010, 5_000] {
        let gap = " ".repeat(blanks);
        assert_eq!(lexer.skim(&format!("A{gap};"), text) == text, blanks >= 2_000, "{blanks}");
        assert!(blanks == 0 || lexer.skim(&format!("A{gap}b"), text) == text, "{blanks}");
    }
}

/// Behind a string that began on a line above no value starts, also when that is read from there on.
#[test]
fn a_part_starts_behind_a_string() {
    for length in 8_180..8_200 {
        let text = Text::new(&format!("- \"a\n{}\" *x b", "a".repeat(length)));
        let mut colors = Highlighter::new(for_file("a.yaml"), &text);
        while !colors.advance(&text, 200) {}
        check(&mut colors, &text, for_file("a.yaml"), &mut Random(length as u64));
    }
}

/// Colors end at one place whatever an edit moves there.
#[test]
fn an_edit_moves_what_is_at_the_end_of_the_colors() {
    let mut random = Random(77);
    let line = "x + 'a'; ".repeat(COLORED / 9 - 5) + &"/*a*/ `b` ".repeat(20);
    let mut doc = Document::open((line + "\nx").as_bytes()).unwrap();
    let language = for_file("a.js");
    let mut colors = Highlighter::new(language, doc.text());
    let mut seen = [0, 0];
    for _ in 0..60 {
        while !colors.advance(doc.text(), 3_000) {}
        let mut body = doc.text().line(0);
        body.truncate(COLORED);
        let (mut whole, mut part) = (Vec::new(), Vec::new());
        let below = Lexer::new(language).line(&body, State::default(), &mut whole);
        assert_eq!(colors.start(1), below, "{}", body.len());
        seen[usize::from(below.is_open())] += 1;
        let range = body.len() - 300..body.len();
        assert!(colors.read_in(0, &body, range.clone(), &mut COLORED.clone(), &mut part));
        assert_eq!(cut(&range, part), cut(&range, within(&range, &whole)), "{}", body.len());
        let end = doc.text().line(0).len();
        for _ in 0..1 + random.below(2) {
            doc.select(&[Selection::cursor([100_000, 600_000, end - 8_000, end][random.below(4)] - random.below(300))]);
            let edits = match random.below(3) {
                0 => doc.erase_backward(Unit::Character, 0),
                1 => doc.insert("a b", 0),
                _ => doc.insert("ab", 0),
            };
            colors.edited(&edits);
        }
    }
    assert!(seen.iter().all(|&count| count > 5), "{seen:?}");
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
    assert_eq!(partner(&source, source.len() - 2), Partner::Unknown);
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

/// What lies far behind an edit is read as before when it starts as it did, and else anew.
#[test]
fn what_is_kept_behind_an_edit_is_right() {
    let marks: Vec<_> = PIECES.split_whitespace().chain([" ", "\\", "a"]).collect();
    let mut kept = 0;
    for (number, language) in languages().iter().enumerate() {
        let mut random = Random(number as u64 * 1_299_709 + 11);
        for _ in 0..7 {
            let lines = [line(&mut random, [30, 9_000, 70_000]), line(&mut random, [60_000; 3]), "a b".to_owned()];
            let mut doc = Document::open(lines.join("\n").as_bytes()).unwrap();
            let mut colors = Highlighter::new(language, doc.text());
            while !colors.advance(doc.text(), 100) {}
            for _ in 0..4 {
                // Some edits lie on top of each other before any of it is read again.
                for _ in 0..1 + random.below(3) {
                    let (start, length) = (doc.text().line_start(1), doc.text().line(1).len());
                    // What a line starts with may say how all of it is read.
                    let at_start = random.below(5) == 0;
                    let near = 1 + random.below(if at_start { 6 } else { length - 1 });
                    let count = 1 + random.below(2);
                    let cursors: Vec<_> = (0..count).map(|i| start + near + i * random.below(9_000)).collect();
                    doc.select(&cursors.iter().map(|&at| Selection::cursor(at)).collect::<Vec<_>>());
                    let edits = match random.below(10) {
                        0 => doc.undo(),
                        1 => doc.redo(),
                        2 => {
                            // More than lies between two places.
                            let end = start + length.min(near + random.below(20_000));
                            doc.select(&[Selection { anchor: start + near, head: end }]);
                            doc.insert(&"a b ".repeat(random.below(4_000)), 0)
                        }
                        // Only the first of these lines is the one that was long.
                        3 => doc.insert(&("a 'b' ".repeat(random.below(8_000)) + "\n"), 0),
                        4 => {
                            // Several long ones that others lie between.
                            let cursors = [0, 15_000, 40_000].map(|more| start + length.min(near + more));
                            doc.select(&cursors.map(Selection::cursor));
                            doc.insert(&"a 'b' ".repeat(1_500), 0)
                        }
                        5 | 6 => doc.erase_backward(Unit::Character, 0),
                        _ => doc.insert(marks[random.below(marks.len())], 0),
                    };
                    colors.edited(&edits);
                    if random.below(2) == 0 {
                        colors.advance(doc.text(), random.below(300));
                    }
                }
                let body = doc.text().line(1);
                let mut left = 1_000_000;
                while !colors.advance(doc.text(), 100) {}
                colors.read_in(1, &body, 0..body.len(), &mut left, &mut Vec::new());
                check(&mut colors, doc.text(), language, &mut random);
            }
            // A letter in the middle, where most often nothing more than what is around it has to be read.
            while doc.text().line(1).len() < 59_000 {
                colors.edited(&doc.undo());
            }
            while !colors.advance(doc.text(), 100) {}
            let at = doc.text().line_start(1) + 30_000;
            doc.select(&[Selection::cursor(at)]);
            colors.edited(&doc.insert("a", 0));
            let mut left = 1_000_000;
            colors.finish_line(doc.text(), 1, &mut left);
            kept += usize::from(left > 1_000_000 - 30_000);
            while !colors.advance(doc.text(), 100) {}
            check(&mut colors, doc.text(), language, &mut random);
        }
    }
    assert!(kept > languages().len() * 4, "{kept}");
}

/// What a mark is may go by what stands far from it, on both sides, and with it what is read of a line from its start.
#[test]
fn an_edit_changes_what_marks_around_it_are() {
    let blanks = " ".repeat(20_000);
    let words = |count: usize| "b ".repeat(count);
    let mut shapes = vec![];
    for length in (6_400..8_200).step_by(300) {
        // The slash ends a pattern that starts in front of the first place.
        shapes.push(("a.js", format!("{}= /{}", "x; ".repeat(length / 3), words(900)), "/", " c; ".repeat(9_000)));
    }
    for length in (23_000..24_600).step_by(300) {
        // Behind a dot stands the name of a method, and its argument may be a pattern.
        let start = "x; ".repeat(length / 3);
        shapes.push(("a.rb", start, ".", format!("a{}/ b/; {}", &blanks[..1_800], words(9_000))));
    }
    for file in ["a.md", "a.yaml", "a.c", "a.hs", "a.diff", "a.css", "a.php", "a.sh"] {
        for mark in ["- ", "#", "# ", "> ", "| ", "```", "[a]: ", "a: ", "1. ", "\\", "\""] {
            shapes.push((file, blanks.clone(), mark, "x a / b | c ".repeat(2_000)));
        }
    }
    // What makes a mark of what stands far in front of it does not, and what sets the marks of a client stands first.
    shapes.push(("a.sql", format!("{}${}", &blanks[..8_191], "b".repeat(5_000)), "$", " c $ d".repeat(4_000)));
    shapes.push(("a.sql", blanks.clone(), "delimiter ", "$$ a$$ 'b' $$ ".repeat(2_000)));
    for length in (4_000..8_200).step_by(300) {
        shapes.push(("a.bat", format!("{}set {}", &blanks[..length], words(3_000)), "=", " c %d% ".repeat(4_000)));
        shapes.push((
            "a.bat",
            format!("{}goto {}", &blanks[..length], "b".repeat(5_000)),
            "%",
            " c %d% ".repeat(4_000),
        ));
    }
    let mut random = Random(41);
    for (file, start, mark, end) in shapes {
        let mut doc = Document::open(format!("a\n{start}{end}\na").as_bytes()).unwrap();
        let mut colors = Highlighter::new(for_file(file), doc.text());
        while !colors.advance(doc.text(), 1_000) {}
        doc.select(&[Selection::cursor(2 + start.len())]);
        for back in [false, true] {
            colors.edited(&if back { doc.undo() } else { doc.insert(mark, 0) });
            while !colors.advance(doc.text(), 1_000) {}
            check(&mut colors, doc.text(), for_file(file), &mut random);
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

/// What is known already is not read again for what is asked of a line above.
#[test]
fn a_line_that_is_known_is_not_finished_again() {
    let text = Text::new(&format!("a\nb\n{}\nc\n", "x + ".repeat(50_000)));
    let mut colors = Highlighter::new(for_file("a.js"), &text);
    colors.advance(&text, 2);
    let mut left = 100_000;
    colors.finish_line(&text, 0, &mut left);
    assert_eq!(left, 100_000);
    assert!(colors.finish_line(&text, 2, &mut left));
    assert_eq!(left, 0);
}

/// Rows that wait for the ones above them are asked about once: nothing is done for any of them.
#[test]
fn a_short_line_is_not_finished() {
    let text = Text::new(&format!("a\nb\nc\n{}\n", "x + ".repeat(50_000)));
    let mut colors = Highlighter::new(for_file("a.js"), &text);
    colors.advance(&text, 1);
    let mut left = 100_000;
    assert!((1..5).all(|line| !colors.finish_line(&text, line, &mut left)));
    assert_eq!(left, 100_000);
    colors.advance(&text, 2);
    assert!(colors.finish_line(&text, 4, &mut left));
    assert!(left < 100_000);
}

/// Rows far along many lines wait for each other, also where no line needs the one above it.
#[test]
fn a_row_reads_its_line_only_as_far_as_it_may() {
    // Text without a language is read so many times as fast.
    for (file, times) in [("a.js", 1), ("a.log", 8)] {
        let line = "some words; ".repeat(20_000);
        let mut colors = Highlighter::new(for_file(file), &Text::new(&line));
        let (mut tokens, mut left) = (Vec::new(), line.len() - 1000);
        assert!(colors.read_in(0, &line, 0..100, &mut left, &mut tokens), "{file}");
        let read = (line.len() - 1000 - left) * times;
        assert!((8_192..8_300).contains(&read), "{file}: {read}");
        assert!(!colors.read_in(0, &line, line.len() - 100..line.len(), &mut (100_000 / times), &mut tokens), "{file}");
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

/// Where a key changes what all of the line behind it is, the line is searched no more often than when it is opened.
#[test]
fn a_key_near_the_start_takes_time_in_proportion() {
    let shapes = [
        ("a.sql", "do $a$ ", "select $$b$$, 'c'; ", "'"),
        ("a.sql", "do $a$ do $b$ do $c$ ", "$d$ ", "$"),
        ("a.sql", "do $a$ as $b$ as $c$ as $d$ '", "e ", "'"),
        ("a.html", "", "<script>", "'"),
        ("a.html", "", "<style>a{b:c}</style>", "\""),
        ("a.sh", "cat <<A\n", "b ", "c"),
        ("a.php", "<?php \"", "$a ", "\""),
        ("a.bat", "echo \"", "%a% b ", "\""),
    ];
    for (file, start, piece, key) in shapes {
        let ready = |n: usize| {
            let mut doc = Document::open(format!("{start}{}\n", piece.repeat(n / piece.len())).as_bytes()).unwrap();
            let mut colors = Highlighter::new(for_file(file), doc.text());
            colors.advance(doc.text(), usize::MAX);
            doc.select(&[Selection::cursor(start.len() + piece.len())]);
            (doc, colors)
        };
        clock::grows(&format!("{file} {start}{piece} {key}"), COLORED / 4, ready, |(doc, colors)| {
            for is_undone in [false, true] {
                let edits = if is_undone { doc.undo() } else { doc.insert(key, 0) };
                colors.edited(&edits);
                while !colors.advance(doc.text(), 500) {}
            }
        });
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
        clock::grows_up_to(&format!("{file} {start}{piece}"), COLORED, ready, |(colors, text)| {
            let mut body = text.line(0);
            body.truncate(COLORED);
            let near = body.len() - 100..body.len();
            assert!(colors.read_in(0, &body, near, &mut usize::MAX.clone(), &mut Vec::new()));
        });
    }
    // All of it, slice by slice, where each looks for the mark that ends the code.
    let ready = |n: usize| {
        let text = Text::new(&format!("do $a$ do $b$ do $c$ do $d$ {}\n\n", "a + ".repeat(n / 4)));
        (Highlighter::new(for_file("a.sql"), &text), text)
    };
    clock::grows_up_to(
        "slices of code between dollars",
        COLORED,
        ready,
        |(colors, text)| {
            while !colors.advance(text, 500) {}
        },
    );
    // Blanks before what may be a directive, the address of a link and the like.
    let shapes = [
        ("a.c", "#a "),
        ("a.cs", "#a "),
        ("a.hs", "#a "),
        ("a.md", "x [a]:"),
        ("a.md", "- "),
        ("a.css", "a :"),
        ("a.rb", "a / "),
        ("a.pl", "y / "),
        ("a.ps1", "@\" "),
        ("a.yaml", "a #"),
    ];
    for (file, piece) in shapes {
        let ready = |n: usize| colored(file, &(" ".repeat(n / 2) + &piece.repeat(n / 2 / piece.len())));
        clock::grows_up_to(&format!("{file} blanks {piece}"), COLORED, ready, |(text, colors)| {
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
    // What is in front of a cursor is not copied for each when that is much.
    let ready = |first: usize| {
        let mut doc = Document::open(("a ".repeat(COLORED / 2) + "\n").as_bytes()).unwrap();
        doc.select(&(0..2_000).map(|i| Selection::cursor(first + i * 4)).collect::<Vec<_>>());
        let mut colors = Highlighter::new(for_file("a.py"), doc.text());
        colors.advance(doc.text(), usize::MAX);
        (doc, colors)
    };
    clock::compare("a new line far along a line", [0, COLORED - 10_000], ready, |(doc, colors)| {
        doc.type_text("\n", colors, usize::MAX, 0).unwrap();
    });
    // Lines are not even copied once enough of them were read.
    let ready = |n: usize| {
        let line = "a ".repeat(COLORED / 2) + "\n";
        let mut doc = Document::open(line.repeat(n).as_bytes()).unwrap();
        doc.select(&(1..=n).map(|i| Selection::cursor(i * line.len() - 1)).collect::<Vec<_>>());
        let colors = Highlighter::new(for_file("a.txt"), doc.text());
        (doc, colors)
    };
    clock::compare("a bracket in more long lines", [8, 80], ready, |(doc, colors)| {
        doc.type_text("(", colors, usize::MAX, 0).unwrap();
    });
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
    // In front of what ends code in a line, which is known of the line as it was.
    for (file, start, piece, end) in [
        ("a.html", "<script>", "f(\"a\", [b]); ", "</script> x"),
        ("a.html", "<a b='c'><style>", "a { b: \"c\" } ", "</style> x"),
        ("a.sql", "do $a$ ", "f('a', b); ", "$a$; x"),
        ("a.sql", "do $a$ do $b$ ", "f('a', b); ", "$b$ $a$; x"),
    ] {
        let line = |count: usize| format!("{start}{}{end}\n", piece.repeat(count));
        for at in 0..piece.len() + end.len() {
            for key in ["\"", "'", "("] {
                let far = typed(file, &line(3_000), start.len() + 2_999 * piece.len() + at, key);
                assert_eq!(far, typed(file, &line(3), start.len() + 2 * piece.len() + at, key), "{file} {at} {key}");
            }
        }
        // Code has no words of comments.
        for count in [3, 3_000] {
            let before = format!("{start}/* row */ {}ro", piece.repeat(count));
            let (text, colors) = colored(file, &format!("{before}{end}\n"));
            assert_eq!(complete(&text, &colors, before.len()).names, [], "{file} {start} {count}");
        }
    }
    // In texts that a language has besides its strings.
    for (file, start, piece, end) in [
        ("a.html", "<title>", "a \"b\" &amp; ", "</title>(b"),
        ("a.html", "<script><!-- ", "a (b ", "</script>(b"),
        ("a.cs", "x = $$\"\"\"", "a {b} {{c(d)}} ", "\"\"\" + (b"),
        ("a.groovy", "x = /", "a \\/ ${b(c)} ", "/ + (b"),
        ("a.groovy", "x = $/", "a $/ $b ", "/$ + (b"),
        ("a.sh", "echo \"", "a `b 'c'` ", "\" (b"),
        ("a.py", "x = r\"", "a \\\" b ", "\" + (b"),
        ("a.sql", "select e'", "a \\' b ", "' || (b"),
        ("a.yaml", "a: ", "b c# ", "# (b"),
        ("a.properties", "a = ", "b (c ", "= b"),
    ] {
        let line = |count: usize| format!("{start}{}{end}\n", piece.repeat(count));
        for at in 0..piece.len() + end.len() {
            for key in ["\"", "'", "(", "`"] {
                let far = typed(file, &line(3_000), start.len() + 2_999 * piece.len() + at, key);
                assert_eq!(far, typed(file, &line(3), start.len() + 2 * piece.len() + at, key), "{file} {at} {key}");
            }
        }
    }
    let indented = format!("    {}{{\n", "a ".repeat(30_000));
    assert_eq!(typed("a.js", &indented, indented.len() - 1, "\n"), "\n        ");
    // A line that was not read yet is read as far as that takes no time.
    let unread = |at: usize, above: &str| {
        let mut doc = Document::open(format!("x\n{}\n", "a ".repeat(100_000)).as_bytes()).unwrap();
        let mut colors = Highlighter::new(for_file("a.js"), doc.text());
        if !above.is_empty() {
            // It is known as it was before the edit.
            colors.advance(doc.text(), usize::MAX);
            colors.edited(&doc.insert(above, 0));
        }
        colors.advance(doc.text(), 1);
        doc.select(&[Selection::cursor(doc.text().line_start(1) + at)]);
        let length = doc.text().len();
        doc.type_text("(", &colors, usize::MAX, 0).unwrap();
        doc.text().len() - length
    };
    assert_eq!([unread(20_001, ""), unread(100_001, ""), unread(20_001, "/*")], [2, 1, 1]);
    // So is one before a new line, for the colon at its end.
    let colon = |length: usize| format!("if {}:\n", "a ".repeat(length));
    assert_eq!(typed("a.py", &colon(5_000), 10_004, "\n"), "\n    ");
    assert_eq!(typed("a.py", &colon(20_000), 40_004, "\n"), "\n");
    // Blanks in front go to the next line, up to a number.
    let deep = |length: usize| " ".repeat(length) + "a\n";
    assert_eq!(typed("a.js", &deep(20_000), 20_001, "\n").len(), 20_001);
    assert_eq!(typed("a.js", &deep(20_001), 20_002, "\n"), "\n");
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
fn keywords_that_stand_for_names_are_found_in_long_lines() {
    for (file, piece, words) in [
        ("a.js", "x = { delete: a.type, get() { of = b.delete } }; type(of); ", &["delete", "type", "get", "of"][..]),
        ("a.ts", "let type: number = type + of; readonly = of; ", &["type", "readonly", "of"]),
        ("a.kt", "val by = value + inner(by); a.data = suspend; ", &["by", "value", "inner", "data", "suspend"]),
        ("a.groovy", "def record = record + b.new(permits); a.\"b c\"(); ", &["record", "permits"]),
        ("a.java", "record = yield.with(permits); ", &["record", "with", "permits"]),
        ("a.py", "match = type(case); ", &["match", "type", "case"]),
        ("a.sql", "select \"a b\".\"c\", [d], c, \"C\"; ", &["\"C\"", "c", "d"]),
        ("a.sql", "select `a b`.`c`, \"c\"; do $a$ select `d`, c; $a$; ", &["c", "d"]),
    ] {
        let of = |count: usize| {
            let source = format!("{}\n", piece.repeat(count));
            let (text, colors) = colored(file, &source);
            (source, text, colors)
        };
        let ((_, short, few), (source, long, many)) = (of(3), of(1_000));
        assert!(source.len() > 2 * 8_192);
        let (one, far) = (piece.len(), 900 * piece.len());
        let moved = |range: Range<usize>, from: usize, by: usize| range.start - from + by..range.end - from + by;
        for word in words {
            let all = uses(&long, &many, word);
            let near: Vec<_> = uses(&short, &few, word).iter().map(|found| found.start..found.end).collect();
            assert!(!near.is_empty(), "{file} {word}");
            assert_eq!(all.len(), near.len() / 3 * 1_000, "{file} {word}");
            let there = |range: &&Range<usize>| (one..2 * one).contains(&range.start);
            let wanted: Vec<_> = near.iter().filter(there).map(|range| moved(range.clone(), one, far)).collect();
            let found = all.iter().map(|found| found.start..found.end);
            let found: Vec<_> = found.filter(|range| (far..far + one).contains(&range.start)).collect();
            assert_eq!(found, wanted, "{file} {word}");
        }
        for at in 0..one {
            let near = name_at(&short, &few, one + at).filter(|name| name.start >= one);
            let found = name_at(&long, &many, far + at).filter(|name| name.start >= far);
            assert_eq!(found, near.map(|name| moved(name, one, far)), "{file} {at}");
        }
    }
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
    // A name of which only the end is read is none.
    let line = format!("({}zz_nearest; {} z", "a".repeat(20_000), "x + 1; ".repeat(7_141));
    let (text, colors) = colored("a.js", &(line.clone() + &"; x".repeat(20_000) + "\n"));
    let cut = line.len() - 50_000;
    assert!(line[cut..].starts_with("z_nearest;"), "{}", &line[cut..cut + 20]);
    assert_eq!(complete(&text, &colors, line.len()).names, []);
    // One that goes on behind what is read is given as a whole.
    let from = line.len();
    let line = format!("{line}{};  zz_farthest; {}\n", "; x".repeat(16_665), "x + 1; ".repeat(1_000));
    let (text, colors) = colored("a.js", &line);
    assert!(line[from + 50_000..].starts_with("_farthest"), "{}", &line[from + 49_990..from + 50_010]);
    let names: Vec<_> = complete(&text, &colors, from).names.into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["zz_farthest"]);
    // One that goes on behind what is read is given as a whole on the same line, and not at all on another one.
    let shapes = [
        ("a.js", "z;", 1, 50_001, "zz_nearest"),
        ("a.js", "/*z ", 3, 50_003, "zz_nearest"),
        ("a.js", "// z ", 4, 50_004, "zzé日𝒳nearest"),
        ("a.css", "z {}", 1, 50_001, "zz-nearest"),
        ("a.js", "z\n", 1, 100_002, "zz_nearest"),
        ("a.txt", "z\n", 1, 100_002, "zz_nearest"),
        ("a.css", "z\n", 1, 100_002, "zz-nearest"),
    ];
    for (file, start, at, most, name) in shapes {
        for behind in 0..=name.len() {
            let blanks = " ".repeat(most - start.len() - name.len() + behind);
            let (text, colors) = colored(file, &format!("{start}{blanks}{name};{}\n", " ".repeat(60_000)));
            let names: Vec<_> = complete(&text, &colors, at).names.into_iter().map(|(name, _)| name).collect();
            let is_seen = behind == 0 || !start.contains('\n');
            assert_eq!(names, if is_seen { vec![name] } else { Vec::new() }, "{file} {start:?} {behind}");
        }
    }
    // Such a part starts and ends around the place, whatever it is in.
    let line = format!("{}/*{}*/ x;\n", "x + 1; ".repeat(20_000), "z".repeat(220_000));
    let (text, colors) = colored("a.js", &line);
    for at in [1, 50_000, 110_000, 219_000].map(|at| line.find('z').unwrap() + at) {
        let found = complete(&text, &colors, at);
        assert_eq!((found.part.start == at - 1, found.names.len()), (line[..at].ends_with("*z"), 0));
    }
}

/// The end of what has colors is no end of a word: one that goes on there is not known by its start.
#[test]
fn a_name_that_the_end_of_the_colors_cuts_is_not_given() {
    // One with a blank is never given.
    let shapes = [
        ("a.java", "zz_nearest", 1),
        ("a.js", "zzé日𝒳nearest", 1),
        ("a.css", "zz-nearest", 1),
        ("a.sql", "[zz nearest]", 0),
    ];
    for (file, name, count) in shapes {
        for behind in 0..=name.len() {
            let start = format!("{}z; ", " ".repeat(COLORED - 100));
            let blanks = " ".repeat(COLORED + behind - start.len() - name.len());
            let line = format!("{start}{blanks}{name}; z");
            let (text, colors) = colored(file, &format!("{line}\n"));
            for at in [COLORED - 99, line.len()] {
                let mut names: Vec<_> = complete(&text, &colors, at).names.into_iter().map(|(name, _)| name).collect();
                names.retain(|name| name != "z");
                let expected = if behind == 0 { vec![name; count] } else { Vec::new() };
                assert_eq!(names, expected, "{file} {name:?} {behind} {at}");
            }
        }
    }
}

/// The end of what has colors is read once for all cursors behind it, also when it stands in a word.
#[test]
fn a_name_at_many_cursors_behind_the_colors() {
    let ready = |first: usize| {
        let mut doc = Document::open(("ab ".repeat(COLORED / 2) + "\n").as_bytes()).unwrap();
        doc.select(&(0..2_000).map(|i| Selection::cursor(first + i * 3)).collect::<Vec<_>>());
        let (_, colors) = colored("a.js", &doc.text().slice(0..doc.text().len()));
        (doc, colors)
    };
    clock::compare("a name behind the colors", [0, COLORED + 10], ready, |(doc, colors)| {
        doc.put_name("name", colors, usize::MAX, 0).unwrap();
    });
}

/// What is read of a line may start with a `>`, which is no mark of a quote there.
#[test]
fn a_mark_far_along_a_quoted_line_compares() {
    let start = "a ".repeat(40_000);
    for more in 0..3 {
        // Reading starts 50,000 bytes in front of the end.
        let line = format!("{start}>companion{}", " ".repeat(49_988 + more));
        let (text, colors) = colored("a.md", &format!("> ```kt\n> {line}\n"));
        let found = complete(&text, &colors, text.len() - 1);
        assert!(found.names.iter().any(|(name, _)| name == "companion"), "{more}");
    }
}

/// Whether a place is in a tag or in a script shows far in front of it.
#[test]
fn attributes_far_along_a_line_are_given_in_tags_only() {
    let page = "<p row-kind=1 id='row-1'></p>";
    let script = |piece: &str| format!("{page}<script>row.rowItem = 1; {}ro", piece.repeat(200_000 / piece.len()));
    let cases = [
        (format!("{page}{}<i row-own=1 ro", "<b>x</b>".repeat(20_000)), ">", &["row-own"][..]),
        (format!("{page}{}<i for='ro", "<b id='rows'>x</b>".repeat(10_000)), "'>", &["rows"]),
        (format!("{page}<i {}ro", "row-own=1 ".repeat(20_000)), ">", &["row-own"]),
        (format!("{page}<i {}ro", "x='rows' ".repeat(20_000)), ">", &[]),
        (script("x = 1; "), "</script>", &[]),
        (script("x.rowItem = 1; "), "</script>", &["rowItem"]),
        (script("x < 1 > y; ({ rowItem: 1 }); "), "</script>", &["rowItem"]),
        (format!("{page}<i {}><script>x.rowItem = ro", "row-own=1 ".repeat(20_000)), "</script>", &["rowItem"]),
        (format!("{page}<script>{}ro", "x = 1; ".repeat(3_000)), "</script>", &[]),
        // What is read of the line starts in the blanks, behind the tag.
        (
            format!(
                "{page}<i {}><script>{}x.rowItem = 1; {}ro",
                "row-own=1 ".repeat(20_000),
                " ".repeat(2_000),
                "x = 1; ".repeat(7_000)
            ),
            "</script>",
            &["rowItem"],
        ),
    ];
    for (before, after, expected) in cases {
        let (text, colors) = colored("a.html", &format!("{before}{after}\n"));
        let found = complete(&text, &colors, before.len());
        let names: Vec<_> = found.names.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, expected, "{} .. {}", &before[..60], &before[before.len() - 40..]);
        assert_eq!(found.part, before.len() - 2..before.len());
    }
}

/// The names of a page on one line of more than 1 MiB are those of the same page on many lines.
#[test]
fn a_page_on_one_line_has_its_names() {
    let piece = |n: usize| {
        format!(
            "<p id=\"a{n}\" x='b'>a{n}</p>\n<a href='#a{n}'\nfor=x>a</a>\n<label for=a{n}><style>#a{n} {{ top: 0 }}</style>\
             <script>let c{n} = document.getElementById('a{n}'); let d = new a{n}();</script>\n<h2>a{n}</h2>\n"
        )
    };
    let lines: String = (0..6_000).map(piece).collect();
    let line = lines.replace('\n', " ");
    assert!(line.len() > COLORED + 100_000);
    let read = |source: &str| {
        let (text, colors) = colored("a.html", source);
        let mut reader = ReferenceReader::new(&colors);
        while !reader.advance(&text, &colors, 100) {}
        (Outline::read(&text, &colors), reader, text, colors)
    };
    let (outline, reader, text, colors) = read(&line);
    let (other_outline, other_reader, other_text, other_colors) = read(&lines);
    let symbols = |outline: &Outline| {
        outline.symbols().iter().map(|symbol| (symbol.start, symbol.end, symbol.kind)).collect::<Vec<_>>()
    };
    assert_eq!(symbols(&outline).len(), 12_000);
    assert_eq!(symbols(&outline), symbols(&other_outline));
    for n in [0, 1, 2_999, 5_999] {
        let at = line.find(&format!("\"a{n}\"")).unwrap() + 1;
        for all in [false, true] {
            let found = reader.find(&text, at, all).unwrap();
            assert_eq!(found.len(), if all { 5 } else { 1 }, "{n}");
            assert_eq!(Some(found), other_reader.find(&other_text, at, all));
        }
        assert_eq!(name_at(&text, &colors, at), None);
        let (own, script) = (format!("a{n}"), format!("c{n}"));
        for (name, count) in [(&own, 1), (&script, 1)] {
            let found: Vec<_> = uses(&text, &colors, name).iter().map(|place| place.start).collect();
            assert_eq!(found.len(), count, "{name}");
            assert_eq!(found, uses(&other_text, &other_colors, name).iter().map(|p| p.start).collect::<Vec<_>>());
            let scanned = scan(&line, for_file("a.html"), name, 0, usize::MAX);
            assert!(scanned.iter().all(|place| place.declares.is_none()));
            assert_eq!(found, scanned.iter().map(|place| place.start).collect::<Vec<_>>());
        }
    }
}
