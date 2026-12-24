//! CSS, SCSS and Less. Every statement gets its own line. Within one, a run of blanks becomes one blank, and blanks go
//! or come only where they mean nothing: at commas, brackets, a property's colon, and between selectors. A line break
//! inside a statement stays. The values of custom properties are left as they are.

use super::{Fault, Last, Layout, Want, before_comment, comment_after, fault, line};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Text,
    Comment,
    LineComment,
    Open,
    Close,
    Comma,
    Colon,
    /// `>`, `+` or `~`.
    Combinator,
    Semicolon,
    BlockOpen,
    BlockClose,
    End,
}

struct Piece {
    kind: Kind,
    end: usize,
}

/// A statement up to the mark that ends it.
struct Statement {
    /// The end of its last token.
    end: usize,
    /// What ends it, and where.
    ends_with: Kind,
    mark: usize,
    /// The colon after a property's name.
    colon: Option<usize>,
    /// From here on it is left as it is.
    kept: usize,
}

pub(super) fn format_css(layout: &mut Layout) -> Result<(), Fault> {
    format(layout, false)
}

pub(super) fn format_scss(layout: &mut Layout) -> Result<(), Fault> {
    format(layout, true)
}

/// `slashes`: `//` starts a comment.
fn format(layout: &mut Layout, slashes: bool) -> Result<(), Fault> {
    layout.settles = true;
    // Where each open block starts.
    let mut blocks: Vec<usize> = Vec::new();
    let (mut last, mut from) = (Last::Start, 0);
    // The last token closed a block.
    let mut closed = false;
    loop {
        let (at, breaks) = layout.skip_blanks(from);
        let depth = blocks.len();
        let piece = piece(layout, at, slashes)?;
        let ends_line = last == Last::LineComment;
        match piece.kind {
            Kind::End => break,
            Kind::Comment | Kind::LineComment => {
                layout.gap(from, at, before_comment(last, breaks, depth))?;
                last = comment_after(last, breaks, piece.kind == Kind::LineComment);
                closed = false;
                from = piece.end;
            }
            Kind::Semicolon => {
                layout.gap(from, at, if ends_line { Want::Break(1, depth) } else { Want::Nothing })?;
                (last, closed, from) = (Last::Token, false, piece.end);
            }
            Kind::BlockClose => {
                if blocks.pop().is_none() {
                    return fault(at, "this } closes nothing");
                }
                layout.gap(from, at, if last == Last::Open { Want::Nothing } else { Want::Break(1, depth - 1) })?;
                (last, closed, from) = (Last::Token, true, piece.end);
            }
            Kind::BlockOpen => return fault(at, "a { without a selector before it"),
            _ => {
                let statement = scan(layout, at, slashes, depth)?;
                let goes_on = closed && layout.source.starts_with(at, "@else");
                let beside = goes_on || (last == Last::OwnComment && breaks == 0);
                layout.gap(from, at, if beside { Want::Space } else { line(last, breaks, depth) })?;
                let ends_line = write(layout, at, &statement, slashes, depth)?;
                closed = false;
                last = if ends_line { Last::LineComment } else { Last::Token };
                from = statement.end;
                match statement.ends_with {
                    Kind::Semicolon => {
                        let want = if ends_line { Want::Break(1, depth + 1) } else { Want::Nothing };
                        if statement.kept > statement.mark {
                            layout.gap(from, statement.mark, want)?;
                        }
                        (last, from) = (Last::Token, statement.mark + 1);
                    }
                    Kind::BlockOpen => {
                        let want = if ends_line { Want::Break(1, depth) } else { Want::Space };
                        let want = beside_escape(layout, from, statement.mark, want);
                        layout.gap(from, statement.mark, want)?;
                        blocks.push(at);
                        (last, from) = (Last::Open, statement.mark + 1);
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(&open) = blocks.last() {
        return fault(open, "this block is not closed");
    }
    layout.finish(from)
}

/// Reads a statement to its end and finds out what it is.
fn scan(layout: &mut Layout, start: usize, slashes: bool, depth: usize) -> Result<Statement, Fault> {
    let first = layout.source.byte(start);
    let mut open: Vec<(u8, usize)> = Vec::new();
    let mut found = Statement { end: start, ends_with: Kind::End, mark: start, colon: None, kept: usize::MAX };
    let custom = layout.source.starts_with(start, "--");
    let (mut words, mut property) = (0, false);
    loop {
        let at = layout.skip_blanks(found.end).0;
        let raw = found.kept != usize::MAX;
        let piece = piece(layout, at, slashes && !raw)?;
        let inside = open.last().copied();
        match piece.kind {
            Kind::End | Kind::Semicolon | Kind::BlockOpen | Kind::BlockClose
                if open.is_empty() && !(raw && piece.kind == Kind::BlockOpen) =>
            {
                (found.ends_with, found.mark) = (piece.kind, at);
                break;
            }
            Kind::BlockOpen if raw => open.push((b'{', at)),
            Kind::Open => open.push((layout.source.byte(at), at)),
            Kind::Close | Kind::BlockClose if inside.is_some_and(|(b, _)| closes(b, layout.source.byte(at))) => {
                open.pop();
            }
            Kind::Close if inside.is_none() => return fault(at, "this bracket closes nothing"),
            Kind::End | Kind::BlockOpen | Kind::BlockClose | Kind::Close => {
                return fault(inside.map_or(at, |(_, at)| at), "this bracket is not closed");
            }
            Kind::Colon if open.is_empty() && words > 1 => property = true,
            Kind::Colon if open.is_empty() && words == 1 => {
                (property, found.colon) = (true, Some(at));
                let value = layout.skip_blanks(piece.end).0;
                if custom {
                    found.kept = at;
                } else if layout.source.starts_with(value, "progid:") {
                    found.kept = value;
                }
            }
            _ => {}
        }
        words += 1;
        found.end = piece.end;
    }
    let ends = found.ends_with;
    let named = matches!(first, b'.' | b'&' | b'%') || (first == b'#' && layout.source.byte(start + 1) != b'{');
    if first == b'@' || named || ends == Kind::BlockOpen {
        found.colon = None;
    }
    match ends {
        Kind::BlockOpen => {}
        Kind::End if depth == 0 && !matches!(first, b'@' | b'$') => return fault(start, "this rule has no block"),
        _ if !property && first != b'@' && !named => {
            return fault(start, "this is neither a property nor a rule");
        }
        _ => {}
    }
    Ok(found)
}

/// The blank that ends the number of an escaped character is part of the word, and is space enough behind it.
fn beside_escape(layout: &mut Layout, from: usize, at: usize, want: Want) -> Want {
    let blank = |byte| matches!(byte, b' ' | b'\t');
    // One that is escaped itself is a character like any other.
    let ends = from == at && from > 1 && blank(layout.source.byte(from - 1)) && layout.source.byte(from - 2) != b'\\';
    if ends && want == Want::Space { Want::Nothing } else { want }
}

fn closes(open: u8, close: u8) -> bool {
    matches!((open, close), (b'(', b')') | (b'[', b']') | (b'{', b'}'))
}

/// Lays out the inside of a statement. True when its last token is a comment that ends with its line.
fn write(layout: &mut Layout, start: usize, found: &Statement, slashes: bool, depth: usize) -> Result<bool, Fault> {
    let selector = found.ends_with == Kind::BlockOpen && layout.source.byte(start) != b'@';
    let (mut from, mut last, mut open, mut comma) = (start, Kind::End, 0usize, false);
    let mut after_colon = false;
    while from < found.end {
        let (at, breaks) = layout.skip_blanks(from);
        if at >= found.kept {
            // The blanks before a kept value are laid out unless they belong to it.
            if found.colon != Some(found.kept) {
                layout.gap(from, at, Want::Space)?;
            }
            return Ok(false);
        }
        let piece = piece(layout, at, slashes)?;
        let kind = piece.kind;
        let break_here = || {
            let inside = open - usize::from(kind == Kind::Close && open > 0);
            // A selector after a comma starts where the first one does.
            let further = usize::from(open == 0 && !(selector && comma));
            let near = last == Kind::Open || kind == Kind::Close;
            Want::Break(if near { 1 } else { breaks.clamp(1, 2) }, depth + inside + further)
        };
        let blank = if at > from { Want::Space } else { Want::Nothing };
        let combines = selector && open == 0 && (kind == Kind::Combinator || last == Kind::Combinator);
        let want = if last == Kind::LineComment {
            break_here()
        } else if from == start || found.colon == Some(at) {
            Want::Nothing
        } else if breaks > 0 {
            break_here()
        } else if after_colon || combines {
            Want::Space
        } else if kind == Kind::Comma {
            Want::Nothing
        } else if last == Kind::Comma {
            if kind == Kind::Close { blank } else { Want::Space }
        } else if last == Kind::Open || kind == Kind::Close {
            Want::Nothing
        } else {
            blank
        };
        let want = beside_escape(layout, from, at, want);
        layout.gap(from, at, want)?;
        match kind {
            Kind::Open => open += 1,
            Kind::Close => open = open.saturating_sub(1),
            _ => {}
        }
        if !matches!(kind, Kind::Comment | Kind::LineComment) {
            comma = kind == Kind::Comma;
        }
        after_colon = found.colon == Some(at);
        (from, last) = (piece.end, kind);
    }
    Ok(last == Kind::LineComment)
}

/// The token at `at`.
fn piece(layout: &mut Layout, at: usize, slashes: bool) -> Result<Piece, Fault> {
    let one = |kind| Ok(Piece { kind, end: at + 1 });
    match layout.source.byte(at) {
        0 => Ok(Piece { kind: Kind::End, end: at }),
        b'/' if layout.source.byte(at + 1) == b'*' => match layout.after(at + 2, "*/") {
            Some(end) => Ok(Piece { kind: Kind::Comment, end }),
            None => fault(at, "the comment is not closed"),
        },
        b'/' if slashes && layout.source.byte(at + 1) == b'/' => {
            Ok(Piece { kind: Kind::LineComment, end: layout.line_end(at) })
        }
        b'"' | b'\'' => Ok(Piece { kind: Kind::Text, end: string(layout, at)? }),
        b'(' | b'[' => one(Kind::Open),
        b')' | b']' => one(Kind::Close),
        b',' => one(Kind::Comma),
        b':' => one(Kind::Colon),
        b';' => one(Kind::Semicolon),
        b'{' => one(Kind::BlockOpen),
        b'}' => one(Kind::BlockClose),
        b'>' | b'+' | b'~' => {
            let mut end = at + 1;
            while layout.source.byte(end) == b'>' && layout.source.byte(at) == b'>' {
                end += 1;
            }
            Ok(Piece { kind: Kind::Combinator, end })
        }
        _ => Ok(Piece { kind: Kind::Word, end: word(layout, at, slashes)? }),
    }
}

/// The end of the word at `at`, with the code in `#{}` or `@{}` in it, and with the address in `url()`.
fn word(layout: &mut Layout, at: usize, slashes: bool) -> Result<usize, Fault> {
    let mut end = at;
    loop {
        let (byte, next) = (layout.source.byte(end), layout.source.byte(end + 1));
        match byte {
            b'#' | b'@' if next == b'{' => end = code(layout, end + 1)?,
            b'\\' if matches!(next, b'\n' | b'\r') => return fault(end, "a \\ before a line break"),
            b'\\' if next.is_ascii_hexdigit() => {
                let digits = (1..=6).take_while(|&i| layout.source.byte(end + i).is_ascii_hexdigit()).count();
                end += 1 + digits;
                // One blank ends the number and is part of it.
                match layout.source.byte(end) {
                    b' ' | b'\t' => end += 1,
                    // The break takes the place of the blank; one more before a word would mean something.
                    b'\n' | b'\r' => {
                        let next = layout.skip_blanks(end).0;
                        if !matches!(layout.source.byte(next), 0 | b'}' | b'{' | b';' | b',' | b')') {
                            return fault(end, "an escaped character ends with a line break");
                        }
                    }
                    _ => {}
                }
            }
            // An escaped blank belongs to the word.
            b'\\' if next != 0 => end += 2,
            b'/' if next == b'*' || (slashes && next == b'/') => break,
            0..=b' ' | b',' | b':' | b';' | b'{' | b'}' | b'[' | b']' | b'(' | b')' => break,
            b'"' | b'\'' | b'>' | b'+' | b'~' => break,
            _ => end += 1,
        }
    }
    let address = end - at == 3
        && layout.source.byte(end) == b'('
        && (0..3).all(|i| layout.source.byte(at + i).eq_ignore_ascii_case(&b"url"[i]));
    if !address {
        return Ok(end.max(at + 1));
    }
    let inside = layout.skip_blanks(end + 1).0;
    if matches!(layout.source.byte(inside), b'"' | b'\'') {
        return Ok(end);
    }
    let mut depth = 0;
    loop {
        match layout.source.byte(end) {
            0 => return fault(at, "the address is not closed"),
            b'(' => depth += 1,
            b')' if depth == 1 => return Ok(end + 1),
            b')' => depth -= 1,
            b'\\' => end += 1,
            _ => {}
        }
        end += 1;
    }
}

/// The end of the code in braces that opens at `at`.
fn code(layout: &mut Layout, at: usize) -> Result<usize, Fault> {
    let (mut end, mut depth) = (at, 0);
    loop {
        match layout.source.byte(end) {
            0 => return fault(at, "this { is not closed"),
            b'"' | b'\'' => {
                end = string(layout, end)?;
                continue;
            }
            b'{' => depth += 1,
            b'}' if depth == 1 => return Ok(end + 1),
            b'}' => depth -= 1,
            _ => {}
        }
        end += 1;
    }
}

/// The end of the string at `at`.
fn string(layout: &mut Layout, at: usize) -> Result<usize, Fault> {
    let quote = layout.source.byte(at);
    let mut end = at + 1;
    loop {
        match layout.source.byte(end) {
            0 | b'\n' => return fault(at, "the string is not closed"),
            b'\\' => {
                // A line break may be escaped.
                end += 1 + usize::from(layout.source.byte(end + 1) == b'\r');
                end += usize::from(layout.source.byte(end) != 0);
            }
            byte if byte == quote => return Ok(end + 1),
            _ => end += 1,
        }
    }
}
