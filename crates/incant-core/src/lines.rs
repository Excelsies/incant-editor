//! Edits of whole lines. Each acts on every line a selection touches, and the selections stay on their text.

use crate::config::Style;
use crate::document::{Document, LineEdit, Selection, outgrow};
use std::ops::Range;

/// Lines read to find out how a file is indented; of a longer one half are at its start and half in its middle.
const SAMPLE: usize = 2000;
const SAMPLE_BYTES: usize = 100_000;

/// A line and a byte in it.
pub(crate) type Place = (usize, usize);

/// Bytes of a line and what comes in their place.
pub(crate) type LocalEdit = (Range<usize>, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineAction {
    Indent,
    Outdent,
    /// Takes away the mark in front of every line, or puts it there when one lacks it.
    Comment(&'static str),
    MoveUp,
    MoveDown,
    Duplicate,
    Delete,
}

pub(crate) fn blanks(line: &str) -> usize {
    line.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count()
}

/// Whether a line starts with the mark of a comment. One of letters, such as `rem`, is a word and counts in any case.
fn starts_with(line: &str, mark: &str) -> bool {
    let is_word = mark.ends_with(|c: char| c.is_ascii_alphabetic());
    line.get(..mark.len()).is_some_and(|start| start.eq_ignore_ascii_case(mark))
        && !(is_word && line[mark.len()..].starts_with(|c| !matches!(c, ' ' | '\t')))
}

/// How many lines the runs before each one hold, and all of them at the end.
fn lines_before(runs: &[(usize, usize)]) -> Vec<usize> {
    let mut sums = vec![0];
    for run in runs {
        sums.push(sums[sums.len() - 1] + run.1 - run.0 + 1);
    }
    sums
}

impl Document {
    /// Nothing when the text would grow by more than `room`.
    pub fn edit_touched_lines(&mut self, action: LineAction, room: usize, now_ms: u64) -> Option<Vec<LineEdit>> {
        match action {
            LineAction::Indent if self.selections().iter().all(|s| s.is_empty()) => {
                let unit = self.indent_unit();
                let edits = self.selections().iter().map(|s| {
                    let start = self.text().line_start(self.text().line_of(s.head));
                    let wide = self.text().slice(start..s.head).chars().count();
                    let text =
                        if unit.starts_with('\t') { unit.clone() } else { " ".repeat(unit.len() - wide % unit.len()) };
                    (s.range(), text)
                });
                let edits: Vec<_> = edits.collect();
                (!outgrow(&edits, room)).then(|| self.replace(edits, now_ms))
            }
            LineAction::Indent => {
                let unit = self.indent_unit();
                self.edit_starts(room, now_ms, |line| (!line.is_empty()).then(|| (0..0, unit.clone())))
            }
            LineAction::Outdent => {
                let unit = self.indent_unit();
                let tabs = blanks(unit.trim_end_matches(' ')).max(1);
                let wide = self.style.indent.unwrap_or(unit.len());
                self.edit_starts(room, now_ms, |line| {
                    let run = |most, blank| line.bytes().take(most).take_while(|&b| b == blank).count();
                    let width =
                        if line.starts_with(&unit) { unit.len() } else { run(tabs, b'\t').max(run(wide, b' ')) };
                    (width > 0).then(|| (0..width, String::new()))
                })
            }
            LineAction::Comment(mark) => self.toggle_comment(mark, room, now_ms),
            LineAction::MoveUp => Some(self.move_lines(false, now_ms)),
            LineAction::MoveDown => Some(self.move_lines(true, now_ms)),
            LineAction::Duplicate => self.duplicate_lines(room, now_ms),
            LineAction::Delete => Some(self.delete_lines(now_ms)),
        }
    }

    /// The first and last line of each run of touched lines. A selection that ends at a line's start does not touch it.
    pub(crate) fn touched(&self) -> Vec<(usize, usize)> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for s in self.selections() {
            let range = s.range();
            let (first, mut last) = (self.text().line_of(range.start), self.text().line_of(range.end));
            if last > first && self.text().line_start(last) == range.end {
                last -= 1;
            }
            match runs.last_mut() {
                Some(run) if first <= run.1 + 1 => run.1 = run.1.max(last),
                _ => runs.push((first, last)),
            }
        }
        runs
    }

    fn place_of(&self, at: usize) -> Place {
        let line = self.text().line_of(at);
        (line, at - self.text().line_start(line))
    }

    fn places(&self, moved: impl Fn(Place) -> Place) -> Vec<(Place, Place)> {
        let place = |s: &Selection| (moved(self.place_of(s.anchor)), moved(self.place_of(s.head)));
        self.selections().iter().map(place).collect()
    }

    /// What one step of indentation is in this file: what the project says, else what the text shows.
    pub(crate) fn indent_unit(&self) -> String {
        let Style { tabs, indent, tab_width, .. } = self.style;
        if tabs == Some(true) {
            let (Some(indent), Some(tab)) = (indent, tab_width) else { return "\t".to_owned() };
            // As many tabs as fit, and blanks for the rest.
            return "\t".repeat(indent / tab) + &" ".repeat(indent % tab);
        }
        let shown = if tabs.is_none() || indent.is_none() { self.shown_indent_unit() } else { String::new() };
        if shown.starts_with('\t') && tabs.is_none() {
            return shown;
        }
        let shown = if shown.starts_with(' ') { shown.len() } else { 4 };
        " ".repeat(indent.unwrap_or(shown))
    }

    fn shown_indent_unit(&self) -> String {
        let (mut tabs, mut spaces, mut steps) = (0, 0, [0usize; 9]);
        let (count, mut line) = (self.text().line_count(), String::new());
        let parts: &[usize] = if count > SAMPLE || self.text().len() > SAMPLE_BYTES { &[0, count / 2] } else { &[0] };
        for &first in parts {
            let (mut lines, mut previous) = (self.text().lines_from(first), 0usize);
            let end = lines.offset() + SAMPLE_BYTES / parts.len();
            for _ in 0..SAMPLE / parts.len() {
                if lines.offset() > end || !lines.next_into(&mut line) {
                    break;
                }
                let width = blanks(&line);
                if width == line.len() {
                    continue;
                }
                tabs += usize::from(line.starts_with('\t'));
                spaces += usize::from(line.starts_with(' '));
                // Going back out may leave several steps at once, so only the way in counts.
                let step = width.saturating_sub(previous);
                if (2..=8).contains(&step) {
                    steps[step] += 1;
                }
                previous = width;
            }
        }
        if tabs > spaces {
            return "\t".to_owned();
        }
        let most = steps.iter().copied().max().unwrap_or(0);
        " ".repeat(if most == 0 { 4 } else { steps.iter().position(|&n| n == most).unwrap_or(4) })
    }

    /// Makes one edit before the text of each touched line, given as a range of its bytes.
    fn edit_starts(
        &mut self,
        room: usize,
        now_ms: u64,
        edit: impl Fn(&str) -> Option<LocalEdit>,
    ) -> Option<Vec<LineEdit>> {
        self.edit_touched(room, now_ms, |line| [edit(line), None])
    }

    /// Makes one edit before and one behind the text of each touched line, given as ranges of its bytes. Nothing when the
    /// text would grow by more than `room`.
    pub(crate) fn edit_touched(
        &mut self,
        room: usize,
        now_ms: u64,
        edit: impl Fn(&str) -> [Option<LocalEdit>; 2],
    ) -> Option<Vec<LineEdit>> {
        let (mut inserted, mut removed) = (0usize, room);
        let mut edits = Vec::new();
        let mut local: Vec<(usize, bool, Range<usize>, usize)> = Vec::new();
        let mut text = String::new();
        for (first, last) in self.touched() {
            let mut lines = self.text().lines_from(first);
            for line in first..=last {
                let start = lines.offset();
                lines.next_into(&mut text);
                for (behind, edit) in [false, true].into_iter().zip(edit(&text)) {
                    if let Some((range, text)) = edit {
                        inserted += text.len();
                        removed = removed.saturating_add(range.len());
                        local.push((line, behind, range.clone(), text.len()));
                        edits.push((start + range.start..start + range.end, text));
                    }
                }
                // Not at the end, as there may be many millions of lines.
                if inserted > removed {
                    return None;
                }
            }
        }
        let after = self.places(|(line, column)| {
            let own = local[local.partition_point(|l| l.0 < line)..].iter().take_while(|l| l.0 == line);
            let mut moved = column;
            for (_, behind, range, added) in own {
                // What is put at the text's edge stays outside of a selection that ends there.
                if column > range.end || (column == range.end && !behind) {
                    moved = moved + added - range.len();
                } else {
                    moved -= column.saturating_sub(range.start);
                }
            }
            // A selection from the line's start keeps the whole line.
            (line, if column == 0 { 0 } else { moved })
        });
        Some(self.edit_lines(edits, after, now_ms))
    }

    fn toggle_comment(&mut self, mark: &'static str, room: usize, now_ms: u64) -> Option<Vec<LineEdit>> {
        let (mut indent, mut all) = (usize::MAX, true);
        let mut text = String::new();
        for (first, last) in self.touched() {
            let mut lines = self.text().lines_from(first);
            for _ in first..=last {
                lines.next_into(&mut text);
                let width = blanks(&text);
                if width < text.len() {
                    indent = indent.min(width);
                    all &= starts_with(&text[width..], mark);
                }
            }
        }
        if indent == usize::MAX {
            return Some(Vec::new());
        }
        self.edit_starts(room, now_ms, |line| {
            let width = blanks(line);
            if width == line.len() {
                None
            } else if all {
                let end = width + mark.len();
                Some((width..end + usize::from(line[end..].starts_with(' ')), String::new()))
            } else {
                Some((indent..indent, format!("{mark} ")))
            }
        })
    }

    fn move_lines(&mut self, down: bool, now_ms: u64) -> Vec<LineEdit> {
        let last_line = self.text().line_count() - 1;
        let runs = self.touched();
        let can = |run: &(usize, usize)| if down { run.1 < last_line } else { run.0 > 0 };
        let mut edits = Vec::new();
        for &(first, last) in runs.iter().filter(|run| can(run)) {
            let (from, to) = if down { (first, last + 1) } else { (first - 1, last) };
            let range = self.text().line_start(from)..self.line_after(to);
            let old = self.text().slice(range.clone());
            let split = |line: &str| line.len() - line.ends_with('\n') as usize - line.ends_with("\r\n") as usize;
            let mut texts: Vec<_> = old.split_inclusive('\n').map(|line| line.split_at(split(line))).collect();
            // The file's last line may be empty.
            texts.resize(to - from + 1, ("", ""));
            let breaks: Vec<_> = texts.iter().map(|line| line.1).collect();
            if down {
                texts.rotate_right(1)
            } else {
                texts.rotate_left(1)
            }
            // The breaks stay where they are: the file's last line may have none.
            let moved = texts.into_iter().zip(breaks).flat_map(|(line, own)| [line.0, own]).collect();
            edits.push((range, moved));
        }
        let after = self.places(|(line, column)| {
            // The end of a selection may be the start of the line below its run.
            let near = runs.get(runs.partition_point(|r| r.1 + 1 < line));
            let run = near.filter(|r| r.0 <= line && (line <= r.1 || column == 0));
            match run {
                Some(run) if can(run) => (if down { line + 1 } else { line - 1 }, column),
                _ => (line, column),
            }
        });
        self.edit_lines(edits, after, now_ms)
    }

    fn duplicate_lines(&mut self, room: usize, now_ms: u64) -> Option<Vec<LineEdit>> {
        let runs = self.touched();
        let ends = |last: usize| last + 1 == self.text().line_count();
        let size = |&(first, last): &(usize, usize)| {
            let own = if ends(last) { self.line_break().len() } else { 0 };
            self.line_after(last) - self.text().line_start(first) + own
        };
        // Before any of it is copied.
        if runs.iter().map(size).sum::<usize>() > room {
            return None;
        }
        let lines_in = lines_before(&runs);
        let mut edits = Vec::new();
        for &(first, last) in &runs {
            let (start, end) = (self.text().line_start(first), self.line_after(last));
            let text = self.text().slice(start..end);
            edits.push((end..end, if ends(last) { format!("{}{text}", self.line_break()) } else { text }));
        }
        let after = self.places(|(line, column)| (line + lines_in[runs.partition_point(|r| r.0 <= line)], column));
        Some(self.edit_lines(edits, after, now_ms))
    }

    fn delete_lines(&mut self, now_ms: u64) -> Vec<LineEdit> {
        let runs = self.touched();
        let mut edits = Vec::new();
        for &(first, last) in &runs {
            // The last line has no break of its own, so the one before it goes.
            let ends = last + 1 == self.text().line_count() && first > 0;
            let start = if ends { self.text().line_end(first - 1) } else { self.text().line_start(first) };
            edits.push((start..self.line_after(last), String::new()));
        }
        let lines_in = lines_before(&runs);
        let left = self.text().line_count() - lines_in[runs.len()];
        let after = self.places(|(line, column)| {
            let run = runs.partition_point(|r| r.1 < line);
            let gone = lines_in[run];
            let first = runs.get(run).filter(|r| r.0 <= line).map_or(line, |r| r.0);
            // Below the last line that is left there is nothing.
            ((first - gone).min(left.saturating_sub(1)), column)
        });
        // One cursor for each run is enough.
        let after = after.into_iter().map(|(_, head)| (head, head)).collect();
        self.edit_lines(edits, after, now_ms)
    }
}
