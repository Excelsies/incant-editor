//! Holds the colors of long lines to those that a new reading gives, after random edits. In these tests places lie so
//! close to each other that almost every edit has some on both sides, in the middle of whatever a line holds.
//!
//! INCANT_FUZZ_SECONDS makes it go on for that long, and INCANT_FUZZ_SEED starts it elsewhere.

use crate::document::{Document, Selection, Unit};
use crate::syntax::documents::NEAR_IN_TEXT;
use crate::syntax::{COLORED, Highlighter, LONG_LINE, Language, Lexer, State, Token, for_file, languages};
use crate::text::{Text, floor_char_boundary};
use std::ops::Range;
use std::time::{Duration, Instant};

/// Rounds of a normal test run.
const ROUNDS: u64 = 1_000;

struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        let mut random = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        (0..5).for_each(|_| _ = random.below(2));
        random
    }

    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 7) % limit.max(1) as u64) as usize
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }
}

/// What opens, closes and goes on in some language, one behind a blank each.
const PIECES: &str = r##"" ' ` """ ''' /* */ // # -- --[[ ]] ${ { } \ R"x( )x" r#" "# f' f"{ $$ $a$ @" / /[ ]/ <?php ?> $a é 日
😀 word Type if class 12.5e-3 ( ) 'a @x = < </a <a <script> </script> <style> </style> <!-- --> &amp; ``` ```js [a](b) [a]:
** * _a_ + - \\ \" \' \` ~r/ ~S( ? : #{ %{ $( $ qw( s{ m, <<A <<~'A' A =pod =cut __END__ @' '@ r'--( )--' [a| |] {- -}
{-# #-} . , ; <a> <A.b /> </a> => r#a format!( {a :>b$} \( `a` #" "${ $a->b {$a [ ] | a: b= ! as do $b$ language delimiter
%a% %%i ^ & ( ) set for in if "a= /a > rem echo goto :a call else %a:b=c% !a! == not exist defined <![CDATA[ ]]> <?xml
''' '' - return typeof ... > a:hover {color:red;} #fff q(1) %w[ :: <title> </title> <textarea> </textarea> <plaintext>
$/ /$ \/ $""" $$""" """" $" {{ }} {{{ r" rb''' \\ e' E' "a [a b] match case type record value get in Given k: k= \u00e9 ! *
@startuml note"##;

/// What a line may start with that says how much of it is read.
const STARTS: &[&str] = &[
    "\"",
    "'",
    "`",
    "/*",
    "<!--",
    "<script>",
    "<?php ",
    "<?php \"",
    "<a b='",
    "{-",
    "R\"(",
    "r#\"",
    "''",
    "[[",
    "x = %q(",
    "~s(",
    "[",
    "- {k: ",
    "    - k: ",
    "x = <a>",
    "do $a$ ",
    "as $$ ",
    "do $a$ do $b$ ",
    "do $a$ as $b$ '",
    "delimiter $$ ",
    "echo ",
    "@echo \"",
    "set /a a=",
    "set /a a=(",
    "set \"a=",
    "if \"",
    "if exist ",
    "for %%i in (",
    "((( ",
    "call ",
    "rem ",
    "> ",
    "> - ",
    "# ",
    "| a",
    "    ",
    "\"${\"${\"${\"${\"${\"${\"",
    "`${`${`${`${`${`",
    "[a|",
    "\"\"\"",
    "<<A ",
    "__END__",
    "=pod",
    "<title>",
    "<a><textarea>",
    "<script><!-- ",
    "<style> <!--",
    "<plaintext>",
    "\"a `",
    "\"`a \"",
    "x = /",
    "x = $/",
    "\"${a}",
    "x = \"\"\"\"\"",
    "$$\"\"\"",
    "x = $\"\"\"{",
    "$@\"",
    "r'''",
    "r\"",
    "e'",
    "k: a ",
    "k = ",
    "k ",
    "a b",
    "Given ",
    "# a",
    "select [a",
];

fn piece(random: &mut Random) -> String {
    let all: Vec<_> = PIECES.split_whitespace().collect();
    match random.below(12) {
        0 => {
            let most = random.of(&[3, 100, 2_100, 4_300]);
            random.of(&["a", " ", "a ", "-", "$", "é", "\\", "`", ";", "%a%"]).repeat(1 + random.below(most))
        }
        1 => random.of(&all).repeat(1 + random.below(40)),
        2 => random.of(STARTS).to_owned(),
        _ => random.of(&all).to_owned() + random.of(&["", " "]),
    }
}

/// What a value is goes by the last token, which may stand far in front of it.
fn values(random: &mut Random, length: usize) -> String {
    let mut line = String::new();
    while line.len() < length {
        let most = random.of(&[1, 5, 2_300]);
        let gap = 1 + random.below(most);
        line += &match random.below(9) {
            0 => format!("/*{}*/", "w".repeat(gap)),
            1 => " ".repeat(gap),
            2 => "b ".repeat(gap / 2),
            _ => random
                .of(&["= ", "a ", "/b/ ", ") ", "return ", "/ c ", "[", "] ", "a, ", ": ", "- ", "*c ", "\"a\" "])
                .to_owned(),
        };
    }
    line
}

/// Patterns that have no end use up what may be looked at for one.
fn patterns(random: &mut Random, length: usize) -> String {
    let (gap, mut line) = (random.of(&[20, 100, 300, 600, 900]), String::new());
    while line.len() < length {
        line += random.of(&["x = /[a ", "x = /[a ", "x = /b/g; ", "y = c / d; ", ""]);
        line += &"z ".repeat(random.below(gap) / 2);
    }
    line
}

fn line(random: &mut Random, kind: usize) -> String {
    let length = random.of(&[0, 30, 6_000, 12_000, 24_000]);
    match kind {
        0 => return values(random, length),
        1 => return patterns(random, length),
        _ => {}
    }
    let mut line = if random.below(3) > 0 { random.of(STARTS).to_owned() } else { String::new() };
    let some: Vec<_> = (0..1 + random.below(6)).map(|_| piece(random)).collect();
    while line.len() < length {
        line += &some[random.below(some.len())];
        if random.below(300) == 0 {
            line += &piece(random);
        }
    }
    line
}

/// The tokens that have a part in `range`, cut to it.
fn within(range: &Range<usize>, tokens: &[Token]) -> Vec<Token> {
    let (start, end) = (range.start as u32, range.end as u32);
    let first = tokens.partition_point(|t| t.end <= start);
    let cut = tokens[first..].iter().take_while(|t| t.start < end).map(|t| Token {
        start: t.start.max(start),
        end: t.end.min(end),
        ..*t
    });
    cut.filter(|t| t.start < t.end).collect()
}

fn check(colors: &mut Highlighter, doc: &Document, language: &'static Language, random: &mut Random) {
    let text = doc.text();
    let mut fresh = Highlighter::new(language, text);
    fresh.advance(text, usize::MAX);
    let (lexer, mut whole, mut part) = (Lexer::new(language), Vec::new(), Vec::new());
    for number in 0..text.line_count() {
        let mut body = text.line(number);
        body.truncate(floor_char_boundary(&body, COLORED));
        assert_eq!(colors.start(number), fresh.start(number), "{} line {number}", language.name);
        // Short lines have names where a keyword stands for one, and emphasis goes by the lines below.
        if body.len() <= LONG_LINE {
            fresh.colors(number, &body, &mut whole);
        } else if body.len() > NEAR_IN_TEXT || language.name != "Markdown" {
            lexer.line(&body, fresh.start(number), &mut whole);
        } else {
            fresh.tokens(number, &body, &mut whole);
        }
        // Every place says how some of these are read.
        let parts = (random.below(LONG_LINE)..body.len()).step_by(LONG_LINE).map(|from| from..from + LONG_LINE);
        for range in std::iter::once(0..body.len()).chain(parts) {
            assert!(colors.read_in(number, &body, range.clone(), &mut usize::MAX.clone(), &mut part));
            let (part, whole) = (within(&range, &part), within(&range, &whole));
            let first = part.iter().zip(&whole).position(|(a, b)| a != b).unwrap_or(part.len().min(whole.len()));
            assert_eq!(part.get(first), whole.get(first), "{} line {number}, {range:?}", language.name);
        }
    }
}

fn round(seed: u64) {
    let mut random = Random::new(seed);
    let kind = random.below(12);
    let language = match kind {
        0 => for_file(random.of(&["a.js", "a.yaml"])),
        1 => for_file("a.js"),
        _ => &languages()[random.below(languages().len())],
    };
    let mut lines: Vec<_> = (0..1 + random.below(4)).map(|_| line(&mut random, kind)).collect();
    if language.name == "Markdown" && random.below(2) == 0 {
        let quote = random.of(&["", "> "]);
        lines.iter_mut().for_each(|line| line.insert_str(0, quote));
        lines.insert(
            0,
            format!("{quote}```{}", random.of(&["js", "sql", "bat", "html", "yaml", "sh", "py", "cs", "gherkin"])),
        );
        lines.push(format!("{quote}```"));
    }
    let mut doc = Document::open(lines.join("\n").as_bytes()).unwrap();
    let mut colors = Highlighter::new(language, doc.text());
    if random.below(5) > 0 {
        while !colors.advance(doc.text(), 1 + random.below(300)) {}
    }
    for _ in 0..1 + random.below(10) {
        edit(&mut doc, &mut colors, &mut random, kind);
        // The next edit may come before anything or all is read again.
        let number = random.below(doc.text().line_count());
        match random.below(5) {
            0 => continue,
            1 => {
                colors.advance(doc.text(), 1 + random.below(200));
                continue;
            }
            2 => {
                let body = doc.text().line(number);
                let from = random.below(body.len() + 1);
                let mut left = random.of(&[500, 5_000, usize::MAX]);
                colors.read_in(number, &body, from..from + 200, &mut left, &mut Vec::new());
            }
            3 => {
                colors.finish_line(doc.text(), number, &mut random.of(&[500, 9_000]));
            }
            _ => {}
        }
        while !colors.advance(doc.text(), 1 + random.below(900)) {}
        check(&mut colors, &doc, language, &mut random);
    }
}

fn edit(doc: &mut Document, colors: &mut Highlighter, random: &mut Random, kind: usize) {
    let (text, size) = (doc.text(), doc.text().len());
    let line = random.below(text.line_count());
    let (start, length) = (text.line_start(line), text.line(line).len() + 1);
    let base = random.below(length);
    let place = |random: &mut Random| {
        let at = match random.below(6) {
            0 => start + random.below(24),
            1 => start + base + random.below(4_200),
            2 => random.below(size + 1),
            3 => start + random.below(length),
            _ => start + base,
        };
        text.clamp(at.min(size))
    };
    let mut selections = Vec::new();
    for _ in 0..random.of(&[1, 1, 1, 2, 3]) {
        let anchor = place(random);
        let more = if random.below(5) == 0 { random.of(&[4, 200, 9_000]) } else { 1 };
        selections.push(Selection { anchor, head: text.clamp((anchor + random.below(more)).min(size)) });
    }
    doc.select(&selections);
    let edits = match random.below(10) {
        0 | 1 => doc.undo(),
        2 => doc.redo(),
        3 | 4 => doc.erase_backward(Unit::Character, 0),
        5 => doc.insert(random.of(STARTS), 0),
        6 if random.below(3) == 0 => doc.insert(&(piece(random) + "\n"), 0),
        _ if kind < 2 => doc.insert(&values(random, 1), 0),
        _ => doc.insert(&piece(random), 0),
    };
    colors.edited(&edits);
}

#[test]
fn parts_of_long_lines_are_right_after_any_edit() {
    let number = |name: &str| std::env::var(name).ok().map(|value| value.parse().expect(name));
    let first = number("INCANT_FUZZ_SEED").unwrap_or(1);
    let time = number("INCANT_FUZZ_SECONDS").map(Duration::from_secs);
    let start = Instant::now();
    for seed in first.. {
        if time.map_or(seed == first + ROUNDS, |time| start.elapsed() > time) {
            break;
        }
        let failure = std::panic::catch_unwind(|| round(seed)).err();
        assert!(failure.is_none(), "INCANT_FUZZ_SEED={seed}");
    }
}

#[test]
fn a_part_ends_at_any_byte() {
    for (file, start, piece) in [
        ("a.groovy", "x = /", "\\/ ${b} "),
        ("a.groovy", "x = $/", "$/ $$ $a.b "),
        ("a.cs", "x = $$\"\"\"", "{{a}} {b} \"\" "),
        ("a.html", "<title>", "&amp; <b> "),
        ("a.html", "<script>", "f(\"a\") </b "),
        ("a.sh", "x \"", "`a \"b\"` \\` "),
        ("a.py", "x = r\"", "\\\" a "),
        ("a.sql", "select e'", "\\' '' "),
        ("a.sql", "select ", "\"a b\".[c d], "),
        ("a.js", "x = ", "`a${b}` + /c/g + "),
        ("a.nix", "x = ''", "''$ ''' ${a} "),
        ("a.yaml", "k: ", "a b# "),
        ("a.properties", "a = ", "\\u00e9 b "),
    ] {
        let (language, line) = (for_file(file), start.to_owned() + &piece.repeat(12));
        let text = Text::new(&line);
        let (mut colors, mut whole, mut part) = (Highlighter::new(language, &text), Vec::new(), Vec::new());
        Lexer::new(language).line(&line, State::default(), &mut whole);
        for to in 1..line.len() {
            for range in [0..to, to.saturating_sub(5)..to] {
                assert!(colors.read_in(0, &line, range.clone(), &mut usize::MAX.clone(), &mut part));
                assert_eq!(within(&range, &part), within(&range, &whole), "{file} {start} {range:?}");
            }
        }
    }
}

/// Undoes and redoes an edit that puts `text` in place of `erased` bytes, also where there is one some way in front of
/// it, and looks at the colors each time.
fn change(language: &'static Language, before: &str, at: usize, erased: usize, text: &str) {
    let mut random = Random::new(1);
    for in_front in ["", "a "] {
        let mut doc = Document::open(format!("{before}\nb = 'c' d").as_bytes()).unwrap();
        let mut colors = Highlighter::new(language, doc.text());
        colors.advance(doc.text(), usize::MAX);
        doc.select(&[Selection::cursor(at - 5_000)]);
        colors.edited(&doc.insert(in_front, 0));
        let at = at + in_front.len();
        doc.select(&[Selection { anchor: at, head: at + erased }]);
        for step in 0..3 {
            let edits = match step {
                0 => doc.insert(text, 0),
                1 => doc.undo(),
                _ => doc.redo(),
            };
            colors.edited(&edits);
            colors.advance(doc.text(), usize::MAX);
            check(&mut colors, &doc, language, &mut random);
        }
    }
}

/// What tells apart how a line is read behind an edit may show nowhere until far behind it.
#[test]
fn a_difference_far_behind_an_edit_is_seen() {
    let (words, start) = ("w ".repeat(3_000), "x; ".repeat(9_000));
    let deep = |levels: usize| start.clone() + &"`${".repeat(levels);
    let mut shapes = vec![
        // Only behind a value a slash divides, and a comment is none.
        ("a.js", start.clone() + "= ", "a ", format!("/*{words}*/ /b/ c/ d")),
        // Behind the last bracket no value starts.
        ("a.yaml", format!("k: [{}[", "a, ".repeat(9_000)), "[", format!("\"{words}\"]], *c, \"d\": e")),
        // Too many slashes that start no pattern keep one behind them from being looked for.
        ("a.js", start.clone(), "x = /[a ", "x = /[a x = /b/; ".repeat(1_500)),
        ("a.sql", format!("do $a$ {}", "b, ".repeat(9_000)), "$a$ ", "'c' ".repeat(1_500) + "$a$ 'd'"),
        // Only behind some words a text has a small letter.
        ("a.rb", start.clone(), "x", format!("puts{}<<eos + 1", " ".repeat(1_900))),
        ("a.sh", start.clone(), "cat <<A ", words.clone()),
        ("a.bat", "a ".repeat(12_000) + "& echo b ", "\"", format!("{words}\"d\" e")),
        ("a.bat", "a ".repeat(12_000) + "& ", "a & ", format!("set a\"{}\"%c%=1 & d", "b".repeat(200))),
        ("a.bat", "a ".repeat(12_000) + "& set /a a=", "\"", "1+".repeat(3_000) + "1 & 2\" & c"),
        ("a.bat", "a ".repeat(12_000) + "& if ", "(", format!("\"{words}\"%a%) echo if a on")),
        ("a.bat", "a ".repeat(12_000) + "& set /a a=", "(", format!("{}) & echo 1) & 2", "1+".repeat(3_000))),
        ("a.sh", start.clone() + "\"a ", "`", format!("echo {} ` b\" 'c'", "w ".repeat(900))),
        ("a.sh", start.clone() + "\"a ", "`", format!("echo {} ` b\" 'c'", "w ".repeat(1_100))),
        ("a.sh", start.clone() + "\"a `echo " + &words, "`", " b\" c".to_owned()),
        ("a.md", start.clone() + "*" + &words, "b* ", "c [d](e)".to_owned()),
        ("a.md", start.clone() + "[" + &words, "](b) ", "c *d*".to_owned()),
        ("a.groovy", start.clone() + "x = /a", "\\", "\\".repeat(6_001) + "/ c 'd'"),
        ("a.groovy", start.clone() + "x = ", "1 ", format!("/{}/ c / 'd'", "w ".repeat(400))),
        ("a.groovy", start.clone() + "x = /a", "\\", format!("/{}/ c", "w ".repeat(990))),
        ("a.cs", start.clone(), "$", format!("$\"\"\"{words}{{a}} {{{{b}}}} \"\"\"\" 'c'")),
        ("a.md", start.clone(), "[", format!("{}](b) c", "w ".repeat(1_900))),
        ("a.md", start.clone(), "*", format!("{}b* [c](d)", "w ".repeat(1_990))),
        ("a.html", "a ".repeat(12_000), "<title>", format!("{words}<b> &amp; </title><b>")),
        ("a.yaml", format!("k: {}", "a ".repeat(12_000)), "- ", format!("{words} # c")),
    ];
    // Behind code that is too deep, the words in strings are names.
    shapes.extend((2..8).map(|levels| ("a.js", deep(levels), "`${a}`", format!("; {words}'b c'; d"))));
    // There a name is one also where a row ends in it, with a keyword in front of that.
    let code = start.clone() + &"\"#{".repeat(8);
    shapes.push(("a.rb", code, "a", format!(" %q({})", "classes ".repeat(1_000))));
    for (file, start, mark, end) in shapes {
        change(for_file(file), &(start.clone() + &end), start.len(), 0, mark);
    }
}

/// Colors go by nothing behind their end, and an edit moves what that is.
#[test]
fn the_end_of_the_colors_moves() {
    let language = for_file("a.js");
    let line = |end: usize, start: &str, piece: &str, mark: &str| {
        let words = "a ".repeat((end - 602 - start.len()) / 2);
        words + start + &piece.repeat(300) + mark + &" c".repeat(9_000)
    };
    // The slash at the end makes a pattern of what is behind the first one, and a comma no element of what is in front.
    for (start, piece, mark) in [("= /", "b ", "/"), ("= <a", "  ", ",")] {
        for shift in [2, 9_000] {
            let text = "a ".repeat(shift / 2);
            change(language, &line(COLORED + 1, start, piece, mark), 100_000, shift, "");
            change(language, &line(COLORED + 301 - shift, start, piece, mark), 100_000, 0, &text);
        }
    }
}
