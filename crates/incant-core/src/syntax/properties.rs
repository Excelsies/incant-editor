//! The property files of Java: a key, what divides it from its value, and the value. All of it goes on behind a
//! backslash at a line's end, so quotes and the marks of comments mean nothing in it.

use super::Kind;
use super::documents::{GOES_ON, after_character, blanks};
use super::lexer::{Class, Lexer, Sink, State};

/// In a line that is no comment; value: whether the key has ended.
pub(super) const PROPERTY: u8 = GOES_ON + 1;

const KEY: (u8, u8) = (PROPERTY, 0);

impl Lexer {
    /// Reads what starts at `at`; nothing when it is a number or a mark as in other languages.
    #[inline(never)]
    pub(super) fn property(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let byte = line[at];
        let class = self.class(line, at);
        if class == Class::Blank {
            let end = (at + 1).max(at + blanks(&line[at..]));
            // A key ends at blanks too, but not at those that a line starts with.
            let divides = line.get(end).is_some_and(|b| !matches!(b, b'=' | b':')) && sink.previous.is_some();
            if divides && state.top() == Some(KEY) {
                state.set(1);
            }
            return Some(end);
        }
        if state.top().is_none() {
            if matches!(byte, b'#' | b'!') {
                sink.add(line, at, line.len(), Kind::Comment);
                return Some(line.len());
            }
            state.push(PROPERTY, 0);
        }
        let in_key = state.top() == Some(KEY);
        let (end, kind) = match (byte, class) {
            (b'\\', _) => {
                let hex = line[at + 1..].iter().skip(1).take(4).take_while(|b| b.is_ascii_hexdigit()).count();
                let end = match line.get(at + 1) {
                    None => at + 1,
                    Some(b'u') => at + 2 + hex,
                    Some(_) => after_character(line, at + 1),
                };
                (end, Kind::Escape)
            }
            (b'=' | b':', _) if in_key => {
                state.set(1);
                (at + 1, Kind::Operator)
            }
            (_, Class::Name | Class::Digit) if in_key => (self.name_end(line, at), Kind::Property),
            (_, Class::Name) => {
                let end = self.name_end(line, at);
                let word = std::str::from_utf8(&line[at..end]).ok().and_then(|word| self.word(word));
                (end, word.unwrap_or(Kind::Name))
            }
            _ => return None,
        };
        sink.add(line, at, end, kind);
        Some(end)
    }
}

/// Forgets the key or value at the end of `line`, unless that ends in a backslash of its own.
pub(super) fn end_property(line: &[u8], state: &mut State) {
    let goes_on = line.iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 1;
    if !goes_on && state.top().is_some_and(|(tag, _)| tag == PROPERTY) {
        state.pop();
    }
}
