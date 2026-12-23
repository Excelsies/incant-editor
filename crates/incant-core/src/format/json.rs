//! JSON, with comments and commas before a closing bracket. Every item gets its own line, except that an array or
//! object written on one line, with no filled one in it, stays there while it fits.

use super::{Fault, Last, Layout, Want, before_comment, comment_after, fault, line};

/// Columns an array or object on one line may reach.
const WIDTH: usize = 100;
/// Columns a tab counts for.
const TAB: usize = 4;

struct Scope {
    object: bool,
    // It stays on one line.
    flat: bool,
    at: usize,
}

/// What may come next.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Value,
    /// A value or the end of the array.
    Item,
    /// A key or the end of the object.
    Key,
    Colon,
    /// A comma or the end of the array or object.
    Comma,
    End,
}

pub(super) fn format(layout: &mut Layout) -> Result<(), Fault> {
    layout.settles = true;
    let mut scopes: Vec<Scope> = Vec::new();
    let (mut expect, mut last, mut from) = (Expect::Value, Last::Start, 0);
    // The last token was a comma, and the column in the formatted text.
    let (mut comma, mut column) = (false, 0);
    loop {
        let (at, breaks) = layout.skip_blanks(from);
        let byte = layout.source.byte(at);
        if byte == 0 {
            break;
        }
        let depth = scopes.len();
        if byte == b'/' {
            let line_comment = layout.source.byte(at + 1) == b'/';
            let end = match layout.source.byte(at + 1) {
                b'/' => layout.line_end(at),
                b'*' => match layout.after(at + 2, "*/") {
                    Some(end) => end,
                    None => return fault(at, "the comment is not closed"),
                },
                _ => return fault(at, "this is not JSON"),
            };
            let want = before_comment(last, breaks, depth);
            put(layout, from, at, end, want, &mut column)?;
            last = comment_after(last, breaks, line_comment);
            from = end;
            continue;
        }
        let closes = matches!(byte, b'}' | b']');
        let flat = scopes.last().is_some_and(|s| s.flat);
        let object = scopes.last().is_some_and(|s| s.object);
        let base = match byte {
            b',' | b':' => Want::Nothing,
            _ if closes && last == Last::Open => Want::Nothing,
            _ if flat && comma && !closes => Want::Space,
            _ if flat && (closes || last == Last::Open) => {
                if object {
                    Want::Space
                } else {
                    Want::Nothing
                }
            }
            _ if closes => Want::Break(1, depth.saturating_sub(1)),
            _ if expect == Expect::Value && depth > 0 => Want::Space,
            _ => line(last, breaks, depth),
        };
        let want = match (last, base) {
            (Last::LineComment, Want::Break(..)) => base,
            (Last::LineComment, _) => Want::Break(1, depth),
            (Last::OwnComment, Want::Break(..)) if breaks == 0 && !closes => Want::Space,
            _ => base,
        };
        let mut opened = None;
        let end = match (byte, expect) {
            (b'{' | b'[', Expect::Value | Expect::Item) => {
                opened = Some(byte == b'{');
                at + 1
            }
            (b'}', Expect::Key | Expect::Comma) if object => at + 1,
            (b']', Expect::Item | Expect::Comma) if depth > 0 && !object => at + 1,
            (b',', Expect::Comma) => at + 1,
            (b':', Expect::Colon) => at + 1,
            (b'"', Expect::Value | Expect::Item | Expect::Key) => string(layout, at)?,
            (_, Expect::Value | Expect::Item) => scalar(layout, at)?,
            (_, Expect::Key) => return fault(at, "a key in quotes or a } belongs here"),
            (_, Expect::Colon) => return fault(at, "a colon belongs here"),
            (_, Expect::Comma) => return fault(at, "a comma or the closing bracket belongs here"),
            (_, Expect::End) => return fault(at, "there is text after the end of the value"),
        };
        put(layout, from, at, end, want, &mut column)?;
        if closes {
            scopes.pop();
        }
        if let Some(object) = opened {
            let flat = depth > 0 && fits(layout, at, column);
            scopes.push(Scope { object, flat, at });
        }
        let inside = scopes.last().map(|s| s.object);
        expect = match (byte, expect, inside) {
            (b'{', ..) => Expect::Key,
            (b'[', ..) => Expect::Item,
            (b',', _, Some(true)) => Expect::Key,
            (b',', ..) => Expect::Item,
            (b':', ..) => Expect::Value,
            (_, Expect::Key, _) if !closes => Expect::Colon,
            (_, _, None) => Expect::End,
            _ => Expect::Comma,
        };
        comma = byte == b',';
        last = if opened.is_some() { Last::Open } else { Last::Token };
        from = end;
    }
    if let Some(open) = scopes.last() {
        return fault(open.at, if open.object { "the { is not closed" } else { "the [ is not closed" });
    }
    if expect != Expect::End {
        return fault(from, "there is no value");
    }
    layout.finish(from)
}

/// Puts `want` before the token from `at` to `end` and follows the column.
fn put(layout: &mut Layout, from: usize, at: usize, end: usize, want: Want, column: &mut usize) -> Result<(), Fault> {
    layout.gap(from, at, want)?;
    let step = if layout.unit == "\t" { TAB } else { layout.unit.len() };
    match want {
        Want::Nothing => {}
        Want::Space => *column += 1,
        Want::Break(_, level) => *column = level * step,
    }
    for i in at..end {
        let byte = layout.source.byte(i);
        if byte == b'\n' {
            *column = 0;
        } else if byte & 0xC0 != 0x80 {
            *column += 1;
        }
    }
    Ok(())
}

/// Whether the array or object that opens at `at` is on one line, holds no filled one and no comment, and ends in the
/// allowed width with a comma after it. `column` is the one after its opening bracket.
fn fits(layout: &mut Layout, at: usize, mut column: usize) -> bool {
    let mut p = at + 1;
    let mut empty = true;
    while column <= WIDTH {
        let (next, breaks) = layout.skip_blanks(p);
        if breaks > 0 {
            return false;
        }
        p = next + 1;
        match layout.source.byte(next) {
            0 | b'/' => return false,
            close @ (b'}' | b']') => {
                let spaces = if close == b'}' && !empty { 2 } else { 0 };
                return column + spaces + 2 <= WIDTH;
            }
            b',' | b':' => column += 2,
            b'{' | b'[' => {
                let (close, breaks) = layout.skip_blanks(p);
                if breaks > 0 || !matches!(layout.source.byte(close), b'}' | b']') {
                    return false;
                }
                column += 2;
                p = close + 1;
            }
            b'"' => {
                column += 1;
                loop {
                    let byte = layout.source.byte(p);
                    column += usize::from(byte & 0xC0 != 0x80);
                    p += 1;
                    match byte {
                        b'"' => break,
                        0 | b'\n' => return false,
                        b'\\' => {
                            column += 1;
                            p += 1;
                        }
                        _ if column > WIDTH => return false,
                        _ => {}
                    }
                }
            }
            _ => column += 1,
        }
        empty = false;
    }
    false
}

/// The end of the string that starts at `at`.
fn string(layout: &mut Layout, at: usize) -> Result<usize, Fault> {
    let mut p = at + 1;
    loop {
        match layout.source.byte(p) {
            b'"' => return Ok(p + 1),
            b'\\' => {
                p += 1;
                match layout.source.byte(p) {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                    b'u' if (1..=4).all(|i| layout.source.byte(p + i).is_ascii_hexdigit()) => p += 4,
                    _ => return fault(at, "the string holds an unknown escape"),
                }
            }
            0 | b'\n' | b'\r' => return fault(at, "the string is not closed"),
            1..0x20 => return fault(at, "the string holds a control character"),
            _ => {}
        }
        p += 1;
    }
}

/// The end of the number or word that starts at `at`.
fn scalar(layout: &mut Layout, at: usize) -> Result<usize, Fault> {
    let mut end = at;
    let ends = |b: u8| matches!(b, 0..=b' ' | b',' | b':' | b'{' | b'}' | b'[' | b']' | b'"' | b'/');
    while !ends(layout.source.byte(end)) {
        end += 1;
    }
    let words = ["true", "false", "null"];
    if words.iter().any(|w| end - at == w.len() && layout.source.starts_with(at, w)) {
        return Ok(end);
    }
    let mut p = at + usize::from(layout.source.byte(at) == b'-');
    let whole = p;
    let mut right = digits_at(layout, &mut p);
    right &= p == whole + 1 || layout.source.byte(whole) != b'0';
    if layout.source.byte(p) == b'.' {
        p += 1;
        right &= digits_at(layout, &mut p);
    }
    if matches!(layout.source.byte(p), b'e' | b'E') {
        p += 1;
        p += usize::from(matches!(layout.source.byte(p), b'+' | b'-'));
        right &= digits_at(layout, &mut p);
    }
    if right && p == end { Ok(end) } else { fault(at, "a value belongs here") }
}

/// Steps over digits; false when there is none.
fn digits_at(layout: &mut Layout, p: &mut usize) -> bool {
    let from = *p;
    while layout.source.byte(*p).is_ascii_digit() {
        *p += 1;
    }
    *p > from
}
