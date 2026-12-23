//! Replaces the whole text by another version of it, such as the output of a formatter, and changes only the lines
//! that differ.

use crate::document::{Document, LineEdit, Selection};
use crate::packed::{MAX_CHANGE, Packed};
use crate::reader::Reader;
use crate::text::Text;

/// Lines or words removed and added past which two texts count as unrelated.
const MAX_EDITS: usize = 2000;
/// Steps along equal lines, for texts that repeat themselves.
const MAX_STEPS: usize = 32_000_000;
/// Lines compared, both texts together.
const MAX_LINES: usize = 4_000_000;
/// A changed stretch up to this size is compared word by word to find where a cursor in it belongs.
const MAX_WORDS_TEXT: usize = 64 * 1024;
/// Blanks looked over for the text next to a cursor.
const MAX_REACH: usize = 1000;

/// Lines or words from `a.0` to `a.1` that became those from `b.0` to `b.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) a: (usize, usize),
    pub(crate) b: (usize, usize),
}

/// A block of lines with its bytes. When it holds the last line, `last` is set.
struct Stretch {
    lines: Block,
    old: (usize, usize),
    new: (usize, usize),
    last: bool,
}

impl Document {
    /// Replaces the text as one undo step. Lines that stay keep their own line breaks and new ones get the document's;
    /// a text that did not end in a line break still does not. The cursors stay on their text. Nothing when the text would
    /// grow by more than `room` bytes.
    pub fn replace_all(&mut self, new: &str, room: usize, now_ms: u64) -> Option<Vec<LineEdit>> {
        let mut new = new.strip_prefix('\u{FEFF}').unwrap_or(new);
        let mut old = Reader::new(self.text());
        let len = old.len();
        if len > 0 && old.byte(len - 1) != b'\n' && new.ends_with('\n') {
            new = new.trim_end_matches(['\n', '\r']);
        }
        // Lines may lose their `\r`, so this refuses only what is too large for certain, before anything is copied.
        if new.len() - new.matches('\r').count() > len.saturating_add(room) {
            return None;
        }
        let mut fresh = Reader::over(vec![new]);
        let stretches = stretches(&mut old, &mut fresh, self.text().line_count());
        if stretches.is_empty() {
            return Some(Vec::new());
        }
        let mut changes = Packed::default();
        for stretch in &stretches {
            if only_blanks_differ(&mut old, &mut fresh, stretch) {
                change_blanks(&mut old, &mut fresh, stretch, self.line_break(), &mut changes);
            } else {
                change_lines(&mut old, &mut fresh, stretch, self.line_break(), &mut changes);
            }
        }
        changes.finish();
        if changes.outgrows(room) {
            return None;
        }
        let places = places(self, &mut old, &mut fresh, &stretches);
        let backward: Vec<bool> = self.selections().iter().map(|s| s.head < s.anchor).collect();
        let after = |text: &Text| {
            let at = |(line, column): (usize, usize)| (text.line_start(line) + column).min(text.line_end(line));
            let ends = places.chunks(2).zip(&backward).map(|(pair, &backward)| {
                let (start, end) = (text.clamp(at(pair[0])), text.clamp(at(pair[1])));
                if backward { Selection { anchor: end, head: start } } else { Selection { anchor: start, head: end } }
            });
            ends.collect()
        };
        Some(self.change(changes, after, now_ms))
    }
}

/// The lines that differ, in order.
fn stretches(old: &mut Reader, new: &mut Reader, old_lines: usize) -> Vec<Stretch> {
    let new_lines = 1 + (0..new.len()).filter(|&i| new.byte(i) == b'\n').count();
    let fewest = old_lines.min(new_lines);
    // The lines both start with, and where the first other one starts.
    let (mut head, mut a, mut b) = (0, 0, 0);
    while head < fewest {
        let ((a_end, a_next), (b_end, b_next)) = (old.line(a), new.line(b));
        if !same(old, new, (a, a_end), (b, b_end)) {
            break;
        }
        head += 1;
        (a, b) = (a_next.unwrap_or(old.len()), b_next.unwrap_or(new.len()));
    }
    if head == old_lines && head == new_lines {
        return Vec::new();
    }
    // The lines both end with, and where they start.
    let (mut tail, mut a_tail, mut b_tail) = (0, old.len(), new.len());
    while head + tail < fewest {
        // The break before the last such line.
        let cut = usize::from(tail > 0);
        let (a_start, b_start) = (line_start(old, a_tail - cut), line_start(new, b_tail - cut));
        let (a_end, b_end) = (old.line(a_start).0, new.line(b_start).0);
        if !same(old, new, (a_start, a_end), (b_start, b_end)) {
            break;
        }
        tail += 1;
        (a_tail, b_tail) = (a_start, b_start);
    }
    let whole = Block { a: (head, old_lines - tail), b: (head, new_lines - tail) };
    let all = Stretch { lines: whole, old: (a, a_tail), new: (b, b_tail), last: tail == 0 };
    let (a_count, b_count) = (old_lines - tail - head, new_lines - tail - head);
    if a_count == 0 || b_count == 0 || a_count.abs_diff(b_count) > MAX_EDITS || a_count + b_count > MAX_LINES {
        return vec![all];
    }
    let (a_hashes, b_hashes) = (line_hashes(old, a, a_count), line_hashes(new, b, b_count));
    let Some(blocks) = compare(&mut Search::default(), &a_hashes, &b_hashes) else { return vec![all] };
    drop((a_hashes, b_hashes));
    let mut found = Vec::with_capacity(blocks.len());
    let (mut line, end) = (0, (a_count, b_count));
    for block in blocks.iter().chain([&Block { a: (end.0, end.0), b: (end.1, end.1) }]) {
        // Equal hashes are a hint; the lines decide.
        while line < block.a.0 {
            let ((a_end, a_next), (b_end, b_next)) = (old.line(a), new.line(b));
            if !same(old, new, (a, a_end), (b, b_end)) {
                return vec![all];
            }
            (a, b) = (a_next.unwrap_or(old.len()), b_next.unwrap_or(new.len()));
            line += 1;
        }
        let (old_start, new_start) = (a, b);
        (block.a.0..block.a.1).for_each(|_| a = old.line(a).1.unwrap_or(old.len()));
        (block.b.0..block.b.1).for_each(|_| b = new.line(b).1.unwrap_or(new.len()));
        line = block.a.1;
        if block.a.0 < block.a.1 || block.b.0 < block.b.1 {
            let lines = Block { a: (head + block.a.0, head + block.a.1), b: (head + block.b.0, head + block.b.1) };
            let last = tail == 0 && (block.a.1, block.b.1) == end;
            found.push(Stretch { lines, old: (old_start, a), new: (new_start, b), last });
        }
    }
    found
}

fn same(old: &mut Reader, new: &mut Reader, a: (usize, usize), b: (usize, usize)) -> bool {
    a.1 - a.0 == b.1 - b.0 && (0..a.1 - a.0).all(|i| old.byte(a.0 + i) == new.byte(b.0 + i))
}

/// Where the line that holds `at`, or ends there, starts.
fn line_start(text: &mut Reader, mut at: usize) -> usize {
    while at > 0 && text.byte(at - 1) != b'\n' {
        at -= 1;
    }
    at
}

const HASH_SEED: u64 = 0xCBF2_9CE4_8422_2325;

fn hashed(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
}

fn line_hashes(text: &mut Reader, mut at: usize, count: usize) -> Vec<u64> {
    let mut hashes = Vec::with_capacity(count);
    for _ in 0..count {
        let (end, next) = text.line(at);
        hashes.push((at..end).fold(HASH_SEED, |hash, i| hashed(hash, text.byte(i))));
        at = next.unwrap_or(text.len());
    }
    hashes
}

/// The fewest removals and additions that turn `a` into `b`, by Myers' method in the form that keeps no trace; nothing
/// when they are too many.
pub(crate) fn compare(search: &mut Search, a: &[u64], b: &[u64]) -> Option<Vec<Block>> {
    let mut found: Vec<Block> = Vec::new();
    // Parts that are still to compare, the first one last.
    let mut parts = vec![Block { a: (0, a.len()), b: (0, b.len()) }];
    while let Some(Block { a: (mut a0, mut a1), b: (mut b0, mut b1) }) = parts.pop() {
        while a0 < a1 && b0 < b1 && a[a0] == b[b0] {
            (a0, b0) = (a0 + 1, b0 + 1);
        }
        while a0 < a1 && b0 < b1 && a[a1 - 1] == b[b1 - 1] {
            (a1, b1) = (a1 - 1, b1 - 1);
        }
        if a0 < a1 && b0 < b1 {
            let (x, y) = search.middle(&a[a0..a1], &b[b0..b1])?;
            parts.push(Block { a: (a0 + x, a1), b: (b0 + y, b1) });
            parts.push(Block { a: (a0, a0 + x), b: (b0, b0 + y) });
        } else if a0 < a1 || b0 < b1 {
            match found.last_mut() {
                Some(last) if last.a.1 == a0 && last.b.1 == b0 => (last.a.1, last.b.1) = (a1, b1),
                _ => found.push(Block { a: (a0, a1), b: (b0, b1) }),
            }
        }
    }
    Some(found)
}

/// How far in `a` each diagonal, x - y, got from the start and from the end; -1 where no path leads inside.
#[derive(Default)]
pub(crate) struct Search {
    ahead: Vec<i32>,
    back: Vec<i32>,
    steps: usize,
}

impl Search {
    /// A point in the middle of a shortest path. Both texts differ at their first and at their last line.
    fn middle(&mut self, a: &[u64], b: &[u64]) -> Option<(usize, usize)> {
        let (n, m) = (a.len() as i32, b.len() as i32);
        let most = ((n + m + 1) / 2).min(MAX_EDITS as i32 / 2);
        let delta = n - m;
        // The place of diagonal 0, with room for one more on each side.
        let zero = most + 1;
        for reached in [&mut self.ahead, &mut self.back] {
            reached.clear();
            reached.resize(2 * zero as usize + 1, -1);
        }
        for edits in 0..=most {
            for backward in [false, true] {
                let (own, other) = if backward { (&mut self.back, &self.ahead) } else { (&mut self.ahead, &self.back) };
                for diagonal in (-edits..=edits).step_by(2) {
                    let at = (zero + diagonal) as usize;
                    // One line of `a` more, or one of `b`.
                    let more = if own[at - 1] >= 0 && own[at - 1] < n { own[at - 1] + 1 } else { -1 };
                    let down = if own[at + 1] >= 0 && own[at + 1] - diagonal <= m { own[at + 1] } else { -1 };
                    let mut x = if edits == 0 { 0 } else { more.max(down) };
                    if x < 0 {
                        own[at] = -1;
                        continue;
                    }
                    let mut y = x - diagonal;
                    while x < n && y < m {
                        let (i, j) = if backward { (n - 1 - x, m - 1 - y) } else { (x, y) };
                        if a[i as usize] != b[j as usize] {
                            break;
                        }
                        (x, y, self.steps) = (x + 1, y + 1, self.steps + 1);
                    }
                    own[at] = x;
                    // The same diagonal from the other end, when that end got there with as many edits or one less.
                    let across = delta - diagonal;
                    let turn = if backward { delta % 2 == 0 } else { delta % 2 != 0 };
                    if turn && across.abs() <= edits && other[(zero + across) as usize] >= n - x {
                        let (x, y) = if backward { (n - x, m - y) } else { (x, y) };
                        return Some((x as usize, y as usize));
                    }
                }
            }
            if self.steps > MAX_STEPS {
                return None;
            }
        }
        None
    }
}

/// Whether two versions of the same lines have the same text without their blanks, as most of what a formatter changes.
fn only_blanks_differ(old: &mut Reader, new: &mut Reader, s: &Stretch) -> bool {
    if s.lines.a.0 == s.lines.a.1 || s.lines.b.0 == s.lines.b.1 {
        return false;
    }
    let (mut a, mut b) = (s.old.0, s.new.0);
    loop {
        while a < s.old.1 && is_blank(old.byte(a)) {
            a += 1;
        }
        while b < s.new.1 && is_blank(new.byte(b)) {
            b += 1;
        }
        if a == s.old.1 || b == s.new.1 || old.byte(a) != new.byte(b) {
            return a == s.old.1 && b == s.new.1;
        }
        (a, b) = (a + 1, b + 1);
    }
}

/// Turns a stretch in which only blanks differ into changes of those blanks.
fn change_blanks(old: &mut Reader, new: &mut Reader, s: &Stretch, line_break: &str, changes: &mut Packed) {
    let (mut a, mut b) = (s.old.0, s.new.0);
    let (mut have, mut want, mut removed) = (String::new(), String::new(), String::new());
    while a < s.old.1 || b < s.new.1 {
        let start = a;
        a = read_blanks(old, a, s.old.1, line_break, &mut have);
        b = read_blanks(new, b, s.new.1, line_break, &mut want);
        if have != want {
            removed.clear();
            old.copy(start, a, &mut removed);
            changes.push(start, &removed, &want);
        }
        (a, b) = ((a + 1).min(s.old.1), (b + 1).min(s.new.1));
    }
}

/// Puts the blanks at `at` in `out`, with the document's line breaks, and gives their end.
fn read_blanks(text: &mut Reader, mut at: usize, end: usize, line_break: &str, out: &mut String) -> usize {
    out.clear();
    while at < end && is_blank(text.byte(at)) {
        match text.byte(at) {
            b'\n' => out.push_str(line_break),
            b'\r' if at + 1 < end && text.byte(at + 1) == b'\n' => {}
            byte => out.push(byte as char),
        }
        at += 1;
    }
    at
}

/// Turns a stretch into changes of at most about `MAX_CHANGE` bytes each.
fn change_lines(old: &mut Reader, new: &mut Reader, s: &Stretch, line_break: &str, changes: &mut Packed) {
    let (mut from, end) = s.old;
    let mut inserted = String::new();
    let added = s.lines.b.1 - s.lines.b.0;
    if s.last && s.lines.a.0 == s.lines.a.1 {
        inserted.push_str(line_break);
    } else if s.last && added == 0 {
        // The line before becomes the last, so its break goes.
        from -= 1;
        from -= usize::from(from > 0 && old.byte(from - 1) == b'\r');
    }
    let mut at = s.new.0;
    for i in 0..added {
        let (line_end, next) = new.line(at);
        loop {
            // A long line goes in pieces.
            let piece = new.boundary(line_end.min(at + MAX_CHANGE));
            new.copy(at, piece, &mut inserted);
            at = piece;
            if at == line_end && !(s.last && i + 1 == added) {
                inserted.push_str(line_break);
            }
            if inserted.len() >= MAX_CHANGE {
                let to = old.boundary(end.min(from + MAX_CHANGE));
                put(old, from, to, &mut inserted, changes);
                from = to;
            }
            if at == line_end {
                break;
            }
        }
        at = next.unwrap_or(new.len());
    }
    while end - from > 2 * MAX_CHANGE {
        let to = old.boundary(from + MAX_CHANGE);
        put(old, from, to, &mut inserted, changes);
        from = to;
    }
    put(old, from, end, &mut inserted, changes);
}

/// Replaces the old text from `from` to `to` by `inserted`, and empties it.
fn put(old: &Reader, from: usize, to: usize, inserted: &mut String, changes: &mut Packed) {
    let mut removed = String::with_capacity(to - from);
    old.copy(from, to, &mut removed);
    changes.push(from, &removed, inserted);
    inserted.clear();
}

/// The line and column in the new text of both ends of each selection.
fn places(doc: &Document, old: &mut Reader, new: &mut Reader, stretches: &[Stretch]) -> Vec<(usize, usize)> {
    let mut places = Vec::with_capacity(doc.selections().len() * 2);
    // The ends inside the stretch at hand: which they are, and the byte each is next to and on which side.
    let mut inside: Vec<(usize, Option<(usize, bool)>)> = Vec::new();
    let mut next = 0;
    let ends = doc.selections().iter().flat_map(|s| {
        let range = s.range();
        [(range.start, !s.is_empty()), (range.end, false)]
    });
    for (at, starts) in ends {
        let line = doc.text().line_of(at);
        while next < stretches.len() && stretches[next].lines.a.1 <= line {
            settle(old, new, &stretches[next], &mut inside, &mut places);
            next += 1;
        }
        match stretches.get(next) {
            Some(s) if line >= s.lines.a.0 => {
                inside.push((places.len(), beside(old, at, s.old, starts)));
                places.push((0, 0));
            }
            _ => {
                let before = next.checked_sub(1).map_or((0, 0), |i| (stretches[i].lines.a.1, stretches[i].lines.b.1));
                places.push((line - before.0 + before.1, at - doc.text().line_start(line)));
            }
        }
    }
    if let Some(s) = stretches.get(next) {
        settle(old, new, s, &mut inside, &mut places);
    }
    places
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// The byte of text a cursor belongs to and whether the cursor is after it: the one it touches, else the one before it
/// on its line, else the next one.
fn beside(old: &mut Reader, at: usize, range: (usize, usize), starts: bool) -> Option<(usize, bool)> {
    let before = at > range.0 && !is_blank(old.byte(at - 1));
    let after = at < range.1 && !is_blank(old.byte(at));
    if before && !(starts && after) {
        return Some((at - 1, true));
    }
    if after {
        return Some((at, false));
    }
    let mut p = at;
    while p > range.0.max(at.saturating_sub(MAX_REACH)) && old.byte(p - 1) != b'\n' {
        p -= 1;
        if !is_blank(old.byte(p)) {
            return Some((p, true));
        }
    }
    (at..range.1.min(at + MAX_REACH)).find(|&i| !is_blank(old.byte(i))).map(|i| (i, false))
}

/// Finds the ends inside a stretch in its new text and empties the list.
fn settle(
    old: &mut Reader,
    new: &mut Reader,
    s: &Stretch,
    inside: &mut Vec<(usize, Option<(usize, bool)>)>,
    places: &mut [(usize, usize)],
) {
    if inside.is_empty() {
        return;
    }
    let targets: Vec<usize> = inside.iter().map(|(_, beside)| beside.map_or(s.old.0, |(at, _)| at)).collect();
    let found = find_again(old, new, s, &targets);
    // Lines are counted on from one end to the next.
    let (mut line, mut start, mut read) = (s.lines.b.0, s.new.0, s.new.0);
    for ((place, beside), at) in inside.drain(..).zip(found) {
        let (at, exact) = at;
        let at = (at + usize::from(exact && beside.is_some_and(|(_, after)| after))).max(read);
        while read < at {
            if new.byte(read) == b'\n' {
                (line, start) = (line + 1, read + 1);
            }
            read += 1;
        }
        places[place] = (line, at - start);
    }
}

/// Where the bytes at `targets`, ascending, are in the new text of a stretch, and whether that is the same byte or
/// only the nearest place. Both texts are compared without their blanks from both ends, and what is left word by word.
fn find_again(old: &mut Reader, new: &mut Reader, s: &Stretch, targets: &[usize]) -> Vec<(usize, bool)> {
    let mut found = vec![(s.new.0, false); targets.len()];
    let ((mut a, a_end), (mut b, b_end)) = (s.old, s.new);
    let (mut first, mut last) = (0, targets.len());
    loop {
        while a < a_end && is_blank(old.byte(a)) {
            a += 1;
        }
        while b < b_end && is_blank(new.byte(b)) {
            b += 1;
        }
        while first < last && targets[first] < a {
            found[first] = (b, false);
            first += 1;
        }
        if a >= a_end || b >= b_end || first == last || old.byte(a) != new.byte(b) {
            break;
        }
        while first < last && targets[first] == a {
            found[first] = (b, true);
            first += 1;
        }
        (a, b) = (a + 1, b + 1);
    }
    let (mut x, mut y) = (a_end, b_end);
    while first < last {
        while x > a && is_blank(old.byte(x - 1)) {
            x -= 1;
        }
        while y > b && is_blank(new.byte(y - 1)) {
            y -= 1;
        }
        if x <= a || y <= b || old.byte(x - 1) != new.byte(y - 1) {
            break;
        }
        (x, y) = (x - 1, y - 1);
        while first < last && targets[last - 1] >= x {
            last -= 1;
            found[last] = (y, targets[last] == x);
        }
    }
    if first == last {
        return found;
    }
    found[first..last].iter_mut().for_each(|place| *place = (b, false));
    if x - a > MAX_WORDS_TEXT || y - b > MAX_WORDS_TEXT {
        return found;
    }
    let ((a_words, a_starts), (b_words, b_starts)) = (words(old, a, x), words(new, b, y));
    if a_words.is_empty() {
        return found;
    }
    let Some(blocks) = compare(&mut Search::default(), &a_words, &b_words) else { return found };
    for (target, place) in targets[first..last].iter().zip(&mut found[first..last]) {
        let word = a_starts.partition_point(|start| start <= target).saturating_sub(1);
        let passed = blocks.partition_point(|block| block.a.1 <= word);
        let start = |i: usize| b_starts.get(i).copied().unwrap_or(y);
        *place = match blocks.get(passed) {
            Some(block) if block.a.0 <= word => (start(block.b.0), false),
            _ => {
                let (from, to) = passed.checked_sub(1).map_or((0, 0), |i| (blocks[i].a.1, blocks[i].b.1));
                (start(word - from + to) + target.saturating_sub(a_starts[word]), true)
            }
        };
    }
    found
}

/// The words and marks of a text: a hash and the start of each.
fn words(text: &mut Reader, start: usize, end: usize) -> (Vec<u64>, Vec<usize>) {
    let (mut hashes, mut starts) = (Vec::new(), Vec::new());
    let mut at = start;
    while at < end {
        if is_blank(text.byte(at)) {
            at += 1;
            continue;
        }
        starts.push(at);
        let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
        let mut hash = hashed(HASH_SEED, text.byte(at));
        let joins = is_word(text.byte(at));
        at += 1;
        while joins && at < end && is_word(text.byte(at)) {
            hash = hashed(hash, text.byte(at));
            at += 1;
        }
        hashes.push(hash);
    }
    (hashes, starts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The most lines two texts have in common in order.
    fn common(a: &[u64], b: &[u64]) -> usize {
        let mut row = vec![0; b.len() + 1];
        for x in a {
            let mut corner = 0;
            for (j, y) in b.iter().enumerate() {
                let next = if x == y { corner + 1 } else { row[j].max(row[j + 1]) };
                corner = std::mem::replace(&mut row[j + 1], next);
            }
        }
        row[b.len()]
    }

    #[test]
    fn the_fewest_lines_change() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        for _ in 0..20_000 {
            let kinds = 1 + below(6);
            let mut list = || (0..below(20)).map(|_| below(kinds)).collect::<Vec<_>>();
            let (a, b) = (list(), list());
            let blocks = compare(&mut Search::default(), &a, &b).unwrap();
            let (mut x, mut y, mut changed) = (0, 0, 0);
            for block in blocks.iter().chain([&Block { a: (a.len(), a.len()), b: (b.len(), b.len()) }]) {
                assert_eq!(a[x..block.a.0], b[y..block.b.0], "{a:?} {b:?} {blocks:?}");
                changed += block.a.1 - block.a.0 + block.b.1 - block.b.0;
                (x, y) = (block.a.1, block.b.1);
            }
            assert_eq!(changed, a.len() + b.len() - 2 * common(&a, &b), "{a:?} {b:?} {blocks:?}");
        }
    }

    #[test]
    fn texts_with_little_in_common_are_given_up_on() {
        let numbers = |from: u64, count: u64| (from..from + count).collect::<Vec<_>>();
        let half = MAX_EDITS as u64 / 2;
        assert_eq!(
            compare(&mut Search::default(), &numbers(0, half), &numbers(half, half)).map(|blocks| blocks.len()),
            Some(1)
        );
        assert_eq!(compare(&mut Search::default(), &numbers(0, half + 1), &numbers(half + 1, half + 1)), None);
    }

    #[test]
    fn a_search_that_took_too_many_steps_ends() {
        let mut search = Search { ahead: Vec::new(), back: Vec::new(), steps: MAX_STEPS };
        assert!(search.middle(&[1, 2], &[3, 4]).is_some());
        search.steps += 1;
        assert_eq!(search.middle(&[1, 2], &[3, 4]), None);
    }
}
