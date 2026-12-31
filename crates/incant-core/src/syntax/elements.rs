//! Elements in JavaScript and TypeScript, whose text is no code: `<p>don't</p>`. One frame holds all that are open
//! inside each other up to the code in them, which may hold elements of its own.

use super::Kind;
use super::documents::entity;
use super::lexer::{Class, JOINED_QUOTES, Lexer, Sink, State};
use super::literals::TICKS;
use super::parts::up_to;

// Frame tags, above every index of a quote and below those of `literals.rs`; value: how many elements are open.
const TEXT: u8 = 11; // between two tags
const TAG: u8 = TEXT + 1; // in `<a b="c"`, which is not one of those that are open yet
const END: u8 = TEXT + 2; // in `</a`
const DOUBLE: u8 = TEXT + 3; // in the string of an attribute
const SINGLE: u8 = TEXT + 4;
const CODE: u8 = TEXT + 5; // in `{code}`, of which every second one is in a tag; half of the rest are open braces
const LAST: u8 = PAIR - 1;
// Two frames of code in one, below the frame on top; the four low bits and the value hold six bits of each.
const PAIR: u8 = 48;
pub(super) const LAST_PAIR: u8 = 63;
const _: () = assert!(JOINED_QUOTES <= TICKS && TICKS < TEXT);
/// Braces inside each other that are counted.
const MAX_BRACES: u8 = (LAST - CODE - 1) / 2;
/// Frames that an element leaves for the code in it: a string, the code in that and a string there.
const LEFT: usize = 2;

/// Bytes searched for what tells an element from the parameters of a type.
const NEAR: usize = 1000;

/// Whether a frame with this tag is an element, or code in one.
pub(super) fn is_element(tag: u8) -> bool {
    (TEXT..=LAST).contains(&tag)
}

/// Six bits that say what a frame of code does, when few elements and braces are open.
fn packed((tag, open): (u8, u8)) -> Option<u8> {
    let parts = tag.checked_sub(CODE).filter(|_| tag <= LAST)?;
    // Code in the text of an element has one around it at least.
    let open = open.checked_sub(u8::from(parts % 2 == 0))?;
    (parts < 8 && open < 8).then_some(parts << 3 | open)
}

fn unpacked(bits: u8) -> (u8, u8) {
    let parts = bits >> 3;
    (CODE + parts, (bits & 7) + u8::from(parts % 2 == 0))
}

/// One frame for two of code in elements inside each other.
pub(super) fn pair(outer: (u8, u8), inner: (u8, u8)) -> Option<(u8, u8)> {
    let (outer, inner) = (packed(outer)?, packed(inner)?);
    Some((PAIR + (outer >> 2), outer << 6 | inner))
}

/// The two frames that `pair` made one of.
pub(super) fn parted((tag, value): (u8, u8)) -> Option<((u8, u8), (u8, u8))> {
    let high = tag.checked_sub(PAIR).filter(|_| tag <= LAST_PAIR)?;
    Some((unpacked(high << 2 | value >> 6), unpacked(value & 0x3F)))
}

/// How many braces are open in the code in an element.
pub(super) fn braces(tag: u8) -> Option<u8> {
    (CODE..=LAST).contains(&tag).then(|| (tag - CODE) / 2)
}

/// The frame of the same code with as many open braces.
pub(super) fn with_braces(tag: u8, open: u8) -> u8 {
    CODE + (tag - CODE) % 2 + open.min(MAX_BRACES) * 2
}

/// What the code in an element is in.
pub(super) fn around_code(tag: u8) -> u8 {
    if (tag - CODE).is_multiple_of(2) { TEXT } else { TAG }
}

fn starts_name(line: &[u8], at: usize) -> bool {
    line.get(at).is_some_and(|&b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'$' | 0x80..))
}

impl Lexer {
    /// Whether the `<` at `at`, where a value may start, opens an element. It may also stand before the parameters of
    /// a type, as in `<T,>(a: T) => a` and `<T>(a: T) => void`, or compare at the start of a line.
    pub(super) fn starts_element(&self, line: &[u8], at: usize, state: &State, sink: &mut Sink) -> bool {
        // `i--<n`, `1<<n` and `class<T> {}`
        if [&b"--"[..], b"++", b"<", b"class"].iter().any(|before| line[..at].ends_with(before))
            || !state.has_room_for_element(sink.outer + 1 + LEFT)
        {
            return false;
        }
        if line.get(at + 1) == Some(&b'>') {
            return true;
        }
        if !starts_name(line, at + 1) {
            return false;
        }
        let look = up_to(line, at + NEAR);
        let near = look.bytes;
        let name = self.tag_name_end(near, at + 1);
        let Some(end) = after_types(near, name) else { return false };
        let next = end + near[end..].iter().take_while(|b| b.is_ascii_whitespace()).count();
        match near.get(next) {
            None => !look.is_cut,
            Some(b'{' | b'/') => true,
            Some(b'>') if line.get(next + 1) == Some(&b'(') => {
                let last = near.len() - 1;
                sink.near.end_tag.find(next..last, |at| near[at..].starts_with(b"</")) < last
            }
            Some(b'>') => true,
            Some(_) => {
                let last = self.name_end(near, next);
                let word = &near[next..last];
                let is_whole = last < near.len() || !look.is_cut;
                is_whole
                    && next > end
                    && starts_name(near, next)
                    && word != b"extends"
                    && &near[at + 1..name] != b"const"
            }
        }
    }

    /// The end of a tag's name with all of its parts: `a.b`, `a-b`, `a:b`.
    fn tag_name_end(&self, line: &[u8], at: usize) -> usize {
        let mut end = self.name_end(line, at);
        while matches!(line.get(end), Some(b'.' | b'-' | b':')) && starts_name(line, end + 1) {
            end = self.name_end(line, end + 1);
        }
        end
    }

    /// Opens an element in code.
    pub(super) fn open_element(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> usize {
        state.join_elements();
        state.push(TAG, 0);
        self.open_tag(line, at, sink)
    }

    fn open_tag(&self, line: &[u8], at: usize, sink: &mut Sink) -> usize {
        sink.add(line, at, at + 1, Kind::Operator);
        let name = self.tag_name(line, at + 1, sink);
        let end = after_types(up_to(line, name + NEAR).bytes, name).unwrap_or(name);
        self.types(line, name, end, sink);
        end
    }

    fn tag_name(&self, line: &[u8], from: usize, sink: &mut Sink) -> usize {
        let (mut at, end) = (from, self.tag_name_end(line, from));
        while at < end {
            let part = at + line[at..end].iter().position(|&b| b == b'.').unwrap_or(end - at);
            let plain = if at > from { Kind::Property } else { Kind::Name };
            let name = std::str::from_utf8(&line[at..part]).unwrap_or_default();
            sink.add(line, at, part, self.capital(name).unwrap_or(plain));
            at = part;
            if at < end {
                sink.add(line, at, at + 1, Kind::Operator);
                at += 1;
            }
        }
        end
    }

    /// The types in `<List<Item>>`.
    fn types(&self, line: &[u8], mut at: usize, to: usize, sink: &mut Sink) {
        while at < to {
            let mut end = self.name_end(line, at).max(at + 1);
            match self.class(line, at) {
                Class::Name => {
                    let name = std::str::from_utf8(&line[at..end]).unwrap_or_default();
                    let word = self.word_in(name, line, end, sink);
                    sink.add(line, at, end, word.or(self.capital(name)).unwrap_or(Kind::Name));
                }
                Class::Digit => sink.add(line, at, end, Kind::Number),
                Class::Blank => {}
                _ if matches!(line[at], b'"' | b'\'') => {
                    let length = line[at + 1..to].iter().position(|&b| b == line[at]);
                    end = length.map_or(to, |length| at + length + 2);
                    sink.add(line, at, end, Kind::String);
                }
                Class::Other => {
                    end = at + 1;
                    let kind = if b"()[]{},;".contains(&line[at]) { Kind::Punctuation } else { Kind::Operator };
                    sink.add(line, at, end, kind);
                }
            }
            at = end;
        }
    }

    /// Reads on in an element, but not in the code in one.
    pub(super) fn in_element(
        &self,
        line: &[u8],
        at: usize,
        tag: u8,
        open: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        let mut add = |length: usize, kind: Kind| {
            sink.add(line, at, at + length, kind);
            at + length
        };
        match tag {
            TEXT => {
                let Some(length) = line[at..].iter().position(|b| b"{}<&".contains(b)) else { return line.len() };
                let at = at + length;
                match line[at] {
                    b'&' => {
                        let end = entity(line, at);
                        sink.add(line, at, end.unwrap_or(at), Kind::Escape);
                        end.unwrap_or(at + 1)
                    }
                    b'{' => {
                        state.replace(CODE, open);
                        sink.add(line, at, at + 1, Kind::Punctuation);
                        at + 1
                    }
                    // No text holds one, so an end is missing: code goes on here.
                    b'}' => {
                        state.pop();
                        at
                    }
                    _ if line.get(at + 1) == Some(&b'/') => {
                        state.replace(END, open);
                        sink.add(line, at, at + 1, Kind::Operator);
                        sink.add(line, at + 1, at + 2, Kind::Operator);
                        self.tag_name(line, at + 2, sink)
                    }
                    _ if starts_name(line, at + 1) || line.get(at + 1) == Some(&b'>') => {
                        state.replace(TAG, open);
                        self.open_tag(line, at, sink)
                    }
                    _ => at + 1,
                }
            }
            DOUBLE | SINGLE => attribute(line, at, at, tag, open, state, sink),
            _ if self.class(line, at) == Class::Blank => at + 1,
            END | TAG if line[at] == b'>' => {
                let end = add(1, Kind::Operator);
                close(if tag == END { open.saturating_sub(1) } else { open.saturating_add(1) }, state, sink);
                end
            }
            TAG => match line[at] {
                b'/' if line.get(at + 1) == Some(&b'>') => {
                    add(1, Kind::Operator);
                    sink.add(line, at + 1, at + 2, Kind::Operator);
                    close(open, state, sink);
                    at + 2
                }
                b'/' if matches!(line.get(at + 1), Some(b'/' | b'*')) => {
                    self.opening(line, at, state, sink).unwrap_or(at + 1)
                }
                b'{' => {
                    state.replace(CODE + 1, open);
                    add(1, Kind::Punctuation)
                }
                b'"' => attribute(line, at, at + 1, DOUBLE, open, state, sink),
                b'\'' => attribute(line, at, at + 1, SINGLE, open, state, sink),
                b'=' => add(1, Kind::Operator),
                _ if starts_name(line, at) => add(self.tag_name_end(line, at) - at, Kind::Property),
                // What comes here is in no tag, so it was none.
                _ => {
                    state.pop();
                    at
                }
            },
            _ => {
                state.pop();
                at
            }
        }
    }
}

/// Reads the string of an attribute from `at` on; what is on this line starts at `from`. It has no escapes.
fn attribute(line: &[u8], from: usize, at: usize, tag: u8, open: u8, state: &mut State, sink: &mut Sink) -> usize {
    let quote = if tag == DOUBLE { b'"' } else { b'\'' };
    let length = line[at..].iter().position(|&b| b == quote);
    state.replace(if length.is_some() { TAG } else { tag }, open);
    let end = length.map_or(line.len(), |length| at + length + 1);
    sink.add(line, from, end, Kind::String);
    end
}

/// What a tag leaves behind when as many elements are open.
fn close(open: u8, state: &mut State, sink: &mut Sink) {
    if open > 0 {
        return state.replace(TEXT, open);
    }
    state.pop();
    // It was a value, so that a slash divides.
    sink.previous = Some((Kind::Punctuation, b')'));
}

/// The end of the `<...>` at `at`, or `at` when there is none; nothing when it has no end in `line`.
fn after_types(line: &[u8], at: usize) -> Option<usize> {
    if line.get(at) != Some(&b'<') {
        return Some(at);
    }
    let mut depth = 0usize;
    for i in at..line.len() {
        match line[i] {
            b'<' => depth += 1,
            b'>' if line[i - 1] != b'=' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(i + 1);
        }
    }
    None
}
