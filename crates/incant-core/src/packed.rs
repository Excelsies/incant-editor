//! Many small changes as one: each takes 12 bytes besides its text, so undoing a reformatted file costs little more
//! than the blanks that changed.

use crate::document::LineEdit;
use crate::marks::Moved;
use crate::text::Text;
use std::ops::Range;

/// Text that one edit replaces at most, unless a single change is larger.
pub(crate) const MAX_CHANGE: usize = 64 * 1024;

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
    // What each change removed and then what it inserted.
    text: String,
}

impl Packed {
    pub(crate) fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// The memory it takes, about.
    pub(crate) fn bytes(&self) -> usize {
        self.text.len() + self.spans.len() * size_of::<Span>()
    }

    /// Whether the changes make the text longer by more than `room`.
    pub(crate) fn outgrows(&self, room: usize) -> bool {
        let inserted: usize = self.spans.iter().map(|s| s.inserted as usize).sum();
        inserted > (self.text.len() - inserted).saturating_add(room)
    }

    /// Adds the change of `removed`, at `at`, into `inserted`, without what both start and end with.
    pub(crate) fn push(&mut self, mut at: usize, mut removed: &str, mut inserted: &str) {
        let same = removed.bytes().zip(inserted.bytes()).take_while(|(a, b)| a == b).count();
        let same = removed.floor_char_boundary(same);
        (at, removed, inserted) = (at + same, &removed[same..], &inserted[same..]);
        let same = removed.bytes().rev().zip(inserted.bytes().rev()).take_while(|(a, b)| a == b).count();
        let end = removed.ceil_char_boundary(removed.len() - same);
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

    /// Each change as the place of what it removes and the new text.
    pub(crate) fn changes(&self) -> impl Iterator<Item = (Range<usize>, &str)> {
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

    pub(crate) fn finish(&mut self) {
        self.spans.shrink_to_fit();
        self.text.shrink_to_fit();
    }

    /// Makes the changes, or takes them back. Changes near each other go in one edit, the last ones first.
    pub(crate) fn run(&self, text: &mut Text, forward: bool) -> Vec<LineEdit> {
        let near = (text.len() >> 12).max(256);
        let mut edits = Vec::new();
        // The end of the spans still to do and of their text, and how much longer those before make the text.
        let (mut last, mut stored) = (self.spans.len(), self.text.len());
        let added: usize = self.spans.iter().map(|s| s.inserted as usize).sum();
        let mut shift = added as isize - (stored - added) as isize;
        while last > 0 {
            let (mut first, mut from) = (last, stored);
            while first > 0 {
                let span = &self.spans[first - 1];
                let end = (span.at + span.removed) as usize;
                let next = self.spans.get(first).filter(|_| first < last);
                let reach = |next: &Span| {
                    let far = self.spans[last - 1].at + self.spans[last - 1].removed - next.at;
                    next.at as usize - end > near || (far as usize).max(stored - from) >= MAX_CHANGE
                };
                if next.is_some_and(reach) {
                    break;
                }
                from -= (span.removed + span.inserted) as usize;
                shift -= span.inserted as isize - span.removed as isize;
                first -= 1;
            }
            let group = &self.spans[first..last];
            // In the text at hand, spans are shifted by those before the group and by those before them in it.
            let start = (group[0].at as usize).wrapping_add_signed(if forward { 0 } else { shift });
            let length = |s: &Span| if forward { s.removed } else { s.inserted } as usize;
            let kept = (group[group.len() - 1].at - group[0].at) as usize
                - group[..group.len() - 1].iter().map(|s| s.removed as usize).sum::<usize>();
            let old = text.slice(start..start + kept + group.iter().map(length).sum::<usize>());
            let (mut with, mut at, mut read) = (String::new(), 0, from);
            let mut previous = group[0].at;
            for span in group {
                let between = (span.at - previous) as usize;
                with.push_str(&old[at..at + between]);
                let middle = read + span.removed as usize;
                let end = middle + span.inserted as usize;
                with.push_str(&self.text[if forward { middle..end } else { read..middle }]);
                at += between + length(span);
                previous = span.at + span.removed;
                read = end;
            }
            let breaks = |s: &str| s.bytes().filter(|&b| b == b'\n').count();
            edits.push(LineEdit { first: text.line_of(start), removed: breaks(&old), inserted: breaks(&with) });
            text.replace(start..start + old.len(), &with);
            (last, stored) = (first, from);
        }
        edits
    }
}
