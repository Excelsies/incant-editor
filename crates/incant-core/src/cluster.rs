//! Boundaries of what a reader sees as one character: a letter with its accents, a flag, a joined emoji.
//! Covers the marks that take no cell, variation selectors, skin tones, joiners and flags. Indic conjuncts and marks with
//! a cell of their own count as separate characters.

use crate::cells;
use crate::reader::Reader;
use crate::text::Text;

/// Whether `c` belongs to the character before it.
fn extends(c: char) -> bool {
    completes(c) || (cells::of(c) == 0 && !steers(c))
}

/// Whether `c` makes one sign with what is before it: an accent, a voice mark of kana, or a part of an emoji. Other
/// marks, such as the vowels of Thai, are typed as letters are.
fn completes(c: char) -> bool {
    matches!(c as u32,
        0x300..=0x36F | 0x483..=0x489 | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200D | 0x20D0..=0x20FF | 0x3099..=0x309A
        | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F | 0xE0100..=0xE01EF)
}

/// Whether `c` belongs to the character that `before` is in.
pub(crate) fn joins(before: Option<char>, c: char) -> bool {
    extends(c) || before == Some('\u{200D}')
}

/// The bytes of the last letter or mark of a character that ends with `end`, when that is typed by itself; nothing when
/// the character is one sign.
pub(crate) fn last_typed(end: &str) -> Option<usize> {
    let mut chars = end.chars().rev();
    let (last, before) = (chars.next()?, chars.next()?);
    let is_typed = |c: char| !completes(c) && (c.is_alphabetic() || extends(c));
    (is_typed(last) || last == '\u{200D}' && is_typed(before)).then_some(last.len_utf8())
}

/// Whether `c` takes no cell because it only steers how the text around it is written.
fn steers(c: char) -> bool {
    matches!(c as u32,
        0x61C | 0x180E | 0x200B | 0x200E..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB
        | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001)
}

pub(crate) fn is_flag_half(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

/// Bytes of a line read on each side to find a character that goes over a place.
const MAX_REACH: usize = 1000;

/// The nearest place where a cursor may stand, at the start or at the `end` of the character that `at` is in, and in
/// front of a line break. `reader` reads `text`, as looking a place up there takes longer.
pub(crate) fn edge(text: &Text, reader: &mut Reader, at: usize, end: bool) -> usize {
    let at = reader.boundary(at.min(reader.len()));
    if at == 0 || reader.byte(at - 1).is_ascii() && reader.byte(at).is_ascii() {
        let splits = at > 0 && reader.byte(at - 1) == b'\r' && reader.byte(at) == b'\n';
        return at - usize::from(splits);
    }
    // Most other places are between two characters of which none joins another one, too.
    let near = text.slice(text.clamp(at - at.min(4))..at);
    let last = near.chars().next_back();
    let joins =
        text.slice(at..text.clamp(at + 4)).chars().next().is_some_and(|c| {
            extends(c) || last == Some('\u{200D}') || is_flag_half(c) && last.is_some_and(is_flag_half)
        });
    if !joins {
        return at;
    }
    let line = text.line_of(at);
    let from = text.clamp(at.saturating_sub(MAX_REACH)).max(text.line_start(line));
    let line = text.slice(from..text.clamp(at + MAX_REACH).min(text.line_end(line)).max(at));
    let start = previous(&line, at - from);
    let stop = next(&line, start);
    from + if end || stop == at - from { stop } else { start }
}

/// The end of the character that starts at `at`; the end of `line` when there is none.
pub fn next(line: &str, at: usize) -> usize {
    if let [a, b, ..] = line.as_bytes()[at..]
        && a.is_ascii()
        && b.is_ascii()
    {
        return at + 1;
    }
    let mut chars = line[at..].char_indices();
    let Some((_, first)) = chars.next() else { return line.len() };
    let (mut previous, mut flag) = (first, is_flag_half(first));
    for (i, c) in chars {
        let joins = extends(c) || previous == '\u{200D}' || (flag && is_flag_half(c));
        if !joins {
            return at + i;
        }
        flag = false;
        previous = c;
    }
    line.len()
}

/// The start of the character that ends at `at`; 0 when there is none.
pub fn previous(line: &str, at: usize) -> usize {
    previous_in(line, at).0
}

/// The same in part of a line, and whether that is sure whatever stands before the part.
pub(crate) fn previous_in(part: &str, at: usize) -> (usize, bool) {
    // Flags pair from the start of their run, so the search begins where no character can span.
    let (mut start, mut sure) = (at, false);
    let mut before = part[..at].char_indices().rev().peekable();
    while let Some((i, c)) = before.next() {
        start = i;
        let begins = !extends(c) && !is_flag_half(c) && before.peek().is_some_and(|(_, c)| *c != '\u{200D}');
        if begins {
            sure = true;
            break;
        }
    }
    loop {
        let end = next(part, start);
        if end >= at || end == start {
            return (start, sure);
        }
        start = end;
    }
}
