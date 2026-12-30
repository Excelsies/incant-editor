//! The reply that describes a Markdown document for a host that draws a rendered view of it.

use crate::session::token_number;
use crate::wire::Frame;
use incant_core::markdown::{
    Alert, Align, Block, BlockKind, Content, FOOTNOTE, IMAGE, LINK, Markdown, Run, Span, Task,
};
use incant_core::syntax::{Grammar, Language};
use incant_core::text::Text;
use std::ops::Range;

/// The blocks with a line in `lines`, with footnotes and the like when the host asks for `extras`. Nothing of them is
/// kept: a host asks again when the text or its view changes.
pub fn blocks(
    request: usize,
    text: &Text,
    language: &Language,
    lines: Range<usize>,
    extras: bool,
) -> Result<Frame, String> {
    if language.grammar != Grammar::Markdown {
        return Err("this document is not Markdown".to_owned());
    }
    let mut read = Markdown::read(text, lines, extras).ok_or("the document is too long for a rendered view")?;
    let mut frame = Frame::new(request, 7);
    frame.number(read.blocks.len());
    let mut content = Content::default();
    for i in 0..read.blocks.len() {
        read.content(i, &mut content);
        write_block(&mut frame, &read, &read.blocks[i], &content);
    }
    frame.number(read.targets.iter().len());
    read.targets.iter().for_each(|target| frame.text(target));
    if extras {
        frame.number(read.targets.titles().len());
        for (target, title) in read.targets.titles() {
            frame.number(target as usize);
            frame.text(title);
        }
    }
    Ok(frame)
}

fn write_block(frame: &mut Frame, read: &Markdown, block: &Block, content: &Content) {
    frame.byte(match block.kind {
        BlockKind::Paragraph if content.is_image() => 7,
        BlockKind::Paragraph => 0,
        BlockKind::Heading(_) => 1,
        BlockKind::Quote => 2,
        BlockKind::Item { .. } => 3,
        BlockKind::Code(_) => 4,
        BlockKind::Table => 5,
        BlockKind::Rule => 6,
        BlockKind::FrontMatter(_) => 8,
        BlockKind::Footnote(_) => 9,
        BlockKind::Alert(_) => 10,
    });
    frame.byte(block.depth);
    frame.number(block.first as usize);
    frame.number(block.last as usize);
    match block.kind {
        BlockKind::Quote | BlockKind::Rule => {}
        BlockKind::Paragraph => write_runs(frame, read, content, &content.runs),
        BlockKind::Footnote(number) => {
            frame.number(number as usize);
            frame.text(&content.text);
        }
        BlockKind::Alert(alert) => frame.byte(match alert {
            Alert::Note => 0,
            Alert::Tip => 1,
            Alert::Important => 2,
            Alert::Warning => 3,
            Alert::Caution => 4,
        }),
        BlockKind::Heading(level) => {
            frame.byte(level);
            write_runs(frame, read, content, &content.runs);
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
        BlockKind::Code(line) | BlockKind::FrontMatter(line) => {
            frame.text(content.text_of(content.language));
            frame.number(line as usize);
            frame.number(content.lines.len());
            for line in &content.lines {
                frame.text(content.text_of(line.text));
                frame.number(line.tokens.range().len());
                for token in &content.tokens[line.tokens.range()] {
                    frame.number(token.start as usize);
                    frame.number(token.end as usize);
                    frame.byte(token_number(token.kind));
                }
            }
        }
        BlockKind::Table => {
            frame.number(content.columns.len());
            for column in &content.columns {
                frame.byte(match column {
                    Align::None => 0,
                    Align::Left => 1,
                    Align::Center => 2,
                    Align::Right => 3,
                });
            }
            frame.number(content.rows.len());
            for row in &content.rows {
                frame.number(row.range().len());
                let runs = |cell: &Span| &content.runs[cell.range()];
                content.cells[row.range()].iter().for_each(|cell| write_runs(frame, read, content, runs(cell)));
            }
        }
    }
}

fn write_runs(frame: &mut Frame, read: &Markdown, content: &Content, runs: &[Run]) {
    frame.number(runs.len());
    for run in runs {
        frame.byte(run.style);
        frame.text(content.text_of(run.text));
        if run.style & LINK != 0 {
            frame.number(run.link as usize);
        }
        if run.style & IMAGE != 0 {
            frame.number(run.image as usize);
        }
        if run.style & FOOTNOTE != 0 {
            let (number, line) = read.footnote(run);
            frame.number(number as usize);
            frame.number(line as usize);
        }
    }
}
