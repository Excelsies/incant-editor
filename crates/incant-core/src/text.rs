//! UTF-8 text in chunks of a few KiB, so an edit costs the same in a small file and a large one.

use std::cell::Cell;
use std::ops::Range;

/// The most bytes a chunk holds.
const MAX_CHUNK: usize = 8192;
/// Chunk size when text is split, leaving room to type before the next split.
const SPLIT_CHUNK: usize = 6144;
/// A chunk rebuilt smaller than this joins its neighbor.
const MIN_CHUNK: usize = 1024;

#[derive(Clone, Copy)]
struct Size {
    bytes: usize,
    breaks: usize,
}

/// The most bytes a character takes.
pub(crate) const MAX_CHAR: usize = 4;

/// A chunk, and the bytes and line breaks before it.
#[derive(Clone, Copy, Default)]
struct Spot {
    chunk: usize,
    bytes: usize,
    breaks: usize,
}

/// Text addressed by byte offset. Lines end at `\n`; a `\r` before it is stored and is not part of the line's text.
#[derive(Clone)]
pub struct Text {
    chunks: Vec<String>,
    // One entry per chunk, apart from the text so that a search over all of them stays in cache.
    sizes: Vec<Size>,
    len: usize,
    breaks: usize,
    // Where the text was last looked at. Many places gone through in order are near each other, so that finding the
    // next one takes no longer in a large text.
    near: Cell<Spot>,
}

pub(crate) fn count_breaks(text: &[u8]) -> usize {
    // Bytes are added up as bytes, many at once, for as long as the sum fits in one.
    let blocks = text.chunks(u8::MAX as usize);
    blocks.map(|block| usize::from(block.iter().map(|&b| u8::from(b == b'\n')).sum::<u8>())).sum()
}

/// Where the text after line break `number` starts, counted from 1. When there are not that many, how many there are.
fn after_break(text: &str, number: usize) -> Result<usize, usize> {
    let (mut left, mut start) = (number, 0);
    // Counting a block is far cheaper than stopping at each break.
    for block in text.as_bytes().chunks(256) {
        let count = block.iter().filter(|&&b| b == b'\n').count();
        if count >= left {
            let mut breaks = block.iter().enumerate().filter(|(_, b)| **b == b'\n');
            return Ok(start + breaks.nth(left - 1).map_or(block.len(), |(at, _)| at + 1));
        }
        left -= count;
        start += block.len();
    }
    Err(number - left)
}

/// Where `byte` is first. Most lines are short, and `str::find` takes longer to start than to pass over them.
pub(crate) fn find_byte(bytes: &[u8], byte: u8) -> Option<usize> {
    let (blocks, rest) = bytes.as_chunks::<16>();
    // Each byte of a block at once, which the compiler makes one comparison of.
    let found = blocks.iter().position(|block| block.iter().fold(false, |found, &b| found | (b == byte)));
    let Some(at) = found else { return rest.iter().position(|&b| b == byte).map(|at| blocks.len() * 16 + at) };
    let places = blocks[at].iter().enumerate().fold(0u16, |places, (i, &b)| places | u16::from(b == byte) << i);
    Some(at * 16 + places.trailing_zeros() as usize)
}

/// The nearest character boundary of `text` at or before `at`; its end when that is past it.
pub fn floor_char_boundary(text: &str, at: usize) -> usize {
    if at >= text.len() {
        return text.len();
    }
    (at.saturating_sub(MAX_CHAR - 1)..=at).rev().find(|&at| text.is_char_boundary(at)).unwrap_or(0)
}

/// The nearest character boundary of `text` at or behind `at`; its end when that is past it.
pub(crate) fn ceil_char_boundary(text: &str, at: usize) -> usize {
    (at..text.len()).find(|&at| text.is_char_boundary(at)).unwrap_or(text.len())
}

fn split(text: &str, chunks: &mut Vec<String>, sizes: &mut Vec<Size>) {
    let mut rest = text;
    while !rest.is_empty() {
        let mut at = rest.len();
        if at > MAX_CHUNK {
            at = SPLIT_CHUNK;
            while !rest.is_char_boundary(at) {
                at -= 1;
            }
        }
        let (head, tail) = rest.split_at(at);
        chunks.push(head.to_owned());
        sizes.push(Size { bytes: head.len(), breaks: count_breaks(head.as_bytes()) });
        rest = tail;
    }
}

impl Text {
    pub fn new(text: &str) -> Self {
        let (mut chunks, mut sizes) = (Vec::new(), Vec::new());
        split(text, &mut chunks, &mut sizes);
        if chunks.is_empty() {
            chunks.push(String::new());
            sizes.push(Size { bytes: 0, breaks: 0 });
        }
        let breaks = sizes.iter().map(|s| s.breaks).sum();
        Self { chunks, sizes, len: text.len(), breaks, near: Cell::default() }
    }

    /// Puts text behind the last line. Chunks are as large as in one that is made at once when it comes in large pieces.
    pub(crate) fn append(&mut self, text: &str) {
        if self.is_empty() {
            (self.chunks, self.sizes) = (Vec::new(), Vec::new());
        }
        let known = self.sizes.len();
        split(text, &mut self.chunks, &mut self.sizes);
        self.len += text.len();
        self.breaks += self.sizes[known..].iter().map(|size| size.breaks).sum::<usize>();
        if self.chunks.is_empty() {
            *self = Self::new("");
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// One more than the number of line breaks.
    pub fn line_count(&self) -> usize {
        self.breaks + 1
    }

    /// Whether nothing stands behind the last line break; true for an empty text.
    pub fn ends_with_break(&self) -> bool {
        self.is_empty() || self.byte(self.len - 1) == Some(b'\n')
    }

    /// The pieces that, joined, are the text.
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.chunks.iter().map(String::as_str)
    }

    /// The pieces of the first `end` bytes.
    pub(crate) fn pieces(&self, end: usize) -> Vec<&str> {
        let (last, local) = self.locate(end);
        self.chunks[..last].iter().map(String::as_str).chain([&self.chunks[last][..local]]).collect()
    }

    /// How many of `bytes` the text has from `at` on.
    pub(crate) fn same_from(&self, at: usize, bytes: &[u8]) -> usize {
        let (mut chunk, mut local) = self.locate(at);
        let mut same = 0;
        while let Some(own) = self.chunks.get(chunk) {
            let (own, other) = (&own.as_bytes()[local..], &bytes[same..]);
            let both = own.len().min(other.len());
            // At once where all of it is, which is far faster.
            if own[..both] != other[..both] {
                return same + own.iter().zip(other).take_while(|(a, b)| a == b).count();
            }
            same += both;
            if both == other.len() {
                break;
            }
            (chunk, local) = (chunk + 1, 0);
        }
        same
    }

    /// One of the pieces by its number.
    pub(crate) fn chunk(&self, number: usize) -> Option<&str> {
        self.chunks.get(number).map(String::as_str)
    }

    /// The characters in front of `offset` with their places, the nearest first.
    pub(crate) fn chars_before(&self, offset: usize) -> impl Iterator<Item = (usize, char)> {
        let (last, local) = self.locate(offset);
        let (mut start, mut end) = (offset - local, local);
        (0..=last).rev().flat_map(move |chunk| {
            if chunk < last {
                end = self.sizes[chunk].bytes;
                start -= end;
            }
            let start = start;
            self.chunks[chunk][..end].char_indices().rev().map(move |(at, c)| (start + at, c))
        })
    }

    /// The characters from `offset` on with their places.
    pub(crate) fn chars_from(&self, offset: usize) -> impl Iterator<Item = (usize, char)> {
        let (first, mut from) = self.locate(offset);
        let mut start = offset;
        self.chunks[first..].iter().flat_map(move |chunk| {
            let own = start;
            let rest = &chunk[std::mem::take(&mut from)..];
            start += rest.len();
            rest.char_indices().map(move |(at, c)| (own + at, c))
        })
    }

    /// The first chunk whose end is not `before` what is looked for; the last one when all are.
    fn find(&self, before: impl Fn(Spot) -> bool) -> Spot {
        let mut at = self.near.get();
        while at.chunk > 0 && !before(at) {
            let size = self.sizes[at.chunk - 1];
            at = Spot { chunk: at.chunk - 1, bytes: at.bytes - size.bytes, breaks: at.breaks - size.breaks };
        }
        while at.chunk + 1 < self.sizes.len() {
            let size = self.sizes[at.chunk];
            let next = Spot { chunk: at.chunk + 1, bytes: at.bytes + size.bytes, breaks: at.breaks + size.breaks };
            if !before(next) {
                break;
            }
            at = next;
        }
        self.near.set(at);
        at
    }

    /// The chunk holding `offset`; between two chunks, the first.
    fn spot(&self, offset: usize) -> Spot {
        assert!(offset <= self.len, "offset {offset} is past the end {}", self.len);
        self.find(|end| end.bytes < offset)
    }

    /// The chunk holding `offset` and the offset in it; between two chunks, the end of the first.
    fn locate(&self, offset: usize) -> (usize, usize) {
        let spot = self.spot(offset);
        (spot.chunk, offset - spot.bytes)
    }

    /// The line breaks in the first `to` bytes of a chunk.
    fn breaks_to(&self, chunk: usize, to: usize) -> usize {
        self.chunks[chunk].as_bytes()[..to].iter().filter(|&&b| b == b'\n').count()
    }

    pub fn is_char_boundary(&self, offset: usize) -> bool {
        if offset > self.len {
            return false;
        }
        let (chunk, local) = self.locate(offset);
        self.chunks[chunk].is_char_boundary(local)
    }

    /// The nearest place at or before `offset` where a cursor may stand: not inside a character or a `\r\n`.
    pub fn clamp(&self, offset: usize) -> usize {
        let mut at = offset.min(self.len);
        while !self.is_char_boundary(at) {
            at -= 1;
        }
        let splits = at > 0 && self.byte(at) == Some(b'\n') && self.byte(at - 1) == Some(b'\r');
        if splits { at - 1 } else { at }
    }

    fn byte(&self, at: usize) -> Option<u8> {
        if at >= self.len {
            return None;
        }
        let (chunk, local) = self.locate(at);
        // Between two chunks, `locate` gives the end of the first.
        self.chunks[chunk].as_bytes().get(local).or_else(|| self.chunks[chunk + 1].as_bytes().first()).copied()
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        assert!(range.start <= range.end, "range runs backward");
        let mut out = String::with_capacity(range.len());
        let (mut chunk, mut local) = self.locate(range.start);
        while out.len() < range.len() {
            let piece = &self.chunks[chunk][local..];
            out.push_str(&piece[..piece.len().min(range.len() - out.len())]);
            chunk += 1;
            local = 0;
        }
        out
    }

    /// Replaces `range`, whose ends are character boundaries, with `with`.
    pub fn replace(&mut self, range: Range<usize>, with: &str) {
        assert!(range.start <= range.end, "range runs backward");
        let start = self.spot(range.start);
        let (first, from) = (start.chunk, range.start - start.bytes);
        let (mut last, to) = self.locate(range.end);
        // Nothing changes before the first chunk, and there is one in its place afterwards: a chunk that is not the
        // text's first keeps what it has before the range, which is never nothing.
        self.near.set(start);
        let inserted = count_breaks(with.as_bytes());
        self.len = self.len - range.len() + with.len();
        if first == last && self.sizes[first].bytes - range.len() + with.len() <= MAX_CHUNK {
            let removed = count_breaks(&self.chunks[first].as_bytes()[from..to]);
            self.chunks[first].replace_range(from..to, with);
            let size = &mut self.sizes[first];
            size.bytes = size.bytes - range.len() + with.len();
            size.breaks = size.breaks - removed + inserted;
            self.breaks = self.breaks - removed + inserted;
            return;
        }
        let mut merged = String::with_capacity(from + with.len() + self.sizes[last].bytes - to);
        merged.push_str(&self.chunks[first][..from]);
        merged.push_str(with);
        merged.push_str(&self.chunks[last][to..]);
        if merged.len() < MIN_CHUNK && last + 1 < self.chunks.len() {
            last += 1;
            merged.push_str(&self.chunks[last]);
        }
        let before: usize = self.sizes[first..=last].iter().map(|s| s.breaks).sum();
        let (mut chunks, mut sizes) = (Vec::new(), Vec::new());
        split(&merged, &mut chunks, &mut sizes);
        let after: usize = sizes.iter().map(|s| s.breaks).sum();
        self.chunks.splice(first..=last, chunks);
        self.sizes.splice(first..=last, sizes);
        self.breaks = self.breaks - before + after;
        if self.chunks.is_empty() {
            self.chunks.push(String::new());
            self.sizes.push(Size { bytes: 0, breaks: 0 });
        }
    }

    /// The offset where `line` starts; the end of the text for a line past the last.
    pub fn line_start(&self, line: usize) -> usize {
        let (chunk, local, before) = self.locate_line(line);
        before + local.min(self.chunks[chunk].len())
    }

    /// The chunk where `line` starts, the offset in it, and the bytes before that chunk.
    fn locate_line(&self, line: usize) -> (usize, usize, usize) {
        if line == 0 {
            return (0, 0, 0);
        }
        let spot = self.find(|end| end.breaks < line);
        let local = after_break(&self.chunks[spot.chunk], line - spot.breaks).unwrap_or(self.sizes[spot.chunk].bytes);
        (spot.chunk, local, spot.bytes)
    }

    pub fn line_of(&self, offset: usize) -> usize {
        let spot = self.spot(offset);
        // By bytes, so that an offset inside a character has a line too.
        spot.breaks + self.breaks_to(spot.chunk, offset - spot.bytes)
    }

    /// The line of `offset` and where that starts.
    pub fn line_at(&self, offset: usize) -> (usize, usize) {
        let spot = self.spot(offset);
        let (chunk, local) = (spot.chunk, offset - spot.bytes);
        let last_break =
            |chunk: usize, to: usize| self.chunks[chunk].as_bytes()[..to].iter().rposition(|&b| b == b'\n');
        let line = spot.breaks + self.breaks_to(chunk, local);
        let mut start = offset - local;
        if let Some(at) = last_break(chunk, local) {
            return (line, start + at + 1);
        }
        for (i, size) in self.sizes[..chunk].iter().enumerate().rev() {
            start -= size.bytes;
            if size.breaks > 0 {
                return (line, start + last_break(i, size.bytes).map_or(0, |at| at + 1));
            }
        }
        (line, 0)
    }

    /// The offset where the text of `line` ends, before its line break.
    pub fn line_end(&self, line: usize) -> usize {
        if line >= self.breaks {
            return self.len;
        }
        let end = self.line_start(line + 1) - 1;
        end - usize::from(end > 0 && self.byte(end - 1) == Some(b'\r'))
    }

    /// The text of `line` without its line break; empty past the last line.
    pub fn line(&self, line: usize) -> String {
        let mut out = String::new();
        self.lines_from(line).next_into(&mut out);
        out
    }

    /// Reads lines in order from `line`, without searching for each one.
    pub fn lines_from(&self, line: usize) -> Lines<'_> {
        if line > self.breaks {
            return Lines { text: self, chunk: 0, local: 0, offset: self.len, done: true };
        }
        let (chunk, local, before) = self.locate_line(line);
        Lines { text: self, chunk, local, offset: before + local, done: false }
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.chunks().try_for_each(|chunk| f.write_str(chunk))
    }
}

#[derive(Clone)]
pub struct Lines<'a> {
    text: &'a Text,
    chunk: usize,
    local: usize,
    offset: usize,
    done: bool,
}

impl<'a> Lines<'a> {
    /// Where the next line starts.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Passes over `count` lines.
    pub(crate) fn skip(&mut self, count: usize) {
        let mut left = count;
        while left > 0 && !self.done {
            let rest = &self.text.chunks[self.chunk][self.local..];
            let whole = self.text.sizes[self.chunk];
            let found =
                if self.local == 0 && whole.breaks < left { Err(whole.breaks) } else { after_break(rest, left) };
            match found {
                Ok(at) => {
                    self.local += at;
                    self.offset += at;
                    return;
                }
                Err(breaks) => {
                    left -= breaks;
                    self.offset += rest.len();
                    self.done = self.chunk + 1 == self.text.chunks.len();
                    self.chunk += usize::from(!self.done);
                    self.local = 0;
                }
            }
        }
    }

    /// Gives the next line without its line break, from where it is stored if it lies there in one piece, and its
    /// length. Of a line over `enough` bytes that may be more than is given, and may count a `\r` before the break.
    pub(crate) fn next_piece<'b>(&mut self, buffer: &'b mut String, enough: usize) -> Option<(&'b str, usize)>
    where
        'a: 'b,
    {
        if self.done {
            return None;
        }
        let text = self.text;
        if text.sizes[self.chunk].breaks > 0
            && let rest = &text.chunks[self.chunk][self.local..]
            && let Some(at) = find_byte(rest.as_bytes(), b'\n')
        {
            self.local += at + 1;
            self.offset += at + 1;
            let line = rest[..at].strip_suffix('\r').unwrap_or(&rest[..at]);
            return Some((line, line.len()));
        }
        let start = self.offset;
        self.next_start(buffer, enough);
        let bytes = if buffer.len() > enough { self.offset - start - usize::from(!self.done) } else { buffer.len() };
        Some((buffer, bytes))
    }

    /// Puts the next line, without its line break, in `out`; false when there is none.
    pub fn next_into(&mut self, out: &mut String) -> bool {
        self.next_start(out, usize::MAX)
    }

    /// Like [`Self::next_into`], but once `out` holds more than `enough` bytes the rest of the line is passed over.
    pub fn next_start(&mut self, out: &mut String, enough: usize) -> bool {
        out.clear();
        if self.done {
            return false;
        }
        loop {
            let rest = &self.text.chunks[self.chunk][self.local..];
            let takes = out.len() <= enough;
            if self.text.sizes[self.chunk].breaks > 0
                && let Some(at) = find_byte(rest.as_bytes(), b'\n')
            {
                if takes {
                    out.push_str(&rest[..at]);
                }
                self.local += at + 1;
                self.offset += at + 1;
                if out.ends_with('\r') {
                    out.pop();
                }
                return true;
            }
            if takes {
                out.push_str(rest);
            }
            self.offset += rest.len();
            if self.chunk + 1 == self.text.chunks.len() {
                self.done = true;
                return true;
            }
            self.chunk += 1;
            self.local = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_are_counted_however_many_there_are() {
        assert_eq!((0..2000).find(|&many| count_breaks(&b"\na".repeat(many)) != many), None);
        assert_eq!((0..2000).find(|&many| count_breaks(&vec![b'\n'; many]) != many), None);
    }

    #[test]
    fn a_byte_is_found_at_every_place() {
        for length in 0..50 {
            let mut bytes = vec![b'a'; length];
            assert_eq!(find_byte(&bytes, b'\n'), None, "{length}");
            // From the end on, so that each one found has others behind it.
            for at in (0..length).rev() {
                bytes[at] = b'\n';
                assert_eq!(find_byte(&bytes, b'\n'), Some(at), "{length}");
            }
        }
    }

    #[test]
    fn boundaries_are_the_nearest_ones() {
        let text = "aé日👩‍💻\n👩";
        for at in 0..text.len() + 3 {
            let edges = || text.char_indices().map(|(edge, _)| edge).chain([text.len()]);
            assert_eq!(floor_char_boundary(text, at), edges().filter(|&edge| edge <= at).max().unwrap(), "{at}");
            assert_eq!(ceil_char_boundary(text, at), edges().find(|&edge| edge >= at).unwrap_or(text.len()), "{at}");
        }
        assert_eq!((floor_char_boundary("", 1), ceil_char_boundary("", 1)), (0, 0));
    }
}
