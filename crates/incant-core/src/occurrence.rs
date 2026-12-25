//! Selecting the places that hold the same text, one after another.

use crate::document::{Around, Document, Selection, is_word};
use crate::search::Literal;
use std::ops::Range;

impl Document {
    /// Selects the next place that holds the text of the selection made last, and makes it the caret's; with `leave`,
    /// in place of that selection. Plain cursors select their words first, and then only whole words count. Nothing
    /// changes when no such place is left.
    pub fn add_occurrence(&mut self, leave: bool) {
        if self.select_words() {
            return;
        }
        let primary = self.primary();
        let last = self.selections()[primary].range();
        if last.is_empty() {
            return;
        }
        let Some(found) = self.next_free(last) else { return };
        let mut all = self.selections().to_vec();
        if leave {
            all.remove(primary);
        }
        all.push(Selection { anchor: found.start, head: found.end });
        let (whole_words, added) = (self.whole_words, all.len() - 1);
        self.place(all, added);
        self.whole_words = whole_words;
    }

    /// Selects the word at every plain cursor that touches one, and says whether there was any.
    fn select_words(&mut self) -> bool {
        let (mut line, mut found) = (Around::default(), None::<Range<usize>>);
        let mut all = self.selections().to_vec();
        let mut any = false;
        for s in all.iter_mut().filter(|s| s.is_empty()) {
            // Many cursors may be in one long word.
            if found.as_ref().is_none_or(|word| word.end < s.head) {
                self.read_around(&mut line, s.head);
                found = Some(line.word(s.head));
            }
            let Some(word) = found.as_ref().filter(|word| !word.is_empty()) else { continue };
            *s = Selection { anchor: word.start, head: word.end };
            any = true;
        }
        if any {
            let primary = self.primary();
            let whole_words = self.selections()[primary].is_empty();
            self.place(all, primary);
            self.whole_words = whole_words;
        }
        any
    }

    /// The first place behind `last`, and around the end of the text up to it, that holds the same text and is not
    /// selected.
    fn next_free(&self, last: Range<usize>) -> Option<Range<usize>> {
        let text = self.text();
        let what = text.slice(last.clone());
        let literal = Literal::new(&what, true, self.whole_words);
        let parts = [last.end..text.len(), 0..last.start];
        if what.contains('\n') {
            let all = text.slice(0..text.len());
            return parts.into_iter().find_map(|part| self.free_in(&literal, &what, &all, 0, part));
        }
        let mut line = String::new();
        parts.into_iter().find_map(|part| {
            let mut lines = text.lines_from(text.line_of(part.start));
            loop {
                let start = lines.offset();
                if start > part.end || !lines.next_into(&mut line) {
                    return None;
                }
                // Getting ready to look for a long text takes longer than passing over a line that cannot hold it.
                if line.len() >= what.len()
                    && let Some(found) = self.free_in(&literal, &what, &line, start, part.clone())
                {
                    return Some(found);
                }
            }
        })
    }

    /// The first such place that starts in `range`, in `part` of the text, which starts at `start`.
    fn free_in(
        &self,
        literal: &Literal,
        what: &str,
        part: &str,
        start: usize,
        range: Range<usize>,
    ) -> Option<Range<usize>> {
        let mut at = range.start.saturating_sub(start);
        while at <= part.len() {
            let local = literal.next(part, at)?;
            let found = start + local.start..start + local.end;
            if found.start >= range.end {
                return None;
            }
            // A selection cannot start or end inside a line break.
            let bytes = part.as_bytes();
            let splits = |at: usize| at > 0 && bytes[at - 1] == b'\r' && bytes.get(at) == Some(&b'\n');
            if splits(local.start) || splits(local.end) {
                at = local.start + what.chars().next().map_or(1, char::len_utf8);
                continue;
            }
            let near = self.selections().partition_point(|s| s.range().end <= found.start);
            let mut near = self.selections()[near..].iter().map(|s| s.range()).take_while(|s| s.start < found.end);
            let Some(taken) = near.find(|s| !s.is_empty()) else { return Some(found) };
            at = taken.end - start;
        }
        None
    }
}

impl Around {
    /// The word that `at`, a place in this line, is in or touches; empty when there is none.
    fn word(&self, at: usize) -> Range<usize> {
        let (before, after) = self.text().split_at((at - self.start()).min(self.text().len()));
        let start = before.trim_end_matches(is_word).len();
        let end = before.len() + after.len() - after.trim_start_matches(is_word).len();
        self.start() + start..self.start() + end
    }
}
