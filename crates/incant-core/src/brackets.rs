//! Brackets and their partners. Those in comments and strings do not count.

use crate::syntax::{COLORED, Highlighter, Kind, LONG_LINE, Token};
use crate::text::{Text, floor_char_boundary};
use std::ops::Range;

/// Bytes read in one direction before the search gives up, so that it can run at every move of the caret. A line
/// without the brackets in question costs an eighth of its bytes, for it is not colored.
pub const REACH: usize = 32 * 1024;
/// The same for one part of a search that goes on.
pub const FAR_REACH: usize = 64 * 1024;
/// Lines read for their colors in such a part.
const FAR_LINES: usize = 1000;
/// Bytes read past a bracket on its own line: what follows may decide what it is, as in a regular expression.
const AHEAD: usize = 1000;
/// What a line costs on top of its bytes.
const LINE_COST: usize = 16;
/// Bytes taken at once on the way back, and on the way through a long line: few at first, for most partners are near.
const BLOCK: usize = 4 * 1024;
const LARGEST_BLOCK: usize = 64 * 1024;
/// Bytes of a long line that are copied in the time that one is read for its colors.
const COPIED: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Partner {
    At(usize),
    None,
    /// It is not within reach, or the colors of the line are not known yet.
    Unknown,
}

pub(crate) fn is_bracket(byte: u8) -> bool {
    matches!(byte, b'(' | b')' | b'[' | b']' | b'{' | b'}')
}

pub(crate) fn opens(byte: u8) -> bool {
    matches!(byte, b'(' | b'[' | b'{')
}

pub(crate) fn partner_of(byte: u8) -> u8 {
    match byte {
        b'(' => b')',
        b')' => b'(',
        b'[' => b']',
        b']' => b'[',
        b'{' => b'}',
        _ => b'{',
    }
}

/// Puts where the brackets in `range` of a line are in `out`, with each bracket's byte. `tokens` are those that touch it.
fn brackets(line: &str, range: Range<usize>, tokens: &[Token], out: &mut Vec<(usize, u8)>) {
    out.clear();
    let bytes = line.as_bytes();
    let mut add = |from: usize, to: usize| {
        let found = bytes[from..to].iter().enumerate().filter(|(_, b)| is_bracket(**b));
        out.extend(found.map(|(i, &b)| (from + i, b)));
    };
    let mut at = range.start;
    for token in tokens {
        let (start, end) = ((token.start as usize).max(range.start), (token.end as usize).min(range.end));
        add(at, start);
        if !matches!(token.kind, Kind::Comment | Kind::String | Kind::Escape) {
            add(start, end);
        }
        at = end;
    }
    add(at, range.end);
}

/// What a look for a partner came to.
enum Seen {
    Partner(Partner),
    /// It is not on this line.
    No,
    /// All that may be read was, or there are no colors yet; the place and the depth say where to go on.
    More,
}

/// A line that is read in parts, up to where colors end.
struct LongLine {
    number: usize,
    body: String,
    tokens: Vec<Token>,
    found: Vec<(usize, u8)>,
}

impl LongLine {
    /// Nothing when `line` is not known or not long.
    fn new(text: &Text, highlighter: &Highlighter, number: usize, reach: &mut usize) -> Option<Self> {
        let (start, end) = (text.line_start(number), text.line_end(number));
        if end - start <= LONG_LINE || !highlighter.is_known(number) {
            return None;
        }
        Some(Self::of(number, text.slice(start..text.clamp(end.min(start + COLORED))), reach))
    }

    fn of(number: usize, body: String, reach: &mut usize) -> Self {
        // One that is within reach costs no more than a short one.
        let copied = if body.len() > REACH { body.len() / COPIED } else { 0 };
        *reach = reach.saturating_sub(LINE_COST + copied);
        Self { number, body, tokens: Vec::new(), found: Vec::new() }
    }

    /// The brackets in `range`; nothing when their colors are not known.
    fn brackets(&mut self, highlighter: &Highlighter, range: Range<usize>) -> Option<&[(usize, u8)]> {
        if !highlighter.tokens_in(self.number, &self.body, range.clone(), &mut self.tokens) {
            return None;
        }
        brackets(&self.body, range, &self.tokens, &mut self.found);
        Some(&self.found)
    }

    /// Looks for the bracket that ends `depth` before or after `at`, in the order that leads away from it.
    fn partner(
        &mut self,
        highlighter: &Highlighter,
        at: &mut usize,
        (own, other): (u8, u8),
        depth: &mut usize,
        reach: &mut usize,
    ) -> Seen {
        let back = opens(other);
        if *at > self.body.len() {
            return Seen::Partner(Partner::Unknown);
        }
        let mut size = BLOCK;
        while *at != if back { 0 } else { self.body.len() } {
            if *reach == 0 {
                return Seen::More;
            }
            let part = size.min(*reach);
            let range = if back { at.saturating_sub(part)..*at } else { *at..self.body.len().min(*at + part) };
            let colored = self.body.as_bytes()[range.clone()].iter().any(|&b| b == own || b == other);
            *reach -= if colored { range.len() } else { range.len().div_ceil(8) };
            let next = if back { range.start } else { range.end };
            if colored {
                let Some(found) = self.brackets(highlighter, range) else { return Seen::More };
                let count = found.len();
                for i in 0..count {
                    let (place, byte) = found[if back { count - 1 - i } else { i }];
                    if byte == own {
                        *depth += 1;
                    } else if byte == other {
                        *depth -= 1;
                        if *depth == 0 {
                            return Seen::Partner(Partner::At(place));
                        }
                    }
                }
            }
            *at = next;
            size = (size * 2).min(LONG_LINE);
        }
        Seen::No
    }
}

/// A search for a partner anywhere in the text.
pub struct Pairing {
    asked: usize,
    // The bracket, its byte, and where the search goes on with how many brackets open.
    found: Option<(usize, u8, usize, usize)>,
}

impl Pairing {
    /// Looks for the partner of the bracket that [`bracket_at`] finds at `at`.
    pub fn new(at: usize) -> Self {
        Self { asked: at, found: None }
    }

    /// Reads a part more. Gives what [`bracket_at`] does once that is known; the partner is unknown only when a line goes
    /// on behind where colors end in front of it.
    pub fn advance(&mut self, text: &Text, highlighter: &mut Highlighter) -> Option<Option<(usize, Partner)>> {
        let line = text.line_of(text.clamp(self.found.map_or(self.asked, |found| found.2)));
        if !highlighter.is_known(line) {
            highlighter.advance(text, FAR_LINES);
            return None;
        }
        let mut left = FAR_REACH;
        highlighter.finish_line(text, line, &mut left);
        let is_read = left == FAR_REACH;
        let Some((bracket, byte, at, depth)) = &mut self.found else {
            let (bracket, byte) = match own_bracket(text, highlighter, self.asked) {
                None => return Some(None),
                Some((_, None)) if !is_read => return None,
                Some((bracket, None)) => return Some(Some((bracket, Partner::Unknown))),
                Some((bracket, Some(byte))) => (bracket, byte),
            };
            self.found = Some((bracket, byte, bracket + usize::from(opens(byte)), 1));
            return None;
        };
        let (before, mut reach) = ((*at, *depth), FAR_REACH);
        let partner = seek(text, highlighter, at, *byte, depth, &mut reach);
        // Nothing is left to wait for when all of the line was read before and it still does not go on.
        let stands = partner.is_none() && is_read && before == (*at, *depth);
        let partner = partner.or(stands.then_some(Partner::Unknown))?;
        Some(Some((*bracket, partner)))
    }
}

/// The bracket at `at`, else the one just before it, and its partner when that is within [`REACH`].
pub fn bracket_at(text: &Text, highlighter: &Highlighter, at: usize) -> Option<(usize, Partner)> {
    let (at, byte) = own_bracket(text, highlighter, at)?;
    let Some(byte) = byte else { return Some((at, Partner::Unknown)) };
    let partner = seek(text, highlighter, &mut (at + usize::from(opens(byte))), byte, &mut 1, &mut REACH.clone());
    Some((at, partner.unwrap_or(Partner::Unknown)))
}

/// Looks for the partner of a bracket from `at` on, which moves with what was read; nothing when there is more to read.
fn seek(
    text: &Text,
    highlighter: &Highlighter,
    at: &mut usize,
    byte: u8,
    depth: &mut usize,
    reach: &mut usize,
) -> Option<Partner> {
    if opens(byte) {
        closer_after(text, highlighter, at, byte, depth, reach)
    } else {
        opener_from(text, highlighter, at, byte, depth, reach)
    }
}

/// The bracket at `at`, else the one just before it, with its byte once the colors there are known.
fn own_bracket(text: &Text, highlighter: &Highlighter, at: usize) -> Option<(usize, Option<u8>)> {
    let at = text.clamp(at);
    let near = text.slice(text.clamp(at.saturating_sub(1))..text.clamp((at + 1).min(text.len())));
    if !near.bytes().any(is_bracket) {
        return None;
    }
    let line = text.line_of(at);
    let start = text.line_start(line);
    let unknown = || {
        let byte = |i: usize| text.slice(text.clamp(i)..text.clamp((i + 1).min(text.len()))).bytes().next();
        let here = byte(at).is_some_and(is_bracket);
        Some((if here { at } else { at - 1 }, None))
    };
    if !highlighter.is_known(line) || at - start > COLORED {
        return unknown();
    }
    let mut reach = REACH;
    let found = if let Some(mut long) = LongLine::new(text, highlighter, line, &mut reach) {
        let local = at - start;
        let near = local.saturating_sub(1)..long.body.len().min(local + 1);
        let Some(found) = long.brackets(highlighter, near) else { return unknown() };
        found.to_vec()
    } else {
        let body = text.slice(start..text.clamp(text.line_start(line + 1).min(at + AHEAD)));
        let (mut tokens, mut found) = (Vec::new(), Vec::new());
        let body = body.trim_end_matches(['\n', '\r']);
        highlighter.read(body, highlighter.start(line), &mut tokens);
        brackets(body, 0..body.len(), &tokens, &mut found);
        found
    };
    let of = |at: usize| found.iter().find(|b| start + b.0 == at);
    let &(local, byte) = of(at).or_else(|| of(at.checked_sub(1)?))?;
    Some((start + local, Some(byte)))
}

fn cost(length: usize, colored: bool) -> usize {
    LINE_COST + if colored { length } else { length / 8 }
}

/// Where the bracket that a closing one put at `at` would close is. Takes what it reads from `reach`.
pub(crate) fn opener_before(
    text: &Text,
    highlighter: &Highlighter,
    at: usize,
    close: u8,
    reach: &mut usize,
) -> Partner {
    opener_from(text, highlighter, &mut { at }, close, &mut 1, reach).unwrap_or(Partner::Unknown)
}

/// The same from further before on, with `depth` brackets that wait for their opening ones. When there is more to read,
/// `next` and `depth` say where to go on.
fn opener_from(
    text: &Text,
    highlighter: &Highlighter,
    next: &mut usize,
    close: u8,
    depth: &mut usize,
    reach: &mut usize,
) -> Option<Partner> {
    let at = *next;
    let mut line = text.line_of(at);
    if !highlighter.is_known(line) {
        return None;
    }
    let open = partner_of(close);
    let (mut tokens, mut found) = (Vec::new(), Vec::new());
    let line_end = text.line_start(line + 1) - usize::from(line + 1 < text.line_count());
    let (mut end, mut size) = (text.clamp(line_end.min(at + AHEAD)), BLOCK);
    let mut from_here = at;
    loop {
        // One that is as long as this is read in parts.
        let start = text.line_start(line);
        if end - start > LONG_LINE
            && let Some(mut long) = LongLine::new(text, highlighter, line, reach)
        {
            let mut at = (from_here - start).min(text.line_end(line) - start);
            match long.partner(highlighter, &mut at, (close, open), depth, reach) {
                Seen::Partner(Partner::At(place)) => return Some(Partner::At(start + place)),
                Seen::Partner(partner) => return Some(partner),
                Seen::More => {
                    *next = start + at;
                    return None;
                }
                Seen::No if line == 0 => return Some(Partner::None),
                Seen::No => {}
            }
            line -= 1;
            end = start - 1;
            from_here = end;
            size = BLOCK;
            continue;
        }
        // Whole lines, as many as fit.
        let from = end.saturating_sub(size);
        let first = if from == 0 { 0 } else { text.line_of(from) + 1 };
        if first > line {
            if size == LARGEST_BLOCK {
                return Some(Partner::Unknown);
            }
            size *= 4;
            continue;
        }
        let base = text.line_start(first);
        let block = text.slice(base..end);
        let mut rest = block.as_str();
        while line >= first {
            let start = rest.rfind('\n').map_or(0, |i| i + 1);
            let body = &rest[start..];
            let body = body.strip_suffix('\r').unwrap_or(body);
            let colored = body.bytes().any(|b| b == open || b == close);
            if *reach < cost(body.len(), colored) {
                *next = base + start + body.len();
                return None;
            }
            *reach -= cost(body.len(), colored);
            if colored {
                highlighter.read(body, highlighter.start(line), &mut tokens);
                brackets(body, 0..body.len(), &tokens, &mut found);
                for &(local, byte) in found.iter().rev().filter(|b| base + start + b.0 < at) {
                    if byte == close {
                        *depth += 1;
                    } else if byte == open {
                        *depth -= 1;
                        if *depth == 0 {
                            return Some(Partner::At(base + start + local));
                        }
                    }
                }
            }
            if line == 0 {
                return Some(Partner::None);
            }
            line -= 1;
            rest = &rest[..start.saturating_sub(1)];
        }
        end = base - 1;
        size = (size * 4).min(LARGEST_BLOCK);
    }
}

/// Where the bracket that closes the last of `depth` brackets `open` before `next` is. Takes what it reads from `reach`;
/// when there is more to read, `next` and `depth` say where to go on.
fn closer_after(
    text: &Text,
    highlighter: &Highlighter,
    next: &mut usize,
    open: u8,
    depth: &mut usize,
    reach: &mut usize,
) -> Option<Partner> {
    let at = *next;
    let mut line = text.line_of(at);
    if !highlighter.is_known(line) {
        return None;
    }
    let close = partner_of(open);
    let (mut lines, mut body) = (text.lines_from(line), String::new());
    let (mut tokens, mut found) = (Vec::new(), Vec::new());
    let mut state = highlighter.start(line);
    loop {
        let start = lines.offset();
        *next = at.max(start);
        if !lines.next_start(&mut body, COLORED) {
            return Some(Partner::None);
        }
        if body.len() > LONG_LINE && highlighter.is_known(line) {
            let is_whole = body.len() <= COLORED;
            body.truncate(floor_char_boundary(&body, COLORED));
            let mut long = LongLine::of(line, std::mem::take(&mut body), reach);
            let mut local = *next - start;
            match long.partner(highlighter, &mut local, (open, close), depth, reach) {
                Seen::Partner(Partner::At(place)) => return Some(Partner::At(start + place)),
                Seen::Partner(partner) => return Some(partner),
                Seen::More => {
                    *next = start + local;
                    return None;
                }
                Seen::No if !is_whole => return Some(Partner::Unknown),
                Seen::No => {}
            }
            line += 1;
            if line == text.line_count() {
                return Some(Partner::None);
            }
            if !highlighter.is_known(line) {
                *next = text.line_start(line);
                return None;
            }
            state = highlighter.start(line);
            continue;
        }
        // Of a long line only its start is read, and no line after it.
        let cut = body.len() > *reach;
        if cut {
            body.truncate(floor_char_boundary(&body, *reach));
        }
        line += 1;
        let known = highlighter.is_known(line);
        let colored = !known || body.bytes().any(|b| b == open || b == close);
        *reach = reach.saturating_sub(cost(body.len(), colored));
        let before = *depth;
        if colored {
            state = highlighter.read(&body, state, &mut tokens);
            brackets(&body, 0..body.len(), &tokens, &mut found);
            for &(local, byte) in found.iter().filter(|b| start + b.0 >= at) {
                if byte == open {
                    *depth += 1;
                } else if byte == close {
                    *depth -= 1;
                    if *depth == 0 {
                        return Some(Partner::At(start + local));
                    }
                }
            }
        }
        if cut {
            // It is read again as a whole.
            *depth = before;
            return None;
        }
        if line == text.line_count() {
            return Some(Partner::None);
        }
        if *reach == 0 {
            *next = lines.offset();
            return None;
        }
        if known {
            state = highlighter.start(line);
        }
    }
}
