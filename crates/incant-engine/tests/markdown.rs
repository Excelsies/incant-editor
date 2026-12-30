//! Asks the real program for the blocks of Markdown documents. INCANT_ENGINE names another program to hold to the
//! same behavior.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const TOKENS: [&str; 14] = [
    "Comment",
    "String",
    "Escape",
    "Number",
    "Keyword",
    "Type",
    "Function",
    "Constant",
    "Name",
    "Property",
    "Annotation",
    "Directive",
    "Operator",
    "Punctuation",
];

struct Host {
    child: Child,
    input: Option<ChildStdin>,
    output: ChildStdout,
}

struct Reply(Vec<u8>, usize);

impl Reply {
    fn byte(&mut self) -> u8 {
        self.1 += 1;
        self.0[self.1 - 1]
    }

    fn number(&mut self) -> usize {
        self.1 += 4;
        u32::from_le_bytes(self.0[self.1 - 4..self.1].try_into().unwrap()) as usize
    }

    fn text(&mut self) -> String {
        let length = self.number();
        self.1 += length;
        String::from_utf8(self.0[self.1 - length..self.1].to_vec()).unwrap()
    }

    /// Targets come last, so their numbers stand in for them until then.
    fn runs(&mut self) -> String {
        let mut out = String::new();
        for _ in 0..self.number() {
            let (style, text) = (self.byte(), self.text().replace('\n', "⏎"));
            let names = ["strong", "emphasis", "strike", "code", "link", "image", "html"];
            let mut styles = Vec::new();
            // Styles without a target come first, in the order the expected results have them.
            for bit in [0, 3, 1, 2, 6].into_iter().filter(|bit| style >> bit & 1 == 1) {
                styles.push(names[bit].to_owned());
            }
            for bit in [4, 5].into_iter().filter(|bit| style >> bit & 1 == 1) {
                styles.push(format!("{} \u{1}{}\u{1}", names[bit], self.number()));
            }
            if style >> 7 == 1 {
                styles.push(format!("footnote {} from {}", self.number(), self.number()));
            }
            assert!(!text.is_empty() || style & 32 != 0, "an empty run");
            out += &if style == 0 { text } else { format!("⟦{}|{text}⟧", styles.join(" ")) };
        }
        out
    }

    /// The blocks as the conformance file writes them, asked for with `options`.
    fn blocks(mut self, options: u8) -> Vec<String> {
        assert_eq!(self.byte(), 7, "{}", String::from_utf8_lossy(&self.0));
        let mut out = Vec::new();
        for _ in 0..self.number() {
            let (kind, depth) = (self.byte(), self.byte() as usize);
            let indent = "  ".repeat(depth);
            let head = format!("{indent}{}-{}", self.number(), self.number());
            let mut more = Vec::new();
            let what = match kind {
                0 => format!("paragraph | {}", self.runs()),
                1 => format!("heading {} | {}", self.byte(), self.runs()),
                2 => "quote".to_owned(),
                3 => {
                    let (numbered, number) = (self.byte(), self.number());
                    let mark = if numbered == 1 { format!("number {number}") } else { "bullet".to_owned() };
                    mark + ["", " open", " done"][self.byte() as usize]
                }
                4 | 8 => {
                    let (language, line) = (self.text(), self.number());
                    for _ in 0..self.number() {
                        let text = self.text();
                        more.push(format!("{indent}> {text}"));
                        for _ in 0..self.number() {
                            let (start, end, kind) = (self.number(), self.number(), self.byte() as usize);
                            if kind < 12 {
                                more.push(format!("{indent}{} {}", TOKENS[kind], &text[start..end]));
                            }
                        }
                    }
                    format!("{} from {line} | {language}", if kind == 4 { "code" } else { "front matter" })
                }
                5 => {
                    let aligns = ["none", "left", "center", "right"];
                    let columns: Vec<_> = (0..self.number()).map(|_| aligns[self.byte() as usize]).collect();
                    for _ in 0..self.number() {
                        let cells: Vec<_> = (0..self.number()).map(|_| self.runs()).collect();
                        assert!(cells.len() <= columns.len(), "a row has more cells than there are columns");
                        more.push(format!("{indent}| {}", cells.join(" | ")));
                    }
                    format!("table {}", columns.join(" "))
                }
                6 => "rule".to_owned(),
                7 => format!("image | {}", self.runs()),
                9 => format!("footnote {} | {}", self.number(), self.text()),
                10 => format!("alert {}", ["note", "tip", "important", "warning", "caution"][self.byte() as usize]),
                _ => panic!("no such kind of block: {kind}"),
            };
            out.push(format!("{head} {what}"));
            out.append(&mut more);
        }
        let mut targets: Vec<_> = (0..self.number()).map(|_| self.text()).collect();
        if options == 1 {
            let titles: Vec<_> = (0..self.number()).map(|_| (self.number(), self.text())).collect();
            assert!(titles.is_sorted_by(|one, next| one.0 < next.0), "titles are out of order");
            titles.iter().for_each(|(target, title)| targets[*target] += &format!(" \"{title}\"").replace('\n', "⏎"));
        }
        assert_eq!(self.1, self.0.len(), "bytes are left over");
        let target = |(i, part): (usize, &str)| match i % 2 {
            0 => part.to_owned(),
            _ => targets[part.parse::<usize>().unwrap()].clone(),
        };
        out.iter().map(|line| line.split('\u{1}').enumerate().map(target).collect()).collect()
    }
}

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_le_bytes()
}

fn text(value: &str) -> Vec<u8> {
    [&number(value.len())[..], value.as_bytes()].concat()
}

impl Host {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
        // As docs/protocol.md asks of a host.
        let release = "glibc.malloc.mmap_threshold=131072:glibc.malloc.trim_threshold=131072:glibc.malloc.arena_max=1";
        command.env("GLIBC_TUNABLES", release);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take(), child.stdout.take().unwrap());
        Self { child, input, output }
    }

    fn ask(&mut self, operation: u8, document: usize, fields: &[&[u8]]) -> Reply {
        let body = [&number(7)[..], &[operation], &number(document), &fields.concat()].concat();
        self.input.as_mut().unwrap().write_all(&[&number(body.len())[..], &body].concat()).unwrap();
        loop {
            let mut length = [0; 4];
            self.output.read_exact(&mut length).unwrap();
            let mut body = vec![0; u32::from_le_bytes(length) as usize];
            self.output.read_exact(&mut body).unwrap();
            let mut reply = Reply(body, 0);
            if reply.number() == 7 {
                return reply;
            }
        }
    }

    fn open(&mut self, document: usize, name: &str, content: &str) {
        assert_eq!(self.ask(1, document, &[&text(name), &text(content)]).byte(), 1);
    }

    /// KiB in use: at the moment (`VmRSS`), or the most so far (`VmHWM`).
    #[cfg(target_os = "linux")]
    fn memory(&self, which: &str) -> usize {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.child.id())).unwrap();
        let line = status.lines().find(|l| l.starts_with(which)).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    }

    fn blocks(&mut self, document: usize, first: usize, count: usize) -> Vec<String> {
        let reply = self.ask(24, document, &[&number(first), &number(count)]);
        // The same as options without the one that is known.
        assert!(reply.0 == self.ask(24, document, &[&number(first), &number(count), &[0xFE]]).0);
        reply.blocks(0)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.input = None;
        assert!(self.child.wait().unwrap().success(), "the engine ends cleanly when its input closes");
    }
}

/// The cases are data, so that any implementation of the engine can be held to them.
#[test]
fn conformance() {
    let data = include_str!("../../../conformance/markdown.txt");
    let mut host = Host::start();
    let mut failed = Vec::new();
    let cases: Vec<_> = data.split("\n=== ").skip(1).collect();
    for (i, case) in cases.iter().enumerate() {
        let (title, body) = case.split_once('\n').unwrap();
        let (source, expected) = body.split_once("\n-->\n").unwrap();
        host.open(i, "a.md", source);
        let found = match title.strip_suffix(": options 1") {
            Some(_) => host.ask(24, i, &[&number(0), &number(usize::MAX), &[1]]).blocks(1),
            None => host.blocks(i, 0, usize::MAX),
        };
        let expected: Vec<_> = expected.trim_end_matches('\n').lines().collect();
        if found != expected {
            failed.push(format!("{title}\nexpected\n{}\nfound\n{}", expected.join("\n"), found.join("\n")));
        }
    }
    assert!(failed.is_empty(), "{} cases failed\n\n{}", failed.len(), failed.join("\n\n"));
    assert!(cases.len() >= 32, "only {} cases were found", cases.len());
}

#[test]
fn a_host_asks_for_the_lines_it_shows() {
    let mut host = Host::start();
    let source = "# A [x]\n\n- b\n- c\n\n  d\n\n```\ne\nf\n```\n\n[x]: y\n";
    host.open(1, "a.md", source);
    // A block is whole, comes with the ones around it, and links to what is defined outside the lines.
    assert_eq!(host.blocks(1, 0, 1), ["0-0 heading 1 | A ⟦link y|x⟧"]);
    assert_eq!(host.blocks(1, 5, 1), ["3-5 bullet", "  5-5 paragraph | d"]);
    assert_eq!(host.blocks(1, 9, 1), ["7-10 code from 8 | ", "> e", "> f"]);
    for (first, count) in [(1, 1), (0, 0), (6, 1), (50, 10)] {
        assert!(host.blocks(1, first, count).is_empty(), "{first} {count}");
    }
    // What follows the last line break is no line of the code.
    host.open(2, "a.md", "```\na\n");
    assert_eq!(host.blocks(2, 0, 9), ["0-1 code from 1 | ", "> a"]);
    // An edit shows in the next answer.
    host.ask(4, 1, &[&number(1), &number(2), &number(3)]);
    host.ask(5, 1, &[&text("Z")]);
    assert_eq!(host.blocks(1, 0, 1), ["0-0 heading 1 | Z ⟦link y|x⟧"]);
}

/// The document is large enough for what reading it takes to stand out from what opening it did.
#[cfg(target_os = "linux")]
#[test]
fn blocks_take_little_memory_and_leave_none_behind() {
    let part = "## Title\n\nSome *text* with a [link](a.md) and `code`.\n\n- one\n- two\n\n```js\nlet a = 1;\n```\n\n";
    // The block of code at the end is not asked for at first, and must not be held then.
    let source =
        part.repeat((4 << 20) / part.len()) + "```\n" + &part.repeat((4 << 20) / part.len()).replace("```", "");
    let (lines, kib) = (source.lines().count(), source.len() / 1024);
    let mut host = Host::start();
    host.open(1, "a.md", &source);
    host.ask(3, 1, &[&number(0), &number(60)]);
    let open = host.memory("VmRSS");
    // The peak of opening is over the limit for a few blocks, so it is cleared first.
    std::fs::write(format!("/proc/{}/clear_refs", host.child.id()), "5").unwrap();
    assert!(host.blocks(1, lines / 4, 60).len() > 30);
    let peak = host.memory("VmHWM");
    assert!(peak < open + 1024, "{open} KiB before a few blocks, {peak} at most");
    host.ask(24, 1, &[&number(0), &number(lines)]);
    host.ask(3, 1, &[&number(0), &number(60)]);
    let (peak, after) = (host.memory("VmHWM"), host.memory("VmRSS"));
    assert!(peak < open + kib * 8, "{open} KiB before all blocks of {kib} KiB, {peak} at most");
    assert!(after < open + 1024, "{open} KiB before all blocks, {after} after");
}

#[test]
fn only_markdown_has_blocks() {
    let mut host = Host::start();
    host.open(1, "a.rs", "fn a() {}\n");
    let mut reply = host.ask(24, 1, &[&number(0), &number(9)]);
    assert_eq!((reply.byte(), reply.text().as_str()), (0, "this document is not Markdown"));
    let mut reply = host.ask(24, 1, &[&number(0)]);
    assert_eq!((reply.byte(), reply.text().as_str()), (0, "the request ends early"));
}
