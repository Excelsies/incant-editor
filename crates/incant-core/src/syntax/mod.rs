//! Coloring: what each stretch of a line is, kept up to date as the text changes.

mod batch;
mod documents;
mod dollars;
mod elements;
mod headers;
mod languages;
mod lexer;
mod literals;
mod parts;
mod properties;
mod scripts;
mod spans;

pub use headers::JUDGED;
pub use languages::{Comment as BlockComment, Grammar, Language, Shape, all as languages, fenced, for_fence, for_file};
pub use lexer::{Lexer, State};
pub(crate) use literals::MAX_SQL_NAME;
pub use parts::LONG_LINE;
pub use scripts::{for_content, open_name};
pub(crate) use spans::is_columns;

use crate::document::LineEdit;
use crate::navigation::{SHOWN, are_names, behind_quotes, show_names};
use crate::text::{Text, floor_char_boundary};
use parts::Long;
use std::cell::OnceCell;
use std::ops::Range;

/// Bytes of a line that have colors and decide how the next line starts. What a longer line opens after them is not seen,
/// so that a keystroke in a file on one line does not read all of it.
pub const COLORED: usize = 1024 * 1024;
/// Bytes of a line that are read at once, so that other work comes in between.
const PART: usize = 50_000;
/// Bytes that count as one line of work.
const ORDINARY_LINE: usize = 100;
/// Bytes of a text without a language that are read in the time that one of code takes.
const PLAIN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Comment,
    String,
    Escape,
    Number,
    Keyword,
    Type,
    Function,
    Constant,
    Name,
    Property,
    Annotation,
    Directive,
    Operator,
    Punctuation,
}

/// A stretch of one line, in bytes from the line's start. Blanks belong to no token unless they are inside one, and
/// neither does the running text of a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: u32,
    pub end: u32,
    pub kind: Kind,
}

/// Remembers how each line begins (inside a comment, a string), so a line is read without the ones before it.
pub struct Highlighter {
    lexer: Lexer,
    // The state each line starts in. Lines from `known` on hold an earlier state, or none.
    states: Vec<State>,
    known: usize,
    // Lines in here, past the ones the last edits replaced, still hold the state they had before those edits.
    // Once a line read again starts as it did, all of them are right.
    old: std::ops::Range<usize>,
    // Every line starts alike in a language that opens nothing, so no starts are kept for one.
    is_plain: bool,
    // Emphasis, code and links go on over the ends of lines.
    has_spans: bool,
    // The long lines read so far, in order.
    long: Vec<Long>,
    // Whether texts in double quotes are names in its SQL, once somebody asked since the last edit.
    has_quoted_names: OnceCell<bool>,
}

impl Highlighter {
    pub fn new(language: &'static Language, text: &Text) -> Self {
        let is_plain = std::ptr::eq(language, for_file(""));
        let states = if is_plain { Vec::new() } else { vec![State::default(); text.line_count()] };
        let has_spans = language.grammar == Grammar::Markdown;
        let lexer = Lexer::new(language);
        let has_quoted_names = OnceCell::new();
        Self { lexer, states, known: 1, old: 0..0, is_plain, has_spans, long: Vec::new(), has_quoted_names }
    }

    /// Whether texts in double quotes are names in the SQL of the document, and not strings.
    pub(crate) fn has_quoted_names(&self, text: &Text) -> bool {
        let read = || are_names(&text.slice(0..text.clamp(SHOWN)), &self.lexer);
        *self.has_quoted_names.get_or_init(read)
    }

    /// The language of the document. Code inside it may be of another one.
    pub fn language(&self) -> &'static Language {
        self.lexer.language()
    }

    /// Follows the edits of a change, in the order it returned them, with the text already changed.
    pub fn edited(&mut self, edits: &[LineEdit]) {
        self.move_long(edits);
        self.has_quoted_names.take();
        if self.is_plain {
            return;
        }
        // Edits come from the last line to the first, once for each undone or repeated change. Those that lie apart
        // hold in the list as it is before all of them.
        for run in edits.chunk_by(lie_apart) {
            run.iter().for_each(|edit| self.follow(*edit));
            // No line moves, so what was known stays as a guess.
            if run.iter().all(|edit| edit.removed == edit.inserted) {
                continue;
            }
            if let [edit] = run {
                let next = edit.first + 1;
                let state = self.states[edit.first];
                self.states.splice(next..next + edit.removed, std::iter::repeat_n(state, edit.inserted));
                continue;
            }
            // Many cursors would move the lines below each of them, so one pass makes a new list.
            let added: usize = run.iter().map(|edit| edit.inserted).sum();
            let mut states = Vec::with_capacity(self.states.len() + added);
            let mut from = 0;
            for edit in run.iter().rev() {
                states.extend_from_slice(&self.states[from..=edit.first]);
                states.extend(std::iter::repeat_n(self.states[edit.first], edit.inserted));
                from = edit.first + 1 + edit.removed;
            }
            states.extend_from_slice(&self.states[from..]);
            self.states = states;
        }
    }

    /// Keeps what is known of the long lines, but for what lies around an edit.
    fn move_long(&mut self, edits: &[LineEdit]) {
        for run in edits.chunk_by(lie_apart) {
            // Those from `left` on are above the line.
            let (mut left, mut added, mut removed) = (run.len(), 0, 0);
            self.long.retain_mut(|long| {
                while left > 0 && run[left - 1].first + run[left - 1].removed < long.line {
                    left -= 1;
                    (added, removed) = (added + run[left].inserted, removed + run[left].removed);
                }
                let on_line = run[..left].iter().rev().take_while(|edit| edit.first <= long.line).count();
                long.line = long.line + added - removed;
                run[left - on_line..left].iter().all(|edit| {
                    let is_within = edit.removed == 0 && edit.inserted == 0;
                    if is_within {
                        long.edited(edit.column, edit.old_end, edit.new_end);
                    }
                    is_within
                })
            });
        }
    }

    fn follow(&mut self, edit: LineEdit) {
        let next = edit.first + 1;
        let moved = |line: usize| line.max(next + edit.removed) - edit.removed + edit.inserted;
        // While older lines wait past `known`, only those stay old: what was read since does not lead up to them.
        let waiting = self.old.end > self.known;
        let old = if waiting { self.old.start.max(self.known)..self.old.end } else { 0..self.known };
        if old.end > next {
            self.old = moved(old.start.max(next))..moved(old.end);
        }
        // What a line opens goes by the lines below it, so some of those above are read again.
        let above = next.saturating_sub(if self.has_spans { spans::LINES } else { 0 }).max(1);
        if old.end <= next {
            self.old.end = self.old.end.min(above);
        }
        self.known = self.known.min(above);
    }

    /// Reads up to `lines` more lines of ordinary length, or fewer long ones; true when every line is known.
    pub fn advance(&mut self, text: &Text, lines: usize) -> bool {
        if !self.is_plain && self.known < self.states.len() {
            self.read_lines(text, lines);
        }
        self.is_plain || self.known >= self.states.len()
    }

    /// The same where some line is not known. Gives how many it read.
    fn read_lines(&mut self, text: &Text, lines: usize) -> usize {
        let count = self.states.len();
        debug_assert_eq!(count, text.line_count());
        let mut reader = text.lines_from(self.known - 1);
        let mut line = String::new();
        let mut read = 0;
        while read < lines && self.known < count {
            reader.next_start(&mut line, COLORED);
            line.truncate(floor_char_boundary(&line, COLORED));
            let state = self.states[self.known - 1];
            let next = if line.len() > LONG_LINE {
                let long = Self::long_line(&mut self.long, self.known - 1, state);
                read += 1 + long.go_on(&self.lexer, &line, lines - read);
                let Some(next) = long.next else { return read };
                if self.has_spans { Lexer::below_long(&line, state, next, &reader) } else { next }
            } else if self.has_spans {
                read += 1 + line.len() / ORDINARY_LINE;
                self.lexer.skim_with_spans(&line, state, self.known == 1, &reader)
            } else {
                read += 1 + line.len() / ORDINARY_LINE;
                self.lexer.skim(&line, state)
            };
            let same = self.old.contains(&self.known) && self.states[self.known] == next;
            self.states[self.known] = next;
            self.known += 1;
            if same {
                self.known = self.old.end;
                if self.known < count {
                    reader = text.lines_from(self.known - 1);
                }
            }
        }
        read
    }

    /// What is known of a long line that starts as `start`.
    fn long_line(all: &mut Vec<Long>, line: usize, start: State) -> &mut Long {
        let at = all.partition_point(|long| long.line < line);
        if all.get(at).is_none_or(|long| long.line != line) {
            all.insert(at, Long::new(line, start));
        } else if all[at].start != start {
            all[at] = Long::new(line, start);
        }
        &mut all[at]
    }

    /// Whether the start of `line` is known. Tokens of other lines are a guess until [`Self::advance`] reaches them.
    pub fn is_known(&self, line: usize) -> bool {
        // The start of the line below a mark says whether that opens something.
        self.is_plain || line + usize::from(self.has_spans) < self.known || self.known >= self.states.len()
    }

    /// How `line` starts; a guess for lines that are not known. It leaves out emphasis, code and links of Markdown that
    /// started above, which end by themselves and hold nothing back.
    pub fn start(&self, line: usize) -> State {
        if self.is_plain { State::default() } else { self.states[line].without_span() }
    }

    /// The same with all that started above.
    fn whole_start(&self, line: usize) -> State {
        if self.is_plain { State::default() } else { self.states[line] }
    }

    /// Whether `line`, whose text is `text`, is text of a Markdown document, and not code in it. What a color covers
    /// there is no name.
    pub(crate) fn is_text(&self, line: usize, text: &str) -> bool {
        self.lexer.is_text(text, self.start(line))
    }

    /// The language of what stands on `line`, whose text is `text`: that of the code there, or of the document.
    pub(crate) fn language_of(&self, line: usize, text: &str) -> &'static Language {
        self.lexer.language_of(text, self.start(line))
    }

    /// How many `>` in front of `line` are marks of the quotes around its code, at most.
    pub(crate) fn quotes(&self, line: usize) -> usize {
        self.lexer.quotes(self.start(line))
    }

    /// The language `line` starts in, which may be that of code inside a document, and what that leaves open there.
    /// Nothing when the engine does not know the language or how to write a line of it here.
    pub(crate) fn code_at(&self, line: usize) -> Option<(&'static Language, State)> {
        self.lexer.code_at(self.start(line))
    }

    /// Whether code inside the document that `line`, whose text is `text`, starts in ends on it.
    pub(crate) fn ends_code(&self, line: usize, text: &str) -> bool {
        self.lexer.ends_code(text, self.start(line))
    }

    /// Puts the tokens of a line that starts as `state` in `out` and returns how the next line starts.
    pub fn read(&self, text: &str, state: State, out: &mut Vec<Token>) -> State {
        self.lexer.line(text, state, out)
    }

    /// Puts the tokens of `line`, whose text is `text`, in `out`.
    pub fn tokens(&self, line: usize, text: &str, out: &mut Vec<Token>) {
        self.tokens_with_words(line, text, out);
    }

    /// The same, and whether a keyword in it may stand for a name.
    pub(crate) fn tokens_with_words(&self, line: usize, text: &str, out: &mut Vec<Token>) -> bool {
        if !self.has_spans {
            return self.lexer.line_with_words(text, self.start(line), out).1;
        }
        let goes_on = self.states.get(line + 1).and_then(State::span);
        self.lexer.line_with_spans(text, self.states[line], goes_on, out)
    }

    /// The same as a host shows them: a keyword that stands for a name has the kind of one, but not in a long line.
    pub fn colors(&self, line: usize, text: &str, out: &mut Vec<Token>) {
        if !self.tokens_with_words(line, text, out) || text.len() > LONG_LINE {
            return;
        }
        let is_code = self.language().grammar == Grammar::Code;
        let language = if is_code { self.language() } else { self.language_of(line, text) };
        show_names(language.name, text, behind_quotes(self.quotes(line), text, out));
    }

    /// Puts the colors of `line` that touch `range` in `out`, where the first and the last one may go on beyond it.
    /// `body` is the text of the line up to [`COLORED`] bytes. A long line is read on for that by `left` bytes at most,
    /// which are taken from it. Says whether these are the right ones: they may be a guess, or be missing.
    pub fn read_in(
        &mut self,
        line: usize,
        body: &str,
        range: Range<usize>,
        left: &mut usize,
        out: &mut Vec<Token>,
    ) -> bool {
        if body.len() <= LONG_LINE {
            self.colors(line, body, out);
            keep_in(range, out);
            return self.is_known(line);
        }
        out.clear();
        let start = self.whole_start(line);
        let long = Self::long_line(&mut self.long, line, start);
        let from = long.known();
        let to = range.end.min(body.len());
        if from < to {
            // Reading them once is enough when little is in front of them.
            let is_new = long.is_new() && (from..from + LONG_LINE).contains(&range.start);
            let cost = if self.is_plain { PLAIN } else { 1 };
            let most = left.saturating_mul(cost);
            let read = long.read_to(&self.lexer, body, to, most, is_new.then_some(&mut *out));
            *left -= read.div_ceil(cost).min(*left);
            if long.known() < to {
                out.clear();
                return false;
            }
            if is_new {
                keep_in(range, out);
                return self.is_plain || line < self.known;
            }
        }
        long.tokens(&self.lexer, body, range.clone(), true, out);
        keep_in(range, out);
        self.is_plain || line < self.known
    }

    /// The same without keeping what was read. Of a long line that is not known up to `range` nothing is read but a
    /// part.
    pub(crate) fn tokens_in(&self, line: usize, body: &str, range: Range<usize>, out: &mut Vec<Token>) -> bool {
        self.tokens_of(line, body, range, true, out)
    }

    /// The same if `body` were the text of the line, which it is in front of the last character in `range`.
    pub(crate) fn tokens_if(&self, line: usize, body: &str, range: Range<usize>, out: &mut Vec<Token>) -> bool {
        self.tokens_of(line, body, range, false, out)
    }

    fn tokens_of(&self, line: usize, body: &str, range: Range<usize>, is_own: bool, out: &mut Vec<Token>) -> bool {
        if body.len() <= LONG_LINE {
            self.tokens(line, body, out);
        } else {
            out.clear();
            let start = self.whole_start(line);
            let known = self.long.binary_search_by_key(&line, |long| long.line).ok().map(|at| &self.long[at]);
            let new = Long::new(line, start);
            let long = known.filter(|long| long.start == start).unwrap_or(&new);
            if range.end.min(body.len()) > long.known().saturating_add(PART) {
                return false;
            }
            long.tokens(&self.lexer, body, range.clone(), is_own, out);
        }
        keep_in(range, out);
        // Nothing of the line below goes into such a line.
        self.is_known(line) || body.len() > LONG_LINE && line < self.known
    }

    /// Where reading of the line starts for a token at `at`, and the language there. `body` is the text of the line.
    pub(crate) fn place_before(&self, line: usize, body: &str, at: usize) -> (usize, &'static Language) {
        let start = self.whole_start(line);
        let known = self.long.binary_search_by_key(&line, |long| long.line).ok().map(|at| &self.long[at]);
        let known = known.filter(|long| body.len() > LONG_LINE && long.start == start);
        let (at, state) = known.and_then(|long| long.place_before(at)).unwrap_or((0, self.start(line)));
        (at, self.lexer.language_of(body, state))
    }

    /// Reads the last line whose start is known to its end when it is a long one and not below `line`, by `left` bytes
    /// at most, which are taken from it. Gives whether it may do something for the unknown lines below `line`.
    pub fn finish_line(&mut self, text: &Text, line: usize, left: &mut usize) -> bool {
        let last = if self.is_plain { line } else { self.known - 1 };
        if last > line {
            return true;
        }
        let (start, end) = (text.line_start(last), text.line_end(last));
        if end - start <= LONG_LINE || *left == 0 {
            return false;
        }
        let lines = (end - start).min(COLORED).min(*left).div_ceil(ORDINARY_LINE);
        let used = |read: usize, left: usize| left.saturating_sub(read * ORDINARY_LINE);
        if !self.is_plain && self.known < self.states.len() {
            *left = used(self.read_lines(text, 1 + lines), *left);
            return true;
        }
        // Nothing below goes by it, so it is only read for what is asked about places in it.
        let state = self.whole_start(last);
        let long = Self::long_line(&mut self.long, last, state);
        if long.next.is_none() {
            let body = text.slice(start..text.clamp(end.min(start + COLORED)));
            *left = used(long.go_on(&self.lexer, &body, lines), *left);
        }
        true
    }
}

/// Whether an edit above another one leaves it at its place in the list of lines before both.
fn lie_apart(below: &LineEdit, above: &LineEdit) -> bool {
    above.first + above.removed <= below.first
}

/// Leaves the tokens that have a part in `range`, so none when it is empty.
fn keep_in(range: Range<usize>, tokens: &mut Vec<Token>) {
    if range.is_empty() {
        tokens.clear();
    }
    tokens.truncate(tokens.partition_point(|token| (token.start as usize) < range.end));
    let first = tokens.partition_point(|token| token.end as usize <= range.start);
    if first > 0 {
        tokens.drain(..first);
    }
}
