//! Replaces the whole text by another version of it, such as the output of a formatter, and changes only the lines
//! that differ.

use crate::changes::MAX_FAILED;
use crate::document::{Document, LineEdit};
use crate::packed::{MAX_CHANGE, Packed};
use crate::pairing::{Lines, paired};
use crate::reader::Reader;

/// Lines or words removed and added past which two texts count as unrelated.
const MAX_EDITS: usize = 2000;
/// Steps of one search.
const MAX_STEPS: usize = 32_000_000;
/// Lines compared, both texts together.
const MAX_LINES: usize = 4_000_000;

/// Lines or words from `a.0` to `a.1` that became those from `b.0` to `b.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) a: (usize, usize),
    pub(crate) b: (usize, usize),
}

/// A block of lines with its bytes. When it holds the last line, `last` is set.
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Stretch {
    lines: Block,
    old: (usize, usize),
    new: (usize, usize),
    last: bool,
    // Whether each line is the one in the same place but for its blanks.
    paired: bool,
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
        let mut changes = self.changes_to(&mut fresh, 0, false);
        if changes.is_empty() {
            return Some(Vec::new());
        }
        changes.finish();
        if changes.outgrows(room) {
            return None;
        }
        Some(self.change(changes, true, now_ms))
    }

    /// What turns the text into `new`: byte for byte when `exact`, else lines keep their breaks or get the document's.
    /// Both are known to start with the same bytes, `known` of them.
    pub(crate) fn changes_to(&self, new: &mut Reader, known: usize, exact: bool) -> Packed {
        let mut old = Reader::new(self.text());
        let mut changes = Packed::default();
        let line_break = (!exact).then(|| self.line_break());
        let head = self.text().line_at(known);
        for stretch in &stretches(&mut old, new, head, exact) {
            if stretch.paired || only_blanks_differ(&mut old, new, stretch) {
                let breaks = match line_break {
                    None => Breaks::Exact,
                    Some(_) if stretch.paired => Breaks::Kept,
                    Some(line_break) => Breaks::Are(line_break),
                };
                change_blanks(&mut old, new, stretch, breaks, &mut changes);
            } else if let Some(line_break) = line_break {
                change_lines(&mut old, new, stretch, line_break, &mut changes);
            } else {
                change_bytes(&mut old, new, stretch, &mut changes);
            }
        }
        changes
    }
}

/// The lines that differ, in order; those with other breaks too when `exact`. Those in which only blanks do are apart
/// from others. `known` is how many lines at the start are the same for certain, and their bytes.
fn stretches(old: &mut Reader, new: &mut Reader, known: (usize, usize), exact: bool) -> Vec<Stretch> {
    let (old_lines, new_lines) = (known.0 + 1 + old.breaks_from(known.1), known.0 + 1 + new.breaks_from(known.1));
    let fewest = old_lines.min(new_lines);
    let line = |text: &mut Reader, at: usize| line_at(text, at, exact);
    // The lines both start with, and where the first other one starts.
    let (mut head, mut a, mut b) = (known.0, known.1, known.1);
    while head < fewest {
        let ((a_end, a_next), (b_end, b_next)) = (line(old, a), line(new, b));
        if !same(old, new, (a, a_end), (b, b_end)) {
            break;
        }
        head += 1;
        (a, b) = (a_next, b_next);
    }
    if head == old_lines && head == new_lines {
        return Vec::new();
    }
    // The lines both end with, and where they start.
    let (mut tail, mut a_tail, mut b_tail) = (0, old.len(), new.len());
    // Most of them are found faster by their bytes: all behind the first break of those.
    let same_end = old.same_end(new, (old.len() - a).min(new.len() - b));
    let (_, first) = old.line(old.len() - same_end);
    if let Some(first) = first {
        tail = 1 + old.breaks_from(first);
        (a_tail, b_tail) = (first, new.len() - (old.len() - first));
    }
    while head + tail < fewest {
        // The break before the last such line.
        let cut = usize::from(tail > 0);
        let (a_start, b_start) = (line_start(old, a_tail - cut), line_start(new, b_tail - cut));
        let (a_end, b_end) = (line(old, a_start).0, line(new, b_start).0);
        if !same(old, new, (a_start, a_end), (b_start, b_end)) {
            break;
        }
        tail += 1;
        (a_tail, b_tail) = (a_start, b_start);
    }
    let whole = Block { a: (head, old_lines - tail), b: (head, new_lines - tail) };
    let all = Stretch { lines: whole, old: (a, a_tail), new: (b, b_tail), last: tail == 0, paired: false };
    let (a_count, b_count) = (old_lines - tail - head, new_lines - tail - head);
    if a_count == 0 || b_count == 0 || a_count + b_count > MAX_LINES {
        return vec![all];
    }
    // Most often every line is indented anew; then there is nothing to look for.
    if a_count == b_count && pass(old, new, (a, b), a_count, exact).is_some() {
        return vec![Stretch { paired: true, ..all }];
    }
    let numbers = |text: &mut Reader, mut at: usize, count: usize| {
        let mut lines = Lines::with_capacity(count);
        for _ in 0..count {
            let (end, next) = line(text, at);
            lines.push((at..end).map(|i| text.byte(i)));
            at = next;
        }
        lines
    };
    let blocks = paired(&numbers(old, a, a_count), &numbers(new, b, b_count), &mut { MAX_FAILED });
    let mut found = Vec::with_capacity(blocks.len());
    let (mut at, end) = ((0, 0), (a_count, b_count));
    for block in blocks.iter().chain([&Block { a: (end.0, end.0), b: (end.1, end.1) }]) {
        // The lines that stay. Equal numbers are a hint; the lines decide.
        let Some((a_next, b_next, blanks)) = pass(old, new, (a, b), block.a.0 - at.0, exact) else { return vec![all] };
        if blanks {
            let lines = Block { a: (head + at.0, head + block.a.0), b: (head + at.1, head + block.b.0) };
            found.push(Stretch { lines, old: (a, a_next), new: (b, b_next), last: false, paired: true });
        }
        (a, b) = (a_next, b_next);
        let (old_start, new_start) = (a, b);
        (block.a.0..block.a.1).for_each(|_| a = line(old, a).1);
        (block.b.0..block.b.1).for_each(|_| b = line(new, b).1);
        at = (block.a.1, block.b.1);
        if block.a.0 < block.a.1 || block.b.0 < block.b.1 {
            let lines = Block { a: (head + block.a.0, head + block.a.1), b: (head + block.b.0, head + block.b.1) };
            let last = tail == 0 && (block.a.1, block.b.1) == end;
            found.push(Stretch { lines, old: (old_start, a), new: (new_start, b), last, paired: false });
        }
    }
    found
}

fn same(old: &mut Reader, new: &mut Reader, a: (usize, usize), b: (usize, usize)) -> bool {
    a.1 - a.0 == b.1 - b.0 && (0..a.1 - a.0).all(|i| old.byte(a.0 + i) == new.byte(b.0 + i))
}

fn same_but_for_blanks(old: &mut Reader, new: &mut Reader, a: (usize, usize), b: (usize, usize)) -> bool {
    let (mut i, mut j) = (a.0, b.0);
    loop {
        while i < a.1 && is_blank(old.byte(i)) {
            i += 1;
        }
        while j < b.1 && is_blank(new.byte(j)) {
            j += 1;
        }
        if i == a.1 || j == b.1 || old.byte(i) != new.byte(j) {
            return i == a.1 && j == b.1;
        }
        (i, j) = (i + 1, j + 1);
    }
}

/// Passes `count` lines in both texts that are the same but for their blanks. Gives where they end, and whether blanks
/// differ in them, breaks counting only when `exact`; nothing when they are not the same.
fn pass(
    old: &mut Reader,
    new: &mut Reader,
    (mut a, mut b): (usize, usize),
    mut count: usize,
    exact: bool,
) -> Option<(usize, usize, bool)> {
    let mut differ = false;
    let skips = |text: &mut Reader, at: &mut usize, differ: &mut bool| {
        let byte = text.byte(*at);
        let skips = is_blank(byte) && byte != b'\n';
        if skips {
            *differ |= exact || byte != b'\r' || text.byte(*at + 1) != b'\n';
            *at += 1;
        }
        skips
    };
    while count > 0 {
        // Behind the end of a text this is 0.
        let (x, y) = (old.byte(a), new.byte(b));
        // The `\r` of a break is not one that stands alone.
        let is_other = x == b'\r' && (old.byte(a + 1) == b'\n') != (new.byte(b + 1) == b'\n');
        if x == y && x != 0 && !is_other {
            (a, b) = (a + 1, b + 1);
            count -= usize::from(x == b'\n');
        } else if !skips(old, &mut a, &mut differ) && !skips(new, &mut b, &mut differ) {
            if ![0, b'\n'].contains(&x) || ![0, b'\n'].contains(&y) {
                return None;
            }
            // The last line of one of them.
            differ |= exact && x != y;
            (a, b) = (a + usize::from(x != 0), b + usize::from(y != 0));
            count -= 1;
        }
    }
    Some((a, b, differ))
}

/// Where the line at `at` ends, behind its break only when `exact`, and where the next one starts.
fn line_at(text: &mut Reader, at: usize, exact: bool) -> (usize, usize) {
    let (end, next) = text.line(at);
    let next = next.unwrap_or(text.len());
    (if exact { next } else { end }, next)
}

/// Where the line that holds `at`, or ends there, starts.
fn line_start(text: &mut Reader, mut at: usize) -> usize {
    while at > 0 && text.byte(at - 1) != b'\n' {
        at -= 1;
    }
    at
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
pub(crate) struct Search {
    ahead: Vec<i32>,
    back: Vec<i32>,
    // What is left of its steps.
    steps: usize,
}

impl Default for Search {
    fn default() -> Self {
        Self::with(MAX_STEPS)
    }
}

impl Search {
    pub(crate) fn with(steps: usize) -> Self {
        Self { ahead: Vec::new(), back: Vec::new(), steps }
    }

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
        let mut steps = 0;
        for edits in 0..=most {
            steps += 2 * edits as usize;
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
                        (x, y, steps) = (x + 1, y + 1, steps + 1);
                    }
                    own[at] = x;
                    // The same diagonal from the other end, when that end got there with as many edits or one less.
                    let across = delta - diagonal;
                    let turn = if backward { delta % 2 == 0 } else { delta % 2 != 0 };
                    if turn && across.abs() <= edits && other[(zero + across) as usize] >= n - x {
                        let (x, y) = if backward { (n - x, m - y) } else { (x, y) };
                        self.steps = self.steps.saturating_sub(steps);
                        return Some((x as usize, y as usize));
                    }
                }
            }
            if steps > self.steps {
                break;
            }
        }
        self.steps = self.steps.saturating_sub(steps);
        None
    }
}

/// Whether two versions of the same lines have the same text without their blanks, as most of what a formatter changes.
fn only_blanks_differ(old: &mut Reader, new: &mut Reader, s: &Stretch) -> bool {
    if s.lines.a.0 == s.lines.a.1 || s.lines.b.0 == s.lines.b.1 {
        return false;
    }
    same_but_for_blanks(old, new, s.old, s.new)
}

/// What becomes of line breaks among other blanks.
#[derive(Clone, Copy)]
enum Breaks<'a> {
    /// They are those of the new text.
    Exact,
    /// They stay, as there are the same lines.
    Kept,
    Are(&'a str),
}

/// Turns a stretch in which only blanks differ into changes of those blanks.
fn change_blanks(old: &mut Reader, new: &mut Reader, s: &Stretch, breaks: Breaks, changes: &mut Packed) {
    let (mut a, mut b) = (s.old.0, s.new.0);
    let (mut have, mut want, mut removed) = (String::new(), String::new(), String::new());
    // The character behind blanks, or a break that stays.
    let behind = |text: &mut Reader, at: usize, end: usize| {
        let is_two = text.byte(at) == b'\r' && text.byte(at + 1) == b'\n';
        (at + 1 + usize::from(is_two)).min(end)
    };
    while a < s.old.1 || b < s.new.1 {
        let start = a;
        a = read_blanks(old, a, s.old.1, breaks, &mut have);
        b = read_blanks(new, b, s.new.1, breaks, &mut want);
        if have != want {
            removed.clear();
            old.copy(start, a, &mut removed);
            changes.push(start, &removed, &want);
        }
        (a, b) = (behind(old, a, s.old.1), behind(new, b, s.new.1));
    }
}

/// Puts the blanks at `at` in `out`, up to a break that stays, and gives their end.
fn read_blanks(text: &mut Reader, mut at: usize, end: usize, breaks: Breaks, out: &mut String) -> usize {
    out.clear();
    while at < end && is_blank(text.byte(at)) {
        let byte = text.byte(at);
        let is_break = byte == b'\n' || byte == b'\r' && at + 1 < end && text.byte(at + 1) == b'\n';
        match breaks {
            Breaks::Kept if is_break => break,
            Breaks::Are(_) if is_break && byte == b'\r' => {}
            Breaks::Are(line_break) if is_break => out.push_str(line_break),
            _ => out.push(byte as char),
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

/// The same with every byte as it is. The lines go in whole, so that one that moved is known by its text.
fn change_bytes(old: &mut Reader, new: &mut Reader, s: &Stretch, changes: &mut Packed) {
    let ((mut from, end), (mut at, last)) = (s.old, s.new);
    let mut removed = String::new();
    while from < end || at < last {
        let to = old.boundary(end.min(from + MAX_CHANGE));
        let piece = new.boundary(last.min(at + MAX_CHANGE));
        removed.clear();
        old.copy(from, to, &mut removed);
        changes.put(from, &removed, |out| new.copy(at, piece, out));
        (from, at) = (to, piece);
    }
}

/// Replaces the old text from `from` to `to` by `inserted`, and empties it.
fn put(old: &Reader, from: usize, to: usize, inserted: &mut String, changes: &mut Packed) {
    let mut removed = String::with_capacity(to - from);
    old.copy(from, to, &mut removed);
    changes.push(from, &removed, inserted);
    inserted.clear();
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Text, floor_char_boundary};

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

    /// How much of the start is known does not matter, nor what is found by bytes at the end.
    #[test]
    fn what_is_known_to_be_the_same_changes_nothing() {
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % limit as u64) as usize
        };
        let lines = ["a\n", "a\r\n", "  a\n", "\n", "\r\n", "b\n", "\r", "é", " ", "ab"];
        for round in 0..20_000 {
            let mut list: Vec<&str> = (0..below(14)).map(|_| lines[below(lines.len())]).collect();
            let old = list.concat();
            for _ in 0..below(4) {
                let at = below(list.len() + 1);
                let end = (at + below(3)).min(list.len());
                list.splice(at..end, (0..below(3)).map(|_| lines[below(lines.len())]));
            }
            let new = list.concat();
            let doc = Document::open(old.as_bytes()).unwrap();
            let same = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
            let end = old.bytes().rev().zip(new.bytes().rev()).take_while(|(a, b)| a == b).count();
            // The texts are in other pieces.
            let cut = floor_char_boundary(&new, below(new.len() + 1));
            let pieces = || Reader::over([&new[..cut], &new[cut..]].into_iter().filter(|p| !p.is_empty()).collect());
            let (mut whole, mut other) = (pieces(), Reader::new(doc.text()));
            let most = below(new.len().min(old.len()) + 1);
            assert_eq!(whole.same_end(&other, most), end.min(most), "{old:?} {new:?}");
            let at = below(new.len() + 1);
            assert_eq!(whole.breaks_from(at), new.bytes().skip(at).filter(|&b| b == b'\n').count(), "{new:?} {at}");
            let start = floor_char_boundary(&new, same);
            assert_eq!(doc.text().same_from(0, new.as_bytes()), same);
            assert_eq!(doc.text().pieces(start).concat(), new[..start]);
            for exact in [true, false] {
                let wanted = stretches(&mut other, &mut whole, (0, 0), exact);
                for known in [below(start + 1), start] {
                    let known = doc.text().line_at(floor_char_boundary(&new, known));
                    let found = stretches(&mut other, &mut whole, known, exact);
                    assert_eq!(found, wanted, "round {round}: {old:?} {new:?} {known:?} {exact}");
                }
            }
            // The lines at either end that are the same are in none of them.
            let all = stretches(&mut other, &mut whole, (0, 0), true);
            let Some((first, last)) = all.first().zip(all.last()) else { continue };
            let (a, b): (Vec<_>, Vec<_>) = (old.split('\n').collect(), new.split('\n').collect());
            let head = a.iter().zip(&b).take_while(|(a, b)| a == b).count().min(a.len().min(b.len()) - 1);
            let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count();
            let tail = tail.min(a.len().min(b.len()) - head);
            assert!(first.lines.a.0 >= head && last.lines.a.1 <= a.len() - tail, "{old:?} {new:?}");
            assert!(last.lines.b.1 <= b.len() - tail, "{old:?} {new:?}");
        }
    }

    #[test]
    fn a_long_text_is_compared_piece_by_piece() {
        let text = Text::new(&"a line of some é length\n".repeat(10_000));
        let whole = text.to_string();
        for (at, end) in
            [(0, whole.len()), (0, 100_000), (70_000, 70_001), (12_345, 200_000), (whole.len(), whole.len())]
        {
            let new = [&whole.as_bytes()[at..end], b"x"].concat();
            assert_eq!(text.same_from(at, &new), end - at);
            assert_eq!(text.same_from(at, &new[..end - at]), end - at);
        }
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
        let (a, b) = ([1, 2, 3, 4], [1, 5, 3, 4]);
        assert!(compare(&mut Search::with(2), &a, &b).is_some());
        // Both the search across what differs and the way along what is equal count.
        let (other, equal) = ((10..30).collect::<Vec<_>>(), [&[7], &[0; 500][..], &[8]].concat());
        let mut search = Search::with(100);
        assert_eq!(compare(&mut search, &other, &(40..60).collect::<Vec<_>>()), None);
        assert_eq!(search.steps, 0);
        let mut search = Search::with(100);
        assert!(compare(&mut search, &equal, &[&[9], &[0; 500][..], &[6]].concat()).is_some());
        assert_eq!(search.steps, 0);
    }
}
