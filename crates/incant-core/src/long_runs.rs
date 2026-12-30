//! Words and characters too long to be read again for every cursor in them.

use crate::cluster::{is_flag_half, joins};
use crate::document::{Class, Unit, class};
use crate::text::Text;
use std::collections::BTreeMap;
use std::ops::Range;

/// Characters of a line that belong together.
#[derive(Clone)]
pub(crate) struct Run {
    pub(crate) range: Range<usize>,
    pub(crate) class: Class,
}

/// Runs by their first place.
type Runs = BTreeMap<usize, Run>;

/// What was found while cursors go one after another. Each is read once, whichever cursor needs it.
#[derive(Default)]
pub(crate) struct LongRuns {
    // Of one class, with the marks on their letters. Marks at the start of a line are in the range of what follows them,
    // and not among the places it is found by.
    words: Runs,
    // Marks and what a joiner brings.
    joined: Runs,
    // Halves of flags that nothing joins, so that they pair from the first one on.
    flags: Runs,
}

/// The characters of the line in front of `at`, the nearest first.
fn before(text: &Text, at: usize) -> impl Iterator<Item = (usize, char)> {
    text.chars_before(at).take_while(|&(_, c)| c != '\n')
}

/// Those from `at` to the end of the line.
fn behind(text: &Text, at: usize) -> impl Iterator<Item = (usize, char)> {
    let mut chars = text.chars_from(at).peekable();
    std::iter::from_fn(move || {
        let (at, c) = chars.next()?;
        let ends = c == '\n' || c == '\r' && chars.peek().is_some_and(|&(_, next)| next == '\n');
        (!ends).then_some((at, c))
    })
}

/// The characters around the one at `at` that all are what `is` says of a character and the one in front of it.
fn around(text: &Text, at: usize, is: impl Fn(Option<char>, char) -> bool) -> Range<usize> {
    let (mut start, mut end, mut last) = (at, at, before(text, at).next().map(|(_, c)| c));
    for (i, c) in behind(text, at) {
        if !is(last.replace(c), c) {
            break;
        }
        end = i + c.len_utf8();
    }
    let mut chars = before(text, at).peekable();
    while let Some((i, c)) = chars.next()
        && is(chars.peek().map(|&(_, c)| c), c)
    {
        start = i;
    }
    start..end
}

/// The run that is known to hold the character at `at`.
fn known(runs: &Runs, at: usize) -> Option<&Run> {
    runs.range(..=at).next_back().map(|(_, run)| run).filter(|run| at < run.range.end)
}

/// What [`around`] finds, read once for all places in it.
fn marks_at(runs: &mut Runs, text: &Text, at: usize, is: impl Fn(Option<char>, char) -> bool) -> Range<usize> {
    if let Some(run) = known(runs, at) {
        return run.range.clone();
    }
    let range = around(text, at, is);
    runs.insert(range.start, Run { range: range.clone(), class: Class::Mark });
    range
}

impl LongRuns {
    /// Whether what is read already tells of a step from `at` over the character there, or over the one in front of it.
    pub(crate) fn knows(&self, at: usize, forward: bool, unit: Unit) -> bool {
        // Backward, the run that ends at a place is the one before that which starts there.
        let place = if forward { Some(at) } else { at.checked_sub(1) };
        let holds = |runs: &Runs| place.is_some_and(|place| known(runs, place).is_some());
        match unit {
            Unit::Character => holds(&self.joined) || holds(&self.flags),
            Unit::Word => holds(&self.words) || holds(&self.joined),
            Unit::Line => false,
        }
    }

    /// The run of one class that the character at `at` is in.
    pub(crate) fn word(&mut self, text: &Text, at: usize) -> Run {
        if let Some(run) = known(&self.words, at) {
            return run.clone();
        }
        let own = behind(text, at).next().map_or(at, |(i, c)| i + c.len_utf8());
        let (mut start, mut first, mut kind) = (at, None, None);
        let mut chars = before(text, own).peekable();
        while let Some((i, c)) = chars.next() {
            let next = chars.peek().map(|&(_, c)| c);
            if joins(next, c) {
                start = if next.is_none() { i } else { start };
                continue;
            }
            if *kind.get_or_insert(class(c)) != class(c) {
                break;
            }
            (start, first) = (i, Some(i));
        }
        let class = kind.unwrap_or(Class::Mark);
        let end = self.read_to_end(text, own, class);
        let run = Run { range: start..end, class };
        self.words.insert(first.unwrap_or(start), run.clone());
        run
    }

    /// Where the characters of a class end that start at `at` or go on there.
    fn read_to_end(&self, text: &Text, at: usize, kind: Class) -> usize {
        let (mut end, mut last) = (at, before(text, at).next().map(|(_, c)| c));
        for (i, c) in behind(text, at) {
            if class(c) != kind && !joins(last, c) {
                break;
            }
            (end, last) = (i + c.len_utf8(), Some(c));
        }
        end
    }

    /// The same, read once for all places.
    pub(crate) fn word_end(&mut self, text: &Text, at: usize, kind: Class) -> usize {
        let last = before(text, at).next().map(|(_, c)| c);
        let mut at = at;
        if behind(text, at).next().is_some_and(|(_, c)| joins(last, c)) {
            at = self.joined(text, at).end;
        }
        let goes_on = behind(text, at).next().is_some_and(|(_, c)| class(c) == kind);
        if goes_on { self.word(text, at).range.end } else { at }
    }

    /// The run at `at`; at the end of the line the one in front of it.
    pub(crate) fn word_at(&mut self, text: &Text, at: usize) -> Range<usize> {
        let own = behind(text, at).next().or_else(|| before(text, at).next());
        own.map_or(at..at, |(at, _)| self.word(text, at).range)
    }

    /// The word that `at` is in or touches; empty when there is none.
    pub(crate) fn word_touching(&mut self, text: &Text, at: usize) -> Range<usize> {
        let own = before(text, at).next().map(|(at, _)| self.word(text, at)).filter(|run| run.class == Class::Word);
        own.map_or(at, |run| run.range.start)..self.word_end(text, at, Class::Word)
    }

    /// Where the word in front of `at` starts, or the line.
    pub(crate) fn word_before(&mut self, text: &Text, at: usize) -> usize {
        let mut start = at;
        while let Some((i, _)) = before(text, start).next() {
            let run = self.word(text, i);
            start = run.range.start;
            if run.class != Class::Blank {
                break;
            }
        }
        start
    }

    /// Where the word at `at` ends with the blanks behind it.
    pub(crate) fn word_after(&mut self, text: &Text, at: usize) -> usize {
        let Some((_, first)) = behind(text, at).next() else { return at };
        let end = self.word_end(text, at, class(first));
        self.word_end(text, end, Class::Blank)
    }

    /// The start of the character that ends at `at`, or that `at` is in.
    pub(crate) fn character_before(&mut self, text: &Text, at: usize) -> usize {
        let last_two = |at: usize| {
            let mut chars = before(text, at);
            (chars.next(), chars.next().map(|(_, c)| c))
        };
        let (Some((mut start, mut c)), mut last) = last_two(at) else { return at };
        if joins(last, c) {
            let marks = self.joined(text, start).start;
            let (Some((base, own)), next) = last_two(marks) else { return marks };
            (start, c, last) = (base, own, next);
        }
        if is_flag_half(c) && last.is_some_and(is_flag_half) {
            let halves = |last, c| is_flag_half(c) && !joins(last, c);
            let number = (start - marks_at(&mut self.flags, text, start, halves).start) / c.len_utf8();
            start -= number % 2 * c.len_utf8();
        }
        start
    }

    /// The end of the character that starts at `at`, or of what is behind `at` when that is in one.
    pub(crate) fn character_after(&mut self, text: &Text, at: usize) -> usize {
        let mut chars = behind(text, at);
        let Some((_, first)) = chars.next() else { return at };
        let (mut last, mut end) = (first, at + first.len_utf8());
        let mut next = chars.next();
        if is_flag_half(first) && next.is_some_and(|(_, c)| is_flag_half(c)) {
            (last, end) = (next.map_or(last, |(_, c)| c), end + first.len_utf8());
            next = chars.next();
        }
        if next.is_some_and(|(_, c)| joins(Some(last), c)) { self.joined(text, end).end } else { end }
    }

    /// The marks around the one at `at`.
    fn joined(&mut self, text: &Text, at: usize) -> Range<usize> {
        marks_at(&mut self.joined, text, at, joins)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever was asked before, each place gets the answer that it gets alone.
    #[test]
    fn what_is_known_changes_no_answer() {
        const PIECES: [&str; 9] = ["a", " ", "=", "\n", "\u{301}", "\u{301}\u{302}", "\u{200D}", "🇫", "é"];
        type Ask = fn(&mut LongRuns, &Text, usize) -> Range<usize>;
        let asks: [Ask; 8] = [
            |runs, text, at| runs.word_at(text, at),
            |runs, text, at| runs.word_touching(text, at),
            |runs, text, at| runs.word_before(text, at)..at,
            |runs, text, at| at..runs.word_after(text, at),
            |runs, text, at| at..runs.word_end(text, at, Class::Word),
            |runs, text, at| at..runs.word_end(text, at, Class::Blank),
            |runs, text, at| runs.character_before(text, at)..at,
            |runs, text, at| at..runs.character_after(text, at),
        ];
        let mut seed = 3u32;
        let mut below = |limit: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % limit
        };
        for _ in 0..3000 {
            let text = Text::new(&(0..12).map(|_| PIECES[below(PIECES.len())]).collect::<String>());
            let mut runs = LongRuns::default();
            for _ in 0..12 {
                let (at, ask) = (text.clamp(below(text.len() + 1)), asks[below(asks.len())]);
                let alone = ask(&mut LongRuns::default(), &text, at);
                assert_eq!(ask(&mut runs, &text, at), alone, "at {at} of {:?}", text.to_string());
            }
        }
    }
}
