use incant_core::brackets::{FAR_REACH, Pairing, Partner, REACH, bracket_at};
use incant_core::complete::complete;
use incant_core::document::{Document, LineEdit, Selection, Unit};
use incant_core::folds::folds;
use incant_core::marks::Mark;
use incant_core::navigation::name_at;
use incant_core::regex::{Matcher, Pattern};
use incant_core::replace::{ReplaceError, Search, find_pattern};
use incant_core::search::{Finding, find};
use incant_core::syntax::{COLORED, Highlighter, Language, fenced, for_file, languages};
use incant_core::text::Text;
use std::rc::Rc;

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

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

/// A pattern as a tree, for a matcher that simply tries everything in order.
enum Node {
    /// Characters it takes, in both cases when case does not matter.
    One(Takes),
    Start,
    End,
    Edge,
    Group(usize, Vec<Vec<Node>>),
    Repeat(Box<Node>, usize, usize, bool),
}

type Takes = fn(char) -> bool;

const ENDLESS: usize = usize::MAX;

fn grow(random: &mut Random, depth: usize, groups: &mut usize, written: &mut String) -> Vec<Vec<Node>> {
    let mut branches = Vec::new();
    for branch in 0..1 + random.below(3) / 2 {
        if branch > 0 {
            written.push('|');
        }
        let mut nodes = Vec::new();
        for _ in 0..random.below(4) {
            let from = written.len();
            let ones: [(&str, Takes); 8] = [
                ("a", |c| c == 'a'),
                ("b", |c| c == 'b'),
                ("é", |c| c == 'é'),
                (".", |_| true),
                ("[^a]", |c| c != 'a'),
                ("[b-é]", |c| ('b'..='é').contains(&c)),
                (r"\w", |c| c != ' '),
                (r"[\Wa]", |c| c == ' ' || c == 'a'),
            ];
            let node = match random.below(if depth > 0 { 14 } else { 11 }) {
                0 => {
                    written.push('^');
                    Node::Start
                }
                1 => {
                    written.push('$');
                    Node::End
                }
                2 => {
                    written.push_str(r"\b");
                    Node::Edge
                }
                i @ 3..11 => {
                    written.push_str(ones[i - 3].0);
                    Node::One(ones[i - 3].1)
                }
                _ => {
                    *groups += 1;
                    let number = *groups;
                    written.push('(');
                    if random.below(3) == 0 {
                        written.push_str(&format!("?<g{number}>"));
                    }
                    let inner = grow(random, depth - 1, groups, written);
                    written.push(')');
                    Node::Group(number, inner)
                }
            };
            let anchor = written[from..].starts_with(['^', '$']) || &written[from..] == r"\b";
            if anchor || random.below(2) == 0 {
                nodes.push(node);
                continue;
            }
            let (mark, min, max) = [
                ("*", 0, ENDLESS),
                ("+", 1, ENDLESS),
                ("?", 0, 1),
                ("{2}", 2, 2),
                ("{1,}", 1, ENDLESS),
                ("{1,3}", 1, 3),
            ][random.below(6)];
            let greedy = random.below(3) > 0;
            written.push_str(mark);
            written.push_str(if greedy { "" } else { "?" });
            nodes.push(Node::Repeat(Box::new(node), min, max, greedy));
        }
        branches.push(nodes);
    }
    branches
}

type Groups = Vec<Option<(usize, usize)>>;
type Then<'a> = &'a mut dyn FnMut(usize, &mut Groups) -> bool;

fn try_all(nodes: &[Node], text: &[char], at: usize, groups: &mut Groups, then: Then) -> bool {
    match nodes.split_first() {
        None => then(at, groups),
        Some((node, rest)) => try_one(node, text, at, groups, &mut |at, groups| try_all(rest, text, at, groups, then)),
    }
}

fn try_one(node: &Node, text: &[char], at: usize, groups: &mut Groups, then: Then) -> bool {
    let word = |i: usize| text.get(i).is_some_and(|c| *c != ' ');
    match node {
        Node::One(takes) => at < text.len() && takes(text[at]) && then(at + 1, groups),
        Node::Start => at == 0 && then(at, groups),
        Node::End => at == text.len() && then(at, groups),
        Node::Edge => (at > 0 && word(at - 1)) != word(at) && then(at, groups),
        Node::Group(number, branches) => branches.iter().any(|branch| {
            let old = groups[*number];
            let found = try_all(branch, text, at, groups, &mut |end, groups| {
                let old = groups[*number].replace((at, end));
                let found = then(end, groups);
                if !found {
                    groups[*number] = old;
                }
                found
            });
            if !found {
                groups[*number] = old;
            }
            found
        }),
        Node::Repeat(node, min, max, greedy) => repeat(node, (*min, *max, *greedy), text, at, groups, then),
    }
}

fn repeat(
    node: &Node,
    (min, max, greedy): (usize, usize, bool),
    text: &[char],
    at: usize,
    groups: &mut Groups,
    then: Then,
) -> bool {
    let less = |n: usize| if n == ENDLESS { n } else { n.saturating_sub(1) };
    if min == 0 && !greedy && then(at, groups) {
        return true;
    }
    let more = max > 0
        && try_one(node, text, at, groups, &mut |end, groups| {
            // Going around a loop without reading anything leads nowhere new.
            !(min == 0 && max == ENDLESS && end == at)
                && repeat(node, (less(min), less(max), greedy), text, end, groups, then)
        });
    more || (min == 0 && greedy && then(at, groups))
}

#[test]
fn patterns_match_as_a_search_that_tries_everything() {
    let (mut matches, mut held, mut far) = (0, 0, 0);
    for seed in 1..=6000 {
        let mut random = Random(u64::wrapping_mul(seed, 0x9E37_79B9_7F4A_7C15));
        // Some patterns start with groups of nothing, so that those behind them have no digit.
        let mut groups = if seed % 3 == 0 { 9 } else { 0 };
        let mut written = "()".repeat(groups);
        let mut tree = grow(&mut random, 2, &mut groups, &mut written);
        if seed % 3 == 0 {
            tree[0].splice(0..0, (1..=9).map(|n| Node::Group(n, vec![Vec::new()])));
        }
        let chars: Vec<char> = (0..random.below(9)).map(|_| ['a', 'b', 'é', ' '][random.below(4)]).collect();
        let text: String = chars.iter().collect();
        let byte = |i: usize| chars[..i].iter().map(|c| c.len_utf8()).sum::<usize>();
        let whole = Node::Group(0, tree);
        let mut expected = None;
        for at in 0..=chars.len() {
            let mut found = vec![None; groups + 1];
            if try_one(&whole, &chars, at, &mut found, &mut |_, _| true) {
                expected = Some(found.iter().map(|g| g.map(|(from, to)| byte(from)..byte(to))).collect::<Vec<_>>());
                break;
            }
        }
        let pattern = Pattern::new(&written, true, false).unwrap_or_else(|e| panic!("{written}: {e:?}"));
        assert_eq!(pattern.groups(), groups);
        let is_named = |n: usize| written.contains(&format!("?<g{n}>"));
        assert!((1..=groups).all(|n| pattern.named(&format!("g{n}")) == is_named(n).then_some(n)));
        let mut matcher = Matcher::new(Rc::new(pattern), groups + 1, text.len());
        let found = matcher.search(&text, 0, text.len()).unwrap();
        // Any of the groups may be kept, in any order.
        let mut pattern = Pattern::new(&written, true, false).unwrap();
        let mut kept: Vec<usize> = (0..=groups).filter(|&n| n < 10 || is_named(n)).collect();
        let last = kept.len() - 1;
        (0..last).for_each(|i| kept.swap(i + 1, 1 + random.below(last)));
        kept.truncate(1 + random.below(10));
        pattern.keep(&kept);
        let mut chosen = Matcher::new(Rc::new(pattern), kept.len(), text.len());
        chosen.search(&text, 0, text.len()).unwrap();
        let all = expected.as_deref().unwrap_or(&[]);
        assert!(kept.iter().enumerate().all(|(i, &n)| chosen.group(i) == all.get(n).cloned().flatten()), "{written}");
        far += usize::from(kept.iter().any(|&n| all.get(n).is_some_and(|g| n > 9 && g.is_some())));
        let expected = expected.map(|groups| groups.into_iter().take(10).collect::<Vec<_>>());
        let found = found.map(|_| (0..(groups + 1).min(10)).map(|n| matcher.group(n)).collect::<Vec<_>>());
        assert_eq!(found, expected, "{written} in {text:?} (seed {seed})");
        matches += usize::from(found.is_some());
        held += usize::from(seed % 3 > 0 && found.is_some_and(|f| f[1..].iter().any(Option::is_some)));
    }
    assert!(matches > 2000 && held > 400 && far > 20, "only {matches} matched, {held} with groups, {far} past nine");
}

#[test]
fn names_are_looked_up_quickly() {
    // As many names as a pattern holds, and a new text full of them, of what looks like one and of ends that miss.
    let pattern: String = (0..900).map(|i| format!("(?<a{i:03}>)")).collect();
    let search = Search { pattern: &pattern, match_case: true, whole_words: false, regex: true };
    for new in ["${a899}", "${b", "${", "${a899", "${a899}$"] {
        let new = new.repeat((8 << 20) / new.len());
        let ready = || Document::open(b"x").unwrap();
        clock::within("replace", 1500, ready, |doc| _ = doc.replace_matches(search, &new, false, usize::MAX, 0));
    }
}

#[test]
fn finding_by_pattern_and_as_written_agree() {
    let text = Text::new(&"one two\r\nTwo three\ntwotwo É é two_\n".repeat(400));
    for (literal, pattern) in [("two", "two"), ("é", "é"), ("Two", "T[w]o"), ("o", "o"), ("E t", r"E\x20t")] {
        for options in 0..4 {
            let (match_case, whole_words) = (options & 1 != 0, options & 2 != 0);
            let search = Search { pattern, match_case, whole_words, regex: true };
            let expected = incant_core::search::find(&text, literal, match_case, whole_words, 5000);
            assert_eq!(find_pattern(&text, search, 5000).unwrap(), expected, "{literal} {options}");
        }
    }
    let every = Search { pattern: "o", match_case: true, whole_words: false, regex: true };
    assert_eq!(find_pattern(&text, every, 7).unwrap().len(), 7);
}

fn follow(highlighter: &mut Highlighter, doc: &Document, edits: Vec<LineEdit>) {
    if !edits.is_empty() {
        highlighter.edited(&edits);
        highlighter.advance(doc.text(), usize::MAX);
    }
}

fn written(doc: &Document) -> String {
    doc.file_pieces().collect()
}

#[test]
fn undo_takes_back_every_keystroke_and_replacement() {
    let keys = ["(", ")", "[", "]", "{", "}", "\"", "'", "`", "\n", "a", " ", "\\", "é", "/*"];
    let pieces = ["a", " ", "(", ")", "{", "}", "\"", "\n", "\r\n", "  ", "'", "/*", "*/", "é"];
    for seed in 1..=60 {
        let mut random = Random(u64::wrapping_mul(seed, 0xD134_2543_DE82_EF95));
        let original: String = (0..200).map(|_| random.pick(&pieces)).collect();
        let mut doc = Document::open(original.as_bytes()).unwrap();
        let name = random.pick(&["a.js", "a.py", "a.html", "a.yaml", "a.md", "a.rs", "a.txt"]);
        let mut highlighter = Highlighter::new(for_file(name), doc.text());
        highlighter.advance(doc.text(), usize::MAX);
        let mut now = 0;
        for _ in 0..200 {
            now += random.below(1500) as u64;
            let len = doc.text().len() + 1;
            if random.below(4) == 0 {
                let cursors: Vec<_> = (0..1 + random.below(5))
                    .map(|_| Selection { anchor: random.below(len), head: random.below(len) })
                    .map(|s| if s.anchor % 3 > 0 { Selection::cursor(s.head) } else { s })
                    .collect();
                doc.select(&cursors);
            }
            let edits = match random.below(12) {
                0 => doc.erase_backward(Unit::Character, now),
                1 => {
                    let pattern = random.pick(&["a|b", "^", "$", r"\(", "(a)(?<b>b)?", r"\n"]);
                    let search = Search { pattern, match_case: false, whole_words: false, regex: true };
                    let inside = random.below(2) == 0 && doc.selections().iter().any(|s| !s.is_empty());
                    doc.replace_matches(
                        search,
                        random.pick(&["", "a", "$1b", "${b}$1", "x\ny"]),
                        inside,
                        usize::MAX,
                        now,
                    )
                    .unwrap()
                }
                _ => doc.type_text(random.pick(&keys), &highlighter, usize::MAX, now).unwrap(),
            };
            follow(&mut highlighter, &doc, edits);
            for s in doc.selections() {
                assert!(doc.text().is_char_boundary(s.anchor) && doc.text().is_char_boundary(s.head));
            }
        }
        let (last, cursors) = (written(&doc), doc.selections().to_vec());
        let mut steps = 0;
        while !doc.undo().is_empty() {
            steps += 1;
        }
        assert_eq!(written(&doc), original, "seed {seed}");
        (0..steps).for_each(|_| assert!(!doc.redo().is_empty()));
        assert_eq!(written(&doc), last, "seed {seed}");
        assert_eq!(doc.selections().len(), cursors.len(), "seed {seed}");
    }
}

#[test]
fn code_typed_with_its_closing_marks_comes_out_as_typed() {
    let code = "go(a[1], \"x\", {b: 'c'}); f(() => { return `t`; });";
    let mut doc = Document::open(b"").unwrap();
    let mut highlighter = Highlighter::new(for_file("a.js"), doc.text());
    for (i, c) in code.char_indices() {
        let edits = doc.type_text(&code[i..i + c.len_utf8()], &highlighter, usize::MAX, i as u64).unwrap();
        follow(&mut highlighter, &doc, edits);
    }
    assert_eq!(written(&doc), code);
    doc.undo();
    assert_eq!(written(&doc), "");
}

/// With more cursors than this one key still answers in time, and those past a bound only get what was typed.
#[test]
fn partners_are_bounded() {
    let type_all = |source: &str, step: usize, keys: &[&str]| {
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let mut highlighter = Highlighter::new(for_file("a.js"), doc.text());
        highlighter.advance(doc.text(), usize::MAX);
        doc.select(&(1..=source.len() / step).map(|i| Selection::cursor(i * step - 1)).collect::<Vec<_>>());
        for key in keys {
            let edits = doc.type_text(key, &highlighter, usize::MAX, 0).unwrap();
            follow(&mut highlighter, &doc, edits);
        }
        written(&doc).matches(')').count()
    };
    let long = format!("{}\n", "a ".repeat(500)).repeat(100);
    let partners = type_all(&long, 1001, &["("]);
    assert!((30..50).contains(&partners), "{partners} partners");
    // The marks of 1,000 are remembered and stepped over.
    assert_eq!(type_all(&"\n".repeat(1500), 1, &["(", ")"]), 2000);
}

#[test]
fn typing_over_a_partner_after_a_pause_starts_a_new_step() {
    let mut doc = Document::open(b"").unwrap();
    let highlighter = Highlighter::new(for_file("a.js"), doc.text());
    doc.type_text("(", &highlighter, usize::MAX, 0).unwrap();
    doc.type_text(")", &highlighter, usize::MAX, 5000).unwrap();
    doc.type_text("a", &highlighter, usize::MAX, 5001).unwrap();
    doc.undo();
    assert_eq!(written(&doc), "()");
}

#[test]
fn brackets_agree_with_a_plain_count() {
    let pieces = ["(", ")", "{", "}", "[", "]", "a", "\n", "\n\n", " // ( {\n", "\"(\"", "\r\n", "é"];
    for seed in 1..=300 {
        let mut random = Random(u64::wrapping_mul(seed, 0x2545_F491_4F6C_DD1D));
        let source: String = (0..random.below(400)).map(|_| random.pick(&pieces)).collect();
        // Brackets that do not count are blanked out for the count.
        let plain = source.replace("// ( {", "//    ").replace("\"(\"", "\" \"");
        let text = Text::new(&source);
        let mut highlighter = Highlighter::new(for_file("a.js"), &text);
        highlighter.advance(&text, usize::MAX);
        for (at, open, close) in
            plain.bytes().enumerate().filter_map(|(at, b)| "([{".find(b as char).map(|i| (at, b, b")]}"[i])))
        {
            let mut depth = 0;
            let partner = plain.bytes().enumerate().skip(at).find(|&(_, b)| {
                depth += i32::from(b == open) - i32::from(b == close);
                depth == 0
            });
            let expected = partner.map_or(Partner::None, |(i, _)| Partner::At(i));
            assert_eq!(bracket_at(&text, &highlighter, at), Some((at, expected)), "{source:?} (seed {seed})");
            if let Some((end, _)) = partner {
                assert_eq!(bracket_at(&text, &highlighter, end), Some((end, Partner::At(at))), "{source:?}");
            }
        }
    }
}

#[test]
fn a_partner_is_found_at_any_distance() {
    let word = "[a] \"}\" /* { */ b ";
    let fill = |bytes: usize, size: usize| {
        let line = word.repeat(size.div_ceil(word.len())) + "\n";
        line.repeat(bytes / line.len())
    };
    let first = "{a} ".repeat(REACH);
    let (short, long, one) = (fill(3 * FAR_REACH, 20), fill(3 * FAR_REACH, 20_000), word.repeat(20_000));
    let blank = "\n".repeat(FAR_REACH);
    // A part ends between two brackets of a line, or between two lines with one each.
    let wide = format!("{{{}}}\n", "a ".repeat(2000)).repeat(3 * FAR_REACH / 4000);
    let steps = format!("{{{0}\n}}{0}\n", "a ".repeat(1100)).repeat(3 * FAR_REACH / 4400);
    for between in [&*short, &long, &one, &blank, &first, &wide, &steps, &format!("{short}{one}{blank}{long}{short}")] {
        for end in ["}", ""] {
            let source = format!("({{{between}\r\n é{end} [c]");
            let text = Text::new(&source);
            let mut colors = Highlighter::new(for_file("a.js"), &text);
            let last = source.len() - 5;
            for (at, partner) in [(1, last), (last, 1)] {
                let found = |partner| if end.is_empty() { Partner::None } else { Partner::At(partner) };
                let expected = (at == 1 || !end.is_empty()).then_some((at, found(partner)));
                let mut pairing = Pairing::new(at);
                let mut parts = 0;
                let given = loop {
                    if let Some(given) = pairing.advance(&text, &mut colors) {
                        break given;
                    }
                    parts += 1;
                    assert!(parts < 200, "{} bytes from {at}", source.len());
                };
                assert_eq!(given, expected, "{} bytes from {at}", source.len());
            }
        }
    }
    // Behind the last colors of a line nothing is known.
    let text = Text::new(&format!("{{\n[{}", "a ".repeat(COLORED)));
    let mut colors = Highlighter::new(for_file("a.js"), &text);
    for at in [0, 2, COLORED + 10] {
        let mut pairing = Pairing::new(at);
        let given = (0..200).find_map(|_| pairing.advance(&text, &mut colors)).unwrap();
        assert_eq!(given, (at < 3).then_some((at, Partner::Unknown)));
    }
}

#[test]
fn a_bracket_out_of_reach_is_not_called_single() {
    let known = |source: &str| {
        let text = Text::new(source);
        let mut highlighter = Highlighter::new(for_file("a.js"), &text);
        highlighter.advance(&text, usize::MAX);
        (text, highlighter)
    };
    let at = |source: &str, at: usize| {
        let (text, highlighter) = known(source);
        bracket_at(&text, &highlighter, at).map(|found| found.1)
    };
    let far = format!("{{{}}}", "{a}\n".repeat(REACH));
    assert_eq!((at(&far, 0), at(&far, far.len() - 1)), (Some(Partner::Unknown), Some(Partner::Unknown)));
    let long = format!("{{{}}}", "a".repeat(REACH * 9));
    assert_eq!((at(&long, 0), at(&long, long.len() - 1)), (Some(Partner::Unknown), Some(Partner::Unknown)));
    let long = format!("{{\n{}\n}}", "a".repeat(REACH * 9));
    assert_eq!((at(&long, 0), at(&long, long.len() - 1)), (Some(Partner::Unknown), Some(Partner::Unknown)));
    let blank = format!("{{{}", "\n".repeat(REACH));
    assert_eq!(at(&blank, 0), Some(Partner::Unknown));
    // Lines without the bracket cost little, so this one is found.
    let sparse = format!("{{\n{}}}", "some(words);\n".repeat(1500));
    assert_eq!(
        (at(&sparse, 0), at(&sparse, sparse.len() - 1)),
        (Some(Partner::At(sparse.len() - 1)), Some(Partner::At(0)))
    );
    // What is not colored yet is not guessed at.
    let text = Text::new("/*\n(\n*/");
    assert_eq!(bracket_at(&text, &Highlighter::new(for_file("a.js"), &text), 3), Some((3, Partner::Unknown)));
}

#[test]
fn folds_are_apart_or_inside_each_other() {
    let pieces = [
        "(", ")", "{", "}", "\n", "\n", "\n  ", "\n    ", "a", "/*", "*/", "import a", "<b>", "</b>", "# a", "- ",
        "\"", ": ",
    ];
    for seed in 1..=600 {
        let mut random = Random(u64::wrapping_mul(seed, 0xA076_1D64_78BD_642F));
        let source: String = (0..random.below(200)).map(|_| random.pick(&pieces)).collect();
        let text = Text::new(&source);
        let name = random.pick(&["a.js", "a.py", "a.html", "a.yaml", "a.md", "a.xml", "a.txt"]);
        let found = folds(&text, &Highlighter::new(for_file(name), &text));
        for (i, fold) in found.iter().enumerate() {
            assert!(fold.first < fold.last && fold.last < text.line_count(), "{source:?}");
            for later in &found[i + 1..] {
                let apart = later.first > fold.last || later.last <= fold.last;
                assert!(later.first > fold.first && apart, "{fold:?} {later:?} in {name} {source:?}");
            }
        }
    }
}

fn sections(source: &str) -> Vec<(usize, usize)> {
    let text = Text::new(source);
    let found = folds(&text, &Highlighter::new(for_file("a.md"), &text));
    found.iter().map(|fold| (fold.first, fold.last)).collect()
}

/// The conformance files have no bars in Markdown, as one stands for the caret there.
#[test]
fn a_table_is_no_heading() {
    assert_eq!(sections("| a |\n---\nb"), []);
    assert_eq!(sections("a | b\n---\nc"), [(0, 2)]);
    for rule in ["---|---", ":-- | --:", "|-|-|", ":-:"] {
        assert_eq!(sections(&format!("a | b\n{rule}\n---\nc")), [], "{rule}");
        assert_eq!(sections(&format!("a | b\n{rule}\nc | d\n---\ne")), [], "{rule}");
        assert_eq!(sections(&format!("a | b\n{rule}\n\nc\n---\nd")), [(3, 5)], "{rule}");
    }
    assert_eq!(sections("a\n- | b\n---\nc"), []);
    assert_eq!(sections("a\n|:|\n---\nc"), []);
    assert_eq!(sections("a\n:|:\n---\nc"), [(0, 3)]);
    assert_eq!(sections("a\nb-c | d: e\n---\nc"), [(0, 3)]);
}

#[test]
fn the_mark_of_an_item_alone_is_no_heading() {
    assert_eq!(sections("# Todo\n\n-\n-\n-\ntext\n"), [(0, 5)]);
    for mark in ["-", "*", "+", "1.", "12)"] {
        assert_eq!(sections(&format!("{mark}\n===\nz")), [], "{mark}");
        assert_eq!(sections(&format!("a\n\n{mark}\n---\nz")), [], "{mark}");
    }
    for text in ["--", "1", "a.", "1.)", "1234567890."] {
        assert_eq!(sections(&format!("{text}\n===\nz")), [(0, 2)], "{text}");
    }
    assert_eq!(sections("a\n-\nz"), [(0, 2)]);
}

#[test]
fn a_heading_may_stand_around_html_and_links() {
    let found = [(1, 3)];
    for before in ["<!-- x -->", "  <!-- x --> y", "<?x?>", "<!X y>", "<pre>x</pre>", "[a]: b", "[a]: <b c> 'd'"] {
        assert_eq!(sections(&format!("{before}\nT\n---\na")), found, "{before}");
    }
    assert_eq!(sections("a\n<!-- x -->\nT\n---\na"), [(2, 4)]);
    assert_eq!(sections("```\n<div>\n```\nT\n---\na"), [(0, 1), (3, 5)]);
    assert_eq!(sections("a\n    <div>\n---\na"), [(0, 3)]);
    assert_eq!(sections("<!--\n\nx\n-->\nT\n---\na"), [(0, 3), (4, 6)]);
    for title in
        ["<a name=\"x\"></a>T", "<b>T</b>", "<b>T", "<https://a.b>", "[T]: a b c", "[T]:", "a\n<b>", "<br/>\nT"]
    {
        assert_eq!(sections(&format!("{title}\n---\na"))[0].0, 0, "{title}");
    }
    let none = [
        "<div>\nT\n---\na",
        "<b>\nT\n---\na",
        "</p>\nT\n---\na",
        "<div>\n<!-- x -->\nT\n---\na",
        "- x\nT\n---\na",
        "<pre>\n\nT\n---\na",
        "<PRE>\n\nT\n---\n</pre> a\n---",
        "<script>\n\nT\n---\n</script>",
        "<?x\n\nT\n---\na",
        "[^a]: T\n---\na",
        "T\n[^a]: T\n---\na",
    ];
    for source in none {
        assert_eq!(sections(source), [], "{source}");
    }
    assert_eq!(sections("<pre>\n\nT\n---\n</pre>\nT\n---\na"), [(5, 7)]);
    assert_eq!(sections("<div>\n<!-- x\ny -->\nT\n---\na"), [(1, 2)]);
    // What is indented may be in an item, and ends with that.
    assert_eq!(sections("- a\n  <pre>\n\nT\n---\na"), [(3, 5)]);
}

#[test]
fn front_matter_has_no_headings() {
    assert_eq!(sections("---\n# a\nb\n---\nc\n---\nd"), [(4, 6)]);
    assert_eq!(sections("---\na\nb\n...\nc\n---\nd"), [(4, 6)]);
    // Without an end it is none.
    assert_eq!(sections("---\n# a\nb\nc\n===\nd"), [(2, 5)]);
    assert_eq!(sections("---\n\nb\n---\nd"), [(2, 4)]);
}

#[test]
fn many_replacements_come_out_as_in_a_plain_string() {
    for (gap, count) in [(1, 600_000), (3, 30_000), (100, 9_000), (300, 6_000), (5_000, 300)] {
        let source = format!("word{}\n", "-".repeat(gap)).repeat(count);
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let at = source.len() / 2 / (gap + 5) * (gap + 5);
        doc.select(&[Selection { anchor: at, head: at + 4 }]);
        let search = Search { pattern: "w(or)d", match_case: true, whole_words: false, regex: true };
        let edits = doc.replace_matches(search, "$1$1\n!", false, usize::MAX, 0).unwrap();
        // Each is told, unless there are very many.
        let told = if count > 100_000 { 1..=2000 } else { count..=count };
        assert!(told.contains(&edits.len()), "{} edits", edits.len());
        assert!(written(&doc) == source.replace("word", "oror\n!"), "{gap} apart");
        let before = at / (gap + 5) * 2;
        assert_eq!(doc.selections(), [Selection { anchor: at + before, head: at + before + 6 }]);
        doc.undo();
        assert!(written(&doc) == source, "{gap} apart, undone");
    }
}

/// Nothing here may take long or fill the stack.
#[test]
fn hostile_input_is_survived() {
    let known = |name: &str, source: &str| {
        let text = Text::new(source);
        let highlighter = Highlighter::new(for_file(name), &text);
        folds(&text, &highlighter).len()
    };
    known("a.js", &"(\n".repeat(300_000));
    assert_eq!(known("a.js", &format!("{}{}", "(\n".repeat(150_000), ")\n".repeat(150_000))), 10_000);
    known("a.html", &format!("{}{}", "<a>\n".repeat(9_000), "</b>".repeat(100_000)));
    let around = |unclosed: usize| known("a.html", &format!("<b>\n{}</b>", "<p>\n".repeat(unclosed)));
    assert_eq!((around(900), around(1_100)), (1, 0));
    known("a.py", &(0..1500).map(|i| " ".repeat(i) + "a\n").collect::<String>());
    for pattern in
        ["(".repeat(100_000), "(?:".repeat(3000) + &")".repeat(3000), "a|".repeat(100_000), "[a".repeat(9000)]
    {
        _ = Pattern::new(&pattern, false, false);
    }
    let nested = "(?:".repeat(12) + "a" + &"{9})".repeat(12);
    assert!(Pattern::new(&nested, false, false).is_err());
    assert!(Pattern::new(&"a".repeat(5000), false, false).is_err());
    assert!(Pattern::new(&format!("[{}]", "a".repeat(20_000)), false, false).is_err());
    let mut doc = Document::open("a".repeat(100_000).as_bytes()).unwrap();
    let search = Search { pattern: "a", match_case: true, whole_words: false, regex: true };
    assert_eq!(doc.replace_matches(search, &"b".repeat(1000), false, usize::MAX, 0), Err(ReplaceError::TooLarge));
    assert!(!doc.is_modified());
    let slow = Pattern::new("(a*)*b", false, false).unwrap();
    let text = "a".repeat(20_000);
    assert_eq!(Matcher::new(Rc::new(slow), 2, text.len()).search(&text, 0, text.len()), Ok(None));
}

#[test]
fn replacing_text_over_lines_takes_what_finding_it_shows() {
    let text = "one\r\ntwo\none\ntwo\r\nONE\r\ntwos\r\n";
    for (case, whole, inside, count) in
        [(true, false, false, 2), (false, false, false, 3), (false, true, false, 2), (true, false, true, 1)]
    {
        let found = find(&Text::new(text), "one\ntwo", case, whole, 100);
        assert_eq!(found.len(), if inside { 2 } else { count });
        let mut doc = Document::open(text.as_bytes()).unwrap();
        doc.select(&[Selection { anchor: 9, head: text.len() }]);
        let search = Search { pattern: "one\ntwo", match_case: case, whole_words: whole, regex: false };
        doc.replace_matches(search, "x", inside, usize::MAX, 0).unwrap();
        let mut wanted = text.to_owned();
        for range in found.into_iter().rev().filter(|range| !inside || range.start >= 9) {
            wanted.replace_range(range, "x");
        }
        assert_eq!(doc.text().to_string(), wanted, "{case} {whole} {inside}");
        doc.undo();
        assert_eq!(doc.text().to_string(), text);
    }
}

/// Where `pattern` stands by trying every place, a line break in it being of either kind.
fn find_simply(text: &str, pattern: &str, match_case: bool, whole: bool) -> Vec<std::ops::Range<usize>> {
    let lower = |c: char| if match_case { vec![c] } else { c.to_lowercase().collect::<Vec<_>>() };
    let wanted: Vec<char> = pattern.replace("\r\n", "\n").chars().flat_map(lower).collect();
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut found: Vec<std::ops::Range<usize>> = Vec::new();
    for (start, _) in text.char_indices() {
        let inside = text[..start].ends_with('\r') && text[start..].starts_with('\n');
        if inside || found.last().is_some_and(|last| last.end > start) {
            continue;
        }
        let (mut at, mut fits) = (start, 0);
        while fits < wanted.len() {
            let rest = &text[at..];
            if wanted[fits] == '\n' && rest.starts_with("\r\n") {
                (at, fits) = (at + 2, fits + 1);
                continue;
            }
            let Some(c) = rest.chars().next() else { break };
            let own = lower(c);
            if !wanted[fits..].starts_with(&own) {
                break;
            }
            (at, fits) = (at + c.len_utf8(), fits + own.len());
        }
        let word = !is_word(text[..start].chars().next_back()) && !is_word(text[at..].chars().next());
        if fits == wanted.len() && (!whole || word) {
            found.push(start..at);
        }
    }
    found
}

#[test]
fn finding_agrees_with_trying_every_place() {
    let mut random = Random(0x0DDB_1A5E_5BAD_5EED);
    let (mut long, mut over_lines) = (0, 0);
    for round in 0..40_000 {
        let few = ["a", "a", "a", "A", "b", "\n", "\r\n", " ", "é", "É", "İ"];
        let kinds = 2 + random.below(few.len() - 1);
        let length = if round % 4 == 0 { 300 } else { 30 };
        let text: String = (0..random.below(length)).map(|_| few[random.below(kinds)]).collect();
        if text.is_empty() {
            continue;
        }
        // Mostly a piece of the text itself, so that much of it fits in many places.
        let place = |at: usize| (0..=at).rev().find(|&i| text.is_char_boundary(i)).unwrap();
        let (from, to) = (place(random.below(text.len())), place(random.below(text.len() + 1)));
        let mut pattern = text[from.min(to)..from.max(to)].to_owned();
        if random.below(4) == 0 {
            pattern = pattern.to_uppercase();
        }
        if pattern.is_empty() || pattern.starts_with('\n') || pattern.ends_with('\r') || pattern.contains("\r\r") {
            continue;
        }
        let (case, whole) = (random.below(2) == 0, random.below(2) == 0);
        let expected = find_simply(&text, &pattern, case, whole);
        assert_eq!(
            find(&Text::new(&text), &pattern, case, whole, usize::MAX),
            expected,
            "{text:?} {pattern:?} {case} {whole}"
        );
        long += usize::from(pattern.len() > 40 && !pattern.contains('\n') && !expected.is_empty());
        over_lines += usize::from(pattern.matches('\n').count() > 3 && !expected.is_empty());
    }
    assert!(long > 50 && over_lines > 200, "{long} {over_lines}");
}

#[test]
fn finding_what_repeats_itself_does_not_take_long() {
    let quick = |text: &str, pattern: &str, case: bool, whole: bool, count: usize| {
        let found = |text: &mut Text| assert_eq!(find(text, pattern, case, whole, usize::MAX).len(), count);
        clock::within("find", 1500, || Text::new(text), found);
    };
    let lines = "equal\n".repeat(200_000);
    quick(&lines, &lines[..6 * 20_000], true, false, 10);
    quick(&lines, &(lines[..6 * 20_000].to_owned() + "x"), false, false, 0);
    let letters = "a".repeat(1_000_000);
    quick(&letters, &"A".repeat(5000), false, false, 200);
    quick(&letters, &"a".repeat(5000), true, true, 0);
    // Each line is too short to hold it.
    quick(&"\n".repeat(100_000), &"a".repeat(100_000), true, false, 0);
    quick(&"\n".repeat(100_000), &"a".repeat(100_000), false, false, 0);
}

#[test]
fn a_set_of_many_characters_does_not_take_long() {
    let set: String = (0..3200).filter_map(|i| char::from_u32(0x4E00 + i * 2)).collect();
    let search = Search { pattern: &format!("[{set}]{{10}}x"), match_case: true, whole_words: false, regex: true };
    let ready = || Text::new(&"丁".repeat(200_000));
    clock::within("find", 1500, ready, |text| drop(find_pattern(text, search, usize::MAX)));
}

#[test]
fn many_matches_on_short_lines_do_not_take_long() {
    let ready = || Document::open("a\n".repeat(3_000_000).as_bytes()).unwrap();
    let search = Search { pattern: "a", match_case: true, whole_words: false, regex: false };
    clock::within("replace", 2500, ready, |doc| {
        doc.replace_matches(search, "b", false, usize::MAX, 0).unwrap();
        assert_eq!(doc.text().to_string(), "b\n".repeat(3_000_000));
    });
}

#[test]
fn marks_follow_each_of_only_so_many_replacements() {
    let search = Search { pattern: "a", match_case: true, whole_words: false, regex: false };
    for (count, changed) in [(500_000, false), (500_001, true)] {
        let mut doc = Document::open("ab ".repeat(count).as_bytes()).unwrap();
        let start = (count as u32 / 2) * 3 + 1;
        assert!(doc.set_marks(1, &[Mark { start, end: start + 1, id: 1, layer: 1, changed: false }]));
        doc.replace_matches(search, "cd", false, usize::MAX, 0).unwrap();
        assert_eq!(doc.text().to_string(), "cdb ".repeat(count));
        assert_eq!(doc.marks()[0].changed, changed, "{count}");
    }
}

#[test]
fn completing_a_long_name_among_short_lines_does_not_take_long() {
    // Each line is too short to hold the name, and being ready to look for one takes long.
    let text = "ab\n".repeat(200_000) + &"a".repeat(1000);
    let ready = || {
        let text = Text::new(&text);
        let mut colors = Highlighter::new(for_file("a.txt"), &text);
        colors.advance(&text, usize::MAX);
        (text, colors)
    };
    let names = |(text, colors): &mut (Text, Highlighter)| assert!(complete(text, colors, text.len()).names.is_empty());
    clock::within("complete", 60, ready, names);
}

#[test]
fn a_keyword_that_stands_for_a_name_is_one_in_a_part_of_a_long_line_too() {
    for repeats in [1, 40_000] {
        let source = "b; ".repeat(repeats) + "type = 1; ty";
        let text = Text::new(&source);
        let mut colors = Highlighter::new(for_file("a.ts"), &text);
        colors.advance(&text, usize::MAX);
        // A long line is read as far as it is shown.
        assert!(colors.read_in(0, &source, 0..source.len(), &mut usize::MAX.clone(), &mut Vec::new()));
        let names: Vec<_> = complete(&text, &colors, source.len()).names.into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["type"], "{repeats}");
    }
}

#[test]
fn replacing_keeps_to_the_room_there_is() {
    let search = Search { pattern: "a", match_case: true, whole_words: false, regex: false };
    let mut doc = Document::open(b"aaa").unwrap();
    assert_eq!(doc.replace_matches(search, "bb", false, 2, 0), Err(ReplaceError::TooLarge));
    assert_eq!(doc.text().to_string(), "aaa");
    assert!(doc.replace_matches(search, "bb", false, 3, 0).is_ok());
}

#[test]
fn brackets_are_found_past_blocks_of_letters_of_several_bytes() {
    for comment in ["文字很多的一行注释", "déjà vu à l'été", "🙂🙃 ok"] {
        for lines in 1..130 {
            let body = format!("    // {comment}\n    call({lines});\n").repeat(lines);
            let content = format!("function a() {{\n{body}}}\n");
            let doc = Document::open(content.as_bytes()).unwrap();
            let mut highlighter = Highlighter::new(for_file("a.js"), doc.text());
            highlighter.advance(doc.text(), usize::MAX);
            let last = content.len() - 2;
            assert_eq!(bracket_at(doc.text(), &highlighter, last), Some((last, Partner::At(13))), "{lines} {comment}");
        }
    }
    // A position inside a character counts as the one before it.
    let text = Text::new("éé(x)");
    let mut highlighter = Highlighter::new(for_file("a.js"), &text);
    highlighter.advance(&text, usize::MAX);
    for at in 0..=text.len() {
        assert_eq!(bracket_at(&text, &highlighter, at).is_some(), at >= 4, "{at}");
    }
    // And one past the end as the end.
    assert_eq!(bracket_at(&text, &highlighter, 99), Some((6, Partner::At(4))));
}

#[test]
fn a_search_in_small_steps_finds_the_same() {
    let mut random = 0x2545_F491_4F6C_DD1D_u64;
    let mut below = |limit: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % limit as u64) as usize
    };
    let bits = ["a", "b", "ab", " ", "\n", "\r\n", "\r", "é", "É", "İ", "ß", "_", "aab"];
    let patterns =
        ["a+b", "a*", "(a|ab)(b|\\s)", "^", "$", "\\bé", "b\\n", "[^a]+", "\\w+$", "a{2,}?", "x", "(?:a?){3}b", "\\n+"];
    let literals = ["a", "ab", "É", "i̇", "a\nb", "\n", "\n\n", "b\na\nb", "aab aab", "x"];
    for round in 0..3000 {
        let mut text = (0..below(60)).map(|_| bits[below(bits.len())]).collect::<String>();
        if round % 100 == 0 {
            // A match may lie across the places where a long line is cut.
            let long = "ab é".repeat(16_000 + below(3000));
            text = format!("{}{long}{text}", "b".repeat(below(12)));
        }
        let long_pattern = "ab é".repeat(12 + below(3)) + "ab";
        let text = Text::new(&text);
        let (case, words) = (below(2) == 0, below(2) == 0);
        let limit = if below(4) == 0 { below(4) } else { usize::MAX };
        let regex = below(2) == 0;
        let make = |pattern: &str| {
            if regex {
                Finding::pattern(pattern, case, words, limit, text.len()).unwrap()
            } else {
                Finding::literal(pattern, case, words, limit)
            }
        };
        let list = if regex { &patterns[..] } else { &literals[..] };
        let pick = below(list.len() + 1);
        let pattern = list.get(pick).copied().unwrap_or(&long_pattern);
        let mut whole = make(pattern);
        assert_eq!(whole.advance(&text, usize::MAX), Ok(true));
        let (mut parts, work) = (make(pattern), 1 + below(if text.len() > 1000 { 50_000 } else { 40 }));
        let mut turns = 0;
        while !parts.advance(&text, work).unwrap() {
            turns += 1;
            assert!(turns < 1_000_000, "{pattern:?} does not end");
        }
        let (whole, parts) = (whole.finish(), parts.finish());
        assert_eq!(whole, parts, "{pattern:?} {case} {words} {limit} {work} {:.200}", text.to_string());
        if !regex && case && !words && limit == usize::MAX && !pattern.contains('\n') {
            let there = text.to_string().match_indices(pattern).map(|(i, m)| i..i + m.len()).collect::<Vec<_>>();
            assert_eq!(whole, there, "{pattern:?}");
        }
    }
}

#[test]
fn a_name_that_starts_out_of_reach_is_not_offered_in_part() {
    const MOST: usize = 1024 * 1024;
    let lines = (". ".repeat(500) + "\n").repeat(MOST / 1001);
    for first in ["xhelo_far = 1", "xhelo_far"] {
        let near = format!("\nhelo_near\n{lines}");
        // As many bytes in the first line that it is cut behind the `x`.
        let rest = MOST - (first.len() - 1) - near.len() - 4;
        let text = format!("{first}{near}{}\nhel", " ".repeat(rest));
        let at = text.len();
        assert_eq!(&text[at - MOST..at - MOST + 8], "helo_far");
        let text = Text::new(&text);
        let mut colors = Highlighter::new(for_file("a.txt"), &text);
        colors.advance(&text, usize::MAX);
        let names: Vec<_> = complete(&text, &colors, at).names.into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["helo_near"]);
    }
}

/// The caret is where `‸` stands.
#[test]
fn a_name_of_sql_in_quotes_is_offered_whole_or_not_at_all() {
    // Here texts in double quotes are names.
    let (sql, names) = (for_file("a.sql"), "select \"b\".\"c\" from \"d\".\"e\"\n");
    for (name, whole) in [("[abc]", "abc"), ("[abc de]", ""), ("\"abc\"", "abc"), ("\"abc de\"", "")] {
        // In the line of the cursor, in the one below and in the one above, over the end of what is read of it.
        for (lines, size) in [(0, 50_000), (1, 100_000), (2, 100_000)] {
            let mut seen = 0;
            for blanks in size - 25..size - 5 {
                let far = format!(" , {}{name}, 1 {}", " ".repeat(blanks), "1 ".repeat(3_000));
                let (offered, _) = match lines {
                    0 => completed(sql, &format!("{names}select ab"), &far, "abc"),
                    1 => completed(sql, &format!("{names}select ab"), &format!("\nselect 1{far}"), "abc"),
                    _ => completed(sql, &format!("{names}select 1{far}\nselect ab"), "", "abc"),
                };
                assert!(offered.iter().all(|name| name == whole), "{name} behind {blanks} in {lines}: {offered:?}");
                seen += offered.len();
            }
            assert_eq!(seen > 0, !whole.is_empty(), "{name} in {lines}");
        }
    }
    // A name that is a word of the language needs its quotes.
    let source = format!("{names}select \"null\", nulls, ");
    assert_eq!(completed(sql, &format!("{source}nu"), "", "null").0, ["nulls"]);
    assert!(completed(sql, &format!("{source}\"nu"), "\"", "null").0.contains(&"null".to_owned()));
}

fn completed_in_markdown(marked: &str) -> (String, Vec<String>) {
    let at = marked.find('‸').unwrap();
    let source = marked.replacen('‸', "", 1);
    let text = Text::new(&source);
    let mut colors = Highlighter::new(for_file("a.md"), &text);
    colors.advance(&text, usize::MAX);
    let found = complete(&text, &colors, at);
    (source[found.part].to_owned(), found.names.into_iter().map(|(name, _)| name).collect())
}

#[test]
fn words_of_markdown_are_found_whatever_color_they_have() {
    let around = [
        ("", ""),
        ("*", "*"),
        ("_", "_"),
        ("**", "**"),
        ("__", "__"),
        ("***", "***"),
        ("~~", "~~"),
        ("`", "`"),
        ("[", "](x)"),
        ("[", "][x]"),
        ("**[", "](x)**"),
        ("*_", "_*"),
        ("# ", ""),
        ("> # ", " #"),
        ("- [x] ", ""),
        ("<b>", "</b>"),
        ("| ", " |"),
        ("<!-- ", " -->"),
    ];
    for (open, close) in around {
        for words in ["guide", "a guide", "guide b", "a guide b", "(guide)", "the guide-lines", "über guide’s"] {
            for gap in [" ", "\n"] {
                let source = format!("{open}{}{close} x\n\ngu‸", words.replace(' ', gap));
                assert_eq!(completed_in_markdown(&source), ("gu".to_owned(), vec!["guide".to_owned()]), "{source:?}");
            }
        }
    }
    // What is there is a word as well, inside of a color and at the end of one.
    for (open, close) in around {
        for gap in [" ", "\n"] {
            let source = format!("some text\n\n{open}bold{gap}and more tex‸{gap}in it{close}");
            assert_eq!(completed_in_markdown(&source), ("tex".to_owned(), vec!["text".to_owned()]), "{source:?}");
        }
    }
}

#[test]
fn marks_of_markdown_are_no_part_of_a_word() {
    let names = |marked: &str| completed_in_markdown(marked).1;
    assert_eq!(names("_guide_ __gust__ *_gulf_* _a\ngum_\n\ngu‸"), ["gum", "gulf", "gust", "guide"]);
    assert_eq!(names("snake_case _snap_shot_ sn‸"), ["snap_shot", "snake_case"]);
    for source in ["_private pr‸", "_private *b* pr‸", "*a* _private pr‸", "*a* `b` _private pr‸"] {
        assert_eq!(names(source), Vec::<String>::new(), "{source}");
    }
    // Who types the marks means them.
    assert_eq!(names("a __init__ b __in‸"), ["__init__"]);
    assert_eq!(names("a `__init__` b __in‸"), ["__init__"]);
    assert_eq!(names("&nbsp; nb‸"), Vec::<String>::new());
    assert_eq!(names("*___* a‸"), Vec::<String>::new());
}

#[test]
fn code_in_markdown_has_names_of_its_own() {
    let code = "tone *a\ntotal* **top**\n\n```js\nlet tower; // toad\n";
    assert_eq!(completed_in_markdown(&format!("{code}to‸\n```\n[too](x)")).1, ["tower"]);
    let all = ["too", "toad", "tower", "top", "total", "tone"];
    assert_eq!(completed_in_markdown(&format!("{code}```\n[too](x) to‸")).1, all);
    // The code in a quote ends with it.
    assert_eq!(completed_in_markdown("> ```js\n> let tower\n**too** to‸").1, ["too", "tower"]);
}

/// What counts is only what stands between other characters: no color hides a word or adds something to one.
#[test]
fn words_of_random_markdown_are_all_found() {
    let pieces = [
        "gu", "gust", "guide", "snake_gu", "gué", "gu’s", "x", "9", " ", " ", " ", "\n", "\n", "\n\n", "\r\n", "*",
        "**", "_", "__", "***", "~~", "`", "``", "[", "](x) ", "][gulf]", "# ", "> ", "- ", "|", "<b>", "</b>",
        "<!-- ", " -->", "--|--\n", "\n===\n", "(", ".",
    ];
    let is_part = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = 0;
    for seed in 1..=3000 {
        let mut random = Random(u64::wrapping_mul(seed, 0x9E37_79B9_7F4A_7C15));
        let source: String = (0..random.below(60)).map(|_| pieces[random.below(pieces.len())]).collect();
        // Code blocks have names of their own.
        if source.contains("```") || source.contains("~~~") {
            continue;
        }
        let names = completed_in_markdown(&format!("{source}\n\ngu‸")).1;
        let words: Vec<_> = source.split(|c| !is_part(c)).collect();
        let is_word = |name: &String| words.iter().any(|word| word == name || word.trim_matches('_') == name);
        assert!(names.iter().all(is_word), "{names:?} in {source:?}");
        for word in words.iter().filter(|word| word.starts_with("gu") && !word.ends_with('_')) {
            assert!(names.iter().any(|name| name == word), "{word} is not among {names:?} in {source:?}");
            found += 1;
        }
    }
    assert!(found > 5000, "only {found} words");
}

/// The names offered at the end of `before`, and the text with `name` put there.
fn completed(language: &'static Language, before: &str, after: &str, name: &str) -> (Vec<String>, String) {
    let mut doc = Document::open(format!("{before}{after}").as_bytes()).unwrap();
    let mut highlighter = Highlighter::new(language, doc.text());
    highlighter.advance(doc.text(), usize::MAX);
    let offered = complete(doc.text(), &highlighter, before.len()).names.into_iter().map(|(name, _)| name).collect();
    doc.select(&[Selection::cursor(before.len())]);
    doc.put_name(name, &highlighter, usize::MAX, 0).unwrap();
    (offered, written(&doc))
}

/// Every start of `name`, one character at least.
fn starts(name: &str) -> impl Iterator<Item = &str> {
    name.char_indices().skip(1).map(|(at, _)| &name[..at])
}

#[test]
fn words_that_no_program_can_declare_are_not_offered() {
    let cases = [
        (
            "a.java",
            "int a; long b; Object c = null; // null\nboolean d = false;",
            "null false int long boolean",
            "Object",
        ),
        ("a.kt", "val a: Int = null; b { it }", "null", "Int it"),
        ("a.cs", "string a = null; dynamic b;", "string null", "dynamic"),
        ("a.ts", "let a: string = null; let b = undefined;", "null", "string undefined"),
        ("a.py", "a: list = None", "None", "list"),
        ("a.go", "var a string = nil", "", "string nil"),
        ("a.groovy", "int a = null\nit.b", "int null", "it b"),
        ("a.c", "int a = NULL; size_t b;", "int", "NULL size_t"),
        ("a.sql", "select Null, NULL, nodes from nodes;", "Null NULL", "nodes"),
        ("a.md", "```java\nint a = null;\n```\n```ts\nlet b: int;\n```\n```java\n", "null", "int"),
        ("a.html", "<p>null</p>\n<p>", "", "null"),
    ];
    for (file, text, never, always) in cases {
        for word in never.split_whitespace().chain(always.split(' ')) {
            for typed in ["", &word[..1]] {
                let (offered, _) = completed(for_file(file), &format!("{text}\n{typed}"), "", "x");
                let is_offered = offered.iter().any(|name| name == word);
                assert_eq!(is_offered, always.split(' ').any(|name| name == word), "{file} {word}: {offered:?}");
            }
        }
    }
    // What belongs to something may have such a name, and is offered where that is named.
    let members = [
        ("a.proto", "message A { bool inf = 1; bool nan = 2; }", "inf nan", ""),
        (
            "a.ts",
            "interface A { null: string; true?: B; false(): C }\nlet a = b ? undefined : null;",
            "null true false",
            "",
        ),
        ("a.js", "x = { true: 1 }; y == true ? false : null; f(false, null); null == a;", "true", "null false"),
        (
            "a.php",
            "<?php class A { const NULL = 1; } match (1) { true => 1, false => null };",
            "NULL",
            "true false null",
        ),
        ("a.zig", "const A = struct { bool: u8, null: u8 }; const b: u8 = undefined;", "bool null", "undefined"),
        ("a.java", "int a = null; a.b;", "b", "int null"),
    ];
    for (file, text, always, never) in members {
        for word in always.split_whitespace().chain(never.split_whitespace()) {
            for typed in ["", &word[..1]] {
                let lead = if file == "a.php" { "a::" } else { "a." };
                let (offered, _) = completed(for_file(file), &format!("{text}\n{lead}{typed}"), "", "x");
                let is_offered = offered.iter().any(|name| name == word);
                assert_eq!(is_offered, always.split(' ').any(|name| name == word), "{file} {word}: {offered:?}");
                let (offered, _) = completed(for_file(file), &format!("{text}\n{typed}"), "", "x");
                assert!(word == "b" || offered.iter().all(|name| name != word), "{file} {word}: {offered:?}");
            }
        }
    }
    for (typed, expected) in [("@s", &["string", "size"][..]), ("@", &["string", "f", "size"]), ("s", &["size"])] {
        let source = format!("int size; void f(string @string) {{ {typed}");
        let (offered, _) = completed(for_file("a.cs"), &source, "", "x");
        assert_eq!(offered, expected, "{typed}");
    }
    // The nearer place of the same word is no name, so it does not say how far away that is.
    for source in ["a = { true: 1 }; b.tea; c = true;\na.t", "a = { true: 1 };\nb.tea;\nc = true;\na.t"] {
        assert_eq!(completed(for_file("a.js"), source, "", "x").0, ["tea", "true"]);
    }
    for (typed, expected) in [("t", &["tea"][..]), ("a.t", &["tea", "true"])] {
        let source = format!("a.true = b.true(); tea;\n{typed}");
        assert_eq!(completed(for_file("a.js"), &source, "", "x").0, expected);
    }
    let (offered, _) = completed(for_file("a.js"), "a = { true: 1 };\nswitch (b) { case true: }\na.t", "", "x");
    assert_eq!(offered, ["true"]);
    // Words that are not offered take no place of others.
    let many: String = (0..60).map(|i| format!("n{i} ")).collect();
    let source = format!("{many}\nint bool char double float long short void true false nullptr;\n");
    assert_eq!(completed(for_file("a.cpp"), &source, "", "x").0.len(), 50);
    // In a comment every word counts, also one that is nearer as code.
    let (offered, _) = completed(for_file("a.java"), "// null and int\nint a = null;\n// ", "", "x");
    assert!(["null", "int"].iter().all(|word| offered.iter().any(|name| name == word)), "{offered:?}");
    let (offered, _) = completed(for_file("a.java"), "// null;\nint a = null;\n// ", "", "x");
    assert!(offered.contains(&"null".to_owned()), "{offered:?}");
}

/// Documents that hold code of a language: their own language, what stands before the code and before each of its lines.
fn documents_of(language: &'static Language) -> Vec<(&'static Language, String, &'static str)> {
    let mut all = vec![(language, String::new(), "")];
    if fenced().any(|l| std::ptr::eq(l, language)) {
        let word = language.name.to_lowercase();
        all.push((for_file("a.md"), format!("a\n\n```{word}\n"), ""));
        all.push((for_file("a.md"), format!("> ```{word}\n"), "> "));
    }
    match language.name {
        "JavaScript" => all.push((for_file("a.vue"), "<p></p>\n<script>\n".to_owned(), "")),
        "CSS" => all.push((for_file("a.vue"), "<p></p>\n<style>\n".to_owned(), "")),
        _ => {}
    }
    all
}

/// In the tag of an element attributes are offered, in a value the words of strings, and in the code of a page neither.
#[test]
fn attributes_are_offered_in_tags_only() {
    let page = "<p row-kind=1 id='row-1' title='rows'></p><b id='row two'></b>\n";
    let cases = [
        ("a.html", "<i ro", ">", &["row-kind"][..], "ro"),
        ("a.html", "<i\nro", ">", &["row-kind"], "ro"),
        ("a.html", "<i a='b' ro", ">", &["row-kind"], "ro"),
        ("a.html", "<i row-own=1 ro", ">", &["row-own", "row-kind"], "ro"),
        ("a.html", "<i for='ro", "'>", &["row", "rows"], "ro"),
        ("a.html", "<i headers='a ro", "'>", &["row", "rows"], "ro"),
        ("a.html", "<i for='row-", "'>", &["row", "two", "rows"], ""),
        ("a.html", "<i for=ro", ">", &["row", "rows"], "ro"),
        ("a.html", "<i for=", ">", &[], ""),
        ("a.html", "<i name='row tw", "'>", &["two"], "tw"),
        ("a.html", "<script>ro", "</script>", &[], "ro"),
        ("a.html", "<style>ro", "</style>", &[], "ro"),
        ("a.xml", "<i ro", ">", &["row-kind"], "ro"),
        ("a.xml", "<i ref='row-", "'>", &["row", "two", "rows"], ""),
    ];
    for (file, before, after, expected, part) in cases {
        let source = format!("{page}{before}{after}");
        let text = Text::new(&source);
        let mut colors = Highlighter::new(for_file(file), &text);
        colors.advance(&text, usize::MAX);
        let found = complete(&text, &colors, page.len() + before.len());
        let names: Vec<_> = found.names.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!((&source[found.part], &names[..]), (part, expected), "{file}: {before}");
    }
}

/// Names that start with a mark in any language, found by trying all marks.
#[test]
fn a_completion_does_not_repeat_the_mark_of_a_name() {
    let marks = (33u8..127).filter(|b| !b.is_ascii_alphanumeric()).map(|b| (b as char).to_string());
    let leads: Vec<String> = marks.chain(["r#", "@\""].map(String::from)).collect();
    let mut tried = Vec::new();
    for language in languages() {
        for (lead, close) in leads.iter().flat_map(|lead| ["", "`", "\""].map(|close| (lead, close))) {
            let first = format!("x = {lead}size{close}\n");
            let doc = Document::open(first.as_bytes()).unwrap();
            let mut highlighter = Highlighter::new(language, doc.text());
            highlighter.advance(doc.text(), usize::MAX);
            let Some(name) = name_at(doc.text(), &highlighter, 4 + lead.len() + 1).map(|range| &first[range]) else {
                continue;
            };
            if name != format!("{lead}size{close}") || name == "size" {
                continue;
            }
            tried.push(format!("{} {name}", language.name));
            let documents = documents_of(language);
            for (start, (language, head, mark)) in starts(name).flat_map(|s| documents.iter().map(move |d| (s, d))) {
                let first = format!("{head}{mark}{first}{mark}");
                // What was typed with its partner has that behind it.
                let partner = if start.starts_with(lead.as_str()) { close } else { "" };
                for after in ["", "\n", partner] {
                    let (offered, text) = completed(language, &format!("{first}x = {start}"), after, name);
                    let context = format!("{} {start:?} {after:?}: {offered:?}", language.name);
                    assert!(offered.contains(&name.to_owned()), "{context}");
                    let rest = after.strip_prefix(close).unwrap_or(after);
                    assert_eq!(text, format!("{first}x = {name}{rest}"), "{context}");
                }
            }
        }
    }
    let known =
        ["JavaScript #size", "Kotlin `size`", "Rust r#size", "Zig @\"size\"", "Elixir @size", "CSS .size", "PHP $size"];
    assert!(known.iter().all(|name| tried.iter().any(|tried| tried == name)), "{tried:?}");
}

#[test]
fn a_completion_fits_what_stands_before_it() {
    let php = "<?php class A { private static $total; function __construct(private $store) { ";
    let js = "class A { #size = 1; f() { ";
    let ex = "@limit 5\n";
    let cases = [
        ("a.js", js, "this.", "#size", "; } }"),
        ("a.js", js, "return ", "#size", "; } }"),
        ("a.vue", "<script>class A { #size = 1; f() { ", "this.", "#size", "; } }</script>"),
        ("a.ex", ex, "def f, do: ", "@limit", "\n"),
        ("a.ex", ex, "def f, do: {1,", "@limit", "}\n"),
        ("a.ex", "size = 1\n", "<<a::", "size", ">>"),
        ("a.ex", "size = 1\n", "\"#{a}:", "size", "\""),
        ("a.html", "<p>size</p>\n", "<a href=#", "size", ">"),
        ("a.html", "<p>size</p>\n", "<!-- #", "size", " -->"),
        ("a.rs", "let r#type = 1;\n", "x + ", "r#type", ";"),
        ("a.kt", "val `my val` = 1\n", "f(", "`my val`", ")"),
        ("a.swift", "let `my val` = 1\n", "f(", "`my val`", ")"),
        ("a.css", ".card { }\n", "a", ".card", " { }"),
        ("a.css", "#card { }\n", "a, ", "#card", " { }"),
        ("a.ps1", "f -Path x\n", "f ", "-Path", ""),
        ("a.ps1", "f -x- 1\n", "f ", "-x-", "-y"),
        ("a.kt", "val name = 1\n", "f(`b c`, ", "name", ")"),
        ("a.zig", "const name = 1;\n", "@\"b c\" + ", "name", ";"),
        ("a.php", php, "", "$store", "; } }"),
        ("a.php", php, "self::$", "total", "; } }"),
        ("a.php", php, "$this->", "total", "; } }"),
        ("a.java", "@Entry class A {}\n", "", "Entry", "\n"),
        ("a.java", "class Entry {}\n", "@", "Entry", " class A {}\n"),
        ("a.py", "@a.cached\n", "@", "cached", "\n"),
        ("a.groovy", "def \"adds two\"() {}\n", "// ", "adds", "\n"),
        ("a.groovy", "def total = 1\n", "def \"adds ", "total", "\"() {}\n"),
        ("a.kt", "annotation class Entry\n", "@get:", "Entry", " val x = 1\n"),
        ("a.md", "```ts\n@Entry class A {}\n", "", "Entry", "\n```\n"),
    ];
    for (file, declared, before, name, after) in cases {
        for start in starts(name) {
            let (offered, text) = completed(for_file(file), &format!("{declared}{before}{start}"), after, name);
            assert_eq!(text, format!("{declared}{before}{name}{after}"), "{file} {start:?}");
            assert!(offered.contains(&name.to_owned()), "{file} {start:?}: {offered:?}");
        }
    }
    // A backtick closes a name that was typed with one; else it opens another one.
    let (_, text) = completed(for_file("a.kt"), "f(my", "`c`)", "`my val`");
    assert_eq!(text, "f(`my val``c`)");
    let (_, text) = completed(for_file("a.kt"), "f(`my", "`)", "name");
    assert_eq!(text, "f(name)");
    let (_, text) = completed(for_file("a.kt"), "f(", "`c`)", "name");
    assert_eq!(text, "f(name`c`)");
    // Here the mark is none of a name, so what is put there would hold it twice.
    let marked = [
        ("a.js", js, "// #", "", "#size"),
        ("a.js", js, "\"#", "", "#size"),
        ("a.ex", ex, "x = a@", "", "@limit"),
        ("a.php", php, "self::$", "", "$store"),
        ("a.php", php, "self::", "$total; } }", "$store"),
        ("a.ex", "x = :size\n", "<<a::si", "", ":size"),
        ("a.groovy", "def \"adds two\"() {}\n", "ad", "", "adds two"),
        ("a.groovy", "def \"adds two\"() {}\n", "ad", "", "adds"),
        ("a.java", "@Entry class A {}\n", "@", "", "@Entry"),
        ("a.java", "@interface A {}\n", "@", "", "interface"),
    ];
    for (file, declared, before, after, name) in marked {
        let (offered, _) = completed(for_file(file), &format!("{declared}{before}"), after, name);
        assert!(!offered.contains(&name.to_owned()), "{file} {before:?}: {offered:?}");
    }
}
