use incant_core::markdown::{Block, BlockKind, Content, FOOTNOTE, IMAGE, LINK, MAX_BYTES, MAX_DEPTH, Markdown};
use incant_core::syntax::Kind;
use incant_core::text::Text;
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

const PIECES: [&str; 84] = [
    "\n",
    "\n",
    "\n",
    "\n\n",
    " ",
    "  ",
    "    ",
    "\t",
    "\r",
    "a",
    "word",
    "é",
    "日",
    "\u{301}",
    "🙂",
    "#",
    "## ",
    "> ",
    ">",
    "- ",
    "* ",
    "+ ",
    "1. ",
    "12) ",
    "- [ ] ",
    "[x] ",
    "```",
    "```js\n",
    "~~~",
    "~~~html\n",
    "`",
    "``",
    "*",
    "**",
    "***",
    "_",
    "__",
    "~",
    "~~",
    "[",
    "]",
    "![",
    "](",
    "(",
    ")",
    "[a]",
    "[a]: ",
    "[^a]",
    "[^A]",
    "[^a]: ",
    "[^b]:",
    "[!NOTE]",
    "> [!tip]\n",
    " \"t\"",
    "[a](b \"t\")",
    "[b]",
    "[b]: c 't'\n",
    "^",
    "~~~md\n",
    "<u>",
    "<",
    ">",
    "<div>",
    "<!--",
    "-->",
    "<br>",
    "<script>",
    "http://",
    "www.",
    "a.b",
    "@",
    "://",
    "|",
    "|-|-|",
    "---",
    "===",
    "\\",
    "\\|",
    "&amp;",
    "&#x41;",
    "&",
    "\"",
    "'",
    ":",
];

/// The blocks with a line in `lines` and what is in each, and where their links lead.
type Whole = (Vec<(Block, Content)>, Vec<String>);

/// With footnotes and the like, also the titles of links and which footnotes the runs name.
type More = (Whole, Vec<(u32, String)>, Vec<(u32, u32)>);

fn read_more(text: &Text, lines: Range<usize>, extras: bool) -> More {
    let mut read = Markdown::read(text, lines, extras).unwrap();
    let count = read.blocks.len();
    let content = |i: usize| {
        let mut content = Content::default();
        read.content(i, &mut content);
        (read.blocks[i], content)
    };
    let blocks: Vec<_> = (0..count).map(content).collect();
    let runs = blocks.iter().flat_map(|(_, content)| &content.runs);
    let notes = runs.filter(|run| run.style & FOOTNOTE != 0).map(|run| read.footnote(run)).collect();
    let titles = read.targets.titles().map(|(target, title)| (target, title.to_owned())).collect();
    ((blocks, read.targets.iter().map(str::to_owned).collect()), titles, notes)
}

fn read(text: &Text, lines: Range<usize>) -> Whole {
    read_more(text, lines, false).0
}

fn blocks(source: &str) -> Whole {
    read(&Text::new(source), 0..usize::MAX)
}

/// Everything a host relies on when it walks the blocks.
fn check(block: &Block, content: &Content, targets: &[String], lines: usize, open: &mut Vec<Block>) {
    let depth = block.depth as usize;
    assert!(depth <= open.len() && depth <= MAX_DEPTH, "a block has nothing around it");
    open.truncate(depth);
    assert!(block.first <= block.last && (block.last as usize) < lines, "{block:?}");
    if let Some(around) = open.last() {
        assert!(around.first <= block.first && block.last <= around.last, "{block:?} is not inside {around:?}");
    }
    let holds =
        matches!(block.kind, BlockKind::Quote | BlockKind::Alert(_) | BlockKind::Footnote(_) | BlockKind::Item { .. });
    if holds {
        open.push(*block);
    }
    if let BlockKind::Code(line) | BlockKind::FrontMatter(line) = block.kind {
        assert!(line as usize + content.lines.len() <= block.last as usize + 1, "{block:?}");
    }
    assert_eq!(block.kind == BlockKind::Table, !content.columns.is_empty());
    assert!(content.rows.iter().all(|row| row.range().len() <= content.columns.len()));
    for line in &content.lines {
        let (text, mut at) = (content.text_of(line.text), 0);
        for token in &content.tokens[line.tokens.range()] {
            assert!(token.start >= at && token.end > token.start);
            assert!(text.get(token.start as usize..token.end as usize).is_some());
            at = token.end;
        }
    }
    for run in &content.runs {
        assert!(!content.text_of(run.text).is_empty() || run.style & IMAGE != 0, "an empty run");
        assert!(run.style & LINK == 0 || (run.link as usize) < targets.len());
        assert!(run.style & IMAGE == 0 || (run.image as usize) < targets.len());
    }
}

fn describe((b, c): &(Block, Content)) -> impl PartialEq + std::fmt::Debug + use<> {
    let runs: Vec<_> = c.runs.iter().map(|r| (r.style, r.text)).collect();
    (b.depth, b.first, b.last, b.kind, c.text.clone(), runs, (c.rows.len(), c.tokens.len()))
}

fn check_all(read: &Whole, lines: usize) {
    let (mut open, mut first) = (Vec::new(), 0);
    for (block, content) in &read.0 {
        assert!(block.first >= first, "blocks are out of order");
        first = block.first;
        check(block, content, &read.1, lines, &mut open);
    }
}

#[test]
fn any_text_gives_blocks_in_order() {
    let mut random = Random(4242);
    let (mut all_titles, mut all_notes) = (0, 0);
    for _ in 0..60_000 {
        let source: String = (0..random.below(40)).map(|_| PIECES[random.below(PIECES.len())]).collect();
        let text = Text::new(&source);
        let lines = text.line_count();
        let first = random.below(lines);
        let end = first + random.below(6);
        let mut plain = Vec::new();
        let compare = || {
            for extras in [false, true] {
                let (whole, titles, notes) = read_more(&text, 0..usize::MAX, extras);
                check_all(&whole, lines);
                // Part of the lines gives the same blocks as all of them do.
                let (part, ..) = read_more(&text, first..end, extras);
                check_all(&part, lines);
                let shown = |(b, _): &&(Block, Content)| (b.first as usize) < end && b.last as usize >= first;
                let expected: Vec<_> = whole.0.iter().filter(shown).map(describe).collect();
                assert_eq!(part.0.iter().map(describe).collect::<Vec<_>>(), expected);
                assert!(titles.is_sorted_by(|a, b| a.0 < b.0) && titles.iter().all(|t| !t.1.is_empty()));
                assert!(titles.last().is_none_or(|(target, _)| (*target as usize) < whole.1.len()));
                let named = |(number, line): &(u32, u32)| {
                    whole.0.iter().any(|(b, _)| b.first == *line && b.kind == BlockKind::Footnote(*number))
                };
                assert!(notes.iter().all(named), "a footnote that is not there");
                (all_titles, all_notes) = (all_titles + titles.len(), all_notes + notes.len());
                if !extras {
                    assert!(titles.is_empty() && notes.is_empty());
                    plain = whole.0.iter().map(describe).collect();
                } else if ["[^", "[!", "~~~md"].iter().all(|mark| !source.contains(mark)) {
                    // Text without any of it reads as it does for a host that does not ask.
                    assert!(whole.0.iter().map(describe).eq(plain.drain(..)));
                }
            }
        };
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(compare));
        assert!(done.is_ok(), "lines {first}..{end} of {source:?}");
    }
    assert!(all_titles > 500 && all_notes > 500, "only {all_titles} titles and {all_notes} footnotes");
}

/// Input made to be slow. Each of these takes far more than the limit when some part of it is read again and again.
#[test]
fn hostile_text_takes_time_in_proportion_to_its_length() {
    let repeated = [
        "[",
        "]",
        "![",
        "[a](",
        "[a](b",
        "[a](<b",
        "[a](b \"",
        "[a](b 'c",
        "[a](b (",
        "[a](b)",
        "![[a](b)",
        "[[a](b)",
        "*",
        "_",
        "*a ",
        "a*",
        "*a_",
        "a**b",
        "*a **a ",
        "~a ",
        "~~a ~",
        "**x* ",
        "`",
        "a``b```c`",
        "<",
        "<a ",
        "<a b=\"",
        "<a b='",
        "<!--",
        "<?",
        "<!X",
        "<![CDATA[",
        "<a:",
        "<a@",
        "&",
        "&a",
        "&#",
        "\\",
        "http://",
        "http://a.b)",
        "www.",
        "www.a_",
        "www.a.b_",
        "a@",
        "a.b@",
        "a@b.",
        "@a.",
        "|",
        "a|",
        "\\|",
        "> ",
        ">",
        "- ",
        "1. ",
        "#",
        "# \n",
        "-\n",
        "- a\n",
        "> a\n\n",
        "\n",
        "    a\n",
        "\t",
        "    ",
        "```\n",
        "```js\n",
        "~~~\na\n",
        "a\n---\n",
        "a\n===\n",
        "|a|\n|-|\n",
        "|-|\n",
        "| - ",
        "[a]: b\n",
        "[a]: b\n===\n",
        "[a]: b \"\n",
        "[a]: b\n\"c\n",
        "[a]:\n",
        "[a][",
        "[a][b]",
        "[a",
        "a](",
        "<div>\n",
        "<b>\n",
        "<script>\n",
        "<!--\n",
        "a  \n",
        "a\\\n",
        "---\n",
        "é",
        "日*",
        "- [ ] a\n",
        "- - a\n\n",
        "[^a]: b\n",
        "[^a]: b\n\n    c\n",
        "[^a]:",
        "[^a]",
        "[^",
        "![^a]",
        "[^a[",
        "[^a*b",
        "> [!NOTE]\n",
        "> [!NOTE]\n\n",
        "[!NOTE]",
        "[a](b \"c\")",
        "[a]: b \"c\"\n",
        "> - > a\n\n",
    ];
    let time = |name: &str, source: String| {
        clock::within(
            name,
            3000,
            || Text::new(&source),
            |text| {
                let mut read = Markdown::read(text, 0..usize::MAX, true).unwrap();
                let mut content = Content::default();
                (0..read.blocks.len()).for_each(|i| read.content(i, &mut content));
            },
        );
    };
    let size = 1 << 19;
    for piece in repeated {
        let many = piece.repeat(size / piece.len());
        time(piece, many.clone());
        // The same inside a line of a list and a quote, with a link definition, and with something that closes at the
        // very end.
        time(&format!("ends {piece}"), format!("[a]: b\n[^a]: b\n\n- > x {many}*_~`\"')]>|"));
    }
    for (open, close) in
        [("[", "]"), ("![", "](a)"), ("*", "*"), ("**a ", " a**"), ("(", ")"), ("~~a ", " a~~"), ("[", "](a)")]
    {
        let half = size / (open.len() + close.len());
        time(&format!("nested {open}"), open.repeat(half) + "x" + &close.repeat(half));
        time(&format!("defined {open}"), format!("[a]: b\n\n{}x{}", open.repeat(half), close.repeat(half)));
        time(&format!("target {open}"), format!("[a]({}x{})", open.repeat(half), close.repeat(half)));
    }
    let ticks: String = (1..1400).map(|n| "`".repeat(n) + "a").collect();
    time("ticks of every length", ticks);
    for language in ["html", "css", "js", "yaml", "md", "diff", "kt", "sql"] {
        for piece in ["a:", "(a:", "#a", "<script>", "<a ", "[", "(", "{", "'", "\"", "/*", "&a", "`", "${"] {
            time(&format!("{language} {piece}"), format!("```{language}\n{}", piece.repeat(size / piece.len())));
            let line = piece.repeat(20_000 / piece.len()) + "\n";
            time(&format!("{language} lines of {piece}"), format!("```{language}\n{}", line.repeat(size / 20_000)));
        }
        let lines = "a: '\" /* {\n".repeat(size / 12);
        time(&format!("{language} lines"), format!("```{language}\n{lines}"));
    }
}

#[test]
fn a_long_line_of_code_is_colored_in_part() {
    let text = Text::new(&format!("```js\n{}\n```", "1 ".repeat(600_000)));
    for (extras, colored) in [(false, 2_000), (true, 512 * 1024)] {
        let mut content = Content::default();
        Markdown::read(&text, 0..usize::MAX, extras).unwrap().content(0, &mut content);
        assert_eq!((content.tokens.len(), content.text.len()), (colored, "JavaScript".len() + 1_200_000));
    }
}

#[test]
fn a_keyword_in_a_line_of_code_over_8_kib_is_one_wherever_it_stands() {
    for (bytes, kind) in [(8 * 1024, Kind::Name), (8 * 1024 + 1, Kind::Keyword)] {
        let all = blocks(&format!("```ts\ntype = {}\n```\n", "a".repeat(bytes - 7)));
        assert_eq!(all.0[0].1.tokens[0].kind, kind, "a line of {bytes} bytes");
    }
}

#[test]
fn line_breaks_of_any_kind_read_the_same() {
    let source = "# a\n\nb  \nc\\\nd\n===\n\n```\nx\n```\n| a |\n| - |\n";
    let texts = |source: &str| -> Vec<_> {
        blocks(source).0.into_iter().map(|(b, content)| (b.first, b.last, content.text)).collect()
    };
    let expected = [(0, 0, "a"), (2, 5, "b\nc\nd"), (7, 9, "x"), (10, 11, "a")];
    let expected: Vec<_> = expected.into_iter().map(|(first, last, text)| (first, last, text.to_owned())).collect();
    assert_eq!(texts(source), expected);
    assert_eq!(texts(&source.replace('\n', "\r\n")), expected);
}

#[test]
fn very_long_text_is_one_plain_run() {
    let runs = |count: usize| blocks(&"*a* ".repeat(count)).0.remove(0).1.runs;
    assert_eq!(runs(1 << 20).len(), (2 << 20) - 1, "text at the limit has styles");
    let long = runs((1 << 20) + 1);
    assert_eq!((long.len(), long[0].style), (1, 0));
}

/// A target used many times is given once, and empty cells are left out, so an answer stays in proportion to the text.
#[test]
fn an_answer_does_not_repeat_the_text() {
    let target = "x".repeat(100_000);
    let (_, targets) = blocks(&format!("{}\n\n[a]: {target}\n[b]: unused\n", "[a] ".repeat(1000)));
    assert_eq!(targets, [target]);
    let row = format!("|{}\n", "a|".repeat(1000));
    let (read, _) = blocks(&format!("{row}|{}\n{}", "-|".repeat(1000), "b\n".repeat(1000)));
    assert_eq!((read[0].1.rows.len(), read[0].1.cells.len()), (1001, 2000));
}

#[test]
fn deep_and_long_text_has_limits() {
    let (read, _) = blocks(&format!("{}a", "> ".repeat(MAX_DEPTH + 2)));
    assert_eq!((read.len(), read[MAX_DEPTH].1.text.as_str()), (MAX_DEPTH + 1, "> > a"));
    let (read, _) = blocks(&format!("{}a", "- ".repeat(MAX_DEPTH + 2)));
    assert_eq!((read.len(), read[MAX_DEPTH].1.text.as_str()), (MAX_DEPTH + 1, "- - a"));
    let linked = |length: usize| blocks(&format!("[{0}]\n\n[{0}]: b", "a".repeat(length))).1.len();
    assert_eq!((linked(999), linked(1000)), (1, 0));
    let style = |ticks: usize| blocks(&format!("a {0}b{0}", "`".repeat(ticks))).0[0].1.runs.len();
    assert_eq!((style(64), style(65)), (2, 1));
    assert!(Markdown::read(&Text::new(&"a".repeat(MAX_BYTES)), 0..1, false).is_some());
    assert!(Markdown::read(&Text::new(&"a".repeat(MAX_BYTES + 1)), 0..1, true).is_none());
}
