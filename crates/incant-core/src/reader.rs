//! Reads text byte by byte where it is stored, so that a pass over a file needs no copy of it.

use crate::text::Text;

pub(crate) struct Reader<'a> {
    pieces: Vec<&'a str>,
    // Where each piece starts.
    starts: Vec<usize>,
    len: usize,
    // The piece read last.
    low: usize,
    piece: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(text: &'a Text) -> Self {
        Self::over(text.chunks().collect())
    }

    pub(crate) fn over(pieces: Vec<&'a str>) -> Self {
        let mut starts = Vec::with_capacity(pieces.len());
        let mut len = 0;
        for piece in &pieces {
            starts.push(len);
            len += piece.len();
        }
        Self { pieces, starts, len, low: 0, piece: &[] }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The byte at `at`; 0, which no text holds, past the end.
    pub(crate) fn byte(&mut self, at: usize) -> u8 {
        if let Some(&byte) = self.piece.get(at.wrapping_sub(self.low)) {
            return byte;
        }
        if at >= self.len {
            return 0;
        }
        let found = self.starts.partition_point(|&start| start <= at) - 1;
        self.low = self.starts[found];
        self.piece = self.pieces[found].as_bytes();
        self.piece[at - self.low]
    }

    pub(crate) fn starts_with(&mut self, at: usize, what: &str) -> bool {
        what.bytes().enumerate().all(|(i, b)| self.byte(at + i) == b)
    }

    /// The start of the character at `at`.
    pub(crate) fn boundary(&mut self, mut at: usize) -> usize {
        while at < self.len && self.byte(at) & 0xC0 == 0x80 {
            at -= 1;
        }
        at
    }

    /// Adds the text from `start` to `end`, both character boundaries, to `out`.
    pub(crate) fn copy(&self, start: usize, end: usize, out: &mut String) {
        let mut at = start;
        let mut found = self.starts.partition_point(|&s| s <= at).saturating_sub(1);
        while at < end {
            let low = self.starts[found];
            let piece = self.pieces[found];
            let last = piece.len().min(end - low);
            out.push_str(&piece[at - low..last]);
            at = low + last;
            found += 1;
        }
    }

    /// Where the text of the line at `at` ends, before its break, and where the next line starts; nothing for the last.
    pub(crate) fn line(&mut self, at: usize) -> (usize, Option<usize>) {
        let mut end = at;
        while end < self.len {
            if self.byte(end) == b'\n' {
                let cut = end > at && self.byte(end - 1) == b'\r';
                return (end - usize::from(cut), Some(end + 1));
            }
            end += 1;
        }
        (self.len, None)
    }
}
