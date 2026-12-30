//! A Markdown file as a flat list of blocks, for a host that draws it with its own widgets. Nothing in it is HTML:
//! tags are text, and the targets of links and images are data that only the host may open or load.

pub(crate) mod blocks;
mod content;
mod entities;
mod inline;

use crate::syntax::{Lexer, Token};
use crate::text::Text;
use inline::Inline;
use std::ops::Range;

/// The longest text that is read, in bytes.
pub const MAX_BYTES: usize = 32 << 20;
/// Quotes and list items open at once; the marks of deeper ones are text.
pub const MAX_DEPTH: usize = 32;

/// The styles of a [`Run`], as bits.
pub const STRONG: u8 = 1;
pub const EMPHASIS: u8 = 2;
pub const STRIKE: u8 = 4;
pub const CODE: u8 = 8;
pub const LINK: u8 = 16;
/// The run's text describes an image.
pub const IMAGE: u8 = 32;
/// The run is an HTML tag or comment as it is written.
pub const HTML: u8 = 64;
/// The run names a footnote.
pub const FOOTNOTE: u8 = 128;

/// A stretch of a list or a text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    None,
    Open,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    /// Its level, 1 to 6.
    Heading(u8),
    Quote,
    /// A quote that `[!NOTE]` or the like starts.
    Alert(Alert),
    /// What a footnote says, and which one it is, counted from 1. Its name is the content's text.
    Footnote(u32),
    Item {
        numbered: bool,
        number: u32,
        task: Task,
    },
    /// The source line of the first line of code.
    Code(u32),
    FrontMatter(u32),
    Table,
    Rule,
}

/// Quotes, alerts, footnotes and items come before the blocks inside them, which are one deeper.
#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub kind: BlockKind,
    pub depth: u8,
    /// The first and the last source line.
    pub first: u32,
    pub last: u32,
    /// Its text is HTML.
    html: bool,
    source: Span,
}

/// Text of one style. A line break in it is a break to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub text: Span,
    pub style: u8,
    /// Indexes into the targets, set when the style has the bit.
    pub link: u32,
    pub image: u32,
    /// An index for [`Markdown::footnote`], set when the style has the bit.
    pub footnote: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct CodeLine {
    pub text: Span,
    pub tokens: Span,
}

/// What is in one block. The spans in its lists point into the others.
#[derive(Default)]
pub struct Content {
    pub text: String,
    /// The text of a paragraph or heading, or of the cells of a table.
    pub runs: Vec<Run>,
    pub language: Span,
    pub lines: Vec<CodeLine>,
    pub tokens: Vec<Token>,
    pub columns: Vec<Align>,
    /// Each a span of cells, of which there are at most as many as columns.
    pub rows: Vec<Span>,
    /// Each a span of runs.
    pub cells: Vec<Span>,
}

/// Where links and images lead, by number. They share one text, for there may be very many.
#[derive(Default)]
pub struct Targets {
    text: String,
    spans: Vec<Span>,
    // Each with the number of its target, ascending.
    titles: Vec<(u32, Span)>,
}

/// The blocks of a file with their text as it is written. What that says is read for one block at a time, so a long
/// file does not take many times its size.
pub struct Markdown {
    pub blocks: Vec<Block>,
    /// Where the links and images of the blocks read so far lead.
    pub targets: Targets,
    source: String,
    extras: bool,
    inline: Inline,
    lexers: Vec<Lexer>,
}

impl Span {
    fn new(start: usize, end: usize) -> Self {
        Self { start: start as u32, end: end as u32 }
    }

    pub fn range(self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

impl Targets {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &str> {
        self.spans.iter().map(|&span| self.text_of(span))
    }

    /// The titles of links and images, each with the number of its target, ascending.
    pub fn titles(&self) -> impl ExactSizeIterator<Item = (u32, &str)> {
        self.titles.iter().map(|&(target, title)| (target, self.text_of(title)))
    }

    fn text_of(&self, span: Span) -> &str {
        &self.text[span.range()]
    }

    fn add_text(&mut self, text: &str) -> Span {
        let start = self.text.len();
        self.text.push_str(text);
        Span::new(start, self.text.len())
    }

    /// Gives the last target a title, unless that is empty.
    fn add_title(&mut self, title: Span) {
        if title != Span::default() {
            self.titles.push((self.spans.len() as u32 - 1, title));
        }
    }

    fn add_span(&mut self, span: Span) -> u32 {
        self.spans.push(span);
        self.spans.len() as u32 - 1
    }

    /// Adds a target made of two parts, and gives its number.
    fn add(&mut self, before: &str, rest: &str) -> u32 {
        let (start, end) = (self.add_text(before).start, self.add_text(rest).end);
        self.add_span(Span { start, end })
    }
}

impl Content {
    pub fn text_of(&self, span: Span) -> &str {
        &self.text[span.range()]
    }

    /// Whether this is one image and nothing else.
    pub fn is_image(&self) -> bool {
        self.runs.len() == 1 && self.runs[0].style & IMAGE != 0
    }

    fn add_text(&mut self, text: &str) -> Span {
        let start = self.text.len();
        self.text.push_str(text);
        Span::new(start, self.text.len())
    }

    fn clear(&mut self) {
        self.text.clear();
        self.runs.clear();
        self.language = Span::default();
        self.lines.clear();
        self.tokens.clear();
        self.columns.clear();
        self.rows.clear();
        self.cells.clear();
    }
}

impl Markdown {
    /// The blocks with a source line in `lines`, each one whole. All of the text is looked through, for what comes
    /// before decides how a line is read and a link may be defined anywhere, but only these blocks are kept.
    /// Nothing when the text is longer than [`MAX_BYTES`]. With `extras`, footnotes, alerts, titles of links and the
    /// colors of Markdown in blocks of code are read as well.
    pub fn read(text: &Text, lines: Range<usize>, extras: bool) -> Option<Self> {
        (text.len() <= MAX_BYTES).then(|| blocks::read(text, lines, extras))
    }

    /// The number of the footnote that a run names, and the source line that what it says starts on.
    pub fn footnote(&self, run: &Run) -> (u32, u32) {
        self.inline.note(run.footnote)
    }

    /// Puts what is in a block in `out`.
    pub fn content(&mut self, block: usize, out: &mut Content) {
        out.clear();
        let block = &self.blocks[block];
        let source = &self.source[block.source.range()];
        match block.kind {
            BlockKind::Quote | BlockKind::Alert(_) | BlockKind::Item { .. } | BlockKind::Rule => {}
            BlockKind::Footnote(_) => out.text.push_str(source),
            BlockKind::Code(_) | BlockKind::FrontMatter(_) => {
                content::read_code(source, self.extras, &mut self.lexers, out);
            }
            BlockKind::Table => content::read_table(source, &mut self.inline, &mut self.targets, out),
            BlockKind::Paragraph | BlockKind::Heading(_) if block.html => {
                let text = out.add_text(source);
                out.runs.push(Run { text, style: HTML, ..Run::default() });
            }
            BlockKind::Paragraph | BlockKind::Heading(_) => self.inline.read(source, &mut self.targets, out),
        }
    }
}
