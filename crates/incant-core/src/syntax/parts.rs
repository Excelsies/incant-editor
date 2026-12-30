//! Long lines are read in parts. At places in them everything is kept that the lexer goes by there, so that it can read
//! on from the nearest one instead of the start of the line, and gives the same tokens.

use super::lexer::{Lexer, Sink, State};
use super::{Kind, ORDINARY_LINE, PART, Token};
use std::ops::Range;

/// About how far places lie apart, in bytes. A line that is no longer has none, and is read at once.
pub(crate) const LONG_LINE: usize = 8 * 1024;

/// A place between two tokens where reading can go on.
#[derive(Clone, Copy)]
struct Place {
    at: u32,
    looked: u32,
    deep: Option<u32>,
    items: Items,
    state: State,
    around: Option<State>,
    after: State,
    previous: Option<(Kind, u8)>,
}

/// What a line of YAML goes by.
#[derive(Clone, Copy)]
pub(super) struct Items {
    /// Where the innermost list item or key of the line stands.
    pub(super) indent: usize,
    /// Brackets that are open on the line.
    pub(super) depth: usize,
    /// Whether a value may start.
    pub(super) value: bool,
    /// The last token is a text without quotes; the least indent of a line that it goes on in. At a line's start, the
    /// same of the text above.
    pub(super) goes_on: Option<u8>,
}

/// What a [`Sink`] knows of the parts of a line.
pub(super) struct Parts {
    // Where a place is due next, or the part ends.
    due: usize,
    stop: usize,
    // Places are kept.
    keeps: bool,
    paused: bool,
    places: Vec<Place>,
    /// The state of a document while code of another language in it is read.
    pub(super) around: Option<State>,
    /// How that code starts in the middle of a line.
    pub(super) inner: Option<State>,
    pub(super) items: Items,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            due: usize::MAX,
            stop: usize::MAX,
            keeps: false,
            paused: false,
            places: Vec::new(),
            around: None,
            inner: None,
            items: Items { indent: 0, depth: 0, value: true, goes_on: None },
        }
    }
}

impl Parts {
    /// Whether reading stopped before the end of the line, so that nothing that ends with it has ended.
    pub(super) fn is_paused(&self) -> bool {
        self.paused
    }

    /// Whether to go back to the loop that keeps places.
    pub(super) fn is_due(&self, at: usize) -> bool {
        at >= self.due
    }
}

impl Sink<'_> {
    /// Whether there is more to read at `at`, which is between two tokens.
    #[inline]
    pub(super) fn goes_on(&mut self, line: &[u8], at: usize, state: &State) -> bool {
        at < line.len() && (at < self.parts.due || self.keep(at, state))
    }

    #[cold]
    fn keep(&mut self, at: usize, state: &State) -> bool {
        self.parts.paused = at >= self.parts.stop;
        if self.parts.keeps {
            self.parts.places.push(Place {
                at: at as u32,
                looked: self.looked as u32,
                deep: self.deep.map(|at| at as u32),
                items: self.parts.items,
                state: *state,
                around: self.parts.around,
                after: self.after,
                previous: self.previous,
            });
            self.parts.due = self.parts.stop.min(at + LONG_LINE);
        }
        !self.parts.paused
    }
}

/// Where the next ones stand of what is looked for in front of many tokens.
#[derive(Default)]
pub(super) struct Near {
    pub(super) semicolon: Next,
    pub(super) brace: Next,
    pub(super) end_tag: Next,
    pub(super) quote: Next,
    pub(super) tick: Next,
}

/// Up to where none was found. Every range that is searched starts behind the one before it, and whether one is at a
/// place must not depend on the range.
#[derive(Default)]
pub(super) struct Next(usize);

impl Next {
    /// The first place in `range` where one is, or its end.
    pub(super) fn find(&mut self, range: Range<usize>, is_there: impl Fn(usize) -> bool) -> usize {
        self.0 = self.0.max(range.start);
        while self.0 < range.end && !is_there(self.0) {
            self.0 += 1;
        }
        self.0.min(range.end)
    }
}

/// A long line as far as it was read.
pub(super) struct Long {
    pub(super) line: usize,
    /// How it starts.
    pub(super) start: State,
    places: Vec<Place>,
    /// How the next line starts, once all of this one was read.
    pub(super) next: Option<State>,
}

impl Long {
    pub(super) fn new(line: usize, start: State) -> Self {
        Self { line, start, places: Vec::new(), next: None }
    }

    /// The bytes that were read.
    pub(super) fn known(&self) -> usize {
        if self.next.is_some() { usize::MAX } else { self.places.last().map_or(0, |place| place.at as usize) }
    }

    /// Reads on up to about `to`, or to the end of the line. Its tokens go into `out`.
    pub(super) fn read_to(&mut self, lexer: &Lexer, body: &str, to: usize, out: Option<&mut Vec<Token>>) {
        let mut sink = Sink::new(out);
        // Places do not lie closer to each other when little is read at once.
        (sink.parts.keeps, sink.parts.stop) = (true, to.next_multiple_of(LONG_LINE));
        let state = read_from(lexer, body, self.start, self.places.last(), &mut sink);
        self.places.append(&mut sink.parts.places);
        if !sink.parts.paused {
            self.next = Some(state);
            // Files may have many such lines.
            self.places.shrink_to_fit();
        }
    }

    /// Reads on for as long as `lines` of ordinary length take at least, or to the end. Gives how many it read.
    pub(super) fn go_on(&mut self, lexer: &Lexer, body: &str, lines: usize) -> usize {
        let mut read = 0;
        while self.next.is_none() && read < lines {
            let from = self.known();
            self.read_to(lexer, body, from + PART, None);
            read += (self.known().min(body.len()) - from).div_ceil(ORDINARY_LINE);
        }
        read
    }

    /// Puts the tokens from the last place before `range` to its end in `out`.
    pub(super) fn tokens(&self, lexer: &Lexer, body: &str, range: Range<usize>, out: &mut Vec<Token>) {
        let next = self.places.partition_point(|place| place.at as usize <= range.start);
        let mut sink = Sink::new(Some(out));
        (sink.parts.stop, sink.parts.due) = (range.end, range.end);
        read_from(lexer, body, self.start, next.checked_sub(1).map(|at| &self.places[at]), &mut sink);
    }
}

fn read_from(lexer: &Lexer, body: &str, start: State, place: Option<&Place>, sink: &mut Sink) -> State {
    let Some(place) = place else {
        sink.parts.due = sink.parts.stop.min(if sink.parts.keeps { LONG_LINE } else { usize::MAX });
        return lexer.read_document(body, start.as_read(), sink);
    };
    let at = place.at as usize;
    sink.parts.due = sink.parts.stop.min(if sink.parts.keeps { at + LONG_LINE } else { usize::MAX });
    sink.parts.items = place.items;
    sink.looked = place.looked as usize;
    sink.deep = place.deep.map(|at| at as usize);
    sink.after = place.after;
    sink.previous = place.previous;
    lexer.resume(body, at, place.state, place.around, sink)
}
