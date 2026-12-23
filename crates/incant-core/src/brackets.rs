//! Brackets and their partners. Those in comments and strings do not count.

use crate::syntax::{Highlighter, Kind, Token};
use crate::text::Text;

/// Bytes read in one direction before the search gives up, so that it can run at every move of the caret. A line
/// without the brackets in question costs an eighth of its bytes, for it is not colored.
pub const REACH: usize = 40 * 1024;
/// Bytes read past a bracket on its own line: what follows may decide what it is, as in a regular expression.
const AHEAD: usize = 1000;
/// What a line costs on top of its bytes.
const LINE_COST: usize = 16;
/// Bytes taken at once on the way back: few at first, for most partners are near.
const BLOCK: usize = 4 * 1024;
const LARGEST_BLOCK: usize = 64 * 1024;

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

/// Puts where the brackets of a line are in `out`, with each bracket's byte.
fn brackets(line: &str, tokens: &[Token], out: &mut Vec<(usize, u8)>) {
    out.clear();
    let bytes = line.as_bytes();
    let mut add = |from: usize, to: usize| {
        let found = bytes[from..to].iter().enumerate().filter(|(_, b)| is_bracket(**b));
        out.extend(found.map(|(i, &b)| (from + i, b)));
    };
    let mut at = 0;
    for token in tokens {
        let (start, end) = (token.start as usize, token.end as usize);
        add(at, start);
        if !matches!(token.kind, Kind::Comment | Kind::String | Kind::Escape) {
            add(start, end);
        }
        at = end;
    }
    add(at, bytes.len());
}

/// The bracket at `at`, else the one just before it, and its partner.
pub fn bracket_at(text: &Text, highlighter: &Highlighter, at: usize) -> Option<(usize, Partner)> {
    let near = text.slice(text.clamp(at.saturating_sub(1))..text.clamp((at + 1).min(text.len())));
    if !near.bytes().any(is_bracket) {
        return None;
    }
    let line = text.line_of(at);
    let start = text.line_start(line);
    if !highlighter.is_known(line) || at - start > REACH {
        let byte = |i: usize| text.slice(text.clamp(i)..text.clamp((i + 1).min(text.len()))).bytes().next();
        let here = byte(at).is_some_and(is_bracket);
        return Some((if here { at } else { at - 1 }, Partner::Unknown));
    }
    let body = text.slice(start..text.clamp(text.line_start(line + 1).min(at + AHEAD)));
    let (mut tokens, mut found) = (Vec::new(), Vec::new());
    let body = body.trim_end_matches(['\n', '\r']);
    highlighter.read(body, highlighter.start(line), &mut tokens);
    brackets(body, &tokens, &mut found);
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

fn cost(line: &str, colored: bool) -> usize {
    LINE_COST + if colored { line.len() } else { line.len() / 8 }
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
    loop {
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
            if *reach < cost(body, colored) {
                return Partner::Unknown;
            }
            *reach -= cost(body, colored);
            if colored {
                highlighter.read(body, highlighter.start(line), &mut tokens);
                brackets(body, &tokens, &mut found);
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
        if !lines.next_into(&mut body) {
            return Partner::None;
        }
        // Of a long line only its start is read, and no line after it.
        let cut = body.len() > *reach;
        if cut {
            if start > at {
                return Partner::Unknown;
            }
            body.truncate(body.floor_char_boundary(*reach));
        }
        line += 1;
        let known = highlighter.is_known(line);
        let colored = !known || body.bytes().any(|b| b == open || b == close);
        *reach = reach.saturating_sub(cost(&body, colored));
        if colored {
            state = highlighter.read(&body, state, &mut tokens);
            brackets(&body, &tokens, &mut found);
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
