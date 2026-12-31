//! Marks: ranges a host ties to the text, such as notes, findings or what changed since a commit. They follow every
//! edit, undo and redo.

use crate::document::Document;
use crate::sort::by_key;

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

/// `removed` bytes at `at` became `inserted` ones, of which the first and the last ones may be as they were.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moved {
    pub at: usize,
    pub removed: usize,
    pub inserted: usize,
    pub head: usize,
    pub tail: usize,
}

impl Moved {
    pub(crate) fn new(at: usize, removed: usize, inserted: usize) -> Self {
        Self { at, removed, inserted, head: 0, tail: 0 }
    }

    /// With the characters both texts start with and end with.
    pub(crate) fn between(at: usize, old: &str, new: &str) -> Self {
        let same = |(a, b): &(char, char)| a == b;
        let head: usize = old.chars().zip(new.chars()).take_while(same).map(|(c, _)| c.len_utf8()).sum();
        let rest = old[head..].chars().rev().zip(new[head..].chars().rev());
        let tail = rest.take_while(same).map(|(c, _)| c.len_utf8()).sum();
        Self { at, removed: old.len(), inserted: new.len(), head, tail }
    }

    /// Where a range that starts within what was removed starts now, from `at`: past the text that went away.
    fn start(&self, off: usize) -> usize {
        if off < self.head {
            off
        } else if off >= self.removed - self.tail {
            self.inserted - (self.removed - off)
        } else {
            self.inserted - self.tail
        }
    }

    /// Where a range that ends within what was removed ends now: before the text that went away.
    fn end(&self, off: usize) -> usize {
        if off <= self.head {
            off
        } else if off > self.removed - self.tail {
            self.inserted - (self.removed - off)
        } else {
            self.head
        }
    }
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
        by_key(&mut self.marks, |mark| u64::from(mark.start));
        self.marks.shrink_to_fit();
        true
    }
}

/// Moves marks along with changes. Those must be ascending and apart, with their places in the text before any of them.
/// Text put in at an edge of a mark stays outside of it, unless it takes the place of text that was inside. A mark whose
/// text went away stays, empty, where it was.
pub(crate) fn carry(marks: &mut [Mark], changes: &[Moved]) {
    // How much longer the changes before each one make the text.
    let mut longer = Vec::with_capacity(changes.len());
    let mut sum = 0;
    for change in changes {
        longer.push(sum);
        sum += change.inserted as isize - change.removed as isize;
    }
    for mark in marks.iter_mut() {
        let (start, end) = (mark.start as usize, mark.end as usize);
        let inside = |c: &Moved| c.removed > 0 && c.at >= start && c.at + c.removed <= end;
        let place = |i: usize, off: usize| (changes[i].at + off).wrapping_add_signed(longer[i]);
        let new_start = match changes.partition_point(|c| c.at <= start).checked_sub(1) {
            None => start,
            Some(i) => {
                let (c, off) = (&changes[i], start - changes[i].at);
                let now = if off >= c.removed {
                    c.inserted + off - c.removed
                } else if inside(c) {
                    mark.changed = true;
                    0
                } else {
                    c.start(off)
                };
                place(i, now)
            }
        };
        let new_end = match changes.partition_point(|c| c.at < end).checked_sub(1) {
            None => end,
            Some(i) => {
                let (c, off) = (&changes[i], end - changes[i].at);
                // An empty mark right behind it stays there.
                let behind = off > c.removed || off == c.removed && start == end || inside(c);
                mark.changed |= inside(c);
                place(i, if behind { c.inserted + off - c.removed } else { c.end(off) })
            }
        };
        if let Some(i) = changes.partition_point(|c| c.at + c.head < end).checked_sub(1) {
            let c = &changes[i];
            mark.changed |= c.at + c.head > start || c.at + c.removed - c.tail > start;
        }
        (mark.start, mark.end) = (new_start.min(new_end) as u32, new_end as u32);
    }
}
