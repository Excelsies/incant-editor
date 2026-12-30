//! Finds the blocks: which quotes and list items each line goes on, and what starts or ends on it.

use super::content::cells;
use super::inline::{self, Inline, Label, Note};
use super::{Alert, Block, BlockKind, MAX_DEPTH, Markdown, Span, Targets, Task};
use crate::text::Text;
use std::ops::Range;

/// An open quote, list item or footnote.
struct Container {
    block: usize,
    /// The columns the lines of an item or a footnote are indented by; nothing for a quote.
    indent: Option<usize>,
    /// Nothing is in it yet.
    empty: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HtmlEnd {
    /// The end tag of a script, a style or text kept as it is.
    Raw,
    Mark(&'static str),
    BlankLine,
}

impl HtmlEnd {
    /// Whether the block ends on `line`, or before it when it is blank.
    pub(crate) fn is_on(self, line: &str) -> bool {
        match self {
            HtmlEnd::Raw => {
                let line = line.to_ascii_lowercase();
                ["</script>", "</pre>", "</style>", "</textarea>"].iter().any(|tag| line.contains(tag))
            }
            HtmlEnd::Mark(mark) => line.contains(mark),
            HtmlEnd::BlankLine => line.trim_ascii().is_empty(),
        }
    }
}

/// The open block that takes lines of text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Leaf {
    None,
    Paragraph,
    Heading,
    Table,
    Html(HtmlEnd),
    Indented,
    Fence { mark: u8, run: usize, indent: usize },
}

struct Reader {
    blocks: Vec<Block>,
    lines: Range<usize>,
    extras: bool,
    /// The text of the blocks that stay. Code has the word that names its language on a line before it, and a table
    /// has all of its lines. A footnote has its name.
    raw: String,
    labels: Vec<Label>,
    notes: Vec<Note>,
    targets: Targets,
    containers: Vec<Container>,
    /// The mark and number of the item that was the last block at each depth.
    siblings: [Option<(u8, u32)>; MAX_DEPTH + 2],
    leaf: Leaf,
    leaf_block: usize,
    /// The leaf is the first block of a list item.
    leaf_leads: bool,
    /// Where the leaf's text starts in `raw`.
    leaf_start: usize,
    /// The last line that had something on it.
    last: usize,
}

/// A place in a line that counts columns, where a tab goes on to the next multiple of four.
struct Cursor<'a> {
    line: &'a str,
    at: usize,
    column: usize,
    /// `at` is a tab of which some columns were passed.
    split: bool,
    /// The next character that is not a blank, and its column.
    next: usize,
    next_column: usize,
}

impl<'a> Cursor<'a> {
    fn new(line: &'a str) -> Self {
        let mut cursor = Self { line, at: 0, column: 0, split: false, next: 0, next_column: 0 };
        cursor.look();
        cursor
    }

    fn look(&mut self) {
        (self.next, self.next_column) = (self.at, self.column);
        while let Some(byte) = self.line.as_bytes().get(self.next) {
            match byte {
                b' ' | b'\r' => self.next_column += 1,
                b'\t' => self.next_column += 4 - self.next_column % 4,
                _ => return,
            }
            self.next += 1;
        }
    }

    fn indent(&self) -> usize {
        self.next_column - self.column
    }

    fn is_blank(&self) -> bool {
        self.next == self.line.len()
    }

    /// The text after the blanks.
    fn text(&self) -> &'a str {
        &self.line[self.next..]
    }

    /// Goes past the blanks and `count` bytes after them.
    fn pass(&mut self, count: usize) {
        (self.at, self.column, self.split) = (self.next + count, self.next_column + count, false);
        self.look();
    }

    /// Goes past `columns` of blanks, or as many as there are.
    fn skip(&mut self, columns: usize) {
        let mut left = columns.min(self.indent());
        while left > 0 {
            let width = if self.line.as_bytes()[self.at] == b'\t' { 4 - self.column % 4 } else { 1 };
            let step = width.min(left);
            self.split = step < width;
            self.at += usize::from(!self.split);
            self.column += step;
            left -= step;
        }
    }

    /// Adds the rest of the line with its blanks to `out`.
    fn rest_into(&self, out: &mut String) {
        if self.split {
            (self.column % 4..4).for_each(|_| out.push(' '));
        }
        out.push_str(&self.line[self.at + usize::from(self.split)..]);
    }
}

pub(super) fn read(text: &Text, lines: Range<usize>, extras: bool) -> Markdown {
    let mut reader = Reader {
        blocks: Vec::new(),
        lines,
        extras,
        raw: String::new(),
        labels: Vec::new(),
        notes: Vec::new(),
        targets: Targets::default(),
        containers: Vec::new(),
        siblings: [None; MAX_DEPTH + 2],
        leaf: Leaf::None,
        leaf_block: 0,
        leaf_leads: false,
        leaf_start: 0,
        last: 0,
    };
    let count = text.line_count();
    let mut number = reader.front_matter(text);
    let mut source = text.lines_from(number);
    let mut line = String::new();
    while source.next_into(&mut line) {
        // What follows the last line break is a line only when something is on it.
        if number + 1 < count || !line.is_empty() {
            reader.line(number, &line);
        }
        number += 1;
    }
    reader.close_to(0);
    let (mut labels, mut notes, targets) = (reader.labels, reader.notes, reader.targets);
    // The first definition of a label counts, so equal ones keep their order.
    labels.sort_by(|a, b| targets.text_of(a.name).cmp(targets.text_of(b.name)));
    notes.sort_by(|a, b| targets.text_of(a.name).cmp(targets.text_of(b.name)));
    let inline = Inline::new(labels, notes, extras);
    Markdown { blocks: reader.blocks, targets, source: reader.raw, extras, inline, lexers: Vec::new() }
}

/// The lines of the front matter at the start of a document, with those around it.
pub(crate) fn front_matter(text: &Text) -> usize {
    let (mut source, mut line) = (text.lines_from(0), String::new());
    source.next_into(&mut line);
    if line.trim_end() != "---" {
        return 0;
    }
    let mut count = 1;
    while source.next_into(&mut line) {
        let end = line.trim_end();
        // Two rules with text between them have a blank line after the first.
        if count == 1 && end.is_empty() {
            break;
        }
        count += 1;
        if matches!(end, "---" | "...") {
            return count;
        }
    }
    0
}

impl Reader {
    /// Reads the block between two lines of dashes at the start of the file; gives the lines it takes.
    fn front_matter(&mut self, text: &Text) -> usize {
        let count = front_matter(text);
        if count > 0 {
            self.open(BlockKind::FrontMatter(1), 0, Leaf::Fence { mark: 0, run: 0, indent: 0 });
            self.touch(count - 1);
            self.raw.push_str("YAML\n");
            let (mut source, mut line) = (text.lines_from(1), String::new());
            for _ in 0..count - 2 {
                source.next_into(&mut line);
                self.raw.push_str(&line);
                self.raw.push('\n');
            }
            self.close_leaf();
        }
        count
    }

    fn push(&mut self, kind: BlockKind, line: usize) -> usize {
        let depth = self.containers.len();
        self.siblings[depth] = None;
        if let Some(container) = self.containers.last_mut() {
            container.empty = false;
        }
        self.last = line;
        let line = line as u32;
        let depth = depth as u8;
        self.blocks.push(Block { kind, depth, first: line, last: line, html: false, source: Span::default() });
        self.blocks.len() - 1
    }

    fn open(&mut self, kind: BlockKind, line: usize, leaf: Leaf) {
        self.leaf_leads = self.containers.last().is_some_and(|c| c.empty && c.indent.is_some());
        self.leaf_block = self.push(kind, line);
        self.leaf = leaf;
        self.leaf_start = self.raw.len();
    }

    fn open_container(&mut self, kind: BlockKind, line: usize, indent: Option<usize>) {
        let block = self.push(kind, line);
        self.containers.push(Container { block, indent, empty: true });
        self.siblings[self.containers.len()] = None;
    }

    /// The leaf has something on `line`.
    fn touch(&mut self, line: usize) {
        self.last = line;
        self.blocks[self.leaf_block].last = line as u32;
    }

    /// Whether a block was asked for. One that was not is dropped as soon as it ends.
    fn stays(&self, block: usize) -> bool {
        let block = &self.blocks[block];
        (block.first as usize) < self.lines.end && block.last as usize >= self.lines.start
    }

    /// Ends the leaf and the containers inside the first `depth`.
    fn close_to(&mut self, depth: usize) {
        self.close_leaf();
        while self.containers.len() > depth {
            let Some(container) = self.containers.pop() else { return };
            self.blocks[container.block].last = self.last as u32;
            if !self.stays(container.block) {
                self.blocks.truncate(container.block);
            }
        }
    }

    fn close_leaf(&mut self) {
        let leaf = std::mem::replace(&mut self.leaf, Leaf::None);
        match leaf {
            Leaf::None => return,
            Leaf::Paragraph => {
                self.take_task();
                self.take_definitions();
            }
            Leaf::Indented => {
                let kept = self.raw[self.leaf_start..].trim_end_matches([' ', '\t', '\r', '\n']).len();
                let end = self.leaf_start + kept;
                self.raw.truncate(end);
                self.raw.push('\n');
            }
            Leaf::Heading | Leaf::Table | Leaf::Html(_) | Leaf::Fence { .. } => {}
        }
        let mut end = self.raw.len();
        if !matches!(leaf, Leaf::Indented | Leaf::Fence { .. }) {
            end = self.leaf_start + self.raw[self.leaf_start..].trim_ascii_end().len();
        }
        let gone = leaf == Leaf::Paragraph && end == self.leaf_start;
        if gone || !self.stays(self.leaf_block) {
            self.blocks.truncate(self.leaf_block);
            self.raw.truncate(self.leaf_start);
        } else {
            let block = &mut self.blocks[self.leaf_block];
            block.html = matches!(leaf, Leaf::Html(_));
            block.source = Span::new(self.leaf_start, end);
        }
    }

    /// Moves `[x]` at the start of an item's first paragraph to the item.
    fn take_task(&mut self) {
        let text = &self.raw.as_bytes()[self.leaf_start..];
        let task = match text {
            [b'[', b' ', b']', b' ' | b'\t' | b'\n', ..] => Task::Open,
            [b'[', b'x' | b'X', b']', b' ' | b'\t' | b'\n', ..] => Task::Done,
            _ => return,
        };
        let blanks = text[3..].iter().take_while(|b| b.is_ascii_whitespace()).count();
        let leads = self.leaf_leads && 3 + blanks < text.len();
        let Some(parent) = self.containers.last().filter(|_| leads) else { return };
        if let BlockKind::Item { task: state, .. } = &mut self.blocks[parent.block].kind {
            *state = task;
            self.leaf_start += 3 + blanks;
        }
    }

    /// Takes the link definitions that start the paragraph out of it.
    fn take_definitions(&mut self) {
        while let Some((name, target, title, end)) = inline::definition(&self.raw[self.leaf_start..]) {
            let (name, target) = (self.targets.add_text(&name), self.targets.add_text(&target));
            let title = title.filter(|_| self.extras).map(inline::unescape).unwrap_or_default();
            let title = if title.is_empty() { Span::default() } else { self.targets.add_text(&title) };
            self.labels.push(Label { name, target, title, number: None });
            let lines = self.raw.as_bytes()[self.leaf_start..][..end].iter().filter(|&&b| b == b'\n').count();
            self.blocks[self.leaf_block].first += lines as u32;
            self.leaf_start += end;
        }
    }

    fn add_line(&mut self, number: usize, text: &str) {
        self.raw.push_str(text);
        self.raw.push('\n');
        self.touch(number);
    }

    fn add_code(&mut self, number: usize, cursor: &Cursor) {
        // Blank lines count once more code follows them.
        if self.leaf != Leaf::Indented || !cursor.is_blank() {
            self.touch(number);
        }
        // A block that starts after the lines asked for is only followed to its end.
        if (self.blocks[self.leaf_block].first as usize) < self.lines.end {
            cursor.rest_into(&mut self.raw);
            self.raw.push('\n');
        }
    }

    /// Reads a line into the leaf when that takes lines as they are; false when the line is to be read as usual.
    fn goes_on(&mut self, number: usize, cursor: &mut Cursor) -> bool {
        match self.leaf {
            Leaf::Fence { mark, run, indent } => {
                let text = cursor.text().as_bytes();
                let marks = text.iter().take_while(|&&b| b == mark).count();
                if cursor.indent() < 4 && marks >= run && text[marks..].trim_ascii_end().is_empty() {
                    self.touch(number);
                    self.close_leaf();
                } else {
                    cursor.skip(indent);
                    self.add_code(number, cursor);
                }
                true
            }
            Leaf::Html(end) => {
                if end == HtmlEnd::BlankLine && cursor.is_blank() {
                    self.close_leaf();
                } else {
                    self.add_html(number, cursor, end);
                }
                true
            }
            Leaf::Indented if cursor.indent() >= 4 || cursor.is_blank() => {
                cursor.skip(4);
                self.add_code(number, cursor);
                true
            }
            _ => false,
        }
    }

    fn add_html(&mut self, number: usize, cursor: &Cursor, end: HtmlEnd) {
        cursor.rest_into(&mut self.raw);
        self.raw.push('\n');
        self.touch(number);
        if end.is_on(cursor.text()) {
            self.close_leaf();
        }
    }

    fn line(&mut self, number: usize, line: &str) {
        let mut cursor = Cursor::new(line);
        let mut depth = 0;
        for container in &self.containers {
            match container.indent {
                None if cursor.indent() < 4 && cursor.text().starts_with('>') => {
                    cursor.pass(1);
                    cursor.skip(1);
                }
                // An item may start with one blank line, not with two.
                Some(indent) if if cursor.is_blank() { !container.empty } else { cursor.indent() >= indent } => {
                    cursor.skip(indent);
                }
                _ => break,
            }
            depth += 1;
        }
        let whole = depth == self.containers.len();
        if whole && self.goes_on(number, &mut cursor) {
            return;
        }
        // The line may add to an open paragraph even without the marks of the quotes and items around it.
        let mut open = self.leaf == Leaf::Paragraph;
        while !cursor.is_blank() {
            let text = cursor.text();
            let bytes = text.as_bytes();
            if cursor.indent() >= 4 {
                if open {
                    break;
                }
                self.close_to(depth);
                self.open(BlockKind::Code(number as u32), number, Leaf::Indented);
                self.raw.push('\n');
                cursor.skip(4);
                self.add_code(number, &cursor);
                return;
            }
            if bytes[0] == b'>' && depth < MAX_DEPTH {
                self.close_to(depth);
                self.open_container(BlockKind::Quote, number, None);
                cursor.pass(1);
                cursor.skip(1);
                (depth, open) = (depth + 1, false);
                continue;
            }
            if let Some((level, title)) = heading(text) {
                self.close_to(depth);
                self.open(BlockKind::Heading(level), number, Leaf::Heading);
                self.raw.push_str(title);
                self.close_leaf();
                return;
            }
            if let Some(run) = fence(bytes) {
                self.close_to(depth);
                let info = text[run..].trim();
                let end = info.find(char::is_whitespace).unwrap_or(info.len());
                let kind = BlockKind::Code(number as u32 + 1);
                self.open(kind, number, Leaf::Fence { mark: bytes[0], run, indent: cursor.indent() });
                self.raw.push_str(&inline::unescape(&info[..end]));
                self.raw.push('\n');
                return;
            }
            if let Some(end) = html_start(text, open) {
                self.close_to(depth);
                self.open(BlockKind::Paragraph, number, Leaf::Html(end));
                self.add_html(number, &cursor, end);
                return;
            }
            if open && whole && matches!(bytes[0], b'=' | b'-') && is_underline(bytes) {
                self.take_definitions();
                if self.raw.len() > self.leaf_start {
                    self.touch(number);
                    self.leaf = Leaf::Heading;
                    self.blocks[self.leaf_block].kind = BlockKind::Heading(if bytes[0] == b'=' { 1 } else { 2 });
                    self.close_leaf();
                    return;
                }
                self.close_leaf();
                open = false;
            }
            if is_rule(bytes) {
                self.close_to(depth);
                self.push(BlockKind::Rule, number);
                if !self.stays(self.blocks.len() - 1) {
                    self.blocks.pop();
                }
                return;
            }
            if self.extras
                && depth < MAX_DEPTH
                && let Some((name, width)) = inline::footnote(text)
            {
                self.close_to(depth);
                self.open_footnote(number, name);
                cursor.pass(width);
                cursor.skip(cursor.indent());
                (depth, open) = (depth + 1, false);
                continue;
            }
            if let Some(mark) = list_mark(bytes)
                && depth < MAX_DEPTH
                && !(open && whole && !mark.interrupts(bytes))
            {
                self.close_to(depth);
                self.open_item(number, &mark, &mut cursor);
                (depth, open) = (depth + 1, false);
                continue;
            }
            if open && whole && self.open_table(number, text) {
                return;
            }
            break;
        }
        if cursor.is_blank() {
            self.close_to(depth);
        } else if open || (whole && self.leaf == Leaf::Table) {
            self.add_line(number, cursor.text());
        } else {
            self.close_to(depth);
            if self.extras && self.starts_alert(number, cursor.text()) {
                return;
            }
            self.open(BlockKind::Paragraph, number, Leaf::Paragraph);
            self.add_line(number, cursor.text());
        }
    }

    fn open_footnote(&mut self, line: usize, name: &str) {
        let start = self.raw.len();
        self.raw.push_str(name);
        let folded = self.targets.add_text(&inline::fold(name));
        let number = self.notes.len() as u32 + 1;
        self.notes.push(Note { name: folded, number, line: line as u32 });
        self.open_container(BlockKind::Footnote(number), line, Some(4));
        if let Some(block) = self.blocks.last_mut() {
            block.source = Span::new(start, self.raw.len());
        }
        // Unlike an item, it may start with any number of blank lines.
        if let Some(container) = self.containers.last_mut() {
            container.empty = false;
        }
    }

    /// Makes an alert of a quote that nothing is around or in yet, when `text` says so.
    fn starts_alert(&mut self, line: usize, text: &str) -> bool {
        let [Container { block, indent: None, empty: empty @ true }] = &mut self.containers[..] else { return false };
        let Some(alert) = alert(text) else { return false };
        *empty = false;
        self.blocks[*block].kind = BlockKind::Alert(alert);
        self.last = line;
        true
    }

    fn open_item(&mut self, line: usize, mark: &ListMark, cursor: &mut Cursor) {
        let before = cursor.indent();
        cursor.pass(mark.width);
        // Code indented inside the item keeps its blanks.
        let after = if cursor.is_blank() || cursor.indent() > 4 { 1 } else { cursor.indent() };
        cursor.skip(after);
        let number = match self.siblings[self.containers.len()] {
            Some((sign, number)) if sign == mark.sign => number.saturating_add(1),
            _ => mark.number,
        };
        let numbered = matches!(mark.sign, b'.' | b')');
        let kind = BlockKind::Item { numbered, number: if numbered { number } else { 0 }, task: Task::None };
        self.open_container(kind, line, Some(before + mark.width + after));
        self.siblings[self.containers.len() - 1] = Some((mark.sign, number));
    }

    /// Makes the paragraph's last line the head of a table when `text` is the line of dashes below one.
    fn open_table(&mut self, line: usize, text: &str) -> bool {
        if !text.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t' | b'\r')) {
            return false;
        }
        let marks = cells(text);
        if marks.is_empty() || !marks.iter().all(|cell| is_column(&text[cell.clone()])) {
            return false;
        }
        let body = &self.raw[self.leaf_start..self.raw.len() - 1];
        let head = self.leaf_start + body.rfind('\n').map_or(0, |i| i + 1);
        if cells(&self.raw[head..]).len() != marks.len() {
            return false;
        }
        let head = self.raw.split_off(head);
        if self.raw.len() > self.leaf_start {
            self.blocks[self.leaf_block].last = line as u32 - 2;
        }
        self.close_leaf();
        self.open(BlockKind::Table, line - 1, Leaf::Table);
        self.raw.push_str(&head);
        self.add_line(line, text);
        true
    }
}

/// `[!NOTE]` and nothing else.
fn alert(text: &str) -> Option<Alert> {
    let name = text.trim_ascii_end().strip_prefix("[!")?.strip_suffix(']')?;
    let names = ["note", "tip", "important", "warning", "caution"];
    let kinds = [Alert::Note, Alert::Tip, Alert::Important, Alert::Warning, Alert::Caution];
    Some(kinds[names.iter().position(|known| name.eq_ignore_ascii_case(known))?])
}

/// Dashes, with a colon at the sides the column is aligned to.
fn is_column(cell: &str) -> bool {
    let dashes = cell.strip_prefix(':').unwrap_or(cell);
    let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
    !dashes.is_empty() && dashes.bytes().all(|b| b == b'-')
}

/// The level and title of a line that starts with `#`.
fn heading(text: &str) -> Option<(u8, &str)> {
    let level = text.bytes().take_while(|&b| b == b'#').count();
    let rest = &text[level..];
    if !(1..=6).contains(&level) || !rest.bytes().next().is_none_or(|b| b.is_ascii_whitespace()) {
        return None;
    }
    let title = rest.trim_ascii();
    // Marks that close the title stand apart from it.
    let open = title.trim_end_matches('#');
    let closed = open.is_empty() || open.ends_with([' ', '\t']);
    Some((level as u8, if closed { open.trim_ascii_end() } else { title }))
}

/// The length of the mark that opens a code block.
fn fence(line: &[u8]) -> Option<usize> {
    let mark = line[0];
    if !matches!(mark, b'`' | b'~') {
        return None;
    }
    let run = line.iter().take_while(|&&b| b == mark).count();
    (run >= 3 && (mark == b'~' || !line[run..].contains(&b'`'))).then_some(run)
}

fn is_underline(line: &[u8]) -> bool {
    let line = line.trim_ascii_end();
    line.iter().all(|&b| b == line[0])
}

/// Three or more of one mark and nothing else.
fn is_rule(line: &[u8]) -> bool {
    let mark = line[0];
    let only = |b: &u8| *b == mark || matches!(b, b' ' | b'\t' | b'\r');
    matches!(mark, b'-' | b'*' | b'_') && line.iter().all(only) && line.iter().filter(|&&b| b == mark).count() >= 3
}

struct ListMark {
    width: usize,
    /// The bullet, or what follows the number.
    sign: u8,
    number: u32,
}

impl ListMark {
    /// Whether the item may end a paragraph: a number in running text is seldom a list.
    fn interrupts(&self, line: &[u8]) -> bool {
        self.number == 1 && !line[self.width..].trim_ascii_start().is_empty()
    }
}

fn list_mark(line: &[u8]) -> Option<ListMark> {
    let digits = line.iter().take(10).take_while(|b| b.is_ascii_digit()).count();
    let sign = *line.get(digits)?;
    let fits = if digits == 0 { matches!(sign, b'-' | b'*' | b'+') } else { matches!(sign, b'.' | b')') };
    if !fits || digits > 9 || !line.get(digits + 1).is_none_or(|b| matches!(b, b' ' | b'\t' | b'\r')) {
        return None;
    }
    // A bullet counts as number 1, which may end a paragraph.
    let number = line[..digits].iter().fold(0, |n, b| n * 10 + u32::from(b - b'0'));
    let number = if digits == 0 { 1 } else { number };
    Some(ListMark { width: digits + 1, sign, number })
}

/// Whether `line` starts a footnote.
pub(crate) fn is_footnote(line: &str) -> bool {
    inline::footnote(line).is_some()
}

/// Whether a paragraph that starts with `line` says there where a link leads.
pub(crate) fn is_definition(line: &str) -> bool {
    inline::definition(&format!("{line}\n")).is_some()
}

/// Tags that start a block of HTML, which ends at a blank line.
const HTML_BLOCKS: &str = "address article aside base basefont blockquote body caption center col colgroup dd details \
    dialog dir div dl dt fieldset figcaption figure footer form frame frameset h1 h2 h3 h4 h5 h6 head header hr html \
    iframe legend li link main menu menuitem nav noframes ol optgroup option p param search section summary table \
    tbody td tfoot th thead title tr track ul";

/// How the block of HTML that starts with `text` ends, when it does start one.
pub(crate) fn html_start(text: &str, open_paragraph: bool) -> Option<HtmlEnd> {
    let rest = text.strip_prefix('<')?;
    match rest.as_bytes().first()? {
        b'?' => return Some(HtmlEnd::Mark("?>")),
        b'!' if rest.starts_with("!--") => return Some(HtmlEnd::Mark("-->")),
        b'!' if rest.starts_with("![CDATA[") => return Some(HtmlEnd::Mark("]]>")),
        b'!' if rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) => return Some(HtmlEnd::Mark(">")),
        _ => {}
    }
    let name = rest.strip_prefix('/').unwrap_or(rest);
    let after = name.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
    let name = &name[..name.len() - after.len()];
    let is = |list: &str| list.split_whitespace().any(|tag| tag.eq_ignore_ascii_case(name));
    let ends = after.is_empty() || after.starts_with([' ', '\t', '\r', '>']);
    if ends && !rest.starts_with('/') && is("script pre style textarea") {
        return Some(HtmlEnd::Raw);
    }
    if (ends || after.starts_with("/>")) && is(HTML_BLOCKS) {
        return Some(HtmlEnd::BlankLine);
    }
    // Any other tag alone on its line; a line break is text.
    let alone = !open_paragraph
        && !name.eq_ignore_ascii_case("br")
        && inline::tag_end(text.as_bytes(), 0).is_some_and(|end| text[end..].trim_ascii().is_empty());
    alone.then_some(HtmlEnd::BlankLine)
}
