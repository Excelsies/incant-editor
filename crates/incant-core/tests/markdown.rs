use incant_core::markdown::{BlockKind, IMAGE, LINK, MAX_BYTES, MAX_DEPTH, Markdown};
use incant_core::text::Text;
use std::time::{Duration, Instant};

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

const PIECES: [&str; 72] = [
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

fn blocks(source: &str) -> Markdown {
    Markdown::read(&Text::new(source), 0..usize::MAX).unwrap()
}

/// Everything a host relies on when it walks the blocks.
fn check(read: &Markdown, lines: usize, source: &str) {
    let mut open: Vec<(u32, u32)> = Vec::new();
    let mut before = (0, 0);
    for block in &read.blocks {
        let depth = block.depth as usize;
        assert!(depth <= open.len() && depth <= MAX_DEPTH, "a block has nothing around it: {source:?}");
        open.truncate(depth);
        assert!(block.first <= block.last && (block.last as usize) < lines, "{block:?} {source:?}");
        assert!(block.first >= before.0, "blocks are out of order: {source:?}");
        if let Some(&(first, last)) = open.last() {
            assert!(first <= block.first && block.last <= last, "{block:?} is not inside {first}-{last}: {source:?}");
        }
        before = (block.first, block.last);
        if matches!(block.kind, BlockKind::Quote | BlockKind::Item { .. }) {
            open.push(before);
        }
        let runs = match block.kind {
            BlockKind::Paragraph | BlockKind::Heading(_) | BlockKind::Image => vec![block.parts],
            BlockKind::Table { columns } => {
                assert!(!columns.range().is_empty());
                let rows = &read.rows[block.parts.range()];
                assert!(rows.iter().all(|row| row.range().len() <= columns.range().len()));
                rows.iter().flat_map(|row| read.cells[row.range()].iter().copied()).collect()
            }
            BlockKind::Code { line, .. } | BlockKind::FrontMatter { line, .. } => {
                let code = &read.lines[block.parts.range()];
                assert!(line as usize + code.len() <= block.last as usize + 1, "{block:?} {source:?}");
                for line in code {
                    let text = read.text_of(line.text);
                    let mut at = 0;
                    for token in &read.tokens[line.tokens.range()] {
                        assert!(token.start >= at && token.end > token.start, "{source:?}");
                        assert!(text.get(token.start as usize..token.end as usize).is_some(), "{source:?}");
                        at = token.end;
                    }
                }
                continue;
            }
            _ => continue,
        };
        for run in runs.iter().flat_map(|span| &read.runs[span.range()]) {
            assert!(!read.text_of(run.text).is_empty() || run.style & IMAGE != 0, "an empty run: {source:?}");
            assert!(run.style & LINK == 0 || (run.link as usize) < read.targets.len());
            assert!(run.style & IMAGE == 0 || (run.image as usize) < read.targets.len());
        }
    }
}

#[test]
fn any_text_gives_blocks_in_order() {
    let mut random = Random(4242);
    for _ in 0..60_000 {
        let source: String = (0..random.below(40)).map(|_| PIECES[random.below(PIECES.len())]).collect();
        let text = Text::new(&source);
        let whole = blocks(&source);
        check(&whole, text.line_count(), &source);
        // Part of the lines gives the same blocks as all of them do.
        let first = random.below(text.line_count());
        let end = first + random.below(6);
        let part = Markdown::read(&text, first..end).unwrap();
        check(&part, text.line_count(), &source);
        let shown = |b: &&incant_core::markdown::Block| (b.first as usize) < end && b.last as usize >= first;
        let describe = |read: &Markdown, b: &incant_core::markdown::Block| {
            let runs = match b.kind {
                BlockKind::Paragraph | BlockKind::Heading(_) | BlockKind::Image => &read.runs[b.parts.range()],
                _ => &[],
            };
            let texts: Vec<_> = runs.iter().map(|r| (r.style, read.text_of(r.text).to_owned())).collect();
            let kind = match b.kind {
                BlockKind::Code { language, line } => format!("{} {line}", read.text_of(language)),
                BlockKind::Table { columns } => format!("{:?}", &read.columns[columns.range()]),
                kind => format!("{kind:?}"),
            };
            (b.depth, b.first, b.last, kind, b.parts.range().len(), texts)
        };
        let expected: Vec<_> = whole.blocks.iter().filter(shown).map(|b| describe(&whole, b)).collect();
        let found: Vec<_> = part.blocks.iter().map(|b| describe(&part, b)).collect();
        assert_eq!(found, expected, "lines {first}..{end} of {source:?}");
    }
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
        "> - > a\n\n",
    ];
    let mut slow = Vec::new();
    let mut time = |name: &str, source: String| {
        let text = Text::new(&source);
        let start = Instant::now();
        let read = Markdown::read(&text, 0..usize::MAX).unwrap();
        let took = start.elapsed();
        check(&read, text.line_count(), "");
        if took > Duration::from_secs(3) {
            slow.push((name.to_owned(), took));
        }
    };
    let size = 1 << 19;
    for piece in repeated {
        let many = piece.repeat(size / piece.len());
        time(piece, many.clone());
        // The same in a list and a quote, with a link definition, and with something that closes at the very end.
        time(&format!("ends {piece}"), format!("[a]: b\n\n- > {many}*_~`\"')]>|-->"));
    }
    for (open, close) in
        [("[", "]"), ("![", "](a)"), ("*", "*"), ("**a ", " a**"), ("(", ")"), ("~~a ", " a~~"), ("[", "](a)")]
    {
        let half = size / (open.len() + close.len());
        time(&format!("nested {open}"), open.repeat(half) + "x" + &close.repeat(half));
        time(&format!("target {open}"), format!("[a]({}x{})", open.repeat(half), close.repeat(half)));
    }
    let ticks: String = (1..1400).map(|n| "`".repeat(n) + "a").collect();
    time("ticks of every length", ticks);
    for language in ["html", "css", "js", "yaml", "md", "diff", "kt", "sql"] {
        for piece in ["a:", "#a", "<script>", "<a ", "[", "(", "{", "'", "\"", "/*", "&a", "`", "${"] {
            let line = piece.repeat(size / 8 / piece.len()) + "\n";
            time(&format!("{language} {piece}"), format!("```{language}\n{}", line.repeat(8)));
        }
        let lines = "a: '\" /* {\n".repeat(size / 12);
        time(&format!("{language} lines"), format!("```{language}\n{lines}"));
    }
    assert!(slow.is_empty(), "{slow:?}");
}

#[test]
fn line_breaks_of_any_kind_read_the_same() {
    let source = "# a\n\nb  \nc\\\nd\n===\n\n```\nx\n```\n| a |\n| - |\n";
    let texts = |source: &str| {
        let read = blocks(source);
        let kinds: Vec<_> = read.blocks.iter().map(|b| (b.first, b.last, b.parts)).collect();
        (kinds, read.text)
    };
    let (kinds, text) = texts(source);
    assert_eq!((kinds.len(), text.as_str()), (4, "ab\nc\ndxa"));
    assert_eq!(texts(&source.replace('\n', "\r\n")), (kinds, text));
}

#[test]
fn very_long_text_is_one_plain_run() {
    let read = blocks(&"*a* ".repeat(1 << 20));
    assert_eq!(read.runs.len(), (2 << 20) - 1, "text at the limit has styles");
    let read = blocks(&"*a* ".repeat((1 << 20) + 1));
    assert_eq!((read.runs.len(), read.runs[0].style), (1, 0));
}

/// A target used many times is given once, so an answer stays in proportion to the text.
#[test]
fn a_shared_target_is_given_once() {
    let target = "x".repeat(100_000);
    let read = blocks(&format!("{}\n\n[a]: {target}\n[b]: unused\n", "[a] ".repeat(1000)));
    assert_eq!(read.targets, [target]);
    let row = format!("|{}\n", "a|".repeat(1000));
    let read = blocks(&format!("{row}|{}\n{}", "-|".repeat(1000), "b\n".repeat(1000)));
    assert_eq!((read.rows.len(), read.cells.len()), (1001, 2000));
}

#[test]
fn deep_and_long_text_has_limits() {
    let read = blocks(&format!("{}a", "> ".repeat(MAX_DEPTH + 2)));
    assert_eq!(read.blocks.len(), MAX_DEPTH + 1);
    assert_eq!(read.text_of(read.runs[0].text), "> > a");
    assert!(Markdown::read(&Text::new(&"a".repeat(MAX_BYTES)), 0..1).is_some());
    assert!(Markdown::read(&Text::new(&"a".repeat(MAX_BYTES + 1)), 0..1).is_none());
}
