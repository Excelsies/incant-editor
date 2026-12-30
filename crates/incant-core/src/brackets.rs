//! Brackets and their partners. Those in comments and strings do not count.

use crate::syntax::{COLORED, Highlighter, Kind, LONG_LINE, Token};
use crate::text::{Text, floor_char_boundary};
use std::ops::Range;

/// Bytes read in one direction before the search gives up, so that it can run at every move of the caret. A line
/// without the brackets in question costs an eighth of its bytes, for it is not colored.
pub const REACH: usize = 32 * 1024;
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

    /// Looks for the bracket that ends `depth` before or after `at`, in the order that leads away from it. Nothing when
    /// it is not on the line.
    fn partner(
        &mut self,
        highlighter: &Highlighter,
        mut at: usize,
        (own, other): (u8, u8),
        depth: &mut usize,
        reach: &mut usize,
    ) -> Option<Partner> {
        let back = opens(other);
        if at > self.body.len() {
            return Some(Partner::Unknown);
        }
        let mut size = BLOCK;
        while at != if back { 0 } else { self.body.len() } {
            if *reach == 0 {
                return Some(Partner::Unknown);
            }
            let part = size.min(*reach);
            let range = if back { at.saturating_sub(part)..at } else { at..self.body.len().min(at + part) };
            let colored = self.body.as_bytes()[range.clone()].iter().any(|&b| b == own || b == other);
            *reach -= if colored { range.len() } else { range.len().div_ceil(8) };
            at = if back { range.start } else { range.end };
            if colored {
                let Some(found) = self.brackets(highlighter, range) else { return Some(Partner::Unknown) };
                let count = found.len();
                for i in 0..count {
                    let (place, byte) = found[if back { count - 1 - i } else { i }];
                    if byte == own {
                        *depth += 1;
                    } else if byte == other {
                        *depth -= 1;
                        if *depth == 0 {
                            return Some(Partner::At(place));
                        }
                    }
                }
            }
            size = (size * 2).min(LONG_LINE);
        }
        None
    }
}

/// The bracket at `at`, else the one just before it, and its partner.
pub fn bracket_at(text: &Text, highlighter: &Highlighter, at: usize) -> Option<(usize, Partner)> {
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
        Some((if here { at } else { at - 1 }, Partner::Unknown))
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
    let (at, mut reach) = (start + local, REACH);
    let partner = if opens(byte) {
        closer_after(text, highlighter, at + 1, byte, &mut reach)
    } else {
        opener_before(text, highlighter, at, byte, &mut reach)
    };
    Some((at, partner))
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
    let mut line = text.line_of(at);
    if !highlighter.is_known(line) {
        return Partner::Unknown;
    }
    let (open, mut depth) = (partner_of(close), 1usize);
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
            let at = (from_here - start).min(text.line_end(line) - start);
            match long.partner(highlighter, at, (close, open), &mut depth, reach) {
                Some(Partner::At(place)) => return Partner::At(start + place),
                Some(partner) => return partner,
                None if line == 0 => return Partner::None,
                None => {}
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
                return Partner::Unknown;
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
                return Partner::Unknown;
            }
            *reach -= cost(body.len(), colored);
            if colored {
                highlighter.read(body, highlighter.start(line), &mut tokens);
                brackets(body, 0..body.len(), &tokens, &mut found);
                for &(local, byte) in found.iter().rev().filter(|b| base + start + b.0 < at) {
                    if byte == close {
                        depth += 1;
                    } else if byte == open {
                        depth -= 1;
                        if depth == 0 {
                            return Partner::At(base + start + local);
                        }
                    }
                }
            }
            if line == 0 {
                return Partner::None;
            }
            line -= 1;
            rest = &rest[..start.saturating_sub(1)];
        }
        end = base - 1;
        size = (size * 4).min(LARGEST_BLOCK);
    }
}

/// Where the bracket that closes `open`, which stands before `at`, is. Takes what it reads from `reach`.
fn closer_after(text: &Text, highlighter: &Highlighter, at: usize, open: u8, reach: &mut usize) -> Partner {
    let mut line = text.line_of(at);
    if !highlighter.is_known(line) {
        return Partner::Unknown;
    }
    let (close, mut depth) = (partner_of(open), 1usize);
    let (mut lines, mut body) = (text.lines_from(line), String::new());
    let (mut tokens, mut found) = (Vec::new(), Vec::new());
    let mut state = highlighter.start(line);
    loop {
        let start = lines.offset();
        if !lines.next_start(&mut body, COLORED) {
            return Partner::None;
        }
        if body.len() > LONG_LINE && highlighter.is_known(line) {
            let is_whole = body.len() <= COLORED;
            body.truncate(floor_char_boundary(&body, COLORED));
            let mut long = LongLine::of(line, std::mem::take(&mut body), reach);
            match long.partner(highlighter, at.saturating_sub(start), (open, close), &mut depth, reach) {
                Some(Partner::At(place)) => return Partner::At(start + place),
                Some(partner) => return partner,
                None if !is_whole => return Partner::Unknown,
                None => {}
            }
            line += 1;
            if line == text.line_count() {
                return Partner::None;
            }
            if !highlighter.is_known(line) {
                return Partner::Unknown;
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
        if colored {
            state = highlighter.read(&body, state, &mut tokens);
            brackets(&body, 0..body.len(), &tokens, &mut found);
            for &(local, byte) in found.iter().filter(|b| start + b.0 >= at) {
                if byte == open {
                    depth += 1;
                } else if byte == close {
                    depth -= 1;
                    if depth == 0 {
                        return Partner::At(start + local);
                    }
                }
            }
        }
        if cut || *reach == 0 {
            return if line == text.line_count() && !cut { Partner::None } else { Partner::Unknown };
        }
        if known && line < text.line_count() {
            state = highlighter.start(line);
        }
    }
}
