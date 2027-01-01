//! Emphasis, code and links of Markdown that go on over the end of a line. The state of a line says which one it starts
//! in. A mark only opens one when a line below closes it, so the lines below are looked at before that is written down.

use super::documents::{NEAR_IN_TEXT, blanks, closing, fence, is_blank, is_rule, list_mark};
use super::dollars::AFTER_DOLLARS;
use super::lexer::{Lexer, Sink, State};
use super::literals::LOWEST;
use super::{Kind, Token};
use crate::text::Lines;

/// Frame tag, between those of `dollars.rs` and `literals.rs`; value: a place in [`MARKS`] and the
/// length of the mark, or one of the next two.
pub(super) const SPAN: u8 = AFTER_DOLLARS;
const _: () = assert!(SPAN < LOWEST);
/// Front matter and the rows of a table. Nothing goes on over the end of a line there.
const FRONT: u8 = 0xFF;
const TABLE: u8 = 0xFE;
const MARKS: [u8; 5] = *b"*_~`[";
const LENGTH: u8 = 0x1F;

/// The lines behind the first one that are looked at.
pub(super) const LINES: usize = 8;
/// The marks of a line that may open a span.
const TRIES: usize = 4;

/// What a line opens for the next one.
#[derive(Default)]
pub(super) struct Spans {
    /// Marks are noted, for the lines below are at hand.
    notes: bool,
    /// The span that the next line starts in.
    pub(super) goes_on: Option<u8>,
    tries: usize,
    found: Vec<u8>,
    /// The marks of quotes in front of the line.
    pub(super) quotes: usize,
}

pub(super) enum End {
    /// Where the text of a link and where the whole ends.
    Here(usize, usize),
    Below,
    /// It is none, or it cannot be told.
    Never,
}

pub(super) fn kind(value: u8) -> Kind {
    match (MARKS[(value >> 5) as usize], value & LENGTH) {
        (b'`', _) => Kind::String,
        (b'[', _) => Kind::Function,
        (b'~', _) => Kind::Comment,
        (_, 1) => Kind::Annotation,
        _ => Kind::Constant,
    }
}

fn is_word(line: &[u8], at: usize) -> bool {
    line.get(at).is_some_and(|b| b.is_ascii_alphanumeric() || *b >= 0x80)
}

/// Looks from `at` on for the end of a span. What is not plain is taken for none: a second mark that may open one, a
/// mark in a word, code without an end.
pub(super) fn end(line: &[u8], at: usize, value: u8) -> End {
    let (mark, length) = (MARKS[(value >> 5) as usize], (value & LENGTH) as usize);
    let run = |at: usize| line[at..].iter().take_while(|&&b| b == line[at]).count();
    let (start, mut at, mut depth) = (at, at, 0);
    if line.len() > NEAR_IN_TEXT {
        return End::Never;
    }
    while at < line.len() {
        let byte = line[at];
        at += match byte {
            b'`' if mark == b'`' && run(at) == length => return End::Here(at + length, at + length),
            b'`' if mark == b'`' => run(at),
            _ if mark == b'`' => 1,
            b'\\' => 2,
            b'`' => {
                let mut end = at + run(at);
                while end < line.len() && !(line[end] == b'`' && run(end) == run(at)) {
                    end += if line[end] == b'`' { run(end) } else { 1 };
                }
                if end >= line.len() {
                    return End::Never;
                }
                end + run(at) - at
            }
            b'[' if mark == b'[' => {
                depth += 1;
                1
            }
            b']' if mark == b'[' && depth > 0 => {
                depth -= 1;
                1
            }
            b']' if mark == b'[' => {
                let target = match line.get(at + 1) {
                    Some(b'(') => closing(line, at + 1, b'(', b')'),
                    Some(b'[') => closing(line, at + 1, b'[', b']'),
                    _ => None,
                };
                return target.map_or(End::Never, |target| End::Here(at + 1, target + 1));
            }
            _ if byte == mark && run(at) == length => {
                let (before, after) = (at > start && !is_blank(line, at - 1), !is_blank(line, at + length));
                match (before, after) {
                    (true, _) if !is_word(line, at + length) => return End::Here(at + length, at + length),
                    // `snake_case`
                    (true, true) if mark == b'_' && is_word(line, at - 1) => {}
                    (_, true) => return End::Never,
                    _ => {}
                }
                length
            }
            b'*' | b'_' | b'~' => run(at),
            _ => 1,
        };
    }
    if depth == 0 { End::Below } else { End::Never }
}

/// Whether a line is the one of dashes below the head of a table, with a bar or a colon.
pub(crate) fn is_columns(line: &[u8]) -> bool {
    line.contains(&b'-')
        && line.iter().any(|b| matches!(b, b'|' | b':'))
        && line.iter().all(|b| matches!(b, b'|' | b':' | b'-' | b' ' | b'\t' | b'\r'))
}

/// Where the text of a line starts that goes on with a paragraph in so many quotes.
fn text_start(line: &[u8], quotes: usize) -> Option<usize> {
    let mut at = blanks(line);
    for _ in 0..quotes {
        if line.get(at) != Some(&b'>') {
            return None;
        }
        at += 1 + blanks(&line[at + 1..]);
    }
    let text = line[at..].trim_ascii_end();
    let first = *text.first()?;
    let level = text.iter().take_while(|&&b| b == b'#').count();
    let ends = matches!(first, b'<' | b'|')
        || (1..=6).contains(&level) && is_blank(text, level)
        || matches!(first, b'=' | b'-') && text.iter().all(|&b| b == first)
        || list_mark(line, at).is_some()
        || is_rule(text)
        || is_columns(text)
        || fence(line, at).is_some();
    (!ends).then_some(at)
}

impl Spans {
    /// Whether the mark at `at`, which nothing on its line closes, opens the span that the next line starts in. If the
    /// lines below are at hand, notes it when it may.
    pub(super) fn opens(&mut self, line: &[u8], at: usize, length: usize) -> Option<u8> {
        let looks = self.notes || self.goes_on.is_some();
        if !looks || self.tries == TRIES {
            return None;
        }
        let mark = MARKS.iter().position(|&mark| mark == line[at])?;
        let in_text = !is_blank(line, at + length) && (at == 0 || !is_word(line, at - 1));
        let fits = match line[at] {
            b'`' => length <= LENGTH as usize,
            b'[' => in_text,
            b'~' => in_text && length == 2,
            _ => in_text && length <= 3,
        };
        if !fits {
            return None;
        }
        self.tries += 1;
        let value = (mark as u8) << 5 | length as u8;
        if matches!(line[blanks(line)], b'<' | b'|') || !matches!(end(line, at + length, value), End::Below) {
            return None;
        }
        if self.notes {
            self.found.push(value);
        }
        self.goes_on.filter(|goes_on| *goes_on == value)
    }
}

impl State {
    pub(super) fn span(&self) -> Option<u8> {
        self.lines().filter(|&value| value < TABLE)
    }

    /// The span, front matter or table that goes on.
    fn lines(&self) -> Option<u8> {
        self.top().filter(|frame| frame.0 == SPAN).map(|frame| frame.1)
    }

    /// Front matter and tables are read as any other line.
    pub(super) fn as_read(self) -> Self {
        if self.lines().is_some_and(|value| value >= TABLE) { Self::default() } else { self }
    }

    pub(super) fn without_span(self) -> Self {
        if self.lines().is_some() { Self::default() } else { self }
    }
}

impl Lexer {
    /// Puts the tokens of `line` in `out`, when the next one starts in the span `goes_on`. Says whether a keyword in it
    /// may stand for a name.
    pub(super) fn line_with_spans(&self, line: &str, state: State, goes_on: Option<u8>, out: &mut Vec<Token>) -> bool {
        out.clear();
        let mut sink = Sink::new(Some(out));
        sink.spans.goes_on = goes_on;
        self.read_document(line, state.as_read(), &mut sink);
        sink.has_soft
    }

    /// How the next line starts, which is the first of those `below`; `first` is the first line of the text.
    pub(super) fn skim_with_spans(&self, line: &str, state: State, first: bool, below: &Lines) -> State {
        let start = state;
        let mut sink = Sink::new(None);
        sink.spans.notes = true;
        let mut state = self.read_document(line, start.as_read(), &mut sink);
        if state.depth() > 0 {
            return state;
        }
        if let Some(value) = Self::lines_below(line, start, first, below) {
            state.push(SPAN, value);
            return state;
        }
        let quotes = sink.spans.quotes;
        let closes = |value: u8| {
            let (mut lines, mut line) = (below.clone(), String::new());
            for _ in 0..LINES {
                if !lines.next_start(&mut line, NEAR_IN_TEXT) {
                    return false;
                }
                let line = line.as_bytes();
                let Some(start) = text_start(line, quotes) else { return false };
                match end(line, start, value) {
                    End::Here(..) => return true,
                    End::Below => {}
                    End::Never => return false,
                }
            }
            false
        };
        if let Some(value) = sink.spans.found.iter().copied().find(|&value| closes(value)) {
            state.push(SPAN, value);
        }
        state
    }

    /// The front matter or table that goes on below `line`, which starts as `start` and leaves nothing else open.
    fn lines_below(line: &str, start: State, first: bool, below: &Lines) -> Option<u8> {
        let within = start.lines().filter(|&value| value >= TABLE);
        let text = line.trim_start_matches(['>', ' ', '\t']).trim_end();
        match within {
            Some(FRONT) => (!matches!(line.trim_end(), "---" | "...")).then_some(FRONT),
            Some(_) => (!text.is_empty()).then_some(TABLE),
            None if first && line.trim_end() == "---" => {
                let (mut lines, mut line) = (below.clone(), String::new());
                (lines.next_start(&mut line, NEAR_IN_TEXT) && !line.trim_end().is_empty()).then_some(FRONT)
            }
            None => is_columns(text.as_bytes()).then_some(TABLE),
        }
    }

    /// How the line behind a long one starts, which is `state` but for front matter and tables: no span goes over the
    /// end of a line of such a length.
    pub(super) fn below_long(line: &str, start: State, mut state: State, below: &Lines) -> State {
        if state.depth() == 0
            && let Some(value) = Self::lines_below(line, start, false, below)
        {
            state.push(SPAN, value);
        }
        state
    }
}
