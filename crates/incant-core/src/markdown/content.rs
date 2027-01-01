//! Reads what is in a block of code or a table.

use super::inline::Inline;
use super::{Align, CodeLine, Content, Span, Targets};
use crate::navigation::show_names;
use crate::syntax::{
    COLORED as COLORED_LINE, Grammar, LONG_LINE, Language, Lexer, State, fenced, for_fence, for_file, languages,
};
use crate::text::floor_char_boundary;
use std::ops::Range;

/// Bytes of a line of code that are colored, by whether a host asks for more. Some lexers look ahead on a line, so a line
/// has to end for them.
const COLORED: [usize; 2] = [4_000, COLORED_LINE];

/// Adds the columns and rows of a table.
pub(super) fn read_table(source: &str, inline: &mut Inline, targets: &mut Targets, out: &mut Content) {
    if let Some(marks) = source.lines().nth(1) {
        out.columns.extend(cells(marks).into_iter().map(|cell| {
            let cell = &marks[cell];
            match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => Align::Center,
                (true, false) => Align::Left,
                (false, true) => Align::Right,
                (false, false) => Align::None,
            }
        }));
    }
    for (_, row) in source.lines().enumerate().filter(|&(i, _)| i != 1) {
        read_row(row, inline, targets, out);
    }
}

fn read_row(row: &str, inline: &mut Inline, targets: &mut Targets, out: &mut Content) {
    let first = out.cells.len();
    for cell in cells(row).into_iter().take(out.columns.len()) {
        let (cell, start) = (&row[cell], out.runs.len());
        if cell.contains("\\|") {
            inline.read(&cell.replace("\\|", "|"), targets, out);
        } else {
            inline.read(cell, targets, out);
        }
        out.cells.push(Span::new(start, out.runs.len()));
    }
    out.rows.push(Span::new(first, out.cells.len()));
}

/// Adds lines of code with their tokens, and the name of the language: the engine's, or the word itself for one it does
/// not know. A lexer is made for the first block that needs it.
pub(super) fn read_code(source: &str, extras: bool, lexers: &mut Vec<Lexer>, out: &mut Content) {
    let (word, source) = source.split_once('\n').unwrap_or((source, ""));
    let word = word.trim_start_matches(['{', '.']).split([',', '}']).next().unwrap_or("");
    let language = language(word);
    out.language = out.add_text(language.map_or(word, |l| l.name));
    let lexer = language.filter(|l| is_colored(l, extras)).map(|language| {
        lexers.iter().position(|l| l.language().name == language.name).unwrap_or_else(|| {
            lexers.push(Lexer::new(language));
            lexers.len() - 1
        })
    });
    let colored = COLORED[usize::from(extras)];
    let (mut state, mut tokens) = (State::default(), Vec::new());
    for line in source.split_terminator('\n') {
        let first = out.tokens.len();
        if let Some(lexer) = lexer {
            let start = &line[..floor_char_boundary(line, colored)];
            let (next, has_soft) = lexers[lexer].line_with_words(start, state, &mut tokens);
            if has_soft && line.len() <= LONG_LINE {
                show_names(lexers[lexer].language().name, start, &mut tokens);
            }
            state = next;
            out.tokens.extend_from_slice(&tokens);
        }
        let text = out.add_text(line);
        out.lines.push(CodeLine { text, tokens: Span::new(first, out.tokens.len()) });
    }
}

fn language(word: &str) -> Option<&'static Language> {
    if word.is_empty() {
        return None;
    }
    if let Some(at) = for_fence(word) {
        return fenced().nth(at);
    }
    let named = languages().iter().find(|l| l.name.eq_ignore_ascii_case(word));
    named.or_else(|| {
        let by_extension = for_file(&["a.", word].concat());
        (by_extension.name != languages()[0].name).then_some(by_extension)
    })
}

/// Markdown inside a code block stays plain unless a host asks for more, as it does in the source view.
fn is_colored(language: &Language, extras: bool) -> bool {
    (extras || language.grammar != Grammar::Markdown) && language.name != languages()[0].name
}

/// Where the cells of a table row are. A bar between them may be escaped.
pub(super) fn cells(row: &str) -> Vec<Range<usize>> {
    let bytes = row.as_bytes();
    let end = row.trim_ascii_end().len();
    let mut start = row.len() - row.trim_ascii_start().len();
    let mut found = Vec::new();
    if bytes.get(start) == Some(&b'|') {
        start += 1;
    }
    let mut at = start;
    while start < end {
        while at < end && bytes[at] != b'|' {
            at += if bytes[at] == b'\\' && at + 1 < end { 2 } else { 1 };
        }
        let blanks = |cell: &[u8]| cell.len() - cell.trim_ascii_start().len();
        let from = start + blanks(&bytes[start..at]);
        found.push(from..from + bytes[from..at].trim_ascii_end().len());
        at += 1;
        start = at;
    }
    found
}
