//! Many small changes as one: each takes 12 bytes besides its text, so undoing a reformatted file costs little more
//! than the blanks that changed. Once they are made, only the text that they removed is kept, as the document has the
//! other one, and once they are taken back, only what they inserted.

use crate::document::{Change, LineEdit, behind};
use crate::marks::Moved;
use crate::text::{Text, ceil_char_boundary, floor_char_boundary};
use std::ops::Range;

/// Text that one edit replaces at most, unless a single change is larger.
pub(crate) const MAX_CHANGE: usize = 64 * 1024;
/// Places of a replacement that are told one by one. An edit for each of more would take much more than they do.
pub(crate) const MAX_TOLD: usize = 100_000;

struct Span {
    // Where it is in the text before all of the changes.
    at: u32,
    removed: u32,
    inserted: u32,
}

/// Changes, ascending and apart from each other.
#[derive(Default)]
pub(crate) struct Packed {
    spans: Vec<Span>,
    // What the text holds of each change.
    holds: Holds,
    // Whether there is an edit for each. Else there is one for those near each other, with what is between them.
    is_told: bool,
    text: String,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Holds {
    /// What it removes and then what it inserts, until it is made.
    #[default]
    Both,
    Removed,
    Inserted,
}

impl Span {
    /// The bytes it takes out of the text, and those it puts there.
    fn sizes(&self, forward: bool) -> (usize, usize) {
        let (removed, inserted) = (self.removed as usize, self.inserted as usize);
        if forward { (removed, inserted) } else { (inserted, removed) }
    }
}

/// Text that is put together from its end.
struct Taken {
    bytes: Vec<u8>,
    left: usize,
}

impl Taken {
    fn put(&mut self, text: &str) {
        let start = self.left - text.len();
        self.bytes[start..self.left].copy_from_slice(text.as_bytes());
        self.left = start;
    }
}

impl Packed {
    pub(crate) fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// Changes of cursors that were made and told. What they inserted is let go of.
    pub(crate) fn made(changes: Vec<Change>) -> Self {
        let span =
            |c: &Change| Span { at: c.at as u32, removed: c.removed.len() as u32, inserted: c.inserted.len() as u32 };
        let spans = changes.iter().map(span).collect();
        let mut removed = changes.into_iter().map(|c| c.removed);
        let mut text = removed.next().unwrap_or_default();
        removed.for_each(|removed| text.push_str(&removed));
        text.shrink_to_fit();
        Self { spans, holds: Holds::Removed, is_told: true, text }
    }

    /// The memory it takes, about.
    pub(crate) fn bytes(&self) -> usize {
        self.text.len() + self.spans.len() * size_of::<Span>()
    }

    /// Whether the changes make the text longer by more than `room`.
    pub(crate) fn outgrows(&self, room: usize) -> bool {
        let (removed, inserted) = self.sums(true);
        inserted > removed.saturating_add(room)
    }

    /// The bytes all of them take out of the text, and those they put there.
    fn sums(&self, forward: bool) -> (usize, usize) {
        self.spans.iter().map(|s| s.sizes(forward)).fold((0, 0), |sum, own| (sum.0 + own.0, sum.1 + own.1))
    }

    /// Adds the change of `removed`, at `at`, into `inserted`, without what both start and end with.
    pub(crate) fn push(&mut self, mut at: usize, mut removed: &str, mut inserted: &str) {
        let same = removed.bytes().zip(inserted.bytes()).take_while(|(a, b)| a == b).count();
        let same = floor_char_boundary(removed, same);
        (at, removed, inserted) = (at + same, &removed[same..], &inserted[same..]);
        let same = removed.bytes().rev().zip(inserted.bytes().rev()).take_while(|(a, b)| a == b).count();
        let end = ceil_char_boundary(removed, removed.len() - same);
        inserted = &inserted[..inserted.len() - (removed.len() - end)];
        removed = &removed[..end];
        if removed.is_empty() && inserted.is_empty() {
            return;
        }
        self.text.push_str(removed);
        self.text.push_str(inserted);
        let (removed, inserted) = (removed.len() as u32, inserted.len() as u32);
        self.spans.push(Span { at: at as u32, removed, inserted });
    }

    /// Adds the change of `removed`, at `at`, into what `write` puts behind a text, whole as it is, unless that is the
    /// same. Gives the length of the new text.
    pub(crate) fn put(&mut self, at: usize, removed: &str, write: impl FnOnce(&mut String)) -> usize {
        let from = self.text.len();
        self.text.push_str(removed);
        let middle = self.text.len();
        write(&mut self.text);
        let inserted = self.text.len() - middle;
        if self.text[from..middle] == self.text[middle..] {
            self.text.truncate(from);
        } else {
            self.spans.push(Span { at: at as u32, removed: removed.len() as u32, inserted: inserted as u32 });
        }
        inserted
    }

    /// Each change as the place of what it removes and the new text, before any was made.
    pub(crate) fn changes(&self) -> impl Iterator<Item = (Range<usize>, &str)> {
        debug_assert!(self.holds == Holds::Both, "one text is gone");
        let mut read = 0;
        self.spans.iter().map(move |span| {
            let middle = read + span.removed as usize;
            read = middle + span.inserted as usize;
            (span.at as usize..(span.at + span.removed) as usize, &self.text[middle..read])
        })
    }

    /// Each change with its place in the text before all of them.
    pub(crate) fn moves(&self) -> impl Iterator<Item = Moved> {
        let moved = |s: &Span| Moved::new(s.at as usize, s.removed as usize, s.inserted as usize);
        self.spans.iter().map(moved)
    }

    /// How many changes there are, and the bytes of their text, to forget those added later.
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.spans.len(), self.text.len())
    }

    /// Forgets all changes but the first ones, those there were at this size.
    pub(crate) fn cut(&mut self, size: (usize, usize)) {
        self.spans.truncate(size.0);
        self.text.truncate(size.1);
    }

    /// Tells each change, unless there are very many: somebody asked for it, and it is not one that a comparison found.
    pub(crate) fn tell_each(mut self) -> Self {
        self.is_told = self.spans.len() <= MAX_TOLD;
        self
    }

    pub(crate) fn finish(&mut self) {
        self.spans.shrink_to_fit();
        self.text.shrink_to_fit();
    }

    /// Makes the changes, or takes them back, the last ones first. Those near each other are made at once.
    pub(crate) fn run(&mut self, text: &mut Text, forward: bool) -> Vec<LineEdit> {
        let is_first = self.holds == Holds::Both;
        debug_assert!(self.holds != if forward { Holds::Removed } else { Holds::Inserted }, "that was done before");
        let near = (text.len() >> 12).max(256);
        let mut edits = Vec::with_capacity(if self.is_told { self.spans.len() } else { 0 });
        let (out, put) = self.sums(forward);
        // What goes out of the text, unless it is known.
        let mut taken = Taken { bytes: vec![0; if is_first { 0 } else { out }], left: if is_first { 0 } else { out } };
        // The end of the spans still to do and of their text, and how much longer those before make the text.
        let (mut last, mut stored) = (self.spans.len(), self.text.len());
        let mut shift = out as isize - put as isize;
        while last > 0 {
            let (mut first, mut from, mut bytes) = (last, stored, 0);
            while first > 0 {
                let span = &self.spans[first - 1];
                let end = (span.at + span.removed) as usize;
                let next = self.spans.get(first).filter(|_| first < last);
                let reach = |next: &Span| {
                    let far = self.spans[last - 1].at + self.spans[last - 1].removed - next.at;
                    next.at as usize - end > near || (far as usize).max(bytes) >= MAX_CHANGE
                };
                if next.is_some_and(reach) {
                    break;
                }
                let (out, put) = span.sizes(forward);
                bytes += out + put;
                from -= if is_first { out + put } else { put };
                shift -= out as isize - put as isize;
                first -= 1;
            }
            let group = &self.spans[first..last];
            // In the text at hand, spans are shifted by those before the group and by those before them in it.
            let start = (group[0].at as usize).wrapping_add_signed(if forward { 0 } else { shift });
            if let [span] = group {
                // It may be a whole text, of which no more copies are made than it needs.
                let out = span.sizes(forward).0;
                let (known, with) = self.text[from..stored].split_at(if is_first { out } else { 0 });
                if is_first {
                    edits.push(LineEdit::new(text, start, known, with));
                } else {
                    let old = text.slice(start..start + out);
                    edits.push(LineEdit::new(text, start, &old, with));
                    taken.put(&old);
                }
                text.replace(start..start + out, with);
                (last, stored) = (first, from);
                continue;
            }
            let kept = (group[group.len() - 1].at - group[0].at) as usize
                - group[..group.len() - 1].iter().map(|s| s.removed as usize).sum::<usize>();
            let old = text.slice(start..start + kept + group.iter().map(|s| s.sizes(forward).0).sum::<usize>());
            let (mut with, mut gone, mut at, mut read) = (String::new(), String::new(), 0, from);
            let (line, line_start) = text.line_at(start);
            let group_place = (line, start - line_start);
            let (told, mut place) = (edits.len(), group_place);
            let mut previous = group[0].at;
            for span in group {
                let (out, put) = span.sizes(forward);
                let between = (span.at - previous) as usize;
                with.push_str(&old[at..at + between]);
                at += between;
                if is_first {
                    read += out;
                } else {
                    gone.push_str(&old[at..at + out]);
                }
                with.push_str(&self.text[read..read + put]);
                if self.is_told {
                    place = behind(place, &old[at - between..at]);
                    let edit = LineEdit::at(place, &old[at..at + out], &self.text[read..read + put]);
                    place = (edit.first + edit.removed, edit.old_end);
                    edits.push(edit);
                }
                (at, read) = (at + out, read + put);
                previous = span.at + span.removed;
            }
            taken.put(&gone);
            if self.is_told {
                edits[told..].reverse();
            } else {
                edits.push(LineEdit::at(group_place, &old, &with));
            }
            text.replace(start..start + old.len(), &with);
            (last, stored) = (first, from);
        }
        if is_first {
            self.keep_removed();
        } else {
            debug_assert_eq!(taken.left, 0, "a change was lost");
            self.text = String::from_utf8(taken.bytes).unwrap_or_default();
        }
        self.holds = if forward { Holds::Removed } else { Holds::Inserted };
        edits
    }

    /// Lets go of what was inserted, once that is in the text.
    fn keep_removed(&mut self) {
        let mut bytes = std::mem::take(&mut self.text).into_bytes();
        let (mut kept, mut read) = (0, 0);
        for span in &self.spans {
            let (removed, inserted) = span.sizes(true);
            bytes.copy_within(read..read + removed, kept);
            (kept, read) = (kept + removed, read + removed + inserted);
        }
        bytes.truncate(kept);
        bytes.shrink_to_fit();
        self.text = String::from_utf8(bytes).unwrap_or_default();
    }
}
