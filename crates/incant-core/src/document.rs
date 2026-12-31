//! An open file: its text, its cursors, and undo.

use crate::changes::bytes_of;
use crate::cluster;
use crate::config::{LineBreak, Style};
use crate::encoding::{Encoder, Encoding, UTF_8};
use crate::journey::{self, Ends, Journey};
use crate::lines::Place;
use crate::long_runs::LongRuns;
use crate::marks::{Mark, Moved};
use crate::motion::Goals;
use crate::opening::Newer;
use crate::packed::Packed;
use crate::reader::Reader;
use crate::sort::by_key;
use crate::text::{Text, count_breaks};
use crate::typing::follow;
use std::collections::VecDeque;
use std::ops::Range;

/// Bytes undo takes before it forgets the oldest steps. The last step is always kept.
pub const HISTORY_BYTES: usize = 8 * 1024 * 1024;
/// A step larger than this takes in no more typing, so that it can be forgotten.
const STEP_BYTES: usize = HISTORY_BYTES / 8;
/// Typing within this many milliseconds of the last keystroke is undone with it.
pub const TYPING_GROUP_MS: u64 = 1000;

/// Blanks a new line takes over at most, so that many cursors in a long run of blanks stay cheap.
const MAX_INDENT: usize = 1000;

const BOM: &str = "\u{FEFF}";

/// A stretch of text with the end that moves, the head, on either side. Empty when it is a plain cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn cursor(at: usize) -> Self {
        Self { anchor: at, head: at }
    }

    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}

/// `removed` line breaks after line `first` were replaced by `inserted` ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineEdit {
    pub first: usize,
    pub removed: usize,
    pub inserted: usize,
    /// Where in line `first` the edit starts, in bytes.
    pub column: usize,
    /// Where what was removed ended, in bytes of the last line it touched.
    pub old_end: usize,
    /// The same for what was inserted, with the line as it is up to the end of the edit.
    pub new_end: usize,
}

impl LineEdit {
    /// The edit that puts `new` in place of `old`, which is at `at` of `text`.
    pub(crate) fn new(text: &Text, at: usize, old: &str, new: &str) -> Self {
        let (line, start) = text.line_at(at);
        Self::at((line, at - start), old, new)
    }

    /// The same for what is at a line and a byte in it.
    pub(crate) fn at(place: (usize, usize), old: &str, new: &str) -> Self {
        let ((first, column), (last, old_end)) = (place, behind(place, old));
        let (last_new, new_end) = behind(place, new);
        Self { first, removed: last - first, inserted: last_new - first, column, old_end, new_end }
    }

    /// Where a place, a line and a byte in it, is after the edit. What was put in at the place is before it then.
    pub fn moved(&self, place: (usize, usize)) -> (usize, usize) {
        let (start, end) = ((self.first, self.column), (self.first + self.removed, self.old_end));
        if place < start || place == start && start < end {
            place
        } else if place < end {
            start
        } else {
            let column = if place.0 == end.0 { place.1 - self.old_end + self.new_end } else { place.1 };
            (place.0 - self.removed + self.inserted, column)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Character,
    Word,
    /// To the line's edge, or over the line break when already there.
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The first byte that is not valid UTF-8.
    NotUtf8(usize),
    /// The first zero byte, which text files do not hold.
    Binary(usize),
    /// The first byte that is no text in this encoding.
    NotIn(Encoding, usize),
    /// It would not be saved with the bytes it has, as this encoding has several for some characters.
    NotExact(Encoding),
    /// It is in no encoding that a text is likely to be in.
    NotText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinesError {
    /// The text has fewer lines.
    NotThere,
    TooLarge,
}

/// Names one state of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StateId(u64);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Typing,
    EraseBackward,
    EraseForward,
    Other,
}

/// Bytes read on either side of a cursor. Where they do not show what is asked, [`LongRuns`] do.
const REACH: usize = 1024;

/// Part of a line, kept while cursors near each other are read one after another.
#[derive(Default)]
pub(crate) struct Stretch {
    // Of the line it is in.
    number: usize,
    start: usize,
    text: String,
    // Whether the line starts and ends with it.
    starts: bool,
    ends: bool,
    read: bool,
    pub(crate) long: LongRuns,
}

pub(crate) struct Change {
    // Offset in the text before the whole transaction.
    pub(crate) at: usize,
    pub(crate) removed: String,
    pub(crate) inserted: String,
}

struct Transaction {
    // Ascending and apart from each other.
    changes: Vec<Change>,
    // Used in place of those for many changes, as of the whole text.
    packed: Packed,
    // Each change is what somebody asked for, and not what is left of a comparison: marks follow it to the letter.
    exact: bool,
    before: Cursors,
    after: Cursors,
}

/// The selections at one time, and which of them moved last.
#[derive(Clone, Default)]
struct Cursors {
    selections: Vec<Selection>,
    primary: usize,
}

impl Transaction {
    /// The changes it makes, or takes back, with their places in the text before that.
    fn moves(&self, forward: bool) -> impl Iterator<Item = Moved> {
        let own = self.changes.iter().map(|c| Moved::new(c.at, c.removed.len(), c.inserted.len()));
        let mut longer = 0isize;
        own.chain(self.packed.moves()).map(move |c| {
            if forward {
                return c;
            }
            let at = c.at.wrapping_add_signed(longer);
            longer += c.inserted as isize - c.removed as isize;
            Moved::new(at, c.inserted, c.removed)
        })
    }

    /// The memory it takes, about.
    fn bytes(&self) -> usize {
        let text: usize = self.changes.iter().map(|c| c.removed.len() + c.inserted.len()).sum();
        text + self.packed.bytes()
            + self.changes.len() * size_of::<Change>()
            + (self.before.selections.len() + self.after.selections.len()) * size_of::<Selection>()
            + size_of::<Self>()
    }

    /// Lets go of what a large one inserted, once that is in the text.
    fn pack(&mut self) {
        if self.packed.is_empty() && self.bytes() >= STEP_BYTES {
            self.packed = Packed::made(std::mem::take(&mut self.changes));
        }
    }

    /// Makes this and the transaction after it one, when each change types or erases on from the same one here.
    fn take_in(&mut self, next: &Transaction) -> bool {
        if self.changes.len() != next.changes.len() {
            return false;
        }
        let mut shift = 0isize;
        let mut places = Vec::with_capacity(self.changes.len());
        for (own, new) in self.changes.iter().zip(&next.changes) {
            // Where the new change is in the text before this transaction, past what this one inserted.
            let at = new.at.wrapping_add_signed(-shift);
            // Between a bracket and its partner typing goes on inside of what was inserted.
            let types = new.removed.is_empty() && at >= own.at && at - own.at <= own.inserted.len();
            let erases = own.inserted.is_empty()
                && new.inserted.is_empty()
                && (at == own.at || at + new.removed.len() == own.at);
            if !types && !erases {
                return false;
            }
            places.push(at);
            shift += own.inserted.len() as isize - own.removed.len() as isize;
        }
        for ((own, new), at) in self.changes.iter_mut().zip(&next.changes).zip(places) {
            if new.removed.is_empty() {
                own.inserted.insert_str(at - own.at, &new.inserted);
            }
            if at < own.at {
                own.removed.insert_str(0, &new.removed);
                own.at = at;
            } else {
                own.removed.push_str(&new.removed);
            }
        }
        self.after.clone_from(&next.after);
        true
    }
}

struct Step {
    transactions: Vec<Transaction>,
    kind: Kind,
    time_ms: u64,
    bytes: usize,
    state_before: StateId,
    state_after: StateId,
    // How the file is written before and after it, when it changes that.
    file: Option<[Form; 2]>,
}

impl Step {
    /// Whether more may join it. One that was packed is large, whatever is left of it.
    fn is_small(&self) -> bool {
        self.bytes < STEP_BYTES && self.transactions.last().is_none_or(|last| last.packed.is_empty())
    }
}

/// What a save writes, so that one that ends later can say it.
#[derive(Clone, Copy, Debug)]
pub struct SavePoint {
    state: StateId,
    // The encoding when the text has more than ASCII, so that the file shows it.
    shown: Option<Encoding>,
}

/// How a file writes its text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Form {
    encoding: Encoding,
    // Nobody chose the encoding, and the file never held more than ASCII, which does not show it.
    is_presumed: bool,
    has_mark: bool,
    // What most lines end with.
    line_break: &'static str,
}

impl Form {
    /// That of a text which has so many line breaks, `crlf` of them `\r\n`.
    pub(crate) fn of(encoding: Encoding, is_presumed: bool, has_mark: bool, crlf: usize, breaks: usize) -> Self {
        Self { encoding, is_presumed, has_mark, line_break: if crlf * 2 > breaks { "\r\n" } else { "\n" } }
    }

    /// Whether a text is the same bytes in both.
    fn writes_like(self, other: Self) -> bool {
        self == Self { is_presumed: self.is_presumed, ..other }
    }
}

/// The text of a file in UTF-8 without its byte order mark, and whether it has one.
pub(crate) fn as_text(bytes: &[u8]) -> Result<(&str, bool), OpenError> {
    let text = std::str::from_utf8(bytes).map_err(|e| OpenError::NotUtf8(e.valid_up_to()))?;
    if let Some(at) = bytes.iter().position(|&b| b == 0) {
        return Err(OpenError::Binary(at));
    }
    let body = text.strip_prefix(BOM).unwrap_or(text);
    Ok((body, body.len() < text.len()))
}

pub struct Document {
    text: Text,
    form: Form,
    selections: Vec<Selection>,
    // The selection that moved last.
    primary: usize,
    // Where heads are at the end of a row and not at the start of the next one, which is the same place in the text,
    // ascending. A place and not a selection is at a side, so two that meet there never differ, and one that takes in
    // others keeps it. Whatever sets the selections anew leaves none.
    row_ends: Vec<usize>,
    pub(crate) goals: Goals,
    // The selections were words at plain cursors, and those added since, so more are looked for as whole words.
    pub(crate) whole_words: bool,
    // What the project says, which goes before what the text shows.
    pub(crate) style: Style,
    // Opening marks and the closing ones typing added for them, ascending, while a cursor is between the two.
    pub(crate) pairs: Vec<(usize, usize)>,
    pub(crate) marks: Vec<Mark>,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    history_bytes: usize,
    group_open: bool,
    state: StateId,
    next_state: u64,
    saved: StateId,
}

impl Document {
    /// Opens the bytes of a file. Every byte is kept: a byte order mark and mixed line breaks are saved as they were.
    pub fn open(bytes: &[u8]) -> Result<Self, OpenError> {
        let (body, has_mark) = as_text(bytes)?;
        let (text, crlf) = (Text::new(body), body.matches("\r\n").count());
        let form = Form::of(UTF_8, false, has_mark, crlf, text.line_count() - 1);
        Ok(Self::of(text, form))
    }

    pub(crate) fn of(text: Text, form: Form) -> Self {
        Self {
            text,
            form,
            selections: vec![Selection::cursor(0)],
            primary: 0,
            row_ends: Vec::new(),
            goals: Goals::default(),
            whole_words: false,
            style: Style::default(),
            pairs: Vec::new(),
            marks: Vec::new(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            history_bytes: 0,
            group_open: false,
            state: StateId(0),
            next_state: 1,
            saved: StateId(0),
        }
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The pieces of the text as a file in UTF-8 holds it, in order. A mark is among them when the file has one there.
    pub fn file_pieces(&self) -> impl Iterator<Item = &str> {
        (self.form.has_mark && self.form.encoding == UTF_8).then_some(BOM).into_iter().chain(self.text.chunks())
    }

    /// Whether the file can be written in its encoding; else where the first character is that it lacks.
    pub fn check(&self, encoder: &Encoder) -> Result<(), usize> {
        let mut start = 0;
        for chunk in self.text.chunks() {
            encoder.check(chunk).map_err(|at| start + at)?;
            start += chunk.len();
        }
        Ok(())
    }

    /// Puts the bytes of the file, or of its text in another encoding, from a piece on behind `out`, until there are
    /// `most` or a few more. Says which piece is next, when there is one. The error is a place in that piece that holds
    /// a character the encoding lacks, which [`Self::check`] finds before anything is written.
    pub fn write(
        &self,
        encoder: &Encoder,
        mut piece: usize,
        most: usize,
        out: &mut Vec<u8>,
    ) -> Result<Option<usize>, usize> {
        if piece == 0 && self.form.has_mark && self.form.encoding == encoder.encoding() {
            out.extend_from_slice(encoder.encoding().mark());
        }
        while let Some(chunk) = self.text.chunk(piece) {
            encoder.push(chunk, out)?;
            piece += 1;
            if out.len() >= most {
                break;
            }
        }
        Ok(self.text.chunk(piece).map(|_| piece))
    }

    pub fn encoding(&self) -> Encoding {
        self.form.encoding
    }

    /// The encoding that the file is read in again; none when it is found anew, as for a file that is opened.
    pub fn settled_encoding(&self) -> Option<Encoding> {
        (!self.form.is_presumed).then_some(self.form.encoding)
    }

    /// The encoding is no longer only presumed, wherever undo and redo bring it back.
    fn settle_encoding(&mut self) {
        if !self.form.is_presumed {
            return;
        }
        self.form.is_presumed = false;
        let forms = self.undo.iter_mut().chain(&mut self.redo).filter_map(|step| step.file.as_mut()).flatten();
        forms.filter(|form| form.encoding == self.form.encoding).for_each(|form| form.is_presumed = false);
    }

    /// Writes the file in another encoding from now on, with or without a byte order mark, as one undo step. The error is
    /// where the first character is that the encoding lacks.
    pub fn set_encoding(&mut self, encoding: Encoding, has_mark: bool, now_ms: u64) -> Result<(), usize> {
        self.check(&Encoder::new(encoding))?;
        let has_mark = has_mark && !encoding.mark().is_empty();
        let form = Form { encoding, is_presumed: false, has_mark, ..self.form };
        if form.writes_like(self.form) {
            self.settle_encoding();
        } else {
            self.change_form(form, now_ms);
        }
        Ok(())
    }

    /// A step that changes how the file is written, and not the text.
    fn change_form(&mut self, form: Form, now_ms: u64) {
        let (changes, packed) = Default::default();
        let (before, after) = (self.cursors(), self.cursors());
        self.record(Transaction { changes, packed, exact: false, before, after }, Kind::Other, now_ms);
        self.note_form(form);
    }

    /// Says that the last step changes how the file is written.
    fn note_form(&mut self, form: Form) {
        if let Some(step) = self.undo.back_mut() {
            step.file = Some([self.form, form]);
        }
        self.form = form;
    }

    /// The line break most lines use, which new lines get.
    pub fn line_break(&self) -> &'static str {
        match self.style.line_break {
            Some(LineBreak::Lf) => "\n",
            Some(LineBreak::CrLf) => "\r\n",
            // A `\r` alone does not end a line here, so it cannot be put in as one that does.
            Some(LineBreak::Cr) | None => self.form.line_break,
        }
    }

    /// Takes over what a project says about its files. What it does not say goes by the text, as before.
    pub fn configure(&mut self, style: Style) {
        self.style = style;
    }

    /// Ascending, never touching. There is always at least one.
    pub fn selections(&self) -> &[Selection] {
        &self.selections
    }

    /// The index of the selection that moved last.
    pub fn primary(&self) -> usize {
        self.primary
    }

    /// The head of the selection that moved last.
    pub fn caret(&self) -> usize {
        self.selections[self.primary].head
    }

    /// Moves the cursors. Offsets go to the nearest character start, and selections that meet become one. The last one
    /// given is the caret's.
    pub fn select(&mut self, selections: &[Selection]) {
        self.place(selections.to_vec(), selections.len().saturating_sub(1));
    }

    /// The same, with the heads of some, by their numbers, at the ends of rows. It holds until the selections are set
    /// again, and counts only while a row ends there. Heads at one place are at the same side of it: the caret's says
    /// which, and without it they are at the end when one of them is.
    pub fn select_at_row_ends(&mut self, selections: &[Selection], at_ends: &[usize]) {
        self.place_at_row_ends(selections.to_vec(), at_ends, selections.len().saturating_sub(1));
    }

    pub(crate) fn place_at_row_ends(&mut self, selections: Vec<Selection>, at_ends: &[usize], primary: usize) {
        let head = |i: usize| self.text.clamp(selections[i].head);
        let mut row_ends: Vec<_> = at_ends.iter().map(|&i| head(i)).collect();
        if !at_ends.is_empty() && !at_ends.contains(&primary) {
            let caret = head(primary);
            row_ends.retain(|&at| at != caret);
        }
        by_key(&mut row_ends, |&at| at as u64);
        row_ends.dedup();
        self.place(selections, primary);
        self.row_ends = row_ends;
    }

    /// The places at the ends of rows that heads were put at, ascending. A selection may have taken in such a head.
    pub(crate) fn row_ends(&self) -> &[usize] {
        &self.row_ends
    }

    pub fn is_at_row_end(&self, selection: usize) -> bool {
        self.row_ends.binary_search(&self.selections[selection].head).is_ok()
    }

    pub(crate) fn place(&mut self, mut selections: Vec<Selection>, primary: usize) {
        // One side after the other: the text goes from place to place, and many selections may cover the same long word.
        selections.iter_mut().for_each(|s| s.anchor = self.text.clamp(s.anchor));
        selections.iter_mut().for_each(|s| s.head = self.text.clamp(s.head));
        let before = std::mem::take(&mut self.selections);
        self.settle(selections, primary);
        follow(&mut self.pairs, std::iter::empty(), &self.selections);
        if before != self.selections {
            self.group_open = false;
        }
    }

    /// Takes selections in any order, and finds the one at `primary` again among those that are left.
    fn settle(&mut self, selections: Vec<Selection>, primary: usize) {
        let head = selections.get(primary).map_or(0, |s| s.head);
        self.selections = normalized(selections);
        self.row_ends.clear();
        self.whole_words = false;
        let holds = |s: &Selection| s.range().start <= head && head <= s.range().end;
        let same = self.selections.iter().position(|s| s.head == head);
        self.primary = same.or_else(|| self.selections.iter().position(holds)).unwrap_or(0);
    }

    fn cursors(&self) -> Cursors {
        Cursors { selections: self.selections.clone(), primary: self.primary }
    }

    fn put_back(&mut self, cursors: &Cursors) {
        self.selections.clone_from(&cursors.selections);
        self.primary = cursors.primary;
        self.row_ends.clear();
        self.whole_words = false;
    }

    /// The current state, to pass to [`Self::saved`] once it is written. Later edits start a new undo step.
    pub fn save_point(&mut self) -> SavePoint {
        self.group_open = false;
        let shows = self.form.is_presumed && !self.text.chunks().all(str::is_ascii);
        SavePoint { state: self.state, shown: shows.then_some(self.form.encoding) }
    }

    pub fn saved(&mut self, point: SavePoint) {
        self.saved = point.state;
        if point.shown == Some(self.form.encoding) {
            self.settle_encoding();
        }
    }

    pub(crate) fn state(&self) -> StateId {
        self.state
    }

    pub fn is_modified(&self) -> bool {
        self.state != self.saved
    }

    /// Types or pastes `text` at every cursor, over any selected text. Line breaks become the document's own.
    pub fn insert(&mut self, text: &str, now_ms: u64) -> Vec<LineEdit> {
        self.insert_within(text, usize::MAX, now_ms).unwrap_or_default()
    }

    /// The same, but nothing when the text would grow by more than `room`.
    pub fn insert_within(&mut self, text: &str, room: usize, now_ms: u64) -> Option<Vec<LineEdit>> {
        let text = self.with_line_breaks(text);
        // Before there is a copy for each cursor.
        if outgrows(self.selections.iter().map(|s| (s.range().len(), text.len())), room) {
            return None;
        }
        let one = !text.is_empty() && !text.contains('\n') && cluster::next(&text, 0) == text.len();
        let typing = one && self.selections.iter().all(|s| s.is_empty());
        let edits = self.selections.iter().map(|s| (s.range(), text.clone())).collect();
        Some(self.apply(edits, if typing { Kind::Typing } else { Kind::Other }, now_ms))
    }

    /// Breaks the line at every cursor and repeats the blanks the line starts with. Nothing when the text would grow by
    /// more than `room`.
    pub fn insert_line_break(&mut self, room: usize, now_ms: u64) -> Option<Vec<LineEdit>> {
        let edits = self.selections.iter().map(|s| {
            let range = s.range();
            let line = self.text.line_of(range.start);
            let start = self.text.line_start(line);
            let text = self.text.slice(start..self.text.clamp(range.start.min(start + MAX_INDENT)));
            let blanks = text.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
            (range, format!("{}{}", self.line_break(), &text[..blanks]))
        });
        let edits: Vec<_> = edits.collect();
        (!outgrow(&edits, room)).then(|| self.apply(edits, Kind::Other, now_ms))
    }

    /// Erases what is selected, or one unit before each plain cursor. A mark goes with the partner typing gave it.
    pub fn erase_backward(&mut self, unit: Unit, now_ms: u64) -> Vec<LineEdit> {
        let mut near = Stretch::default();
        self.erase(Kind::EraseBackward, now_ms, |doc, at| {
            let pair = unit == Unit::Character && at > 0 && doc.pairs.binary_search(&(at - 1, at)).is_ok();
            let mut start = doc.step_back(&mut near, at, unit);
            if unit == Unit::Character && at - start > 1 {
                // The end of it tells, up to 4 bytes for each of two letters or marks.
                let end = doc.text.slice(doc.text.clamp(at.saturating_sub(8)).max(start)..at);
                start = cluster::last_typed(&end).map_or(start, |last| at - last);
            }
            start..at + usize::from(pair)
        })
    }

    /// Erases what is selected, or one unit after each plain cursor.
    pub fn erase_forward(&mut self, unit: Unit, now_ms: u64) -> Vec<LineEdit> {
        let mut near = Stretch::default();
        self.erase(Kind::EraseForward, now_ms, |doc, at| at..doc.step_on(&mut near, at, unit))
    }

    /// Replaces several stretches of text as one undo step. They must be ascending and must not overlap.
    pub fn replace(&mut self, edits: Vec<(Range<usize>, String)>, now_ms: u64) -> Vec<LineEdit> {
        self.apply(edits, Kind::Other, now_ms)
    }

    /// Takes over what the file holds now, as one undo step, and counts as saved.
    pub(crate) fn take_over(&mut self, file: Newer, now_ms: u64) -> Vec<LineEdit> {
        let form = file.form;
        let mut changes = {
            let mut pieces = self.text.pieces(file.same);
            pieces.extend(file.rest.chunks());
            self.changes_to(&mut Reader::over(pieces), file.same, true)
        };
        drop(file);
        let mut lines = Vec::new();
        // A mark or a line break alone is a step, too: with that taken back, each step before it finds the file it was
        // made in.
        if !changes.is_empty() {
            changes.finish();
            lines = self.change(changes, true, now_ms);
            self.note_form(form);
        } else if !self.form.writes_like(form) {
            self.change_form(form, now_ms);
        } else if !form.is_presumed {
            self.settle_encoding();
        }
        self.group_open = false;
        self.saved = self.state;
        lines
    }

    /// Puts other text in place of whole lines, as one undo step. At least one must change. The selections go where most
    /// of their text went, as the marks do.
    fn exchange_lines(&mut self, edits: Vec<(Range<usize>, String)>, now_ms: u64) -> Vec<LineEdit> {
        let primary = self.primary;
        let moved = |(range, new): &(Range<usize>, String)| Moved::new(range.start, range.len(), new.len());
        let ends = Ends::new(&self.text, &self.selections, true, || edits.iter().map(moved));
        let lines = self.apply(edits, Kind::Other, now_ms);
        let transaction = self.undo.back().and_then(|step| step.transactions.last());
        let selections = transaction.map(|made| ends.end(&self.text, made.moves(true)));
        self.land(selections.unwrap_or_default(), primary, true);
        lines
    }

    /// Some lines with their breaks, counted as [`changes`] does; nothing when the text has fewer.
    pub fn lines(&self, lines: Range<usize>) -> Option<String> {
        self.range_of(lines).map(|range| self.text.slice(range))
    }

    /// How many bytes [`Document::lines`] gives.
    pub fn size_of(&self, lines: Range<usize>) -> Option<usize> {
        self.range_of(lines).map(|range| range.len())
    }

    fn range_of(&self, lines: Range<usize>) -> Option<Range<usize>> {
        let there = lines.start <= lines.end && lines.end <= self.text.line_count();
        there.then(|| bytes_of(&self.text, (lines.start, lines.end)))
    }

    /// Puts `new`, lines of another text, in place of some of this one, as one undo step. Either may be none. The lines
    /// get this document's break, also one that needs one now because another line follows. Selections and marks stay
    /// on their text. Says why when that cannot be done; the text may grow by `room` bytes.
    pub fn replace_lines(
        &mut self,
        lines: Range<usize>,
        new: &str,
        room: usize,
        now_ms: u64,
    ) -> Result<Vec<LineEdit>, LinesError> {
        let range = self.range_of(lines).ok_or(LinesError::NotThere)?;
        // A `\r` alone is part of its line.
        let mut new = new.replace("\r\n", "\n").replace('\n', self.line_break());
        if !new.is_empty() {
            if range.start == self.text.len() && !self.text.ends_with_break() {
                new.insert_str(0, self.line_break());
            }
            if range.end < self.text.len() && !new.ends_with('\n') {
                new.push_str(self.line_break());
            }
        }
        if new.len() > range.len().saturating_add(room) {
            return Err(LinesError::TooLarge);
        }
        if range.len() == new.len() && self.text.slice(range.clone()) == new {
            return Ok(Vec::new());
        }
        Ok(self.exchange_lines(vec![(range, new)], now_ms))
    }

    /// Whether the file starts with a byte order mark, which is not part of the text.
    pub fn has_byte_order_mark(&self) -> bool {
        self.form.has_mark
    }

    fn erase(&mut self, kind: Kind, now_ms: u64, mut reach: impl FnMut(&Self, usize) -> Range<usize>) -> Vec<LineEdit> {
        let plain = self.selections.iter().all(|s| s.is_empty());
        let mut edits: Vec<(Range<usize>, String)> = Vec::with_capacity(self.selections.len());
        for s in &self.selections {
            let mut range = if s.is_empty() { reach(self, s.head) } else { s.range() };
            // Two cursors in one word reach for the same text.
            if let Some((last, _)) = edits.last_mut() {
                range.start = range.start.max(last.end);
                range.end = range.end.max(range.start);
            }
            edits.push((range, String::new()));
        }
        self.apply(edits, if plain { kind } else { Kind::Other }, now_ms)
    }

    /// Where the unit before `at` starts.
    pub fn before(&self, at: usize, unit: Unit) -> usize {
        self.step_back(&mut Stretch::default(), at, unit)
    }

    /// `count` units forward or back from `at`.
    pub(crate) fn steps(&self, near: &mut Stretch, mut at: usize, forward: bool, unit: Unit, count: usize) -> usize {
        for _ in 0..count {
            let next = if forward { self.step_on(near, at, unit) } else { self.step_back(near, at, unit) };
            if next == at {
                break;
            }
            at = next;
        }
        at
    }

    /// Reads some of the line on either side of `at`.
    fn read_near(&self, near: &mut Stretch, at: usize) {
        let (number, first) = self.text.line_at(at);
        let mut from = at.saturating_sub(REACH).max(first);
        while !self.text.is_char_boundary(from) {
            from -= 1;
        }
        // What a joiner brings is told by that.
        if let Some((joiner, '\u{200D}')) = self.text.chars_before(from).next() {
            from = joiner;
        }
        let to = self.text.clamp(at.saturating_add(REACH)).max(at);
        (near.number, near.start, near.text) = (number, from, self.text.slice(from..to));
        let end = near.text[at - from..].find('\n').map(|end| at - from + end);
        if let Some(end) = end {
            near.text.truncate(end);
            near.text.truncate(near.text.strip_suffix('\r').map_or(end, str::len).max(at - from));
        }
        (near.starts, near.ends, near.read) = (from == first, end.is_some() || to == self.text.len(), true);
    }

    /// What `look` finds in the stretch of the line around `at`, given `at` in it; nothing when that goes on too far.
    pub(crate) fn look_near<T>(
        &self,
        near: &mut Stretch,
        at: usize,
        look: impl Fn(&Stretch, usize) -> Option<T>,
    ) -> Option<T> {
        if near.read
            && at >= near.start
            && at <= near.start + near.text.len()
            && let Some(found) = look(near, at - near.start)
        {
            return Some(found);
        }
        self.read_near(near, at);
        look(near, at - near.start)
    }

    fn step_back(&self, near: &mut Stretch, at: usize, unit: Unit) -> usize {
        if !near.long.knows(at, false, unit)
            && let Some(start) = self.near_start(near, at, unit)
        {
            return start;
        }
        match unit {
            Unit::Word => near.long.word_before(&self.text, at),
            _ => near.long.character_before(&self.text, at),
        }
    }

    /// Where the unit before `at` starts when that is near.
    fn near_start(&self, near: &mut Stretch, at: usize, unit: Unit) -> Option<usize> {
        self.look_near(near, at, |near, local| {
            if local == 0 && near.starts {
                return Some(if near.number == 0 { 0 } else { self.text.line_end(near.number - 1) });
            }
            let (start, sure) = match unit {
                Unit::Character => cluster::previous_in(&near.text, local),
                Unit::Word => {
                    let start = word_before(&near.text, local);
                    (start, start > 0)
                }
                Unit::Line => return Some(self.text.line_start(near.number)),
            };
            (sure || near.starts).then_some(near.start + start)
        })
    }

    /// Where the unit after `at` ends.
    pub fn after(&self, at: usize, unit: Unit) -> usize {
        self.step_on(&mut Stretch::default(), at, unit)
    }

    fn step_on(&self, near: &mut Stretch, at: usize, unit: Unit) -> usize {
        if !near.long.knows(at, true, unit)
            && let Some(end) = self.near_end(near, at, unit)
        {
            return end;
        }
        match unit {
            Unit::Word => near.long.word_after(&self.text, at),
            _ => near.long.character_after(&self.text, at),
        }
    }

    /// Where the unit after `at` ends when that is near.
    fn near_end(&self, near: &mut Stretch, at: usize, unit: Unit) -> Option<usize> {
        self.look_near(near, at, |near, local| {
            if local == near.text.len() {
                return near.ends.then(|| self.text.line_start(near.number + 1));
            }
            let end = match unit {
                Unit::Character => cluster::next(&near.text, local),
                Unit::Word => word_after(&near.text, local),
                Unit::Line => return Some(self.text.line_end(near.number)),
            };
            (end < near.text.len() || near.ends).then_some(near.start + end)
        })
    }

    /// `text` with the document's own line breaks.
    pub fn with_line_breaks(&self, text: &str) -> String {
        if !text.contains(['\n', '\r']) {
            return text.to_owned();
        }
        text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', self.line_break())
    }

    pub(crate) fn apply(&mut self, edits: Vec<(Range<usize>, String)>, kind: Kind, now_ms: u64) -> Vec<LineEdit> {
        let mut changes = Vec::with_capacity(edits.len());
        let mut after = Vec::with_capacity(edits.len());
        let (mut end, mut added, mut removed) = (0, 0, 0);
        for (range, inserted) in edits {
            assert!(range.start >= end && range.end >= range.start, "edits overlap or are out of order");
            end = range.end;
            added += inserted.len();
            after.push(Selection::cursor(range.start + added - removed));
            removed += range.len();
            let old = self.text.slice(range.clone());
            if old != inserted {
                changes.push(Change { at: range.start, removed: old, inserted });
            }
        }
        let before = self.cursors();
        self.settle(after, self.primary);
        let after = Cursors::default();
        let mut transaction = Transaction { changes, packed: Packed::default(), exact: false, before, after };
        follow(&mut self.pairs, transaction.moves(true), &self.selections);
        if transaction.changes.is_empty() {
            return Vec::new();
        }
        let lines = self.make(&mut transaction, true);
        // Erasing what stands between a `\r` and a `\n` makes one break of them.
        for s in &mut self.selections {
            *s = Selection { anchor: self.text.clamp(s.anchor), head: self.text.clamp(s.head) };
        }
        transaction.after = self.cursors();
        self.record(transaction, kind, now_ms);
        lines
    }

    /// Replaces text as one undo step and puts the selections, anchors and heads, at these places of the new text.
    pub(crate) fn edit_lines(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        after: Vec<(Place, Place)>,
        now_ms: u64,
    ) -> Vec<LineEdit> {
        if edits.is_empty() {
            return Vec::new();
        }
        let primary = self.primary;
        let lines = self.apply(edits, Kind::Other, now_ms);
        let at = |(line, column): Place| {
            if line >= self.text.line_count() {
                return self.text.len();
            }
            self.text.clamp((self.text.line_start(line) + column).min(self.text.line_end(line)))
        };
        let after = after.into_iter().map(|(anchor, head)| Selection { anchor: at(anchor), head: at(head) }).collect();
        // Two equal lines may trade places: the selections move, and there is no step to undo.
        self.land(after, primary, !lines.is_empty());
        lines
    }

    /// The same, and beside whole characters: the text around them may be another one now.
    pub(crate) fn land_on_characters(&mut self, mut selections: Vec<Selection>, primary: usize, changed: bool) {
        let mut reader = Reader::new(&self.text);
        for s in &mut selections {
            let mut edge = |at: usize| cluster::edge(&self.text, &mut reader, at, false);
            *s = Selection { anchor: edge(s.anchor), head: edge(s.head) };
        }
        self.land(selections, primary, changed);
    }

    /// Puts the selections where an edit wants them; when it `changed` the text, redoing it puts them there too.
    pub(crate) fn land(&mut self, mut selections: Vec<Selection>, primary: usize, changed: bool) {
        for s in &mut selections {
            *s = Selection { anchor: self.text.clamp(s.anchor), head: self.text.clamp(s.head) };
        }
        self.settle(selections, primary);
        let after = self.cursors();
        if changed && let Some(last) = self.undo.back_mut().and_then(|step| step.transactions.last_mut()) {
            last.after = after;
        }
    }

    /// A keystroke that moved the cursors and changed no text goes on with the typing before it.
    pub(crate) fn go_on_typing(&mut self, now_ms: u64) {
        let after = self.cursors();
        if let Some(step) = self.undo.back_mut()
            && step.kind == Kind::Typing
            && now_ms.saturating_sub(step.time_ms) <= TYPING_GROUP_MS
            && let Some(last) = step.transactions.last_mut()
        {
            step.time_ms = now_ms;
            last.after = after;
        }
    }

    /// Makes many changes as one undo step. `reorders` is whether lines may be in other places then.
    pub(crate) fn change(&mut self, packed: Packed, reorders: bool, now_ms: u64) -> Vec<LineEdit> {
        if packed.is_empty() {
            return Vec::new();
        }
        let before = self.cursors();
        let after = Cursors::default();
        let mut transaction = Transaction { changes: Vec::new(), packed, exact: false, before, after };
        let ends = Ends::new(&self.text, &self.selections, reorders, || transaction.moves(true));
        let lines = self.make(&mut transaction, true);
        self.settle(ends.end(&self.text, transaction.moves(true)), self.primary);
        self.pairs.clear();
        transaction.after = self.cursors();
        self.record(transaction, Kind::Other, now_ms);
        lines
    }

    /// Makes many changes as one undo step, of which each is meant as it is. `after` are the selections in the new text.
    pub(crate) fn change_exactly(&mut self, packed: Packed, after: Vec<Selection>, now_ms: u64) -> Vec<LineEdit> {
        if packed.is_empty() {
            return Vec::new();
        }
        let (packed, before) = (packed.tell_each(), self.cursors());
        let mut transaction =
            Transaction { changes: Vec::new(), packed, exact: true, before, after: Cursors::default() };
        let lines = self.make(&mut transaction, true);
        self.land_on_characters(after, self.primary, false);
        follow(&mut self.pairs, transaction.moves(true), &self.selections);
        transaction.after = self.cursors();
        self.record(transaction, Kind::Other, now_ms);
        lines
    }

    fn make(&mut self, transaction: &mut Transaction, forward: bool) -> Vec<LineEdit> {
        if self.marks.is_empty() {
            return run(&mut self.text, transaction, forward);
        }
        if transaction.exact {
            let lines = run(&mut self.text, transaction, forward);
            journey::follow(&self.text, &transaction.moves(forward).collect::<Vec<_>>(), &mut self.marks);
            return lines;
        }
        let journey = Journey::new(&self.text, transaction.moves(forward), &self.marks);
        let lines = run(&mut self.text, transaction, forward);
        journey.end(&self.text, transaction.moves(forward), &mut self.marks);
        lines
    }

    fn record(&mut self, mut transaction: Transaction, kind: Kind, now_ms: u64) {
        transaction.pack();
        let bytes = transaction.bytes();
        let state_before = self.state;
        self.state = StateId(self.next_state);
        self.next_state += 1;
        self.redo.clear();
        let joins = self.group_open && kind != Kind::Other;
        let recent = |step: &Step| now_ms.saturating_sub(step.time_ms) <= TYPING_GROUP_MS;
        match self.undo.back_mut() {
            Some(last) if joins && last.kind == kind && recent(last) && last.is_small() => {
                self.history_bytes -= last.bytes;
                if !last.transactions.last_mut().is_some_and(|own| own.take_in(&transaction)) {
                    last.transactions.push(transaction);
                }
                last.time_ms = now_ms;
                last.bytes = last.transactions.iter().map(Transaction::bytes).sum();
                last.state_after = self.state;
                self.history_bytes += last.bytes;
            }
            _ => {
                self.history_bytes += bytes;
                self.undo.push_back(Step {
                    transactions: vec![transaction],
                    kind,
                    time_ms: now_ms,
                    bytes,
                    state_before,
                    state_after: self.state,
                    file: None,
                });
            }
        }
        self.group_open = true;
        while self.history_bytes > HISTORY_BYTES && self.undo.len() > 1 {
            self.history_bytes -= self.undo.pop_front().map_or(0, |step| step.bytes);
        }
    }

    /// Takes back the last step; nothing when there is none.
    pub fn undo(&mut self) -> Vec<LineEdit> {
        let Some(mut step) = self.undo.pop_back() else { return Vec::new() };
        let mut lines = Vec::new();
        for transaction in step.transactions.iter_mut().rev() {
            lines.extend(self.make(transaction, false));
            self.put_back(&transaction.before);
        }
        self.state = step.state_before;
        if let Some([before, _]) = step.file {
            self.form = before;
        }
        self.history_bytes -= step.bytes;
        self.group_open = false;
        self.pairs.clear();
        self.redo.push(step);
        lines
    }

    /// Does the last undone step again; nothing when there is none.
    pub fn redo(&mut self) -> Vec<LineEdit> {
        let Some(mut step) = self.redo.pop() else { return Vec::new() };
        let mut lines = Vec::new();
        for transaction in &mut step.transactions {
            lines.extend(self.make(transaction, true));
            self.put_back(&transaction.after);
        }
        self.state = step.state_after;
        if let Some([_, after]) = step.file {
            self.form = after;
        }
        self.history_bytes += step.bytes;
        self.group_open = false;
        self.pairs.clear();
        self.undo.push_back(step);
        lines
    }
}

/// The place, a line and a byte in it, where a text ends that starts at one.
pub(crate) fn behind((line, column): (usize, usize), text: &str) -> (usize, usize) {
    match text.rfind('\n') {
        Some(last) => (line + count_breaks(text.as_bytes()), text.len() - last - 1),
        None => (line, column + text.len()),
    }
}

/// Whether edits make a text longer by more than `room`. Each is given as the bytes it removes and those it puts in.
pub(crate) fn outgrows(edits: impl Iterator<Item = (usize, usize)>, room: usize) -> bool {
    let sum = |all: (usize, usize), edit: (usize, usize)| (all.0.saturating_add(edit.0), all.1.saturating_add(edit.1));
    let (removed, inserted) = edits.fold((room, 0), sum);
    inserted > removed
}

/// The same for edits that are there already.
pub(crate) fn outgrow(edits: &[(Range<usize>, String)], room: usize) -> bool {
    outgrows(edits.iter().map(|(range, new)| (range.len(), new.len())), room)
}

/// Applies a transaction, or takes it back, from its last change to its first so that offsets stay right.
fn run(text: &mut Text, transaction: &mut Transaction, forward: bool) -> Vec<LineEdit> {
    if !transaction.packed.is_empty() {
        return transaction.packed.run(text, forward);
    }
    let mut shift = 0isize;
    let mut places = Vec::with_capacity(transaction.changes.len());
    for change in &transaction.changes {
        places.push(change.at.wrapping_add_signed(if forward { 0 } else { shift }));
        shift += change.inserted.len() as isize - change.removed.len() as isize;
    }
    let mut lines = Vec::with_capacity(places.len());
    for (change, at) in transaction.changes.iter().zip(places).rev() {
        let (old, new) =
            if forward { (&change.removed, &change.inserted) } else { (&change.inserted, &change.removed) };
        lines.push(LineEdit::new(text, at, old, new));
        text.replace(at..at + old.len(), new);
    }
    lines
}

fn normalized(mut selections: Vec<Selection>) -> Vec<Selection> {
    if selections.is_empty() {
        return vec![Selection::cursor(0)];
    }
    by_key(&mut selections, |s| (s.range().start as u64) << 32 | s.range().end as u64);
    let mut out: Vec<Selection> = Vec::with_capacity(selections.len());
    for s in selections {
        let range = s.range();
        match out.last_mut() {
            Some(last)
                if range.start < last.range().end
                    || (range.start == last.range().end && (s.is_empty() || last.is_empty())) =>
            {
                let joined = last.range().start..last.range().end.max(range.end);
                let backward = if last.is_empty() { s.head < s.anchor } else { last.head < last.anchor };
                *last = if backward {
                    Selection { anchor: joined.end, head: joined.start }
                } else {
                    Selection { anchor: joined.start, head: joined.end }
                };
            }
            _ => out.push(s),
        }
    }
    out
}

impl Stretch {
    /// What `find` finds around a place in it, a start and an end; nothing when it may go on outside.
    pub(crate) fn whole(&self, at: usize, find: impl Fn(&str, usize) -> (usize, usize)) -> Option<Range<usize>> {
        let (start, end) = find(&self.text, at);
        let whole = (start > 0 || self.starts) && (end < self.text.len() || self.ends);
        whole.then_some(self.start + start..self.start + end)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    Blank,
    Word,
    Mark,
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub(crate) fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Blank
    } else if is_word(c) {
        Class::Word
    } else {
        Class::Mark
    }
}

/// The class of the character before `at`, and where those of the same class before it start. Marks go with their
/// letter; they start `line` only when that is cut off.
pub(crate) fn run_before(line: &str, at: usize) -> (usize, Class) {
    let (mut start, mut kind) = (at, None);
    let mut chars = line[..at].char_indices().rev().peekable();
    while let Some((i, c)) = chars.next() {
        if cluster::joins(chars.peek().map(|&(_, before)| before), c) {
            start = if i == 0 { 0 } else { start };
            continue;
        }
        if *kind.get_or_insert(class(c)) != class(c) {
            break;
        }
        start = i;
    }
    (start, kind.unwrap_or(Class::Mark))
}

/// Where the characters of a class end that start at `at` or go on there.
pub(crate) fn run_after(line: &str, at: usize, kind: Class) -> usize {
    let mut before = line[..at].chars().next_back();
    let ends = |c: char| {
        let before = before.replace(c);
        class(c) != kind && !cluster::joins(before, c)
    };
    line[at..].find(ends).map_or(line.len(), |i| at + i)
}

fn word_before(line: &str, at: usize) -> usize {
    match run_before(line, at) {
        (start, Class::Blank) => run_before(line, start).0,
        (start, _) => start,
    }
}

fn word_after(line: &str, at: usize) -> usize {
    let Some(first) = line[at..].chars().next() else { return line.len() };
    let end = run_after(line, at, class(first));
    run_after(line, end, Class::Blank)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packed::MAX_TOLD;

    #[test]
    fn selections_land_on_whole_characters_of_the_text() {
        let mut doc = Document::open("aé".as_bytes()).unwrap();
        doc.land(vec![Selection { anchor: 2, head: 9 }], 0, false);
        assert_eq!(doc.selections(), [Selection { anchor: 1, head: 3 }]);
    }

    #[test]
    fn very_many_replacements_are_told_together() {
        for (count, told) in [(MAX_TOLD, MAX_TOLD..=MAX_TOLD), (MAX_TOLD + 1, 1..=MAX_TOLD / 100)] {
            let mut doc = Document::open(&b"a\n".repeat(count)).unwrap();
            let edits = doc.change_places("a", "b", (0..count).map(|i| i * 2).collect(), |_, _| false, 0, 0).unwrap();
            for edits in [edits, doc.undo(), doc.redo()] {
                assert!(told.contains(&edits.len()), "{} edits", edits.len());
            }
        }
    }

    /// Many changes are made a few at a time, and yet each is told as if it were made alone.
    #[test]
    fn changes_told_one_by_one_and_all_at_once_are_the_same() {
        let mut seed = 7u32;
        let mut below = |limit: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % limit
        };
        for _ in 0..500 {
            let pieces = ["a", "é", "\n", "\r\n", "\n\n", "words ", "a line\nand more\n"];
            let mut source = String::new();
            let mut changes: Vec<Change> = Vec::new();
            for _ in 0..below(40) {
                let kept = if below(9) == 0 { 300 } else { below(3) };
                (0..kept).for_each(|_| source.push_str(pieces[below(pieces.len())]));
                let mut some = |most: usize| (0..below(most)).map(|_| pieces[below(pieces.len())]).collect::<String>();
                let (at, removed, inserted) = (source.len(), some(3), some(if kept == 300 { 5000 } else { 4 }));
                source.push_str(&removed);
                changes.push(Change { at, removed, inserted });
            }
            source.push_str(pieces[below(pieces.len())]);
            let mut packed = Packed::default();
            changes.retain(|c| c.removed != c.inserted);
            for change in &changes {
                packed.put(change.at, &change.removed, |out| out.push_str(&change.inserted));
            }
            let mut packed = packed.tell_each();
            let (before, after) = (Cursors::default(), Cursors::default());
            let mut each = Transaction { changes, packed: Packed::default(), exact: false, before, after };
            let mut texts = [(); 2].map(|()| Text::new(&source));
            for forward in [true, false, true, false] {
                let alone = run(&mut texts[0], &mut each, forward);
                assert_eq!(packed.run(&mut texts[1], forward), alone);
                assert_eq!(texts[0].slice(0..texts[0].len()), texts[1].slice(0..texts[1].len()));
            }
        }
    }
}
