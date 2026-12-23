//! Marks: ranges a host ties to the text, such as notes, findings or what changed since a commit. They follow every
//! edit, undo and redo.

use crate::document::Document;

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
#[derive(Clone, Copy)]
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

/// Moves marks along with changes, which are ascending and apart, with their places in the text before any of them.
/// Text put in at an edge of a mark stays outside of it. A mark whose text went away stays, empty, where it was.
pub(crate) fn carry(marks: &mut [Mark], changes: &[Moved]) {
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
        let new_start = match changes.partition_point(|c| c.at <= start).checked_sub(1) {
            None => start,
            Some(i) => {
                let c = &changes[i];
                let kept = start.max(c.at + c.removed) - c.removed + c.inserted;
                shifted(kept, longer[i])
            }
        };
        let new_end = match changes.partition_point(|c| c.at < end).checked_sub(1) {
            None => end,
            Some(i) => {
                let c = &changes[i];
                mark.changed |= c.at + c.removed > start || c.at > start;
                let kept = if end <= c.at + c.removed { c.at } else { end - c.removed + c.inserted };
                shifted(kept, longer[i])
            }
        };
        (mark.start, mark.end) = (new_start.min(new_end) as u32, new_end as u32);
    }
    if !marks.is_sorted_by_key(|m| m.start) {
        marks.sort_by_key(|m| m.start);
    }
}
