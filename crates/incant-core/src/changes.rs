//! What differs between two texts, for a view of the changes: whole lines first, then the words in them.

use crate::reader::Reader;
use crate::sort::{by_key, sort};
use crate::text::Text;
use crate::version::{Block, Search, compare};
use std::ops::Range;

/// Changes given for two texts; the last one then covers all that is left.
pub const MAX_CHANGES: usize = 20_000;
/// Changed lines up to this size, on either side, are compared word by word.
const MAX_WORDS_TEXT: usize = 64 * 1024;
/// Stretches without a short way from one text to the other, after which only small ones are tried.
pub(crate) const MAX_FAILED: usize = 16;
const SMALL: usize = 400;
/// Lines a block of changed lines is moved by at most to where it reads best.
const MAX_SLIDE: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Text,
    /// Only blanks differ.
    Blanks,
    /// Only the breaks at the ends of the lines differ, or the last line of one text has none.
    LineBreaks,
}

/// Lines of the old text that became lines of the new one. Either side may be empty; its start is then where the lines
/// would be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub old: Range<usize>,
    pub new: Range<usize>,
    pub kind: ChangeKind,
}

/// The changed lines, in order, with at least one unchanged line between two changes. A line is compared with its
/// break, unless `ignore_blanks`, and the end of a text that ends in a break is no line of its own. They are the fewest,
/// unless only breaks differ in all of the texts: then each line is compared with the one in its place.
pub fn changes(old: &Text, new: &Text, ignore_blanks: bool) -> Vec<Change> {
    let (a, b) = (hashes(old, ignore_blanks), hashes(new, ignore_blanks));
    let mut blocks = Blocks(Vec::new());
    // Where the same lines have breaks of both kinds, the fewest changes may pair a line with another one.
    if ignore_blanks || !only_breaks(old, 0, new, 0, (a.len(), b.len())) {
        aligned(&a, &b, &mut blocks, &mut { MAX_FAILED });
    }
    let mut blocks = verified(old, new, &blocks.0, (a.len(), b.len()), ignore_blanks);
    if blocks.len() > MAX_CHANGES {
        blocks.truncate(MAX_CHANGES);
        let last = &mut blocks[MAX_CHANGES - 1];
        (last.a.1, last.b.1) = (a.len(), b.len());
    }
    slide(old, new, &mut blocks, (a.len(), b.len()), ignore_blanks);
    let kinds = blocks.iter().map(|block| kind(old, new, block)).collect::<Vec<_>>();
    let change =
        |(block, kind): (Block, ChangeKind)| Change { old: block.a.0..block.a.1, new: block.b.0..block.b.1, kind };
    blocks.into_iter().zip(kinds).map(change).collect()
}

pub(crate) fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r')
}

pub(crate) fn hashed(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
}

/// One number for each line.
fn hashes(text: &Text, ignore_blanks: bool) -> Vec<u64> {
    const SEED: u64 = 0xCBF2_9CE4_8422_2325;
    let mut found = Vec::with_capacity(text.line_count());
    let (mut hash, mut open) = (SEED, false);
    for byte in text.chunks().flat_map(str::bytes) {
        if byte == b'\n' {
            found.push(if ignore_blanks { hash } else { hashed(hash, byte) });
            (hash, open) = (SEED, false);
        } else {
            open = true;
            if !(ignore_blanks && is_blank(byte)) {
                hash = hashed(hash, byte);
            }
        }
    }
    if open {
        found.push(hash);
    }
    found
}

/// Changed blocks in order; those that touch become one.
pub(crate) struct Blocks(pub Vec<Block>);

impl Blocks {
    fn push(&mut self, block: Block) {
        if block.a.0 == block.a.1 && block.b.0 == block.b.1 {
            return;
        }
        match self.0.last_mut() {
            Some(last) if last.a.1 == block.a.0 && last.b.1 == block.b.0 => {
                (last.a.1, last.b.1) = (block.a.1, block.b.1)
            }
            _ => self.0.push(block),
        }
    }
}

/// Finds the fewest changed lines, or, where the texts have too little in common for that, those between the lines that
/// each text holds once. `tries` is how many large stretches without a short way may still be met.
pub(crate) fn aligned(a: &[u64], b: &[u64], found: &mut Blocks, tries: &mut usize) {
    let mut attempt = |search: &mut Search, a: &[u64], b: &[u64]| {
        if *tries == 0 && a.len() + b.len() > SMALL {
            return None;
        }
        let blocks = compare(search, a, b);
        *tries -= usize::from(blocks.is_none());
        blocks
    };
    if let Some(blocks) = attempt(&mut Search::default(), a, b) {
        blocks.into_iter().for_each(|block| found.push(block));
        return;
    }
    let mut from = (0, 0);
    // The stretches share its steps, as there may be thousands without a short way. What is left then counts as changed.
    let mut search = Search::default();
    for anchor in anchors(a, b).into_iter().chain([(a.len(), b.len())]) {
        let whole = Block { a: (from.0, anchor.0), b: (from.1, anchor.1) };
        match attempt(&mut search, &a[from.0..anchor.0], &b[from.1..anchor.1]) {
            Some(blocks) => {
                for block in blocks {
                    let (a, b) = ((from.0 + block.a.0, from.0 + block.a.1), (from.1 + block.b.0, from.1 + block.b.1));
                    found.push(Block { a, b });
                }
            }
            None => found.push(whole),
        }
        from = (anchor.0 + 1, anchor.1 + 1);
    }
}

/// Lines that both texts hold exactly once, as many as are in the same order in both.
fn anchors(a: &[u64], b: &[u64]) -> Vec<(usize, usize)> {
    let once = |lines: &[u64]| {
        // With their hashes beside them, as those are far apart in `lines`.
        let mut order: Vec<(u64, u32)> = lines.iter().copied().zip(0..).collect();
        sort(&mut order);
        let hash = |i: usize| order.get(i).map(|line| line.0);
        let single = |i: &usize| hash(*i) != hash(i + 1) && (*i == 0 || hash(*i) != hash(i - 1));
        (0..order.len()).filter(single).map(|i| order[i].1).collect::<Vec<_>>()
    };
    let (a_once, b_once) = (once(a), once(b));
    let mut pairs = Vec::new();
    let mut at = 0;
    for &i in &a_once {
        while at < b_once.len() && b[b_once[at] as usize] < a[i as usize] {
            at += 1;
        }
        if at < b_once.len() && b[b_once[at] as usize] == a[i as usize] {
            pairs.push((i, b_once[at]));
        }
    }
    by_key(&mut pairs, |pair| u64::from(pair.0));
    // The longest ascending run of places in `b`: the pair each length of run ends with, and what comes before each.
    let mut ends: Vec<u32> = Vec::new();
    let mut before = vec![u32::MAX; pairs.len()];
    for (i, pair) in pairs.iter().enumerate() {
        let length = ends.partition_point(|&end| pairs[end as usize].1 < pair.1);
        if length > 0 {
            before[i] = ends[length - 1];
        }
        if length == ends.len() {
            ends.push(i as u32);
        } else {
            ends[length] = i as u32;
        }
    }
    let mut found = Vec::with_capacity(ends.len());
    let mut at = ends.last().copied().unwrap_or(u32::MAX);
    while let Some(&(i, j)) = pairs.get(at as usize) {
        found.push((i as usize, j as usize));
        at = before[at as usize];
    }
    found.reverse();
    found
}

/// Where the line after the one at `at` starts.
fn next_line(text: &mut Reader, at: usize) -> usize {
    text.line(at).1.unwrap_or(text.len())
}

fn same(a: &mut Reader, a_line: Range<usize>, b: &mut Reader, b_line: Range<usize>, ignore_blanks: bool) -> bool {
    if !ignore_blanks {
        let length = a_line.len();
        return length == b_line.len() && (0..length).all(|i| a.byte(a_line.start + i) == b.byte(b_line.start + i));
    }
    let (mut i, mut j) = (a_line.start, b_line.start);
    let skipped = |byte: u8| is_blank(byte) || byte == b'\n';
    loop {
        while i < a_line.end && skipped(a.byte(i)) {
            i += 1;
        }
        while j < b_line.end && skipped(b.byte(j)) {
            j += 1;
        }
        if i == a_line.end || j == b_line.end {
            return i == a_line.end && j == b_line.end;
        }
        if a.byte(i) != b.byte(j) {
            return false;
        }
        (i, j) = (i + 1, j + 1);
    }
}

/// Equal numbers are a hint: every line that is said to be unchanged is read, and one that is not becomes a change.
fn verified(old: &Text, new: &Text, blocks: &[Block], end: (usize, usize), ignore_blanks: bool) -> Vec<Block> {
    let (mut a, mut b) = (Reader::new(old), Reader::new(new));
    let (mut a_at, mut b_at, mut line) = (0, 0, (0, 0));
    let mut found = Blocks(Vec::with_capacity(blocks.len()));
    for block in blocks.iter().copied().chain([Block { a: (end.0, end.0), b: (end.1, end.1) }]) {
        while line.0 < block.a.0 {
            let (a_next, b_next) = (next_line(&mut a, a_at), next_line(&mut b, b_at));
            if !same(&mut a, a_at..a_next, &mut b, b_at..b_next, ignore_blanks) {
                found.push(Block { a: (line.0, line.0 + 1), b: (line.1, line.1 + 1) });
            }
            (a_at, b_at, line) = (a_next, b_next, (line.0 + 1, line.1 + 1));
        }
        (block.a.0..block.a.1).for_each(|_| a_at = next_line(&mut a, a_at));
        (block.b.0..block.b.1).for_each(|_| b_at = next_line(&mut b, b_at));
        line = (block.a.1, block.b.1);
        found.push(block);
    }
    found.0
}

/// Lines only added or only removed can often be taken one line earlier or later with the same result. Each such block
/// goes where it starts with the line that is indented least, best after a blank one, and with the last of those.
fn slide(old: &Text, new: &Text, blocks: &mut [Block], end: (usize, usize), ignore_blanks: bool) {
    let mut readers = [(Reader::new(old), Reader::new(old)), (Reader::new(new), Reader::new(new))];
    for i in 0..blocks.len() {
        let Block { a, b } = blocks[i];
        let added = a.0 == a.1;
        if !added && b.0 != b.1 {
            continue;
        }
        let (text, own) = if added { (new, b) } else { (old, a) };
        let side = |block: &Block| if added { block.b } else { block.a };
        // One unchanged line stays between two changes.
        let low = i.checked_sub(1).map_or(0, |before| side(&blocks[before]).1 + 1);
        let high = blocks.get(i + 1).map_or(if added { end.1 } else { end.0 }, |after| side(after).0 - 1);
        let reader = &mut readers[usize::from(added)];
        let mut equal = |one: usize, other: usize| {
            let line = |i: usize| {
                text.line_start(i)..if i + 1 < text.line_count() { text.line_start(i + 1) } else { text.len() }
            };
            same(&mut reader.0, line(one), &mut reader.1, line(other), ignore_blanks)
        };
        let (mut up, mut down) = (0, 0);
        while up < MAX_SLIDE && own.0 - up > low && equal(own.0 - up - 1, own.1 - up - 1) {
            up += 1;
        }
        while down < MAX_SLIDE && own.1 + down < high && equal(own.0 + down, own.1 + down) {
            down += 1;
        }
        if up + down == 0 {
            continue;
        }
        let best = (own.0 - up..=own.0 + down)
            .rev()
            .min_by_key(|&start| (indentation(text, start), !after_blank(text, start)))
            .unwrap_or(own.0);
        let moved = |at: usize| at + best - own.0;
        blocks[i] = Block { a: (moved(a.0), moved(a.1)), b: (moved(b.0), moved(b.1)) };
    }
}

fn after_blank(text: &Text, line: usize) -> bool {
    line == 0 || indentation(text, line - 1) == usize::MAX
}

/// Columns of blanks before a line's text; a blank line is worse to start with than any other.
fn indentation(text: &Text, line: usize) -> usize {
    let mut columns = 0;
    for byte in text.line(line).bytes() {
        match byte {
            b' ' => columns += 1,
            b'\t' => columns += 4,
            _ => return columns,
        }
    }
    usize::MAX
}

/// Where some lines are in their text, the break of the last one with them.
pub(crate) fn bytes_of(text: &Text, lines: (usize, usize)) -> Range<usize> {
    let start = |line: usize| if line < text.line_count() { text.line_start(line) } else { text.len() };
    start(lines.0)..start(lines.1)
}

/// Whether as many lines from two places on, of which `count` says how many, are the same but for their breaks.
fn only_breaks(old: &Text, mut old_at: usize, new: &Text, mut new_at: usize, count: (usize, usize)) -> bool {
    let (mut a, mut b) = (Reader::new(old), Reader::new(new));
    count.0 == count.1
        && (0..count.0).all(|_| {
            let ((a_end, a_next), (b_end, b_next)) = (a.line(old_at), b.line(new_at));
            let equal = same(&mut a, old_at..a_end, &mut b, new_at..b_end, false);
            (old_at, new_at) = (a_next.unwrap_or(a_end), b_next.unwrap_or(b_end));
            equal
        })
}

fn kind(old: &Text, new: &Text, block: &Block) -> ChangeKind {
    let (a_range, b_range) = (bytes_of(old, block.a), bytes_of(new, block.b));
    if a_range.is_empty() || b_range.is_empty() {
        return ChangeKind::Text;
    }
    let count = (block.a.1 - block.a.0, block.b.1 - block.b.0);
    if only_breaks(old, a_range.start, new, b_range.start, count) {
        ChangeKind::LineBreaks
    } else if same(&mut Reader::new(old), a_range, &mut Reader::new(new), b_range, true) {
        ChangeKind::Blanks
    } else {
        ChangeKind::Text
    }
}

/// Ranges of the old text, each with the one of the new text that took its place. Either may be empty.
type Pairs = Vec<(Range<usize>, Range<usize>)>;

/// The parts of the text that differ within a change, for both texts. As many lines on both sides are compared one by
/// one, and one that has little in common with its partner is given whole. When that is so for all of them, or the
/// change is large, there is nothing: all of the lines changed.
pub fn changed_words(
    old: &Text,
    new: &Text,
    change: &Change,
    ignore_blanks: bool,
) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let mut found = (Vec::new(), Vec::new());
    let (a, b) = ((change.old.start, change.old.end), (change.new.start, change.new.end));
    if a.0 >= a.1 || b.0 >= b.1 || a.1 > old.line_count() || b.1 > new.line_count() {
        return found;
    }
    if bytes_of(old, a).len() > MAX_WORDS_TEXT || bytes_of(new, b).len() > MAX_WORDS_TEXT {
        return found;
    }
    let mut pairs = Vec::new();
    let mut alike = false;
    if a.1 - a.0 == b.1 - b.0 {
        for (i, j) in (a.0..a.1).zip(b.0..b.1) {
            let (i, j) = (old.line_start(i)..old.line_end(i), new.line_start(j)..new.line_end(j));
            match words_between(old, i.clone(), new, j.clone(), ignore_blanks) {
                Some(words) => {
                    alike = true;
                    pairs.extend(words);
                }
                None => pairs.push((without_blanks(old, i), without_blanks(new, j))),
            }
        }
    } else if let Some(words) = words_between(old, bytes_of(old, a), new, bytes_of(new, b), ignore_blanks) {
        alike = true;
        pairs = words;
    }
    if alike {
        for (was, is) in pairs {
            found.0.extend(Some(was).filter(|range| !range.is_empty()));
            found.1.extend(Some(is).filter(|range| !range.is_empty()));
        }
    }
    found
}

/// A range of a line without the blanks at its edges.
fn without_blanks(text: &Text, range: Range<usize>) -> Range<usize> {
    let line = text.slice(range.clone());
    let start = range.start + line.len() - line.trim_start().len();
    start..start + line.trim().len()
}

pub(crate) struct Words {
    pub hashes: Vec<u64>,
    spans: Vec<Range<usize>>,
    // Bytes that are not blank, before each and in all.
    solid: Vec<usize>,
}

impl Words {
    /// The text of the words from `block.0` to `block.1`; `end` is that of the whole text.
    pub(crate) fn range(&self, block: (usize, usize), end: usize) -> Range<usize> {
        let start = self.spans.get(block.0).map_or(end, |span| span.start);
        if block.0 < block.1 { start..self.spans[block.1 - 1].end } else { start..start }
    }

    pub(crate) fn is_blank(&self, word: usize) -> bool {
        self.solid[word] == self.solid[word + 1]
    }

    /// Whether what is not in `blocks`, the changes from these words to `other`, may well be the same only by chance.
    pub(crate) fn has_little_in_common(&self, other: &Self, blocks: &[Block]) -> bool {
        let changed: usize = blocks.iter().map(|block| self.solid[block.a.1] - self.solid[block.a.0]).sum();
        let (all, others) = (self.solid[self.hashes.len()], other.solid[other.hashes.len()]);
        (all - changed) * 2 < all.max(others)
    }
}

/// Words, runs of blanks unless they are ignored, and every other character by itself. Letters may differ in case when
/// that is ignored.
pub(crate) fn words(text: &str, from: usize, ignore_blanks: bool, ignore_case: bool) -> Words {
    let mut found = Words { hashes: Vec::new(), spans: Vec::new(), solid: vec![0] };
    let bytes = text.as_bytes();
    let class = |b: u8| -> u8 {
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => 1,
            b'_' | 0x80.. => 2,
            b if b.is_ascii_alphanumeric() => 2,
            _ => 0,
        }
    };
    let (mut at, mut solid) = (0, 0);
    while at < bytes.len() {
        let (start, own) = (at, class(bytes[at]));
        // Beside the byte, not over it: a `!` must not count as a blank.
        let mut hash = u64::from(own) << 8;
        while at < bytes.len() && (at == start || own > 0 && class(bytes[at]) == own) {
            hash = hashed(hash, if ignore_case { bytes[at].to_ascii_lowercase() } else { bytes[at] });
            at += 1;
        }
        if own == 1 && ignore_blanks {
            continue;
        }
        solid += if own == 1 { 0 } else { at - start };
        found.hashes.push(hash);
        found.spans.push(from + start..from + at);
        found.solid.push(solid);
    }
    found
}

/// The words that differ between two ranges; nothing when they have too little in common.
fn words_between(
    old: &Text,
    a_range: Range<usize>,
    new: &Text,
    b_range: Range<usize>,
    ignore_blanks: bool,
) -> Option<Pairs> {
    let a = words(&old.slice(a_range.clone()), a_range.start, ignore_blanks, false);
    let b = words(&new.slice(b_range.clone()), b_range.start, ignore_blanks, false);
    let blocks = compare(&mut Search::default(), &a.hashes, &b.hashes)?;
    if a.has_little_in_common(&b, &blocks) {
        return None;
    }
    let mut joined: Vec<Block> = Vec::new();
    for block in blocks {
        match joined.last_mut() {
            // Only blanks between two changes read as one.
            Some(last) if a.solid[last.a.1] == a.solid[block.a.0] && b.solid[last.b.1] == b.solid[block.b.0] => {
                (last.a.1, last.b.1) = (block.a.1, block.b.1);
            }
            _ => joined.push(block),
        }
    }
    Some(joined.iter().map(|block| (a.range(block.a, a_range.end), b.range(block.b, b_range.end))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_characters_count_as_the_same_word() {
        let mut found: Vec<u64> =
            (0..128u8).map(|b| words(&char::from(b).to_string(), 0, false, false).hashes[0]).collect();
        found.sort_unstable();
        found.dedup();
        assert_eq!(found.len(), 128);
    }

    #[test]
    fn lines_that_only_seem_equal_are_changes() {
        // As if every line of one had the number of the line beside it.
        let (old, new) = (Text::new("a\nb\nc\nd\n"), Text::new("a\nB\nd\n"));
        let blocks = [Block { a: (2, 3), b: (2, 2) }];
        let found = verified(&old, &new, &blocks, (4, 3), false);
        assert_eq!(found, [Block { a: (1, 3), b: (1, 2) }]);
        assert_eq!(verified(&old, &old, &[], (4, 4), false), []);
    }
}
