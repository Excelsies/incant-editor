//! Reads text byte by byte where it is stored, so that a pass over a file needs no copy of it.

use crate::text::{Text, count_breaks};
use std::collections::BTreeMap;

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

    /// The line breaks from `at` on.
    pub(crate) fn breaks_from(&self, at: usize) -> usize {
        let first = self.starts.partition_point(|&start| start <= at).saturating_sub(1);
        let from = |piece: usize| at.saturating_sub(self.starts[piece]).min(self.pieces[piece].len());
        (first..self.pieces.len()).map(|piece| count_breaks(&self.pieces[piece].as_bytes()[from(piece)..])).sum()
    }

    /// How many of the last bytes, `most` at most, are the same in both texts.
    pub(crate) fn same_end(&self, other: &Self, most: usize) -> usize {
        let piece = |text: &Self, end: usize| {
            let found = text.starts.partition_point(|&start| start < end) - 1;
            &text.pieces[found].as_bytes()[..end - text.starts[found]]
        };
        let mut same = 0;
        while same < most {
            let (a, b) = (piece(self, self.len - same), piece(other, other.len - same));
            let both = a.len().min(b.len()).min(most - same);
            let (a, b) = (&a[a.len() - both..], &b[b.len() - both..]);
            if a != b {
                return same + a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count();
            }
            same += both;
        }
        same
    }

    pub(crate) fn starts_with(&mut self, at: usize, what: &str) -> bool {
        what.bytes().enumerate().all(|(i, b)| self.byte(at + i) == b)
    }

    /// Whether `what` stands at `at`, its ASCII letters in any case.
    pub(crate) fn starts_with_any_case(&mut self, at: usize, what: &str) -> bool {
        what.bytes().enumerate().all(|(i, b)| self.byte(at + i).eq_ignore_ascii_case(&b))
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

/// Where long runs start and how far they are known to go. Many places may ask for the end of the same one, such as a
/// line of a megabyte, and it is only gone over once.
#[derive(Default)]
pub(crate) struct Runs {
    // Shorter ones are gone over again each time.
    least: usize,
    known: BTreeMap<usize, usize>,
}

impl Runs {
    pub(crate) fn of(least: usize) -> Self {
        Self { least, known: BTreeMap::new() }
    }

    /// The first place from `at` on that does not go on, or `end`. It must be the same question each time.
    pub(crate) fn end(&mut self, at: usize, end: usize, mut goes_on: impl FnMut(usize) -> bool) -> usize {
        let known = self.known.range(..=at).next_back().map(|(&start, &to)| (start, to)).filter(|&(_, to)| to >= at);
        let (start, from) = known.unwrap_or((at, at));
        let mut to = from;
        while to < end {
            let next = self.known.range(to + 1..).next().map(|(&start, &to)| (start, to));
            let stop = next.map_or(end, |(start, _)| start.min(end));
            to = (to..stop).find(|&at| !goes_on(at)).unwrap_or(stop);
            match next {
                Some((start, known)) if start == to => to = known,
                _ => break,
            }
        }
        if to - from > self.least {
            while let Some(&inside) = self.known.range(start + 1..to).next().map(|(start, _)| start) {
                self.known.remove(&inside);
            }
            self.known.insert(start, to);
        }
        to.min(end)
    }
}
