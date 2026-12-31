//! What can be folded: brackets, elements, indented blocks, comments, imports and sections. Read from the whole text
//! on request; nothing is kept.

use crate::brackets::{is_bracket, opens, partner_of};
use crate::markdown::blocks::{HtmlEnd, front_matter, html_start, is_definition, is_footnote};
use crate::sort::by_key;
use crate::syntax::{Grammar, Highlighter, Kind, Shape, State, Token, is_columns};
use crate::text::Text;

/// Brackets and elements open at once; deeper ones do not fold.
const MAX_OPEN: usize = 10_000;
/// How far out a closing mark looks for its opening one, past marks that were never closed.
const MAX_UNCLOSED: usize = 1_000;
/// Elements of HTML that hold nothing and have no closing tag.
const VOID: &str = "area base br col embed hr img input link meta source track wbr";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldKind {
    Block,
    Comment,
    Imports,
    Section,
}

/// Line `first` stays in view when the lines after it, through `last`, are hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    pub first: usize,
    pub last: usize,
    pub kind: FoldKind,
}

/// An opening bracket or tag.
struct Open {
    line: usize,
    // The bracket's byte, or a hash of the element's name above the bytes.
    mark: u64,
}

struct Block {
    line: usize,
    indent: usize,
    // A deeper line follows.
    holds: bool,
    // The last comment that is indented like what the block holds.
    comment: usize,
}

struct Imports {
    first: usize,
    last: usize,
    depth: usize,
}

/// What a line below may go on with in Markdown.
#[derive(Clone, Copy)]
enum Lines {
    Nothing,
    /// A paragraph: its first line, and the last one before it that is not blank. Marks below it make it a heading.
    Paragraph(usize, usize),
    Html(HtmlEnd),
    /// A quote, a list, a footnote or a table, which text without a mark goes on with, or text that is indented.
    Other,
}

struct Reader {
    folds: Vec<Fold>,
    open: Vec<Open>,
    // Opening marks past MAX_OPEN.
    skipped: usize,
    // The tag being read may still end in `/>`.
    in_tag: bool,
    blocks: Vec<Block>,
    // Markdown headings: line and level.
    sections: Vec<(usize, usize)>,
    // The first lines of a Markdown file, which hold no headings.
    front: usize,
    text: Lines,
    comment: Option<usize>,
    fence: Option<usize>,
    imports: Option<Imports>,
    // The last line that is not blank, and in an indented language is not only a comment.
    last: usize,
}

/// The ranges of lines that can be folded, ascending. No two start on the same line, and one that starts inside
/// another ends in it.
pub fn folds(text: &Text, highlighter: &Highlighter) -> Vec<Fold> {
    let language = highlighter.language();
    let mut reader = Reader {
        folds: Vec::new(),
        open: Vec::new(),
        skipped: 0,
        in_tag: false,
        blocks: Vec::new(),
        sections: Vec::new(),
        front: if language.grammar == Grammar::Markdown { front_matter(text) } else { 0 },
        text: Lines::Nothing,
        comment: None,
        fence: None,
        imports: None,
        last: 0,
    };
    let (mut lines, mut body, mut tokens, mut state) =
        (text.lines_from(0), String::new(), Vec::new(), State::default());
    let indents = language.shape == Shape::Indented || language.grammar == Grammar::Yaml;
    let mut line = 0;
    while lines.next_into(&mut body) {
        let next = highlighter.read(&body, state, &mut tokens);
        reader.comment(line, &tokens, state, next);
        match language.grammar {
            Grammar::Markdown => reader.markdown(line, &body, &tokens, state, next),
            Grammar::Diff => {}
            _ => {
                if indents {
                    reader.indented(line, &body, &tokens, state, language.grammar == Grammar::Yaml);
                }
                if !state.is_open() || language.grammar == Grammar::Markup {
                    reader.imports(line, &body, &tokens, language.shape == Shape::Indented);
                }
                // A bracket of YAML that is open at the line's end is not told from text behind it.
                if language.grammar != Grammar::Yaml {
                    reader.marks(line, &body, &tokens, language.grammar == Grammar::Markup && language.embeds);
                }
            }
        }
        let comment = indents && !state.is_open() && tokens.first().is_some_and(|t| t.kind == Kind::Comment);
        if !body.trim_ascii().is_empty() && !comment {
            reader.last = line;
        }
        (state, line) = (next, line + 1);
    }
    reader.finish(line - 1)
}

/// Whether a line is the mark of a list's item and nothing else.
fn is_item(text: &str) -> bool {
    let number = text.trim_end_matches(['.', ')']);
    matches!(text, "-" | "*" | "+")
        || (number.len() + 1 == text.len()
            && matches!(number.len(), 1..=9)
            && number.bytes().all(|b| b.is_ascii_digit()))
}

fn hash(name: &str, fold: bool) -> u64 {
    let start = 0xCBF2_9CE4_8422_2325;
    let hash = name.bytes().fold(start, |h: u64, b| {
        (h ^ u64::from(if fold { b.to_ascii_lowercase() } else { b })).wrapping_mul(0x100_0000_01B3)
    });
    hash | 1 << 63
}

impl Reader {
    fn add(&mut self, first: usize, last: usize, kind: FoldKind) {
        if last > first {
            self.folds.push(Fold { first, last, kind });
        }
    }

    fn comment(&mut self, line: usize, tokens: &[Token], state: State, next: State) {
        if state.in_comment() && self.comment.is_none() {
            self.comment = Some(line - 1);
        }
        if !next.in_comment()
            && let Some(first) = self.comment.take()
        {
            let alone = tokens.last().is_none_or(|t| t.kind == Kind::Comment);
            self.add(first, if alone { line } else { line - 1 }, FoldKind::Comment);
        }
    }

    fn markdown(&mut self, line: usize, body: &str, tokens: &[Token], state: State, next: State) {
        if state.is_open() && !state.in_comment() && self.fence.is_none() {
            self.fence = Some(line - 1);
        }
        if !next.is_open()
            && let Some(first) = self.fence.take()
        {
            self.add(first, line - 1, FoldKind::Block);
        }
        let level = body.trim_ascii_start().bytes().take_while(|&b| b == b'#').count();
        let heading =
            tokens.first().is_some_and(|t| t.kind == Kind::Keyword && body[t.start as usize..].starts_with('#'));
        if line < self.front {
            return;
        }
        if heading && !state.is_open() {
            self.section(line, self.last, level);
        }
        let text = body.trim_ascii();
        let marks = text.as_bytes();
        let blanks = body.len() - body.trim_ascii_start().len();
        // A list, a quote, a table and a rule start with a token for their mark.
        let mark = tokens.first().filter(|t| t.start as usize == blanks).map(|t| t.kind);
        let html = html_start(text, matches!(self.text, Lines::Paragraph(..)));
        let html = html.filter(|_| blanks < 4 && !state.is_open()).map(|end| match end {
            _ if end.is_on(text) => Lines::Nothing,
            // What is indented may be in an item, and ends with that.
            _ if blanks > 0 => Lines::Html(HtmlEnd::BlankLine),
            _ => Lines::Html(end),
        });
        self.text = match (self.text, marks.first(), mark, html) {
            (Lines::Html(end), ..) if end.is_on(text) => Lines::Nothing,
            (Lines::Html(_), ..) => self.text,
            (_, None, ..) => Lines::Nothing,
            (.., Some(html)) => html,
            _ if state.is_open() || next.is_open() => Lines::Nothing,
            (Lines::Paragraph(first, last), Some(&byte @ (b'=' | b'-')), _, _)
                if blanks < 4 && marks.iter().all(|&b| b == byte) =>
            {
                self.section(first, last, if byte == b'=' { 1 } else { 2 });
                Lines::Nothing
            }
            (Lines::Paragraph(..), _, _, _) if is_columns(marks) => Lines::Other,
            (_, Some(b'['), ..) if is_footnote(text) => Lines::Other,
            (Lines::Nothing, Some(b'['), ..) if is_definition(text) => Lines::Nothing,
            (_, _, Some(Kind::Punctuation), _) => Lines::Other,
            (_, _, Some(Kind::Directive), _) => Lines::Nothing,
            _ if heading => Lines::Nothing,
            (Lines::Nothing, ..) if is_item(text) => Lines::Other,
            (Lines::Nothing, _, _, _) if blanks == 0 => Lines::Paragraph(line, self.last),
            (Lines::Nothing, _, _, _) => Lines::Other,
            (text, _, _, _) => text,
        };
    }

    /// Starts a section, which ends those of its level and below on line `last`.
    fn section(&mut self, line: usize, last: usize, level: usize) {
        while let Some((first, _)) = self.sections.pop_if(|s| s.1 >= level) {
            self.add(first, last, FoldKind::Section);
        }
        self.sections.push((line, level));
    }

    /// Follows the indentation. A line that goes on with a bracket or string has none of its own.
    fn indented(&mut self, line: usize, body: &str, tokens: &[Token], state: State, yaml: bool) {
        let Some(first) = tokens.first() else { return };
        // The first line behind a YAML text only shows by what it is that the text has ended.
        let held = state.is_open() && (!yaml || matches!(first.kind, Kind::String | Kind::Escape));
        if held
            && yaml
            && let Some(block) = self.blocks.last_mut()
        {
            block.holds = true;
        }
        if held || !self.open.is_empty() {
            return;
        }
        let mut indent = body.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
        if first.kind == Kind::Comment {
            let around = self.blocks.partition_point(|b| b.indent < if yaml { indent * 2 } else { indent });
            if around > 0 {
                self.blocks[around - 1].comment = line;
            }
            return;
        }
        if yaml {
            // The items of a list may stand right below its key.
            let item = body[indent..].starts_with("- ") || &body[indent..] == "-";
            indent = indent * 2 + usize::from(item);
        }
        self.outdent(indent);
        if let Some(block) = self.blocks.last_mut() {
            block.holds = true;
        }
        self.blocks.push(Block { line, indent, holds: false, comment: 0 });
    }

    /// Ends the blocks whose first line stands at `indent` or deeper.
    fn outdent(&mut self, indent: usize) {
        while let Some(block) = self.blocks.pop_if(|b| b.indent >= indent) {
            if block.holds {
                self.add(block.line, self.last.max(block.comment), FoldKind::Block);
            }
            if let Some(outer) = self.blocks.last_mut() {
                outer.comment = outer.comment.max(block.comment);
            }
        }
    }

    fn imports(&mut self, line: usize, body: &str, tokens: &[Token], indented: bool) {
        let depth = self.open.len();
        if let Some(group) = &mut self.imports
            && depth > group.depth
        {
            group.last = line;
            return;
        }
        if tokens.first().is_none_or(|t| t.kind == Kind::Comment) {
            return;
        }
        let import = is_import(body, tokens, indented);
        match &mut self.imports {
            Some(group) if import && group.depth == depth => group.last = line,
            _ => {
                self.end_imports();
                self.imports = import.then_some(Imports { first: line, last: line, depth });
            }
        }
    }

    fn end_imports(&mut self) {
        if let Some(group) = self.imports.take() {
            self.add(group.first, group.last, FoldKind::Imports);
        }
    }

    /// Follows brackets and tags.
    fn marks(&mut self, line: usize, body: &str, tokens: &[Token], html: bool) {
        let bytes = body.as_bytes();
        for (i, token) in tokens.iter().enumerate() {
            let word = &body[token.start as usize..token.end as usize];
            if token.kind == Kind::Keyword {
                let before = i.checked_sub(1).map(|i| &tokens[i]).filter(|t| t.end == token.start);
                let mark =
                    before.filter(|t| t.kind == Kind::Punctuation).map(|t| &body[t.start as usize..t.end as usize]);
                match mark {
                    Some("<") if !(html && VOID.split(' ').any(|v| v.eq_ignore_ascii_case(word))) => {
                        self.open(line, hash(word, html));
                        self.in_tag = true;
                    }
                    Some("</") => self.close(line, hash(word, html)),
                    _ => {}
                }
            } else if token.kind == Kind::Punctuation {
                if word == ">" {
                    if self.in_tag && token.start > 0 && bytes[token.start as usize - 1] == b'/' {
                        let mark = self.open.last().map_or(0, |o| o.mark);
                        self.close(line, mark);
                    }
                    self.in_tag = false;
                }
                // Code between dollar quotes in SQL.
                if word.len() > 1 && word.starts_with('$') && word.ends_with('$') {
                    let mark = hash(word, false);
                    if self.opening(mark).is_some() {
                        self.close(line, mark);
                    } else {
                        self.open(line, mark);
                    }
                }
                // `${` opens as well.
                for &byte in word.as_bytes().iter().filter(|b| is_bracket(**b)) {
                    if opens(byte) {
                        self.open(line, u64::from(byte));
                    } else {
                        self.close(line, u64::from(partner_of(byte)));
                    }
                }
            }
        }
    }

    fn open(&mut self, line: usize, mark: u64) {
        if self.open.len() < MAX_OPEN {
            self.open.push(Open { line, mark });
        } else {
            self.skipped += 1;
        }
    }

    fn close(&mut self, line: usize, mark: u64) {
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        if let Some(at) = self.opening(mark) {
            let first = self.open[at].line;
            self.open.truncate(at);
            self.add(first, line.max(1) - 1, FoldKind::Block);
        }
    }

    /// Which of those that are open a closing mark ends.
    fn opening(&self, mark: u64) -> Option<usize> {
        (0..self.open.len()).rev().take(MAX_UNCLOSED).find(|&at| self.open[at].mark == mark)
    }

    fn finish(mut self, end: usize) -> Vec<Fold> {
        self.outdent(0);
        self.end_imports();
        while let Some((first, _)) = self.sections.pop() {
            self.add(first, self.last, FoldKind::Section);
        }
        if let Some(first) = self.comment {
            self.add(first, end, FoldKind::Comment);
        }
        if let Some(first) = self.fence {
            self.add(first, end, FoldKind::Block);
        }
        // Of those that start on one line the longest stays; one that would leave the one around it is cut there.
        let mut folds = self.folds;
        by_key(&mut folds, |f| (f.first as u64) << 32 | u64::from(!(f.last as u32)));
        folds.dedup_by_key(|f| f.first);
        let mut around: Vec<usize> = Vec::new();
        folds.retain_mut(|fold| {
            while around.pop_if(|last| *last < fold.first).is_some() {}
            if let Some(&last) = around.last() {
                fold.last = fold.last.min(last);
            }
            around.push(fold.last);
            fold.last > fold.first
        });
        folds
    }
}

fn is_import(body: &str, tokens: &[Token], indented: bool) -> bool {
    let word = |i: usize| tokens.get(i).map_or("", |t: &Token| &body[t.start as usize..t.end as usize]);
    match tokens[0].kind {
        Kind::Directive => word(0).ends_with("include"),
        Kind::Annotation => matches!(word(0), "@import" | "@use"),
        // `pub(crate) use` is one as well.
        Kind::Keyword if word(0) == "pub" => (1..5).any(|i| word(i) == "use"),
        // `import(...)` and `using (...)` are statements.
        Kind::Keyword => {
            (matches!(word(0), "import" | "use" | "using" | "invoke")
                || (indented && matches!(word(0), "from" | "alias" | "require")))
                && word(1) != "("
        }
        _ => false,
    }
}
