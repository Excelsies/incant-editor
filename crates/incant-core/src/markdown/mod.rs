//! A Markdown file as a flat list of blocks, for a host that draws it with its own widgets. Nothing in it is HTML:
//! tags are text, and the targets of links and images are data that only the host may open or load.

mod blocks;
mod entities;
mod inline;

use crate::syntax::Token;
use crate::text::Text;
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

/// A stretch of one of the lists of [`Markdown`], or of its text.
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
pub enum BlockKind {
    Paragraph,
    /// Its level, 1 to 6.
    Heading(u8),
    Quote,
    Item {
        numbered: bool,
        number: u32,
        task: Task,
    },
    /// `language` is in the text; `line` is the source line of the first line of code.
    Code {
        language: Span,
        line: u32,
    },
    FrontMatter {
        language: Span,
        line: u32,
    },
    /// `columns` is in the list of the same name.
    Table {
        columns: Span,
    },
    Rule,
    /// A paragraph that is one image.
    Image,
}

/// Quotes and items come before the blocks inside them, which are one deeper.
#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub kind: BlockKind,
    pub depth: u8,
    /// The first and the last source line.
    pub first: u32,
    pub last: u32,
    /// Runs, or lines of code, or rows of a table.
    pub parts: Span,
}

/// Text of one style. A line break in it is a break to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: Span,
    pub style: u8,
    /// Indexes into the targets, set when the style has the bit.
    pub link: u32,
    pub image: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct CodeLine {
    pub text: Span,
    pub tokens: Span,
}

/// Blocks, and the lists their spans point into.
#[derive(Default)]
pub struct Markdown {
    pub blocks: Vec<Block>,
    pub text: String,
    pub runs: Vec<Run>,
    pub lines: Vec<CodeLine>,
    pub tokens: Vec<Token>,
    pub columns: Vec<Align>,
    /// Each a span of cells, of which there are at most as many as columns.
    pub rows: Vec<Span>,
    /// Each a span of runs.
    pub cells: Vec<Span>,
    pub targets: Vec<String>,
}

impl Span {
    fn new(start: usize, end: usize) -> Self {
        Self { start: start as u32, end: end as u32 }
    }

    pub fn range(self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

impl Markdown {
    /// The blocks with a source line in `lines`, each one whole. All of the text is looked through, for what comes
    /// before decides how a line is read and a link may be defined anywhere, but only these blocks are kept.
    /// Nothing when the text is longer than [`MAX_BYTES`].
    pub fn read(text: &Text, lines: Range<usize>) -> Option<Self> {
        (text.len() <= MAX_BYTES).then(|| blocks::read(text, lines))
    }

    pub fn text_of(&self, span: Span) -> &str {
        &self.text[span.range()]
    }
}
