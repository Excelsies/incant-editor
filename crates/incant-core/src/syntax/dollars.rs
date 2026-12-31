//! Dollar quotes in SQL, as in `$$it's$$` and `$name$it's$name$`. Behind `as` and `do` they hold code, which ends at the
//! first mark like the one it starts with, also where that stands in a quote or a comment.

use super::Kind;
use super::languages::Dialect;
use super::lexer::{AFTER_JOINED, Class, DEPTH, Lexer, Sink, State, hash};
use super::literals::{PLAIN, is_word, text_frame};
use super::parts::ahead;
use std::ops::Range;

// Frame tags, behind those of strings with code. A string between dollars is a text up to a word, see `literals.rs`.
const CODE: u8 = AFTER_JOINED; // with 4 bits of the hash of the mark's name, whose rest is the value
const TAGS: u8 = 16;
const EXPECTED: u8 = CODE + TAGS; // code may start here, or once a comment ends; value: one of the next three
const DELIMITER: u8 = EXPECTED + 1; // `delimiter $$` makes a mark of it that ends statements
pub(super) const AFTER_DOLLARS: u8 = DELIMITER + 1;

const NEXT: u8 = 0; // a mark starts it
const LANGUAGE: u8 = 1; // so does one, and `language` may come first
const NAME: u8 = 2; // the name of the language comes first

/// Frames that code leaves for what is in it: a comment behind `as`.
const LEFT: usize = 2;

/// Whether what follows a frame with this tag is read as code.
pub(super) fn is_code(tag: u8) -> bool {
    (CODE..AFTER_DOLLARS).contains(&tag)
}

/// What the frame of code remembers of its mark. One name in 4,096 passes for another.
fn code_frame(name: &[u8]) -> (u8, u8) {
    let hash = hash(name, false) % (u32::from(TAGS) << 8);
    (CODE + (hash >> 8) as u8, hash as u8)
}

/// Where the mark at `at` ends, if there is one.
fn mark_end(line: &[u8], at: usize) -> Option<usize> {
    let name = ahead(line, at + 1).run(is_word)?;
    let end = at + 1 + name;
    (line.get(end) == Some(&b'$') && !line[at + 1].is_ascii_digit()).then_some(end + 1)
}

/// The first dollar from `from` on. A long line is searched again for each of its parts, and `contains` is many times as
/// fast as looking at each byte.
fn next_dollar(line: &[u8], from: usize) -> Option<usize> {
    let block = line[from..].chunks(256).position(|block| block.contains(&b'$'))?;
    let start = from + block * 256;
    line[start..].iter().position(|&b| b == b'$').map(|i| start + i)
}

/// The first mark from `at` on that ends what `frame` stands for.
pub(super) fn end_of(line: &[u8], at: usize, frame: (u8, u8)) -> Option<Range<usize>> {
    let is_code = is_code(frame.0);
    let mut from = at;
    while let Some(start) = next_dollar(line, from) {
        if let Some(end) = mark_end(line, start) {
            let name = &line[start + 1..end - 1];
            if frame == if is_code { code_frame(name) } else { text_frame(name, PLAIN) } {
                return Some(start..end);
            }
            // The dollar at its end may start another one.
            from = end - 1;
        } else {
            from = start + 1;
        }
    }
    None
}

/// Whether [`Lexer::dollar`] has something to read at `at` or to note, which is not so in most places.
#[inline(always)]
pub(super) fn is_near(line: &[u8], at: usize, state: &State) -> bool {
    let is_word = |second: u8| {
        line.get(at + 1).is_some_and(|b| b | 0x20 == second) && !line.get(at + 2).is_some_and(|&b| is_word(b))
    };
    let starts = match line[at] {
        b'$' => true,
        b'a' | b'A' => is_word(b's'),
        b'd' | b'D' => is_word(b'o'),
        _ => false,
    };
    starts || state.top().is_some_and(|frame| frame.0 == EXPECTED)
}

/// Where a name ends that is followed by marks: `end$$`.
pub(super) fn name_end(line: &[u8], end: usize, state: &State) -> usize {
    let dollars = line[..end].iter().rev().take_while(|&&b| b == b'$').count();
    if dollars > 1 || has_delimiter(state) { end - dollars } else { end }
}

fn has_delimiter(state: &State) -> bool {
    state.depth() > 0 && state.frame(0).0 == DELIMITER
}

/// What a line that changes the delimiter of a client makes it, as `delimiter $$` does.
fn delimiter(line: &[u8]) -> Option<&[u8]> {
    let start = line.iter().position(|b| !b.is_ascii_whitespace()).filter(|&at| line[at] | 0x20 == b'd')?;
    let (word, rest) = line[start..].split_at_checked(b"delimiter".len())?;
    let name = ahead(rest, 0).bytes.trim_ascii();
    (word.eq_ignore_ascii_case(b"delimiter") && rest.first().is_some_and(u8::is_ascii_whitespace) && !name.is_empty())
        .then_some(name)
}

impl Lexer {
    /// The state behind what a whole line says before any of it is read. A part further along the line says nothing.
    pub(super) fn at_start(&self, line: &str, mut state: State) -> State {
        if self.language.dialect == Dialect::Sql
            && (state.depth() == 0 || state.top().is_some_and(|frame| frame.0 == DELIMITER))
            && let Some(name) = delimiter(line.as_bytes())
        {
            state = State::default();
            if name.starts_with(b"$") {
                state.push(DELIMITER, 0);
            }
        }
        state
    }

    /// Reads SQL from `at` to the end of the line.
    pub(super) fn in_dollars(&self, text: &str, at: usize, state: &mut State, sink: &mut Sink) {
        self.in_code_from(text, at, 0, state, sink);
    }

    /// Reads `text` from `at` on, which ends the code in the frames from `first` on when it holds its mark.
    fn in_code_from(&self, text: &str, at: usize, first: usize, state: &mut State, sink: &mut Sink) {
        let is_open = |at: &usize| (CODE..CODE + TAGS).contains(&state.frame(*at).0);
        let Some(depth) = (first..state.depth()).find(is_open) else { return self.read_on(text, at, state, sink) };
        let (line, frame) = (text.as_bytes(), state.frame(depth));
        let Some(end) = sink.search(line, at, (depth, frame), || end_of(line, at, frame)) else {
            return self.in_code_from(text, at, depth + 1, state, sink);
        };
        self.in_code_from(&text[..end.start], at, depth + 1, state, sink);
        if sink.parts.is_paused() {
            return;
        }
        close(text, depth, end.clone(), state, sink);
        self.read_on(text, end.end, state, sink);
    }

    /// Reads what starts at `at` and has to do with dollars. Nothing for other code, whose place among them is noted.
    pub(super) fn dollar(&self, text: &str, at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let line = text.as_bytes();
        let mut expected = state.top().filter(|frame| frame.0 == EXPECTED).map(|frame| frame.1);
        if expected.is_some() && (line[at..].starts_with(b"--") || line[at..].starts_with(b"/*")) {
            return None;
        }
        if expected.is_some() {
            state.pop();
        }
        if line[at] == b'$' {
            return Some(self.at_dollar(text, at, expected.is_some(), state, sink));
        }
        let is_name = self.class(line, at) == Class::Name;
        let word = if is_name { &line[at..self.name_end(line, at)] } else { b"" };
        let is = |other: &[u8]| word.eq_ignore_ascii_case(other);
        expected = match expected {
            Some(NAME) if is_name || matches!(line[at], b'\'' | b'"') => Some(NEXT),
            Some(LANGUAGE) if is(b"language") => Some(NAME),
            _ if is(b"as") && !sink.is_after_dot() => Some(NEXT),
            _ if is(b"do") && !sink.is_after_dot() => Some(LANGUAGE),
            _ => None,
        };
        if let Some(what) = expected {
            state.push(EXPECTED, what);
        }
        None
    }

    fn at_dollar(&self, text: &str, at: usize, expected: bool, state: &mut State, sink: &mut Sink) -> usize {
        let line = text.as_bytes();
        let follows_name = at > 0 && is_word(line[at - 1]);
        let Some(open) = mark_end(line, at).filter(|_| !follows_name && !has_delimiter(state)) else {
            // The marks behind a name are no quote either.
            let more = line[at..].iter().take_while(|&&b| b == b'$').count();
            let end = if follows_name || has_delimiter(state) { at + more } else { at + 1 };
            sink.add(line, at, end, Kind::Operator);
            return end;
        };
        let name = &line[at + 1..open - 1];
        let depth = state.depth();
        let (tag, value) = code_frame(name);
        if !expected || sink.outer + depth + 1 + LEFT > DEPTH || !state.push(tag, value) {
            let (tag, value) = text_frame(name, PLAIN);
            if state.push(tag, value) {
                return self.in_literal(line, at, open, tag, value, state, sink);
            }
            sink.add(line, at, line.len(), Kind::String);
            return line.len();
        }
        sink.add(line, at, open, Kind::Punctuation);
        let frame = (tag, value);
        let Some(end) = sink.search(line, open, (depth, frame), || end_of(line, open, frame)) else { return open };
        self.read_on(&text[..end.start], open, state, sink);
        if sink.parts.is_paused() {
            // Nothing more of the line is read.
            return line.len();
        }
        close(text, depth, end.clone(), state, sink);
        end.end
    }
}

/// Ends the code in the frame at `depth` with the mark at `end`, and all that is open in it.
fn close(text: &str, depth: usize, end: Range<usize>, state: &mut State, sink: &mut Sink) {
    while state.depth() > depth {
        state.pop();
    }
    sink.add(text.as_bytes(), end.start, end.end, Kind::Punctuation);
}
