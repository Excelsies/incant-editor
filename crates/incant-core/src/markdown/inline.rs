//! Reads the text inside a block: emphasis, code, links, images, tags and line breaks. A pass over the text makes
//! nodes; marks and brackets are matched on stacks as they come, so the time stays in proportion to the length.

use super::entities::named;
use super::{CODE, Content, EMPHASIS, FOOTNOTE, HTML, IMAGE, LINK, Run, STRIKE, STRONG, Span, Targets};

const NONE: u32 = u32::MAX;
/// The longest text that is read for styles, in bytes; longer text is one plain run.
const MAX_TEXT: usize = 4 << 20;
/// The longest label of a link, in bytes.
const MAX_LABEL: usize = 999;
/// The longest run of backticks that can hold code. Only the last run of each length is looked for to the end of the
/// text in vain, so this bounds how often that happens.
const MAX_TICKS: usize = 64;
/// The longest host name.
const MAX_HOST: usize = 253;
/// Brackets inside a link target.
const MAX_BRACKETS: usize = 32;

/// `[name]: target`, both in the text of the targets.
pub(super) struct Label {
    pub(super) name: Span,
    pub(super) target: Span,
    pub(super) title: Span,
    /// Its place in the targets, once it is used.
    pub(super) number: Option<u32>,
}

/// `[^name]: text`, the name in the text of the targets.
pub(super) struct Note {
    pub(super) name: Span,
    pub(super) number: u32,
    pub(super) line: u32,
}

#[derive(Clone, Copy)]
enum NodeKind {
    Text,
    Char(char),
    Code,
    Html,
    /// Emphasis or strikethrough; an index into the marks.
    Mark(u32),
    /// Where a link or an image starts and ends.
    Open {
        target: u32,
        image: bool,
    },
    Close {
        image: bool,
    },
    /// A link whose text is its address.
    Address(u32),
    /// The name of a footnote; an index into the notes.
    Note(u32),
}

// Text made of marks alone has one of these for each, so they are kept small.
struct Node {
    kind: NodeKind,
    start: u32,
    end: u32,
}

/// A run of `*`, `_` or `~`. What is left of it after matching is text; styles end before it and start after it.
struct Mark {
    byte: u8,
    opens: bool,
    closes: bool,
    length: u32,
    left: u32,
    previous: u32,
    next: u32,
    /// How many of a strong and of a light style start and end here.
    starts: [u32; 2],
    ends: [u32; 2],
}

struct Bracket {
    node: u32,
    /// Marks from here on are inside it.
    marks: u32,
    /// Where the text after it starts.
    start: u32,
    image: bool,
    /// It holds another bracket, so its text is no label.
    holds: bool,
}

/// What a pair of brackets is.
enum Closed {
    /// A link or an image, with its target and where it ends.
    Link(Bracket, u32, usize),
    /// The name of a footnote; an index into the notes.
    Note(Bracket, u32),
    Nothing,
}

pub(super) struct Inline {
    labels: Vec<Label>,
    notes: Vec<Note>,
    /// Titles of links are kept.
    titles: bool,
    nodes: Vec<Node>,
    marks: Vec<Mark>,
    last_mark: u32,
    brackets: Vec<Bracket>,
    /// Brackets below this one hold a link and cannot be links themselves.
    dead: usize,
    /// Ends of comments and the like that are known to be missing from the rest of the text.
    missing: [bool; 4],
    special: [bool; 256],
}

/// `<!--`, `<?`, `<![CDATA[` and `<!X`, with what ends each.
const HTML_ENDS: [&str; 4] = ["-->", "?>", "]]>", ">"];

impl Inline {
    /// `labels` and `notes` are sorted by name.
    pub(super) fn new(labels: Vec<Label>, notes: Vec<Note>, titles: bool) -> Self {
        let mut special = [false; 256];
        b"\n\\&`*_~<![]:@w".iter().for_each(|&b| special[b as usize] = true);
        Self {
            labels,
            notes,
            titles,
            nodes: Vec::new(),
            marks: Vec::new(),
            last_mark: NONE,
            brackets: Vec::new(),
            dead: 0,
            missing: [false; 4],
            special,
        }
    }

    /// The number of a footnote, and the line it is on.
    pub(super) fn note(&self, index: u32) -> (u32, u32) {
        let note = &self.notes[index as usize];
        (note.number, note.line)
    }

    /// Adds the runs of `source` to `out`, and where they lead to `targets`.
    pub(super) fn read(&mut self, source: &str, targets: &mut Targets, out: &mut Content) {
        self.nodes.clear();
        self.marks.clear();
        self.brackets.clear();
        (self.last_mark, self.dead, self.missing) = (NONE, 0, [false; 4]);
        if source.len() > MAX_TEXT {
            write_run(source, 0, None, false, &mut false, out);
            return;
        }
        let bytes = source.as_bytes();
        // Text from `plain` on is not in a node yet.
        let (mut at, mut plain) = (0, 0);
        while at < bytes.len() {
            if !self.special[bytes[at] as usize] {
                at += 1;
                continue;
            }
            match bytes[at] {
                b'\n' => {
                    let start = plain + source[plain..at].trim_end_matches([' ', '\t', '\r']).len();
                    let breaks = bytes[start..at].iter().filter(|&&b| b == b' ').count() >= 2;
                    let kind = NodeKind::Char(if breaks { '\n' } else { ' ' });
                    (at, plain) = self.add(kind, plain, start, at + 1);
                }
                b'\\' => match bytes.get(at + 1) {
                    Some(b'\n') => (at, plain) = self.add(NodeKind::Char('\n'), plain, at, at + 2),
                    Some(b) if b.is_ascii_punctuation() => {
                        self.add_text(plain, at);
                        (at, plain) = (at + 2, at + 1);
                    }
                    _ => at += 1,
                },
                b'&' => match entity(source, at) {
                    Some((c, end)) => (at, plain) = self.add(NodeKind::Char(c), plain, at, end),
                    None => at += 1,
                },
                b'`' => {
                    let run = run_of(bytes, at);
                    match closing_ticks(bytes, at, run) {
                        Some(end) => (at, plain) = self.add(NodeKind::Code, plain, at, end),
                        None => at += run,
                    }
                }
                byte @ (b'*' | b'_' | b'~') => {
                    let run = run_of(bytes, at);
                    let (opens, closes) = sides(source, at, run);
                    if (opens || closes) && (byte != b'~' || run <= 2) {
                        (at, plain) = self.add(NodeKind::Mark(self.marks.len() as u32), plain, at, at + run);
                        self.add_mark(byte, run as u32, opens, closes);
                    } else {
                        at += run;
                    }
                }
                b'<' => {
                    if let Some((end, mail)) = address(bytes, at) {
                        let text = &source[at + 1..end - 1];
                        let target = targets.add(if mail { "mailto:" } else { "" }, text);
                        self.add_text(plain, at);
                        self.add(NodeKind::Address(target), at + 1, at + 1, end - 1);
                        (at, plain) = (end, end);
                    } else if let Some(end) = html_end(source, at, &mut self.missing) {
                        let tag = source[at + 1..end - 1].trim_end_matches([' ', '/']);
                        let kind = if tag.eq_ignore_ascii_case("br") { NodeKind::Char('\n') } else { NodeKind::Html };
                        (at, plain) = self.add(kind, plain, at, end);
                    } else {
                        at += 1;
                    }
                }
                b'!' if bytes.get(at + 1) != Some(&b'[') => at += 1,
                byte @ (b'[' | b'!') => {
                    let image = byte == b'!';
                    (at, plain) = self.add(NodeKind::Text, plain, at, at + 1 + usize::from(image));
                    if let Some(outer) = self.brackets.last_mut() {
                        outer.holds = true;
                    }
                    let (node, marks) = (self.nodes.len() as u32 - 1, self.marks.len() as u32);
                    self.brackets.push(Bracket { node, marks, start: at as u32, image, holds: false });
                }
                b']' => match self.close_bracket(source, at, targets) {
                    Closed::Link(bracket, target, end) => {
                        let image = bracket.image;
                        self.nodes[bracket.node as usize].kind = NodeKind::Open { target, image };
                        (at, plain) = self.add(NodeKind::Close { image }, plain, at, end);
                        self.match_marks(bracket.marks);
                        if !image {
                            self.dead = self.brackets.len();
                        }
                    }
                    Closed::Note(bracket, note) => {
                        // What was read inside the brackets is part of the name.
                        self.match_marks(bracket.marks);
                        self.nodes.truncate(bracket.node as usize);
                        let start = bracket.start as usize - 1;
                        self.add_text(start - usize::from(bracket.image), start);
                        (at, plain) = self.add(NodeKind::Note(note), start, start, at + 1);
                    }
                    Closed::Nothing => at += 1,
                },
                _ => match bare_address(source, plain, at, !self.brackets.is_empty()) {
                    Some((start, end, before)) => {
                        let target = targets.add(before, &source[start..end]);
                        (at, plain) = self.add(NodeKind::Address(target), plain, start, end);
                    }
                    None => at += 1,
                },
            }
        }
        self.add_text(plain, bytes.len());
        self.match_marks(0);
        self.write(source, out);
    }

    fn add_text(&mut self, start: usize, end: usize) {
        if start < end {
            self.nodes.push(Node { kind: NodeKind::Text, start: start as u32, end: end as u32 });
        }
    }

    /// Adds a node and the plain text before it; gives where to read on, and where plain text starts again.
    fn add(&mut self, kind: NodeKind, plain: usize, start: usize, end: usize) -> (usize, usize) {
        self.add_text(plain, start);
        self.nodes.push(Node { kind, start: start as u32, end: end as u32 });
        (end, end)
    }

    /// Takes the bracket that closes at `at` off the stack.
    fn close_bracket(&mut self, source: &str, at: usize, targets: &mut Targets) -> Closed {
        let Some(bracket) = self.brackets.pop() else { return Closed::Nothing };
        let dead = !bracket.image && self.brackets.len() < self.dead;
        self.dead = self.dead.min(self.brackets.len());
        if dead {
            return Closed::Nothing;
        }
        if let Some((target, end)) = self.target(source, at, &bracket, targets) {
            return Closed::Link(bracket, target, end);
        }
        let note = self.named_note(&source[bracket.start as usize - 1..=at], targets);
        note.map_or(Closed::Nothing, |note| Closed::Note(bracket, note))
    }

    /// The footnote that `text`, a pair of brackets, names.
    fn named_note(&self, text: &str, targets: &Targets) -> Option<u32> {
        if self.notes.is_empty() {
            return None;
        }
        let name = fold(note_name(text)?.0);
        let found = self.notes.partition_point(|n| targets.text_of(n.name) < name.as_str());
        self.notes.get(found).filter(|n| targets.text_of(n.name) == name).map(|_| found as u32)
    }

    /// What the bracket that closes at `at` links to, and where the link ends.
    fn target(&mut self, source: &str, at: usize, bracket: &Bracket, targets: &mut Targets) -> Option<(u32, usize)> {
        if let Some((target, title, end)) = inline_target(source, at + 1) {
            let number = targets.add("", &target);
            if let Some(title) = title.filter(|title| self.titles && !title.is_empty()) {
                let title = targets.add_text(&unescape(title));
                targets.add_title(title);
            }
            return Some((number, end));
        }
        let own = &source[bracket.start as usize..at];
        let (name, end) = match label(source, at + 1) {
            Some((name, end)) if !name.is_empty() => (name, end),
            _ if bracket.holds => return None,
            Some((_, end)) => (own, end),
            None => (own, at + 1),
        };
        if self.labels.is_empty() {
            return None;
        }
        let name = fold(name);
        let found = self.labels.partition_point(|l| targets.text_of(l.name) < name.as_str());
        let label = self.labels.get_mut(found).filter(|l| targets.text_of(l.name) == name)?;
        let number = *label.number.get_or_insert_with(|| {
            let number = targets.add_span(label.target);
            targets.add_title(label.title);
            number
        });
        Some((number, end))
    }

    fn add_mark(&mut self, byte: u8, length: u32, opens: bool, closes: bool) {
        let index = self.marks.len() as u32;
        if let Some(previous) = self.marks.get_mut(self.last_mark as usize) {
            previous.next = index;
        }
        let (previous, next) = (self.last_mark, NONE);
        let left = length;
        self.marks.push(Mark { byte, opens, closes, length, left, previous, next, starts: [0; 2], ends: [0; 2] });
        self.last_mark = index;
    }

    fn remove_mark(&mut self, index: u32) {
        let (previous, next) = (self.marks[index as usize].previous, self.marks[index as usize].next);
        if let Some(mark) = self.marks.get_mut(previous as usize) {
            mark.next = next;
        }
        match self.marks.get_mut(next as usize) {
            Some(mark) => mark.previous = previous,
            None => self.last_mark = previous,
        }
    }

    /// Pairs the open marks from `first` on, then forgets them.
    fn match_marks(&mut self, first: u32) {
        let mut closer = NONE;
        let mut at = self.last_mark;
        while at != NONE && at >= first {
            closer = at;
            at = self.marks[at as usize].previous;
        }
        // No mark before these can open for a closer of the same class.
        let mut lowest = [first; 14];
        while closer != NONE {
            let (byte, length) = (self.marks[closer as usize].byte, self.marks[closer as usize].length);
            let (opens, next) = (self.marks[closer as usize].opens, self.marks[closer as usize].next);
            if !self.marks[closer as usize].closes {
                closer = next;
                continue;
            }
            let class = match byte {
                b'~' => 11 + length as usize,
                _ => length as usize % 3 + if opens { 3 } else { 0 } + if byte == b'_' { 6 } else { 0 },
            };
            let mut opener = self.marks[closer as usize].previous;
            while opener != NONE && opener >= lowest[class] {
                let mark = &self.marks[opener as usize];
                // Marks that could both open and close only pair when their lengths do not add up to a multiple of 3.
                let odd =
                    (mark.closes || opens) && (mark.length + length).is_multiple_of(3) && !length.is_multiple_of(3);
                let fits = if byte == b'~' { mark.length == length } else { !odd };
                if mark.opens && mark.byte == byte && fits {
                    break;
                }
                opener = mark.previous;
            }
            if opener == NONE || opener < lowest[class] {
                lowest[class] = closer;
                if !opens {
                    self.remove_mark(closer);
                }
                closer = next;
                continue;
            }
            // Marks between the two are text.
            self.marks[opener as usize].next = closer;
            self.marks[closer as usize].previous = opener;
            let two = self.marks[opener as usize].left >= 2 && self.marks[closer as usize].left >= 2;
            let used = if two { 2 } else { 1 };
            let style = usize::from(byte != b'~' && !two);
            self.marks[opener as usize].starts[style] += 1;
            self.marks[closer as usize].ends[style] += 1;
            self.marks[opener as usize].left -= used;
            self.marks[closer as usize].left -= used;
            if self.marks[opener as usize].left == 0 {
                self.remove_mark(opener);
            }
            if self.marks[closer as usize].left == 0 {
                self.remove_mark(closer);
                closer = next;
            }
        }
        while self.last_mark != NONE && self.last_mark >= first {
            self.last_mark = self.marks[self.last_mark as usize].previous;
        }
        if let Some(mark) = self.marks.get_mut(self.last_mark as usize) {
            mark.next = NONE;
        }
    }

    /// Turns the nodes into runs.
    fn write(&self, source: &str, out: &mut Content) {
        // Open styles: strong, emphasis, strikethrough.
        let mut open = [0u32; 3];
        let (mut link, mut images) = (None, 0usize);
        // The run being written may grow.
        let mut grows = false;
        for node in &self.nodes {
            let text = &source[node.start as usize..node.end as usize];
            let mut character = [0; 4];
            let (text, own, address) = match node.kind {
                NodeKind::Text => (text, 0, None),
                NodeKind::Char(c) => (&*c.encode_utf8(&mut character), 0, None),
                NodeKind::Code => (code_text(text), CODE, None),
                NodeKind::Html => (text, HTML, None),
                NodeKind::Address(target) => (text, 0, Some(target)),
                NodeKind::Mark(index) => {
                    let mark = &self.marks[index as usize];
                    let styles = if mark.byte == b'~' { [2, 2] } else { [0, 1] };
                    (0..2).for_each(|i| open[styles[i]] -= mark.ends[i]);
                    let left = &text[..mark.left as usize];
                    write_run(left, style_of(open), link, images > 0, &mut grows, out);
                    (0..2).for_each(|i| open[styles[i]] += mark.starts[i]);
                    continue;
                }
                NodeKind::Note(footnote) if images == 0 => {
                    let name = &text[2..text.len() - 1];
                    let start = out.text.len();
                    out.text.push_str(name);
                    let style = style_of(open) | FOOTNOTE | if link.is_some() { LINK } else { 0 };
                    let text = Span::new(start, out.text.len());
                    out.runs.push(Run { text, style, link: link.unwrap_or(0), image: 0, footnote });
                    continue;
                }
                NodeKind::Note(_) => (text, 0, None),
                NodeKind::Open { target, image: true } => {
                    if images == 0 {
                        let start = Span::new(out.text.len(), out.text.len());
                        let style = style_of(open) | IMAGE | if link.is_some() { LINK } else { 0 };
                        out.runs.push(Run { text: start, style, link: link.unwrap_or(0), image: target, footnote: 0 });
                    }
                    images += 1;
                    continue;
                }
                NodeKind::Close { image: true } => {
                    images -= 1;
                    continue;
                }
                NodeKind::Open { target, .. } => {
                    link = if images > 0 { link } else { Some(target) };
                    continue;
                }
                NodeKind::Close { .. } => {
                    link = if images > 0 { link } else { None };
                    continue;
                }
            };
            if matches!(node.kind, NodeKind::Code) && text.contains('\n') {
                let text = text.replace('\n', " ");
                write_run(&text, style_of(open) | own, link, images > 0, &mut grows, out);
            } else {
                write_run(text, style_of(open) | own, link.or(address), images > 0, &mut grows, out);
            }
        }
    }
}

fn style_of(open: [u32; 3]) -> u8 {
    [STRONG, EMPHASIS, STRIKE]
        .iter()
        .zip(open)
        .fold(0, |style, (bit, count)| if count > 0 { style | bit } else { style })
}

/// Adds text to the last run when its style is the same, and to the description of an open image in any case.
fn write_run(text: &str, style: u8, link: Option<u32>, image: bool, grows: &mut bool, out: &mut Content) {
    if text.is_empty() {
        return;
    }
    let start = out.text.len();
    out.text.push_str(text);
    let end = out.text.len();
    let style = style | if link.is_some() { LINK } else { 0 };
    let link = link.unwrap_or(0);
    if let Some(last) = out.runs.last_mut()
        && (image || (*grows && last.style == style && last.link == link))
    {
        last.text.end = end as u32;
        return;
    }
    out.runs.push(Run { text: Span::new(start, end), style, link, ..Run::default() });
    *grows = true;
}

/// The code between backticks, without the blank that sets it apart from them.
fn code_text(text: &str) -> &str {
    let ticks = text.bytes().take_while(|&b| b == b'`').count();
    let code = &text[ticks..text.len() - ticks];
    let blank = |b: Option<&u8>| matches!(b, Some(b' ' | b'\n'));
    let bytes = code.as_bytes();
    let apart = blank(bytes.first()) && blank(bytes.last()) && bytes.iter().any(|b| !matches!(b, b' ' | b'\n'));
    if apart { &code[1..code.len() - 1] } else { code }
}

/// The end of the code that `run` backticks at `at` open.
fn closing_ticks(bytes: &[u8], at: usize, run: usize) -> Option<usize> {
    if run > MAX_TICKS {
        return None;
    }
    let mut i = at + run;
    while let Some(found) = bytes[i..].iter().position(|&b| b == b'`') {
        let length = run_of(bytes, i + found);
        i += found + length;
        if length == run {
            return Some(i);
        }
    }
    None
}

/// The length of the run of one mark at `at`.
fn run_of(bytes: &[u8], at: usize) -> usize {
    bytes[at..].iter().take_while(|&&b| b == bytes[at]).count()
}

/// Marks and symbols. Letters of any script, with their accents, are not among them.
fn is_mark(c: char) -> bool {
    let other = matches!(c as u32, 0xA1..=0xBF | 0xD7 | 0xF7 | 0x2010..=0x2BFF | 0x2E00..=0x2E7F | 0x3001..=0x3030
        | 0xFE10..=0xFE1F | 0xFE30..=0xFE6B | 0xFF01..=0xFF65 | 0x1F000..=0x1FAFF);
    c.is_ascii_punctuation() || (other && !c.is_alphanumeric())
}

/// Whether the run of marks at `at` may open and close a style, by what stands on both sides of it.
fn sides(source: &str, at: usize, run: usize) -> (bool, bool) {
    let before = source[..at].chars().next_back().unwrap_or(' ');
    let after = source[at + run..].chars().next().unwrap_or(' ');
    let (blank_before, blank_after) = (before.is_whitespace(), after.is_whitespace());
    let (mark_before, mark_after) = (is_mark(before), is_mark(after));
    let left = !blank_after && (!mark_after || blank_before || mark_before);
    let right = !blank_before && (!mark_before || blank_after || mark_after);
    if source.as_bytes()[at] == b'_' {
        return (left && (!right || mark_before), right && (!left || mark_after));
    }
    (left, right)
}

/// The character `&name;` or `&#number;` at `at` stands for, and where it ends.
fn entity(source: &str, at: usize) -> Option<(char, usize)> {
    let rest = &source.as_bytes()[at + 1..];
    let length = rest.iter().take(10).position(|&b| b == b';')?;
    let end = at + length + 2;
    let name = source.get(at + 1..end - 1)?;
    let Some(number) = name.strip_prefix('#') else {
        return Some((named(name)?, end));
    };
    let (digits, base) = number.strip_prefix(['x', 'X']).map_or((number, 10), |digits| (digits, 16));
    if digits.is_empty() || digits.len() > 7 || !digits.chars().all(|c| c.is_digit(base)) {
        return None;
    }
    let c = char::from_u32(u32::from_str_radix(digits, base).ok()?).unwrap_or('\u{FFFD}');
    // A break or another control character is not a way to lay out text.
    let c = if c == '\0' { '\u{FFFD}' } else { c };
    Some((if c.is_control() { ' ' } else { c }, end))
}

/// `text` with its escapes and character references read.
pub(super) fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['\\', '&']) {
        out.push_str(&rest[..at]);
        if let Some((c, end)) = if rest.as_bytes()[at] == b'&' { entity(rest, at) } else { None } {
            out.push(c);
            rest = &rest[end..];
            continue;
        }
        let escapes = rest.as_bytes()[at] == b'\\' && rest[at + 1..].starts_with(|c: char| c.is_ascii_punctuation());
        let end = at + 1 + usize::from(escapes);
        out.push_str(&rest[at + usize::from(escapes)..end]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn skip_blanks(bytes: &[u8], at: usize) -> usize {
    at + bytes[at..].iter().take_while(|b| b.is_ascii_whitespace()).count()
}

/// `[name]` at `at`: the name, and where it ends.
fn label(source: &str, at: usize) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(at) != Some(&b'[') {
        return None;
    }
    let mut end = at + 1;
    while end - at <= MAX_LABEL + 1 {
        match bytes.get(end)? {
            b']' => return Some((&source[at + 1..end], end + 1)),
            b'[' => return None,
            b'\\' => end += 2,
            _ => end += 1,
        }
    }
    None
}

/// `[^name]` at the start of `text`: the name, and where it ends.
fn note_name(text: &str) -> Option<(&str, usize)> {
    let (name, end) = label(text, 0)?;
    let name = name.strip_prefix('^').filter(|name| !name.is_empty() && !name.contains(char::is_whitespace))?;
    Some((name, end))
}

/// `[^name]:` at the start of a line: the name, and how long this is.
pub(super) fn footnote(line: &str) -> Option<(&str, usize)> {
    let (name, end) = note_name(line)?;
    line[end..].starts_with(':').then_some((name, end + 1))
}

/// Labels are equal when they differ only in case and blanks.
pub(super) fn fold(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for word in name.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        // Down and up again joins letters with more than one form, such as the sharp s.
        out.push_str(&word.to_lowercase().to_uppercase());
    }
    out
}

/// `<target>` or a target without blanks: the target, and where it ends.
fn destination(source: &str, at: usize) -> Option<(String, usize)> {
    let bytes = source.as_bytes();
    let mut end = at;
    if bytes.get(at) == Some(&b'<') {
        loop {
            end += 1;
            match bytes.get(end)? {
                b'>' => return Some((unescape(&source[at + 1..end]), end + 1)),
                b'<' | b'\n' => return None,
                b'\\' if bytes.get(end + 1).is_some_and(u8::is_ascii_punctuation) => end += 1,
                _ => {}
            }
        }
    }
    let mut depth = 0;
    while let Some(&byte) = bytes.get(end) {
        match byte {
            b'\\' if bytes.get(end + 1).is_some_and(u8::is_ascii_punctuation) => end += 1,
            b'(' if depth == MAX_BRACKETS => return None,
            b'(' => depth += 1,
            b')' if depth == 0 => break,
            b')' => depth -= 1,
            _ if byte == b' ' || byte.is_ascii_control() => break,
            _ => {}
        }
        end += 1;
    }
    (depth == 0).then(|| (unescape(&source[at..end]), end))
}

/// The title in quotes or brackets at `at`, as it is written, and where it ends.
fn title(source: &str, at: usize) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    let close = match bytes.get(at)? {
        b'(' => b')',
        quote @ (b'"' | b'\'') => *quote,
        _ => return None,
    };
    let mut end = at + 1;
    loop {
        match *bytes.get(end)? {
            b'\\' => end += 1,
            byte if byte == close => return Some((&source[at + 1..end], end + 1)),
            b'(' if close == b')' => return None,
            _ => {}
        }
        end += 1;
    }
}

/// `(target "title")` at `at`: the target, the title as it is written, and where it ends.
fn inline_target(source: &str, at: usize) -> Option<(String, Option<&str>, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(at) != Some(&b'(') {
        return None;
    }
    let (target, end) = destination(source, skip_blanks(bytes, at + 1))?;
    let (mut close, mut name) = (skip_blanks(bytes, end), None);
    if close > end && bytes.get(close) != Some(&b')') {
        let (text, end) = title(source, close)?;
        (close, name) = (skip_blanks(bytes, end), Some(text));
    }
    (bytes.get(close) == Some(&b')')).then_some((target, name, close + 1))
}

/// The label and target of the link definition at the start of `text`, whose lines end with a break, its title as it is
/// written, and where it ends.
pub(super) fn definition(text: &str) -> Option<(String, String, Option<&str>, usize)> {
    let bytes = text.as_bytes();
    let (name, end) = label(text, 0)?;
    // Footnotes are written the same way and stay text.
    let name = Some(fold(name)).filter(|n| !n.is_empty() && !n.starts_with('^'))?;
    if bytes.get(end) != Some(&b':') {
        return None;
    }
    let start = skip_blanks(bytes, end + 1);
    let (target, end) = destination(text, start)?;
    if end == start {
        return None;
    }
    // The end of the line, when nothing else is on it.
    let line_end = |at: usize| {
        let rest = &bytes[at..];
        let blanks = rest.iter().take_while(|b| matches!(b, b' ' | b'\t' | b'\r')).count();
        (rest.get(blanks) == Some(&b'\n')).then_some(at + blanks + 1)
    };
    let next = skip_blanks(bytes, end);
    let titled = if next > end { title(text, next) } else { None };
    if let Some((title, after)) = titled.and_then(|(title, end)| Some((title, line_end(end)?))) {
        return Some((name, target, Some(title), after));
    }
    Some((name, target, None, line_end(end)?))
}

/// `<scheme:rest>` or `<name@host>` at `at`: where it ends, and whether it is a mail address.
fn address(bytes: &[u8], at: usize) -> Option<(usize, bool)> {
    let text = &bytes[at + 1..];
    let length = text.iter().position(|&b| b <= b' ' || b == b'<' || b == b'>' || b == 0x7F)?;
    if text[length] != b'>' {
        return None;
    }
    let text = &text[..length];
    let scheme = text.iter().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')).count();
    let end = at + length + 2;
    if (2..=32).contains(&scheme) && text.get(scheme) == Some(&b':') && text[0].is_ascii_alphabetic() {
        return Some((end, false));
    }
    let name = text.iter().position(|&b| b == b'@')?;
    let local = |b: &u8| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(b);
    let host = &text[name + 1..];
    let fits = name > 0 && text[..name].iter().all(local) && host.len() <= MAX_HOST;
    let part = |p: &[u8]| {
        let edge = |b: Option<&u8>| b.is_some_and(u8::is_ascii_alphanumeric);
        edge(p.first()) && edge(p.last()) && p.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    };
    (fits && host.split(|&b| b == b'.').all(part)).then_some((end, true))
}

/// The end of the tag, comment or the like at `at`.
fn html_end(source: &str, at: usize, missing: &mut [bool; 4]) -> Option<usize> {
    let rest = &source[at..];
    let (kind, skip) = if rest.starts_with("<!--") {
        // `<!-->` is a whole comment.
        (0, 2)
    } else if rest.starts_with("<?") {
        (1, 2)
    } else if rest.starts_with("<![CDATA[") {
        (2, 9)
    } else if rest.starts_with("<!") && rest[2..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        (3, 2)
    } else {
        return tag_end(source.as_bytes(), at);
    };
    if missing[kind] {
        return None;
    }
    let found = rest[skip..].find(HTML_ENDS[kind]);
    missing[kind] = found.is_none();
    found.map(|end| at + skip + end + HTML_ENDS[kind].len())
}

/// The end of the start or end tag at `at`, when it is written in full.
pub(super) fn tag_end(bytes: &[u8], at: usize) -> Option<usize> {
    let count = |from: usize, fits: fn(&u8) -> bool| bytes[from..].iter().take_while(|b| fits(b)).count();
    let closes = bytes.get(at + 1) == Some(&b'/');
    let mut end = at + 1 + usize::from(closes);
    if !bytes.get(end)?.is_ascii_alphabetic() {
        return None;
    }
    end += count(end, |b| b.is_ascii_alphanumeric() || *b == b'-');
    loop {
        let next = skip_blanks(bytes, end);
        match bytes.get(next)? {
            b'>' => return Some(next + 1),
            b'/' if !closes => return (bytes.get(next + 1) == Some(&b'>')).then_some(next + 2),
            b if !closes && next > end && (b.is_ascii_alphabetic() || matches!(b, b'_' | b':')) => {}
            _ => return None,
        }
        end = next + count(next, |b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'-'));
        let equals = skip_blanks(bytes, end);
        if bytes.get(equals) != Some(&b'=') {
            continue;
        }
        let value = skip_blanks(bytes, equals + 1);
        end = match *bytes.get(value)? {
            quote @ (b'"' | b'\'') => value + 2 + bytes[value + 1..].iter().position(|&b| b == quote)?,
            _ => {
                let plain = |b: &u8| !b.is_ascii_whitespace() && !b"\"'=<>`".contains(b);
                value + Some(count(value, plain)).filter(|&n| n > 0)?
            }
        };
    }
}

/// A web or mail address written as plain text, found by the `:`, `@` or `w` at `at` in it. `plain` is where the
/// text before it starts, and `inside` tells of an open bracket, which the address may not close. Gives its start and
/// end, and what its target has before it.
fn bare_address(source: &str, plain: usize, at: usize, inside: bool) -> Option<(usize, usize, &'static str)> {
    let bytes = source.as_bytes();
    let joined = |start: usize| source[..start].chars().next_back().is_some_and(char::is_alphanumeric);
    match bytes[at] {
        b'@' => {
            let name = |b: &&u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+');
            let start = at - bytes[plain..at].iter().rev().take_while(name).count();
            let length = bytes[at + 1..].iter().take(MAX_HOST + 1).take_while(|b| name(b) && **b != b'+').count();
            // A dot after the address ends the sentence.
            let host = source[at + 1..at + 1 + length].trim_end_matches('.');
            let fits = start < at && length <= MAX_HOST && host.contains('.') && !host.contains("..");
            let ends = host.ends_with(|c: char| c.is_ascii_alphanumeric()) && !host.starts_with('.');
            (fits && ends).then_some((start, at + 1 + host.len(), "mailto:"))
        }
        b'w' => {
            let before = bytes[..at].last().is_some_and(|b| matches!(b, b'.' | b'/' | b'-' | b'@' | b':'));
            if before || joined(at) || !source[at..].starts_with("www.") {
                return None;
            }
            let host = host_end(source, at)?;
            source[at + 4..host]
                .trim_end_matches('.')
                .contains('.')
                .then(|| (at, address_end(source, at, host, inside), "http://"))
        }
        _ => {
            let start = ["https", "http", "ftp"].iter().find_map(|scheme| {
                let start = at.checked_sub(scheme.len()).filter(|&s| s >= plain)?;
                bytes[start..at].eq_ignore_ascii_case(scheme.as_bytes()).then_some(start)
            })?;
            if joined(start) || !source[at..].starts_with("://") {
                return None;
            }
            let host = host_end(source, at + 3)?;
            Some((start, address_end(source, at + 3, host, inside), ""))
        }
    }
}

/// The end of the host name at `at`.
fn host_end(source: &str, at: usize) -> Option<usize> {
    let name = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_');
    // One character past the longest name is enough to refuse it.
    let length: usize = source[at..].chars().take(MAX_HOST + 1).take_while(|&c| name(c)).map(char::len_utf8).sum();
    let host = &source[at..at + length];
    let fits = length <= MAX_HOST && host.starts_with(char::is_alphanumeric);
    // The last two parts of a name have no underscore.
    (fits && !host.rsplit('.').take(2).any(|part| part.contains('_'))).then_some(at + length)
}

/// Where an address with its path ends: at a blank, without the marks that belong to the sentence around it.
fn address_end(source: &str, start: usize, host: usize, inside: bool) -> usize {
    let stops = |c: char| c.is_whitespace() || c == '<' || (inside && c == ']');
    let mut end = source[host..].find(stops).map_or(source.len(), |i| host + i);
    let bytes = source.as_bytes();
    let count = |byte: u8| bytes[start..end].iter().filter(|&&b| b == byte).count();
    let (opened, mut closed) = (count(b'('), count(b')'));
    while end > start {
        match bytes[end - 1] {
            b')' if closed > opened => closed -= 1,
            b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' | b'\'' | b'"' => {}
            b';' => {
                let name = bytes[start..end - 1].iter().rev().take_while(|b| b.is_ascii_alphanumeric()).count();
                let reference = end - 1 - name;
                if name > 0 && reference > start && bytes[reference - 1] == b'&' {
                    end = reference;
                }
            }
            _ => break,
        }
        end -= 1;
    }
    end
}
