//! Marks: ranges a host ties to the text, such as notes, findings or what changed since a commit. They follow every
//! edit, undo and redo.

use crate::changes::pieces;
use crate::document::Document;
use crate::text::Text;
use std::collections::HashMap;

/// Marks of one document, all layers together.
pub const MAX_MARKS: usize = 100_000;

/// A range of text with a number for the host's own use. Layers keep the marks of one purpose apart from the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub start: u32,
    pub end: u32,
    pub id: u32,
    pub layer: u32,
    /// Text in it changed since the host put it there.
    pub changed: bool,
}

/// `removed` bytes at `at` became `inserted` ones.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moved {
    pub at: usize,
    pub removed: usize,
    pub inserted: usize,
}

impl Document {
    /// The marks of every layer, by their starts.
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// Puts `marks` in place of those the layer had. Says no when the document would have too many.
    pub fn set_marks(&mut self, layer: u32, marks: &[Mark]) -> bool {
        let others = self.marks.iter().filter(|m| m.layer != layer).count();
        if others + marks.len() > MAX_MARKS {
            return false;
        }
        self.marks.retain(|m| m.layer != layer);
        self.marks.reserve_exact(marks.len());
        for mark in marks {
            let start = self.text().clamp(mark.start.min(mark.end) as usize) as u32;
            let end = self.text().clamp(mark.start.max(mark.end) as usize) as u32;
            self.marks.push(Mark { start, end, layer, ..*mark });
        }
        self.marks.sort_by_key(|m| m.start);
        self.marks.shrink_to_fit();
        true
    }
}

/// Moves marks along with changes. Those must be ascending and apart, with their places in the text before any of them.
/// Text put in at an edge of a mark stays outside of it, unless it takes the place of text that was inside. A mark whose
/// text went away stays, empty, where it was.
fn carry(marks: &mut [Mark], changes: &[Moved]) {
    // How much longer the changes before each one make the text.
    let mut longer = Vec::with_capacity(changes.len());
    let mut sum = 0;
    for change in changes {
        longer.push(sum);
        sum += change.inserted as isize - change.removed as isize;
    }
    let shifted = |at: usize, by: isize| at.wrapping_add_signed(by);
    for mark in marks.iter_mut() {
        let (start, end) = (mark.start as usize, mark.end as usize);
        let inside = |c: &Moved| c.removed > 0 && c.at >= start && c.at + c.removed <= end;
        let new_start = match changes.partition_point(|c| c.at <= start).checked_sub(1) {
            None => start,
            Some(i) => {
                let c = &changes[i];
                let behind = start.max(c.at + c.removed) - c.removed + c.inserted;
                shifted(if inside(c) { c.at } else { behind }, longer[i])
            }
        };
        let new_end = match changes.partition_point(|c| c.at < end).checked_sub(1) {
            None => end,
            Some(i) => {
                let c = &changes[i];
                mark.changed |= c.at + c.removed > start || c.at > start;
                let behind = end > c.at + c.removed || inside(c);
                shifted(if behind { end - c.removed + c.inserted } else { c.at }, longer[i])
            }
        };
        (mark.start, mark.end) = (new_start.min(new_end) as u32, new_end as u32);
    }
}

/// Follows marks through an edit that may put in again much of what it takes away, such as one that moves lines.
pub(crate) struct Journey {
    // Those that touch become one.
    changes: Vec<Moved>,
    // For each, the text it takes away when marks depend on what becomes of it.
    old: Vec<Option<String>>,
}

impl Journey {
    /// `text` is that before the edit.
    pub(crate) fn new(text: &Text, all: Vec<Moved>, marks: &[Mark]) -> Self {
        let mut changes: Vec<Moved> = Vec::with_capacity(all.len());
        for change in all {
            match changes.last_mut() {
                Some(last) if last.at + last.removed == change.at => {
                    last.removed += change.removed;
                    last.inserted += change.inserted;
                }
                _ => changes.push(change),
            }
        }
        let replaces = |c: &Moved| c.removed > 0 && c.inserted > 0;
        let mut edges = Vec::new();
        if changes.iter().any(replaces) {
            edges.extend(marks.iter().flat_map(|m| [m.start, m.end]));
            edges.sort_unstable();
        }
        let read = |c: &Moved| {
            let next = edges.partition_point(|&edge| (edge as usize) < c.at);
            let touched = edges.get(next).is_some_and(|&edge| edge as usize <= c.at + c.removed);
            (replaces(c) && touched).then(|| text.slice(c.at..c.at + c.removed))
        };
        let old = changes.iter().map(read).collect();
        Self { changes, old }
    }

    /// Moves the marks to where they belong in `text`, which is that after the edit.
    pub(crate) fn end(self, text: &Text, marks: &mut [Mark]) {
        let (mut moves, mut longer) = (Vec::with_capacity(self.changes.len()), 0isize);
        let mut replaced = Vec::new();
        for (change, old) in self.changes.iter().zip(&self.old) {
            let at = change.at.wrapping_add_signed(longer);
            longer += change.inserted as isize - change.removed as isize;
            let Some(old) = old else {
                moves.push(*change);
                continue;
            };
            let new = text.slice(at..at + change.inserted);
            moves.extend(pieces(old, &new).into_iter().map(|piece| Moved { at: change.at + piece.at, ..piece }));
            replaced.push(Replaced { at: change.at, old, new_at: at, new, lines: None });
        }
        let before: Vec<Mark> = if replaced.is_empty() { Vec::new() } else { marks.to_vec() };
        carry(marks, &moves);
        for (mark, before) in marks.iter_mut().zip(&before) {
            if !mark.changed || before.changed && (mark.start < mark.end || before.start == before.end) {
                continue;
            }
            // Its lines may be in another place, as they were.
            let next = replaced.partition_point(|part| part.at <= before.start as usize);
            let Some(part) = next.checked_sub(1).map(|i| &mut replaced[i]) else { continue };
            if let Some((start, end)) = part.find_again(before.start as usize, before.end as usize) {
                *mark = Mark { start: start as u32, end: end as u32, ..*before };
            }
        }
        if !marks.is_sorted_by_key(|m| m.start) {
            marks.sort_by_key(|m| m.start);
        }
    }
}

struct Replaced<'a> {
    at: usize,
    old: &'a str,
    new_at: usize,
    new: String,
    // Of the old and of the new text; read when first needed.
    lines: Option<[Lines; 2]>,
}

/// Where the lines of a text start and end, and where each one is that is there only once.
struct Lines {
    spans: Vec<(usize, usize)>,
    once: HashMap<u64, Option<usize>>,
}

impl Lines {
    fn new(text: &str) -> Self {
        let mut found = Self { spans: Vec::new(), once: HashMap::new() };
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            let end = at + line.trim_end_matches(['\r', '\n']).len();
            let same = found.once.entry(line_hash(&text[at..end]));
            same.and_modify(|only| *only = None).or_insert(Some(found.spans.len()));
            found.spans.push((at, end));
            at += line.len();
        }
        found
    }
}

fn line_hash(line: &str) -> u64 {
    line.bytes().fold(0xCBF2_9CE4_8422_2325, |hash, b| (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3))
}

impl Replaced<'_> {
    /// Where the text from `start` to `end` is now, when the lines it is on are in the new text as they were and the
    /// first of them is in each text only once.
    fn find_again(&mut self, start: usize, end: usize) -> Option<(usize, usize)> {
        let (start, end) = (start - self.at, end.checked_sub(self.at)?);
        if end > self.old.len() {
            return None;
        }
        let [old, new] = self.lines.get_or_insert_with(|| [Lines::new(self.old), Lines::new(&self.new)]);
        let line_of = |at: usize| old.spans.partition_point(|span| span.0 <= at).checked_sub(1);
        let (first, last) = (line_of(start)?, line_of(end)?);
        let text = |span: (usize, usize)| &self.old[span.0..span.1];
        let hash = line_hash(text(old.spans[first]));
        (*old.once.get(&hash)?)?;
        let now = (*new.once.get(&hash)?)?;
        let lines = new.spans.get(now..now + (last - first) + 1)?;
        let same = |(was, is): (&(usize, usize), &(usize, usize))| text(*was) == &self.new[is.0..is.1];
        if !old.spans[first..=last].iter().zip(lines).all(same) {
            return None;
        }
        let place = |at: usize, line: usize| {
            let (was, is) = (old.spans[line], lines[line - first]);
            self.new_at + is.0 + (at - was.0).min(was.1 - was.0)
        };
        Some((place(start, first), place(end, last)))
    }
}
