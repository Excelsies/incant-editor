//! The reply that describes a Markdown document for a host that draws a rendered view of it.

use crate::session::token_number;
use crate::wire::Frame;
use incant_core::markdown::{Align, Block, BlockKind, IMAGE, LINK, Markdown, Span, Task};
use incant_core::syntax::{Grammar, Language};
use incant_core::text::Text;
use std::ops::Range;

/// The blocks with a line in `lines`. Nothing of them is kept: a host asks again when the text or its view changes.
pub fn blocks(request: usize, text: &Text, language: &Language, lines: Range<usize>) -> Result<Frame, String> {
    if language.grammar != Grammar::Markdown {
        return Err("this document is not Markdown".to_owned());
    }
    let read = Markdown::read(text, lines).ok_or("the document is too long for a rendered view")?;
    let mut frame = Frame::new(request, 7);
    frame.number(read.targets.len());
    read.targets.iter().for_each(|target| frame.text(target));
    frame.number(read.blocks.len());
    read.blocks.iter().for_each(|block| write_block(&mut frame, &read, block));
    Ok(frame)
}

fn write_block(frame: &mut Frame, read: &Markdown, block: &Block) {
    frame.byte(match block.kind {
        BlockKind::Paragraph => 0,
        BlockKind::Heading(_) => 1,
        BlockKind::Quote => 2,
        BlockKind::Item { .. } => 3,
        BlockKind::Code { .. } => 4,
        BlockKind::Table { .. } => 5,
        BlockKind::Rule => 6,
        BlockKind::Image => 7,
        BlockKind::FrontMatter { .. } => 8,
    });
    frame.byte(block.depth);
    frame.number(block.first as usize);
    frame.number(block.last as usize);
    match block.kind {
        BlockKind::Quote | BlockKind::Rule => {}
        BlockKind::Paragraph | BlockKind::Image => write_runs(frame, read, block.parts),
        BlockKind::Heading(level) => {
            frame.byte(level);
            write_runs(frame, read, block.parts);
        }
        BlockKind::Item { numbered, number, task } => {
            frame.byte(u8::from(numbered));
            frame.number(number as usize);
            frame.byte(match task {
                Task::None => 0,
                Task::Open => 1,
                Task::Done => 2,
            });
        }
        BlockKind::Code { language, line } | BlockKind::FrontMatter { language, line } => {
            frame.text(read.text_of(language));
            frame.number(line as usize);
            frame.number(block.parts.range().len());
            for line in &read.lines[block.parts.range()] {
                frame.text(read.text_of(line.text));
                frame.number(line.tokens.range().len());
                for token in &read.tokens[line.tokens.range()] {
                    frame.number(token.start as usize);
                    frame.number(token.end as usize);
                    frame.byte(token_number(token.kind));
                }
            }
        }
        BlockKind::Table { columns } => {
            frame.number(columns.range().len());
            for column in &read.columns[columns.range()] {
                frame.byte(match column {
                    Align::None => 0,
                    Align::Left => 1,
                    Align::Center => 2,
                    Align::Right => 3,
                });
            }
            frame.number(block.parts.range().len());
            for row in &read.rows[block.parts.range()] {
                frame.number(row.range().len());
                read.cells[row.range()].iter().for_each(|&cell| write_runs(frame, read, cell));
            }
        }
    }
}

fn write_runs(frame: &mut Frame, read: &Markdown, runs: Span) {
    frame.number(runs.range().len());
    for run in &read.runs[runs.range()] {
        frame.byte(run.style);
        frame.text(read.text_of(run.text));
        if run.style & LINK != 0 {
            frame.number(run.link as usize);
        }
        if run.style & IMAGE != 0 {
            frame.number(run.image as usize);
        }
    }
}
