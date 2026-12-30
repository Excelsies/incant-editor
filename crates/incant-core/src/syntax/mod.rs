//! Coloring: what each stretch of a line is, kept up to date as the text changes.

mod documents;
mod elements;
mod headers;
mod languages;
mod lexer;
mod literals;
mod scripts;

pub use headers::JUDGED;
pub use languages::{Comment as BlockComment, Grammar, Language, Shape, all as languages, fenced, for_fence, for_file};
pub use lexer::{Lexer, State};
pub use scripts::{for_content, is_header};

use crate::document::LineEdit;
use crate::text::{Text, floor_char_boundary};

/// Bytes of a line that decide how the next line starts. What a longer line opens after them is not seen, so that a
/// keystroke in a file on one line does not read all of it.
const LONG_LINE: usize = 100_000;
/// Bytes that count as one line of work.
const ORDINARY_LINE: usize = 100;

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
    // Every line starts alike in a language without colors, so nothing is kept for one.
    is_plain: bool,
}

impl Highlighter {
    pub fn new(language: &'static Language, text: &Text) -> Self {
        let is_plain = std::ptr::eq(language, for_file(""));
        let states = if is_plain { Vec::new() } else { vec![State::default(); text.line_count()] };
        Self { lexer: Lexer::new(language), states, known: 1, old: 0..0, is_plain }
    }

    pub fn language(&self) -> &'static Language {
        self.lexer.language()
    }

    /// Follows the edits of a change, in the order it returned them, with the text already changed.
    pub fn edited(&mut self, edits: &[LineEdit]) {
        if self.is_plain {
            return;
        }
        // Edits come from the last line to the first, once for each undone or repeated change. Those that lie apart
        // hold in the list as it is before all of them.
        for run in edits.chunk_by(|below, above| above.first + above.removed <= below.first) {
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

    fn follow(&mut self, edit: LineEdit) {
        let next = edit.first + 1;
        let moved = |line: usize| line.max(next + edit.removed) - edit.removed + edit.inserted;
        // While older lines wait past `known`, only those stay old: what was read since does not lead up to them.
        let waiting = self.old.end > self.known;
        let old = if waiting { self.old.start.max(self.known)..self.old.end } else { 0..self.known };
        if old.end > next {
            self.old = moved(old.start.max(next))..moved(old.end);
        }
        self.known = self.known.min(next);
    }

    /// Reads up to `lines` more lines of ordinary length, or fewer long ones; true when every line is known.
    pub fn advance(&mut self, text: &Text, lines: usize) -> bool {
        if self.is_plain {
            return true;
        }
        let count = self.states.len();
        debug_assert_eq!(count, text.line_count());
        if self.known >= count {
            return true;
        }
        let mut reader = text.lines_from(self.known - 1);
        let mut line = String::new();
        let mut read = 0;
        while read < lines {
            reader.next_start(&mut line, LONG_LINE);
            line.truncate(floor_char_boundary(&line, LONG_LINE));
            read += 1 + line.len() / ORDINARY_LINE;
            let next = self.lexer.skim(&line, self.states[self.known - 1]);
            let same = self.old.contains(&self.known) && self.states[self.known] == next;
            self.states[self.known] = next;
            self.known += 1;
            if same {
                self.known = self.old.end;
                if self.known < count {
                    reader = text.lines_from(self.known - 1);
                }
            }
            if self.known >= count {
                return true;
            }
        }
        false
    }

    /// Whether the start of `line` is known. Tokens of other lines are a guess until [`Self::advance`] reaches them.
    pub fn is_known(&self, line: usize) -> bool {
        self.is_plain || line < self.known
    }

    /// How `line` starts; a guess for lines that are not known.
    pub fn start(&self, line: usize) -> State {
        if self.is_plain { State::default() } else { self.states[line] }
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
        self.lexer.line(text, self.start(line), out);
    }
}
