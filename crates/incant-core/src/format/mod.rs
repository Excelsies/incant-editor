//! Reformatting. A formatter reads the text once and says which stretches of blanks have to change; it cannot change
//! anything else. Each keeps the line breaks and blanks that may mean something in its language.

mod css;
mod json;
mod xml;

use crate::document::{Document, LineEdit, Selection};
use crate::packed::Packed;
use crate::reader::Reader;

const TOO_LARGE: &str = "formatting this text would make it too large";
/// Gaps that wait to become changes, unless the formatter may go back.
const MAX_GAPS: usize = 4096;

/// Why a text cannot be formatted, and where.
pub(crate) struct Fault {
    at: usize,
    what: String,
}

fn fault<T>(at: usize, what: &str) -> Result<T, Fault> {
    Err(Fault { at, what: what.to_owned() })
}

/// What belongs between two tokens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Nothing,
    Space,
    /// Line breaks, one or two, and the depth of the indent after them.
    Break(usize, usize),
}

/// Blanks from `start` to `end` that `want` replaces.
struct Gap {
    start: u32,
    end: u32,
    level: u32,
    breaks: u8,
    space: bool,
}

impl Gap {
    /// Bytes of the blanks that go in.
    fn width(&self, layout: &Layout) -> usize {
        usize::from(self.space)
            + self.breaks as usize * layout.line_break.len()
            + self.level as usize * layout.unit.len()
    }

    fn write(&self, layout: &Layout, out: &mut String) {
        if self.space {
            out.push(' ');
        }
        (0..self.breaks).for_each(|_| out.push_str(layout.line_break));
        (0..self.level).for_each(|_| out.push_str(layout.unit));
    }
}

/// A text being formatted and what has to change in it.
struct Layout<'a> {
    source: Reader<'a>,
    unit: &'a str,
    line_break: &'static str,
    gaps: Vec<Gap>,
    asked: Asked,
    // The first indented line that was laid out: the number of blanks asked for up to it, and its step.
    step: Option<(usize, String)>,
    // The most bytes the text may grow by.
    room: usize,
    // Only counts the gaps.
    counts: bool,
    // The formatter never goes back, so gaps become changes as it reads on.
    settles: bool,
    changes: Packed,
    // The ends of the selections, ascending, and whether text selected from there on starts at them. Those before
    // `placed` are where they are in the formatted text.
    places: Vec<(usize, bool)>,
    placed: usize,
    // The bytes that went in and out so far.
    added: usize,
    removed: usize,
}

/// How much was asked for so far. A formatter goes back to an earlier one to leave the text since then as it is.
#[derive(Clone, Copy, Default)]
struct Asked {
    gaps: usize,
    // Bytes of all blanks, those that are right already too.
    blanks: usize,
}

impl Layout<'_> {
    /// Asks for `want` in place of the blanks from `start` to `end`.
    fn gap(&mut self, start: usize, end: usize, want: Want) -> Result<(), Fault> {
        let (breaks, level) = if let Want::Break(breaks, level) = want { (breaks as u8, level as u32) } else { (0, 0) };
        let gap = Gap { start: start as u32, end: end as u32, level, breaks, space: want == Want::Space };
        self.asked.blanks += gap.width(self);
        // Deep nesting asks for far more blanks than the text has bytes, so this ends before they fill the memory.
        if self.asked.blanks > self.source.len().saturating_add(self.room) {
            return fault(start, TOO_LARGE);
        }
        if level > 0 && self.step.is_none() {
            self.step = self.step_before(end, level as usize).map(|step| (self.asked.blanks, step));
        }
        if !self.is(start, end, want) {
            self.asked.gaps += 1;
            if !self.counts {
                self.gaps.push(gap);
                if self.settles && self.gaps.len() == MAX_GAPS {
                    self.settle();
                }
            }
        }
        Ok(())
    }

    fn go_back(&mut self, to: Asked) {
        self.gaps.truncate(to.gaps);
        self.asked = to;
        self.step.take_if(|(at, _)| *at > to.blanks);
    }

    /// Turns the gaps into changes and moves the ends of selections past them.
    fn settle(&mut self) {
        let gaps = std::mem::take(&mut self.gaps);
        let mut changes = std::mem::take(&mut self.changes);
        let (mut removed, mut inserted) = (String::new(), String::new());
        for gap in &gaps {
            self.place(gap);
            removed.clear();
            inserted.clear();
            self.source.copy(gap.start as usize, gap.end as usize, &mut removed);
            gap.write(self, &mut inserted);
            changes.push(gap.start as usize, &removed, &inserted);
        }
        self.changes = changes;
    }

    /// Moves the ends of selections up to the end of `gap`.
    fn place(&mut self, gap: &Gap) {
        let (start, end, width) = (gap.start as usize, gap.end as usize, gap.width(self));
        while let Some(&(at, starts)) = self.places.get(self.placed)
            && at <= end
        {
            // In the blanks at the end of a line it stays with the text before them, else with the text after them.
            let before = at < start
                || (at == start && !(starts && at == end))
                || (at < end && (start..at).all(|i| self.source.byte(i) != b'\n'));
            let place = if before { at.min(start) } else { start + width };
            self.places[self.placed].0 = place + self.added - self.removed;
            self.placed += 1;
        }
        self.added += width;
        self.removed += end - start;
    }

    /// The step that indents the text at `end` to `level`.
    fn step_before(&mut self, end: usize, level: usize) -> Option<String> {
        let blank = if self.source.byte(end.checked_sub(1)?) == b'\t' { b'\t' } else { b' ' };
        let width = (0..end).rev().take(level * 8).take_while(|&i| self.source.byte(i) == blank).count();
        let step = width / level;
        (step > 0).then(|| if blank == b'\t' { "\t".to_owned() } else { " ".repeat(step) })
    }

    fn is(&mut self, start: usize, end: usize, want: Want) -> bool {
        let (breaks, level) = match want {
            Want::Nothing => return start == end,
            Want::Space => return end - start == 1 && self.source.byte(start) == b' ',
            Want::Break(breaks, level) => (breaks, level),
        };
        let mut at = start;
        for _ in 0..breaks {
            at += usize::from(self.source.byte(at) == b'\r');
            if self.source.byte(at) != b'\n' {
                return false;
            }
            at += 1;
        }
        let unit = self.unit.as_bytes();
        end >= at && end - at == level * unit.len() && (at..end).all(|i| self.source.byte(i) == unit[0])
    }

    /// The end of the blanks at `at` and the line breaks in them.
    fn skip_blanks(&mut self, mut at: usize) -> (usize, usize) {
        let mut breaks = 0;
        loop {
            match self.source.byte(at) {
                b'\n' => breaks += 1,
                b' ' | b'\t' | b'\r' => {}
                _ => return (at, breaks),
            }
            at += 1;
        }
    }

    /// The end of the first `mark` at or after `at`.
    fn after(&mut self, mut at: usize, mark: &str) -> Option<usize> {
        while at < self.source.len() {
            if self.source.starts_with(at, mark) {
                return Some(at + mark.len());
            }
            at += 1;
        }
        None
    }

    /// The end of the line at `at`, before its break.
    fn line_end(&mut self, at: usize) -> usize {
        self.source.line(at).0
    }

    /// The blanks at the end of the text: one line break, or none when the text did not end in one.
    fn finish(&mut self, start: usize) -> Result<(), Fault> {
        let end = self.source.len();
        let broken = end > 0 && self.source.byte(end - 1) == b'\n';
        self.gap(start, end, if broken { Want::Break(1, 0) } else { Want::Nothing })
    }
}

/// What the last token or comment was, for the blanks after it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    /// The start of the text.
    Start,
    /// An opening bracket or tag.
    Open,
    Token,
    /// A comment that ends with its line.
    LineComment,
    /// Another comment, with a line of its own up to it.
    OwnComment,
    Comment,
}

/// What belongs before a comment that stands `breaks` line breaks after `last`.
fn before_comment(last: Last, breaks: usize, level: usize) -> Want {
    match last {
        Last::Start => Want::Nothing,
        _ if breaks == 0 => Want::Space,
        _ => line(last, breaks, level),
    }
}

/// A new line that keeps one empty line, except after an opening bracket.
fn line(last: Last, breaks: usize, level: usize) -> Want {
    match last {
        Last::Start => Want::Nothing,
        Last::Open => Want::Break(1, level),
        _ => Want::Break(breaks.clamp(1, 2), level),
    }
}

/// What a comment is for the blanks after it.
fn comment_after(last: Last, breaks: usize, ends_line: bool) -> Last {
    if ends_line {
        Last::LineComment
    } else if breaks > 0 || matches!(last, Last::Start | Last::OwnComment) {
        Last::OwnComment
    } else {
        Last::Comment
    }
}

type Formatter = fn(&mut Layout) -> Result<(), Fault>;

fn formatter(language: &str) -> Option<Formatter> {
    match language {
        "JSON" => Some(json::format),
        "XML" => Some(xml::format),
        "CSS" => Some(css::format_css),
        "SCSS" => Some(css::format_scss),
        _ => None,
    }
}

/// Whether [`Document::format`] lays out this language.
pub fn has_formatter(language: &str) -> bool {
    formatter(language).is_some()
}

impl Document {
    /// Reformats the text as one undo step; the cursors stay on their text. The error says on which line the text does
    /// not follow its language, or that it would grow by more than `room` bytes.
    pub fn format(&mut self, language: &str, room: usize, now_ms: u64) -> Result<Vec<LineEdit>, String> {
        let formatter = formatter(language).ok_or_else(|| format!("there is no formatter for {language}"))?;
        if u32::try_from(self.text().len()).is_err() {
            return Err("this file is too large to format".to_owned());
        }
        let unit = self.indent_unit();
        let mut layout = self.layout(formatter, &unit, room, false)?;
        if layout.asked.gaps == 0 {
            return Ok(Vec::new());
        }
        // Lines that are left as they are may count for another step than the one that the rest is laid out by. A text
        // that is right by its own first step is formatted.
        if let Some((_, step)) = layout.step.take()
            && step != unit
            && self.layout(formatter, &step, room, true).is_ok_and(|other| other.asked.gaps == 0)
        {
            return Ok(Vec::new());
        }
        let Layout { changes, places, .. } = layout;
        if changes.outgrows(room) {
            return Err(TOO_LARGE.to_owned());
        }
        let ends = places.chunks(2).zip(self.selections()).map(|(pair, s)| {
            let (start, end) = (pair[0].0, pair[1].0);
            if s.head < s.anchor {
                Selection { anchor: end, head: start }
            } else {
                Selection { anchor: start, head: end }
            }
        });
        let after = ends.collect();
        Ok(self.change(changes, |_| after, now_ms))
    }

    fn layout<'a>(
        &'a self,
        formatter: Formatter,
        unit: &'a str,
        room: usize,
        counts: bool,
    ) -> Result<Layout<'a>, String> {
        let mut layout = Layout {
            source: Reader::new(self.text()),
            unit,
            line_break: self.line_break(),
            gaps: Vec::new(),
            asked: Asked::default(),
            step: None,
            room,
            counts,
            settles: false,
            changes: Packed::default(),
            places: Vec::new(),
            placed: 0,
            added: 0,
            removed: 0,
        };
        if !counts {
            let ends =
                self.selections().iter().flat_map(|s| [(s.range().start, !s.is_empty()), (s.range().end, false)]);
            layout.places.extend(ends);
        }
        match formatter(&mut layout) {
            Ok(()) => {
                layout.settle();
                layout.changes.finish();
                let (added, removed) = (layout.added, layout.removed);
                layout.places[layout.placed..].iter_mut().for_each(|place| place.0 = place.0 + added - removed);
                Ok(layout)
            }
            Err(f) => Err(format!("line {}: {}", self.text().line_of(f.at.min(self.text().len())) + 1, f.what)),
        }
    }
}
