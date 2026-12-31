//! One lexer for every language described by a table.

use super::batch::BATCH;
use super::documents::{GOES_ON, after_character};
use super::languages::{Dialect, Grammar, Interpolation, Language, fenced};
use super::literals::{
    END, LOWEST, NEW_TICKS, POD, SQL_ESCAPED, TICKS, is_text, next_tick, opens_groovy, slash_escape,
};
use super::parts::{LOOK, Look, Near, Parts, ahead, before, near, up_to};
use super::properties::{PROPERTY, end_property};
use super::spans::Spans;
use super::{COLORED, Kind, Token, dollars, elements};
use crate::navigation::is_soft;
use crate::text::floor_char_boundary;
use std::sync::OnceLock;

pub(super) const DEPTH: usize = 6;

/// What a line leaves open for the next one: comments, strings, and code inside strings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    frames: [(u8, u8); DEPTH],
    len: u8,
}

// Frame tags; a smaller tag is an index into the language's quotes.
const COMMENT: u8 = 255; // value: nesting depth
pub(super) const CODE: u8 = 254; // value: open braces of code inside a string
const RAW: u8 = 253; // C++ raw string; value: a hash of its delimiter
const TAGGED: u8 = 248; // code between tags in markup; the numbers between are those of `documents.rs`
// The numbers from here down are those of `literals.rs`.
pub(super) const PARENS: u8 = 247; // code inside a string up to a round bracket; value: open ones
// Code in a string and the string itself in one frame, which leaves room for twice as many; value: open brackets. The
// tags hold the string's quote, whether it is one with a letter in front that takes code, and whether the code is round.
pub(super) const JOINED: u8 = 192;
/// The quotes that fit below the numbers of `dollars.rs`. No language has more. Those of `elements.rs` follow.
pub(super) const JOINED_QUOTES: u8 = 6;
/// Behind those of [`joined`].
pub(super) const AFTER_JOINED: u8 = JOINED + JOINED_QUOTES * 4;
pub(super) const WITH_CODE: u8 = 0x40;

/// Bytes a placeholder in a string may take.
const MAX_PLACEHOLDER: usize = 200;
/// Bytes that a raw string of C++ may have between its quote and its bracket, and one more.
const MAX_DELIMITER: usize = 17;

impl State {
    /// Something from an earlier line goes on: a comment, a string, a tag or a code block.
    pub fn is_open(&self) -> bool {
        self.top().is_some_and(|(tag, _)| !leads_code(tag))
    }

    pub fn in_comment(&self) -> bool {
        matches!(self.top(), Some((COMMENT | POD | END, _)))
    }

    /// It is in lines that go on up to one with a word on it, or in code between them.
    pub fn in_text(&self) -> bool {
        self.frames[..self.len as usize].iter().any(|frame| is_text(frame.0))
    }

    /// It is in a command between backticks, or in a string there.
    fn in_ticks(&self) -> bool {
        self.frames[..self.len as usize].iter().any(|frame| frame.0 == TICKS)
    }

    /// Goes back to the string that a command in backticks is in. They end it whatever is open there.
    fn close_ticks(&mut self) {
        while self.in_ticks() {
            self.pop();
        }
    }

    pub(super) fn depth(&self) -> usize {
        self.len as usize
    }

    pub(super) fn frame(&self, at: usize) -> (u8, u8) {
        self.frames[at]
    }

    /// The frames above the first `depth`.
    pub(super) fn above(&self, depth: usize) -> Self {
        let mut above = Self::default();
        for frame in self.frames.iter().take(self.len as usize).skip(depth) {
            above.push(frame.0, frame.1);
        }
        above
    }

    /// The first `depth` frames with those of `above` on them, as far as they fit.
    pub(super) fn with_above(&self, depth: usize, above: Self) -> Self {
        let mut all = Self::default();
        for frame in self.frames[..depth].iter().chain(&above.frames[..above.len as usize]) {
            all.push(frame.0, frame.1);
        }
        // An element leaves more room than the document around it takes.
        debug_assert!(all.top().and_then(elements::parted).is_none());
        all
    }

    pub(super) fn top(&self) -> Option<(u8, u8)> {
        self.len.checked_sub(1).map(|i| self.frames[i as usize])
    }

    pub(super) fn push(&mut self, tag: u8, value: u8) -> bool {
        let fits = (self.len as usize) < DEPTH;
        if fits {
            self.frames[self.len as usize] = (tag, value);
            self.len += 1;
        }
        fits
    }

    pub(super) fn pop(&mut self) {
        self.len -= 1;
        // Equal states must compare equal, so nothing stays behind.
        self.frames[self.len as usize] = (0, 0);
        self.part_top();
    }

    /// Makes two frames again of one that holds two, once it is on top.
    fn part_top(&mut self) {
        if let Some((outer, inner)) = self.top().and_then(elements::parted) {
            self.replace(outer.0, outer.1);
            self.push(inner.0, inner.1);
        }
    }

    /// What the two frames on top are in one, when both are code in elements.
    fn joined_elements(&self) -> Option<(u8, u8)> {
        let below = self.depth().checked_sub(2)?;
        elements::pair(self.frames[below], self.frames[below + 1])
    }

    /// Makes room for an element in the code on top.
    pub(super) fn join_elements(&mut self) {
        if let Some((tag, value)) = self.joined_elements() {
            self.len -= 1;
            self.frames[self.len as usize] = (0, 0);
            self.replace(tag, value);
        }
    }

    /// Whether `count` frames fit when an element opens in the code on top.
    pub(super) fn has_room_for_element(&self, count: usize) -> bool {
        self.depth() - usize::from(self.joined_elements().is_some()) + count <= DEPTH
    }

    /// Opens code inside the string on top. `outer` frames are in use before these.
    fn open_code(&mut self, round: bool, outer: usize) -> bool {
        let used = self.depth() + outer;
        match self.top() {
            // Without room for a string in the code, its quotes would open none.
            Some((quote, value)) if quote < JOINED_QUOTES && value & !WITH_CODE == 0 => {
                let fits = used < DEPTH;
                if fits {
                    let tag = JOINED + quote * 4 + (value >> 5) + u8::from(round);
                    self.frames[self.len as usize - 1] = (tag, 0);
                }
                fits
            }
            _ => used + 2 <= DEPTH && self.push(if round { PARENS } else { CODE }, 0),
        }
    }

    /// Whether the code on top ends with a round bracket, and how many brackets are open in it.
    fn code(&self) -> Option<(bool, u8)> {
        match self.top()? {
            (CODE, open) => Some((false, open)),
            (PARENS, open) => Some((true, open)),
            (tag, _) if elements::is_element(tag) => elements::braces(tag).map(|open| (false, open)),
            (tag, open) => joined(tag).map(|(_, _, round)| (round, open)),
        }
    }

    /// Whether a string that starts here is an argument of a macro that formats.
    fn formats(&self) -> bool {
        self.top() == Some((PARENS, 0))
    }

    /// Goes back to the string or element that the code on top is in.
    fn close_code(&mut self) {
        match self.top() {
            Some((tag, value)) if elements::is_element(tag) => self.replace(elements::around_code(tag), value),
            top => match top.and_then(|(tag, _)| joined(tag)) {
                Some((quote, value, _)) => self.replace(quote, value),
                None => self.pop(),
            },
        }
    }

    /// Changes how many brackets are open in the code on top.
    fn set_brackets(&mut self, open: u8) {
        match self.top() {
            Some((tag, value)) if elements::is_element(tag) => self.replace(elements::with_braces(tag, open), value),
            _ => self.set(open),
        }
    }

    pub(super) fn replace(&mut self, tag: u8, value: u8) {
        self.frames[self.len as usize - 1] = (tag, value);
    }

    pub(super) fn set(&mut self, value: u8) {
        self.frames[self.len as usize - 1].1 = value;
    }
}

/// Whether what follows a frame with this tag is read as code of its language, and nothing has to end it.
fn leads_code(tag: u8) -> bool {
    matches!(tag, TAGGED | BATCH | GOES_ON | PROPERTY) || dollars::is_code(tag)
}

/// The quote and the value of the string that a frame of both holds, and whether its code ends with a round bracket.
fn joined(tag: u8) -> Option<(u8, u8, bool)> {
    let parts = tag.checked_sub(JOINED).filter(|parts| *parts < JOINED_QUOTES * 4)?;
    Some((parts / 4, (parts & 2) << 5, parts & 1 != 0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    Other,
    Blank,
    Name,
    Digit,
}

pub struct Lexer {
    pub(super) language: &'static Language,
    // The languages this one may hold.
    pub(super) inner: Vec<Inner>,
    pub(super) classes: [Class; 256],
    // First bytes that may open a comment or a string.
    opens: [bool; 256],
    /// The place on a line says what a mark means.
    goes_by_place: bool,
    /// With whether a word is a name in some places.
    words: Vec<(&'static str, Kind, bool)>,
    // Where the hash of a word leads: its place in `words` and one, or zero for none.
    slots: Vec<u16>,
}

/// A language inside another. Its lexer is made when the first line needs it, as most documents hold few of them.
pub(super) struct Inner {
    pub(super) language: &'static Language,
    lexer: OnceLock<Box<Lexer>>,
}

impl Inner {
    fn new(language: &'static Language) -> Self {
        Self { language, lexer: OnceLock::new() }
    }

    pub(super) fn lexer(&self) -> &Lexer {
        self.lexer.get_or_init(|| Box::new(Lexer::new(self.language)))
    }
}

pub(super) fn hash(text: &[u8]) -> u32 {
    text.iter().fold(0x811C_9DC5, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// Where a word is looked for first, the same in any case. Most names are none, so only a few bytes are read.
fn slot_of(word: &[u8]) -> usize {
    let &[first, .., last] = word else { return word.first().map_or(0, |&b| usize::from(b | 0x20)) };
    let bytes = [first | 0x20, word[word.len() / 2] | 0x20, last | 0x20, word.len() as u8];
    (u32::from_le_bytes(bytes).wrapping_mul(0x9E37_79B1) >> 16) as usize
}

/// Tokens go here. Skimming keeps only the last one, which decides whether a slash divides.
pub(super) struct Sink<'a> {
    out: Option<&'a mut Vec<Token>>,
    // The last token that was not a comment: its kind and last byte.
    pub(super) previous: Option<(Kind, u8)>,
    // Texts announced on this line that start on the next one, the first of them first.
    pub(super) after: State,
    /// Frames of the document that the code stands in. With any, all lines of the code may be indented.
    pub(super) outer: usize,
    // Where code starts that is nested too deep to be read.
    pub(super) deep: Option<usize>,
    // Bytes in which a regular expression was looked for in vain, on top of those that cost nothing up to there.
    pub(super) looked: usize,
    pub(super) spans: Spans,
    pub(super) parts: Parts<'a>,
    pub(super) near: Near,
    /// Whether a keyword was read that may stand for a name.
    pub(super) has_soft: bool,
}

impl<'a> Sink<'a> {
    pub(super) fn new(out: Option<&'a mut Vec<Token>>) -> Self {
        Self {
            out,
            previous: None,
            after: State::default(),
            outer: 0,
            deep: None,
            looked: 0,
            spans: Spans::default(),
            parts: Parts::default(),
            near: Near::default(),
            has_soft: false,
        }
    }

    pub(super) fn is_after_dot(&self) -> bool {
        matches!(self.previous, Some((Kind::Operator, b'.')))
    }

    pub(super) fn add(&mut self, line: &[u8], start: usize, end: usize, kind: Kind) {
        if start == end {
            return;
        }
        if kind != Kind::Comment {
            self.previous = Some((kind, line[end - 1]));
        }
        if let Some(out) = &mut self.out {
            out.push(Token { start: start as u32, end: end as u32, kind });
        }
    }
}

impl Lexer {
    pub fn new(language: &'static Language) -> Self {
        let mut classes = [Class::Other; 256];
        for b in 0..=255u8 {
            classes[b as usize] = match b {
                b' ' | b'\t' | 0x0B | 0x0C | b'\r' => Class::Blank,
                b'0'..=b'9' => Class::Digit,
                // The first byte of any character but a Greek letter.
                0xC0.. if language.glyphs && !matches!(b, 0xCE | 0xCF) => Class::Other,
                b'a'..=b'z' | b'A'..=b'Z' | b'_' | 0x80.. => Class::Name,
                _ if language.name_marks.contains(b as char) => Class::Name,
                _ => Class::Other,
            };
        }
        let mut opens = [false; 256];
        let marks = language.line_comments.iter().copied().chain(language.block_comment.map(|c| c.open));
        // What opens a comment in a property file is a mark elsewhere on a line.
        let marks = marks.filter(|_| language.dialect != Dialect::Properties);
        for mark in marks.chain(language.quotes.iter().map(|q| q.open)) {
            opens[mark.as_bytes()[0] as usize] = true;
        }
        language.dialect.opens().iter().for_each(|&b| opens[b as usize] = true);
        let lists =
            [(language.keywords, Kind::Keyword), (language.types, Kind::Type), (language.constants, Kind::Constant)];
        let count = lists.iter().map(|(list, _)| list.split_ascii_whitespace().count()).sum();
        let mut words = Vec::with_capacity(count);
        let mut slots = vec![0u16; (count * 2).next_power_of_two()];
        for (list, kind) in lists {
            for text in list.split_ascii_whitespace() {
                let mut at = slot_of(text.as_bytes()) & (slots.len() - 1);
                while slots[at] != 0 {
                    at = (at + 1) & (slots.len() - 1);
                }
                words.push((text, kind, kind == Kind::Keyword && is_soft(language.name, text)));
                slots[at] = words.len() as u16;
            }
        }
        let inner = match language.grammar {
            Grammar::Markup if language.embeds => {
                ["js", "css"].iter().map(|word| Inner::new(super::for_file(&format!("a.{word}")))).collect()
            }
            Grammar::Markdown => fenced().map(Inner::new).collect(),
            _ => Vec::new(),
        };
        let goes_by_place = matches!(language.dialect, Dialect::Batch | Dialect::Properties);
        Self { language, inner, classes, opens, goes_by_place, words, slots }
    }

    pub fn language(&self) -> &'static Language {
        self.language
    }

    /// Puts the tokens of `line` in `out` and returns how the next line starts.
    pub fn line(&self, line: &str, state: State, out: &mut Vec<Token>) -> State {
        self.line_with_words(line, state, out).0
    }

    /// The same, and whether a keyword in it may stand for a name.
    pub(crate) fn line_with_words(&self, line: &str, state: State, out: &mut Vec<Token>) -> (State, bool) {
        out.clear();
        let mut sink = Sink::new(Some(out));
        let next = self.read_document(line, state, &mut sink);
        (next, sink.has_soft)
    }

    /// Only how the next line starts.
    pub fn skim(&self, line: &str, state: State) -> State {
        self.read_document(line, state, &mut Sink::new(None))
    }

    /// How the next line starts, by the start of a line that is very long, and whether a keyword in it may stand for a
    /// name; its tokens go into `out`.
    pub(crate) fn follow(&self, line: &str, state: State, out: Option<&mut Vec<Token>>) -> (State, bool) {
        let start = &line[..floor_char_boundary(line, COLORED)];
        match out {
            None => (self.skim(start, state), false),
            Some(out) => {
                let (next, has_soft) = self.line_with_words(line, state, out);
                (if start.len() < line.len() { self.skim(start, state) } else { next }, has_soft)
            }
        }
    }

    pub(super) fn word(&self, text: &str) -> Option<Kind> {
        self.known_word(text).map(|(_, kind, _)| kind)
    }

    /// The same of `text`, which is in `line` up to `end`, for `sink`, which notes whether it may stand for a name.
    pub(super) fn word_in(&self, text: &str, line: &[u8], end: usize, sink: &mut Sink) -> Option<Kind> {
        let (_, kind, is_soft) = self.known_word(text)?;
        sink.has_soft |= is_soft || self.language.dialect == Dialect::Script && may_be_member(line, end);
        Some(kind)
    }

    /// The word of the language that `text` is, as the language writes it, and whether it is a name in some places.
    #[inline(always)]
    pub(super) fn known_word(&self, text: &str) -> Option<(&'static str, Kind, bool)> {
        if self.words.is_empty() {
            return None;
        }
        let fold = self.language.ignores_case;
        let mut at = slot_of(text.as_bytes()) & (self.slots.len() - 1);
        while self.slots[at] != 0 {
            let (word, kind, is_soft) = self.words[self.slots[at] as usize - 1];
            if word == text || (fold && word.eq_ignore_ascii_case(text)) {
                return Some((word, kind, is_soft));
            }
            at = (at + 1) & (self.slots.len() - 1);
        }
        None
    }

    pub(super) fn class(&self, line: &[u8], at: usize) -> Class {
        line.get(at).map_or(Class::Blank, |&b| self.classes[b as usize])
    }

    pub(super) fn name_end(&self, line: &[u8], mut at: usize) -> usize {
        while at < line.len() && matches!(self.classes[line[at] as usize], Class::Name | Class::Digit) {
            at += 1;
        }
        at
    }

    /// Reads `text` from `at` to its end.
    pub(super) fn read_code(&self, text: &str, at: usize, mut state: State, sink: &mut Sink) -> State {
        let line = text.as_bytes();
        if self.language.dialect == Dialect::Sql {
            self.in_dollars(text, at, &mut state, sink);
        } else {
            self.read_on(text, at, &mut state, sink);
        }
        if let Some(from) = sink.deep.take() {
            self.show_names(line, from, sink);
        }
        if self.language.dialect == Dialect::Properties {
            end_property(line, &mut state);
        }
        // A string that may not span lines ends here, but not in the middle of its code.
        if state.top().is_some_and(|(tag, _)| self.ends_with_line(tag, line)) {
            state.pop();
        }
        // A line of a text is one of it whatever is open there, so that its end is seen. Terraform's own rule is not so.
        if self.language.dialect != Dialect::Terraform
            && let Some(text) = (0..state.len as usize).rfind(|&i| is_text(state.frames[i].0))
        {
            while state.len as usize > text + 1 {
                state.pop();
            }
        }
        while let Some((tag, value)) = sink.after.top() {
            sink.after.pop();
            state.push(tag, value);
        }
        state
    }

    /// The same without what the end of a line means.
    pub(super) fn read_on(&self, text: &str, mut at: usize, state: &mut State, sink: &mut Sink) {
        // Reading may have stopped in a command.
        if self.language.dialect == Dialect::Shell && state.in_ticks() {
            at = self.in_ticks(text, at, state, sink);
        }
        self.read_tokens(text, at, state, sink);
    }

    /// Reads up to the end of `text`, or as far as it may, and gives where that is.
    fn read_tokens(&self, text: &str, mut at: usize, state: &mut State, sink: &mut Sink) -> usize {
        let line = text.as_bytes();
        // Every pass moves `at` forward, or changes the state in a way that makes the next one do so.
        while sink.goes_on(line, at, state) {
            at = match state.top() {
                None if self.language.tagged => in_markup(line, at, state, sink),
                Some(NEW_TICKS) => {
                    state.set(NEW_TICKS.1 + 1);
                    self.in_ticks(text, at, state, sink)
                }
                Some((tag, value)) if !leads_code(tag) && tag != TICKS && state.code().is_none() => {
                    self.in_open(line, at, tag, value, state, sink)
                }
                top => {
                    let what = top.filter(|frame| frame.0 == dollars::EXPECTED).map(|frame| frame.1);
                    match what.and_then(|what| self.expect(text, at, what, state, sink)) {
                        Some(end) => end,
                        None => self.in_code(text, at, state, sink),
                    }
                }
            };
        }
        at
    }

    /// Reads on in a command between backticks, which ends at the next one whatever is open there.
    #[inline(never)]
    fn in_ticks(&self, text: &str, at: usize, state: &mut State, sink: &mut Sink) -> usize {
        let end = next_tick(text.as_bytes(), at, sink).unwrap_or(text.len());
        let at = self.read_tokens(&text[..end], at, state, sink);
        if at < end || end == text.len() {
            return at;
        }
        state.close_ticks();
        sink.add(text.as_bytes(), at, at + 1, Kind::Operator);
        at + 1
    }

    /// Reads on in the comment or string that is open.
    pub(super) fn in_open(
        &self,
        line: &[u8],
        at: usize,
        tag: u8,
        value: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        let from = sink.token_start(at);
        match tag {
            COMMENT => self.in_comment(line, from, at, value, state, sink),
            RAW => in_raw(line, from, at, value, state, sink),
            tag if elements::is_element(tag) => self.in_element(line, at, tag, value, state, sink),
            tag if is_text(tag) || (LOWEST..=PARENS).contains(&tag) => {
                self.in_literal(line, from, at, tag, value, state, sink)
            }
            _ => self.in_quote(line, from, at, tag, value, state, sink),
        }
    }

    fn ends_with_line(&self, tag: u8, line: &[u8]) -> bool {
        self.language.quotes.get(tag as usize).is_some_and(|quote| {
            let continues = quote.escape == Some(b'\\')
                && before(line, line.len()).last_run(|b| b == b'\\').is_some_and(|length| length % 2 == 1);
            !quote.multiline && !continues
        })
    }

    fn in_comment(
        &self,
        line: &[u8],
        from: usize,
        mut at: usize,
        mut depth: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        let Some(comment) = self.language.block_comment else {
            state.pop();
            return at;
        };
        let (close, open) = (comment.close.as_bytes()[0], comment.open.as_bytes()[0]);
        loop {
            at = sink.next_mark(line, at, |b| b == close || b == open);
            if at == line.len() {
                break;
            }
            if sink.leaves(from, at, Kind::Comment) {
                state.set(depth);
                return at;
            }
            let rest = &line[at..];
            if rest.starts_with(comment.close.as_bytes()) {
                at += comment.close.len();
                depth -= 1;
                if depth == 0 {
                    state.pop();
                    sink.add(line, from, at, Kind::Comment);
                    return at;
                }
            } else if comment.nests && rest.starts_with(comment.open.as_bytes()) {
                at += comment.open.len();
                depth = depth.saturating_add(1);
            } else {
                at += 1;
            }
        }
        state.set(depth);
        sink.add(line, from, at, Kind::Comment);
        at
    }

    #[allow(clippy::too_many_arguments)]
    fn in_quote(
        &self,
        line: &[u8],
        mut from: usize,
        mut at: usize,
        tag: u8,
        value: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        if tag == 0 && self.language.dialect == Dialect::CSharp {
            return self.in_raw_quotes(line, from, at, value, state, sink);
        }
        let quote = &self.language.quotes[tag as usize];
        let (raw, code, hashes) = (value & 0x80 != 0, value & 0x40 != 0, (value & 0x3F) as usize);
        let close = quote.close.as_bytes();
        let style = match quote.interpolation {
            Interpolation::Format if !code => Interpolation::None,
            _ if raw && !code => Interpolation::None,
            style => style,
        };
        let leads = style.leads();
        loop {
            // Most bytes of a string are none of the marks that mean something in it.
            at = sink.next_mark(line, at, |b| b == close[0] || Some(b) == quote.escape || leads.contains(&b));
            if at == line.len() {
                break;
            }
            // A slash may be the end of an escape that starts before it.
            if (line[at] != b'/' || close != b"/") && sink.leaves(from, at, Kind::String) {
                return at;
            }
            let rest = &line[at..];
            let is_code = style == Interpolation::Backslash && rest.starts_with(b"\\(");
            if !raw && Some(rest[0]) == quote.escape && hashes == 0 && !is_code {
                let mut end = (at + 2).min(line.len());
                while end < line.len() && line[end] & 0xC0 == 0x80 {
                    end += 1;
                }
                sink.add(line, from, at, Kind::String);
                sink.add(line, at, end, Kind::Escape);
                at = end;
                from = end;
            } else if raw && rest[0] == b'\\' && self.language.name == "Python" {
                // It keeps a quote behind it from ending the string, and both are text.
                at += if matches!(rest.get(1), Some(b'"' | b'\'' | b'\\')) { 2 } else { 1 };
            } else if rest.starts_with(close)
                && rest[close.len()..].iter().take(hashes).filter(|&&b| b == b'#').count() == hashes
            {
                if quote.doubles && rest[close.len()..].starts_with(close) {
                    at += close.len() * 2;
                    continue;
                }
                let escape = match close {
                    b"''" => nix_escape(line, from, at, sink),
                    b"/" => slash_escape(line, from, at, sink),
                    _ => None,
                };
                if let Some(end) = escape {
                    (at, from) = (end, end);
                    continue;
                }
                at += close.len() + hashes;
                if quote.more > 0 {
                    at += line[at..].iter().take(quote.more).take_while(|&&b| b == close[0]).count();
                }
                state.pop();
                sink.add(line, from, at, Kind::String);
                return at;
            } else if code && rest.starts_with(b"{{") {
                at += 2;
            } else if quote.open == "$/" && matches!(rest, [b'$', b'$' | b'/', ..]) {
                let end = at + if rest.starts_with(b"$/$") { 3 } else { 2 };
                sink.add(line, from, at, Kind::String);
                sink.add(line, at, end, Kind::Escape);
                (at, from) = (end, end);
            } else if let Some((end, opened)) = self.interpolated(style, code, line, from, at, state, sink) {
                if opened {
                    return end;
                }
                at = end;
                from = end;
            } else {
                at += 1;
            }
        }
        sink.add(line, from, at, Kind::String);
        at
    }

    /// Reads the name or the start of code at `at` in a string whose text before it starts at `from`. Gives where it
    /// ends, and whether code follows.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn interpolated(
        &self,
        style: Interpolation,
        code: bool,
        line: &[u8],
        from: usize,
        at: usize,
        state: &mut State,
        sink: &mut Sink,
    ) -> Option<(usize, bool)> {
        let rest = &line[at..];
        if let Some(open) = interpolation(style, code, rest) {
            let round = rest[open - 1] == b'(';
            if !state.open_code(round, sink.outer) {
                // As a part of this string, the quotes in it come in pairs.
                sink.deep.get_or_insert(at + open);
                sink.add(line, from, at + open, Kind::String);
                return Some((at + open, false));
            }
            sink.add(line, from, at, Kind::String);
            // The bracket is a token by itself, so that it finds its partner.
            let bracket = if round { at + 1 } else { at };
            sink.add(line, at, bracket, Kind::Operator);
            sink.add(line, bracket, at + open, Kind::Punctuation);
            return Some((at + open, true));
        }
        if style == Interpolation::Template && (rest.starts_with(b"$${") || rest.starts_with(b"%%{")) {
            sink.add(line, from, at, Kind::String);
            sink.add(line, at, at + 3, Kind::Escape);
            return Some((at + 3, false));
        }
        if style == Interpolation::Shell && rest[0] == b'`' {
            return self.open_ticks(line, from, at, state, sink);
        }
        if style == Interpolation::Format {
            return Some((self.placeholder(line, from, at, sink)?, false));
        }
        let names = matches!(
            style,
            Interpolation::Dollar | Interpolation::Names | Interpolation::Parens | Interpolation::Shell
        );
        if !names || rest[0] != b'$' {
            return None;
        }
        let mut end = self.variable_end(line, at + 1)?;
        // `$env:PATH`
        if self.language.dialect == Dialect::PowerShell && line.get(end) == Some(&b':') {
            end = self.variable_end(line, end + 1).unwrap_or(end);
        }
        // The dollar is part of the name in PHP.
        let name = at + usize::from(self.language.name != "PHP");
        sink.add(line, from, at, Kind::String);
        sink.add(line, at, name, Kind::Punctuation);
        sink.add(line, name, end, Kind::Name);
        if self.language.name == "PHP" {
            end = self.properties(line, at, end, sink);
        }
        while self.language.dialect == Dialect::Groovy
            && end < at + LOOK
            && line.get(end) == Some(&b'.')
            && let Some(next) = self.variable_end(line, end + 1)
        {
            sink.add(line, end, end + 1, Kind::Operator);
            sink.add(line, end + 1, next, Kind::Property);
            end = next;
        }
        Some((end, false))
    }

    /// Reads on behind the variable from `at` to `end` in a string of PHP: `$a->b`, and in braces also `{$a[$b]->c->d}`.
    /// Gives where the last name ends.
    fn properties(&self, line: &[u8], at: usize, end: usize, sink: &mut Sink) -> usize {
        let is_braced = at > 0 && line[at - 1] == b'{';
        let close = is_braced.then(|| closing_brace(line, end)).flatten();
        let last = close.unwrap_or(end + 1);
        let (mut plain, mut next) = (end, end);
        while next < last {
            let arrow =
                [&b"->"[..], b"?->"].iter().find(|arrow| line[next..].starts_with(arrow)).map_or(0, |a| a.len());
            let sign = if arrow == 0 && line.get(next) == Some(&b'$') { 1 } else { arrow };
            let Some(stop) = self.variable_end(line, next + sign).filter(|_| sign > 0) else {
                next += 1;
                continue;
            };
            sink.add(line, plain, next, Kind::String);
            if arrow == 0 {
                sink.add(line, next, stop, Kind::Name);
            } else {
                sink.add(line, next, next + arrow, Kind::Operator);
                let called = last > end + 1 && line.get(stop) == Some(&b'(');
                sink.add(line, next + arrow, stop, if called { Kind::Function } else { Kind::Property });
            }
            (plain, next) = (stop, stop);
        }
        plain
    }

    /// Reads the names in the braces at `at`, as in `{name:>width$}`; nothing when there are none.
    fn placeholder(&self, line: &[u8], from: usize, at: usize, sink: &mut Sink) -> Option<usize> {
        let end = closing_brace(line, at)?;
        let own = self.variable_end(line, at + 1).unwrap_or(at + 1);
        if !matches!(line[own + line[own..end].iter().take_while(|b| b.is_ascii_digit()).count()], b':' | b'}') {
            return None;
        }
        // What is not a name yet starts at `plain`.
        let (mut plain, mut next) = (at, own);
        let mut add = |start: usize, stop: usize| {
            if plain == at {
                sink.add(line, from, at, Kind::String);
            }
            sink.add(line, plain, start, Kind::Escape);
            let name = std::str::from_utf8(&line[start..stop]).unwrap_or_default();
            let word = self.word_in(name, line, stop, sink);
            sink.add(line, start, stop, word.or(self.capital(name)).unwrap_or(Kind::Name));
            plain = stop;
        };
        if own > at + 1 {
            add(at + 1, own);
        }
        while next < end {
            let stop = self.variable_end(line, next).unwrap_or(next);
            if stop > next && line[stop] == b'$' {
                add(next, stop);
            }
            next = stop.max(next + 1);
        }
        if plain == at {
            return None;
        }
        sink.add(line, plain, end + 1, Kind::Escape);
        Some(end + 1)
    }

    /// Whether the mark at `at`, behind a `!`, opens the arguments of a macro that formats.
    #[cold]
    fn is_format(&self, line: &[u8], at: usize) -> bool {
        if self.language.formats.is_empty() || line[at] != b'(' {
            return false;
        }
        before(line, at - 1).word().is_some_and(|word| self.language.formats.iter().any(|name| name.as_bytes() == word))
    }

    /// Makes a name of every word in strings and comments from `from` on. Code nested too deep to be read starts there,
    /// so that what they are is a guess, and somebody who looks for a name wants all of its places.
    fn show_names(&self, line: &[u8], from: usize, sink: &mut Sink) {
        let Some(out) = &mut sink.out else { return };
        let first = out.partition_point(|token| token.end as usize <= from);
        for token in out.split_off(first) {
            let (mut start, end) = (token.start as usize, token.end as usize);
            // A backtick that opens nothing is in the middle of a string.
            let mut at = start.max(from);
            while at < end && matches!(token.kind, Kind::String | Kind::Comment) {
                let next = self.name_end(line, at).min(end);
                if next == at {
                    at += 1 + usize::from(line[at] == b'\\' && line.get(at + 1).is_some_and(u8::is_ascii));
                    continue;
                }
                let word = std::str::from_utf8(&line[at..next]).ok().and_then(|word| self.word(word));
                if self.class(line, at) == Class::Name && word != Some(Kind::Keyword) {
                    if start < at {
                        out.push(Token { start: start as u32, end: at as u32, kind: token.kind });
                    }
                    out.push(Token { start: at as u32, end: next as u32, kind: Kind::Name });
                    start = next;
                }
                at = next;
            }
            if start < end {
                out.push(Token { start: start as u32, ..token });
            }
        }
    }

    /// Where the name at `at` ends, after a dollar.
    pub(super) fn variable_end(&self, line: &[u8], at: usize) -> Option<usize> {
        let part =
            |b: &&u8| !matches!(**b, b'$' | b'-') && matches!(self.classes[**b as usize], Class::Name | Class::Digit);
        let length = line.get(at..)?.iter().take_while(part).count();
        (length > 0 && self.class(line, at) == Class::Name).then_some(at + length)
    }

    fn in_code(&self, text: &str, at: usize, state: &mut State, sink: &mut Sink) -> usize {
        let line = text.as_bytes();
        let byte = line[at];
        let class = self.classes[byte as usize];
        if self.goes_by_place
            && let Some(end) = self.of_lines(line, at, state, sink)
        {
            return end;
        }
        if class == Class::Blank {
            // All blanks in a row are passed at once.
            return sink.next_mark(line, at + 1, |b| self.classes[b as usize] != Class::Blank);
        }
        if self.language.tagged && line[at..].starts_with(b"?>") {
            *state = State::default();
            sink.add(line, at, at + 2, Kind::Directive);
            return at + 2;
        }
        if self.opens[byte as usize] {
            if byte == b'$' && self.language.dialect == Dialect::Sql {
                return self.at_dollar(text, at, false, state, sink);
            }
            if let Some(end) = self.opening(line, at, state, sink) {
                return end;
            }
        }
        if self.language.grammar == Grammar::Style
            && let Some(end) = self.style(line, at, sink)
        {
            return end;
        }
        match class {
            Class::Name => self.name(text, at, state, sink),
            Class::Digit => self.number(line, at, sink),
            _ => self.mark(line, at, state, sink),
        }
    }

    /// Reads what starts at `at` in a language where that goes by its place on the line.
    #[inline(never)]
    fn of_lines(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        if self.language.dialect == Dialect::Batch {
            return Some(self.batch(line, at, state, sink));
        }
        self.property(line, at, state, sink)
    }

    /// Reads a comment or string that starts at `at`, if one does.
    pub(super) fn opening(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        if self.language.dialect != Dialect::None
            && let Some(end) = self.literal(line, at, state, sink)
        {
            return Some(end);
        }
        let rest = &line[at..];
        let spaced = at == 0 || self.class(line, at - 1) == Class::Blank || matches!(line[at - 1], b';' | b'(' | b')');
        let first = sink.previous.is_none();
        // `/*` before `//`, and `--[[` before `--`: the longer mark wins.
        if let Some(comment) = self.language.block_comment
            && rest.starts_with(comment.open.as_bytes())
            && state.push(COMMENT, 1)
        {
            return Some(self.in_comment(line, at, at + comment.open.len(), 1, state, sink));
        }
        for mark in self.language.line_comments {
            let may_start = (spaced || !self.language.spaced_comments) && (first || !self.language.by_lines);
            if rest.starts_with(mark.as_bytes()) && may_start {
                if self.language.attributes && rest.starts_with(b"#[") {
                    continue;
                }
                // The end of the code ends a comment too.
                let tag = if self.language.tagged { rest.windows(2).position(|w| w == b"?>") } else { None };
                let end = tag.map_or(line.len(), |length| at + length);
                sink.add(line, at, end, Kind::Comment);
                return Some(end);
            }
        }
        for (tag, quote) in self.language.quotes.iter().enumerate() {
            if rest.starts_with(quote.open.as_bytes())
                && !(self.language.lifetimes && self.is_lifetime(line, at))
                && !(self.language.dialect == Dialect::Groovy && !opens_groovy(line, at, sink))
            {
                let code = match quote.interpolation {
                    Interpolation::Braces => true,
                    Interpolation::Format => state.formats(),
                    _ => false,
                };
                return Some(self.open_quote(
                    line,
                    at,
                    at + quote.open.len(),
                    tag,
                    u8::from(code) * WITH_CODE,
                    state,
                    sink,
                ));
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_quote(
        &self,
        line: &[u8],
        from: usize,
        at: usize,
        tag: usize,
        value: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        if !state.push(tag as u8, value) {
            sink.add(line, from, line.len(), Kind::String);
            return line.len();
        }
        self.in_quote(line, from, at, tag as u8, value, state, sink)
    }

    fn is_lifetime(&self, line: &[u8], at: usize) -> bool {
        line[at] == b'\'' && self.class(line, at + 1) == Class::Name && {
            let end = self.name_end(line, at + 1);
            line.get(end) != Some(&b'\'')
        }
    }

    fn name(&self, text: &str, at: usize, state: &mut State, sink: &mut Sink) -> usize {
        let line = text.as_bytes();
        let mut end = self.name_end(line, at);
        if self.language.dialect == Dialect::Sql && (end - at == 2 || line[end - 1] == b'$') {
            end = self.name_before_dollars(line, at, end, state, sink);
        }
        if !matches!(self.language.dialect, Dialect::None | Dialect::Sql)
            && let Some(end) = self.literal_after(line, at, &mut end, state, sink)
        {
            return end;
        }
        if matches!(line.get(end), Some(b'"' | b'\'' | b'#'))
            && let Some(end) = self.prefixed(line, at, end, state, sink)
        {
            return end;
        }
        let name = &text[at..end];
        let after_dot = sink.is_after_dot();
        // A name before a bracket is a call, but not where calls are written without them.
        let called = self.language.dialect != Dialect::Haskell && is_called(line, end);
        // `x.type` and `map.get` are members, whatever the word means elsewhere.
        let is_member = after_dot || self.language.by_lines && sink.previous.is_some();
        let word = if is_member { None } else { self.word_in(name, line, end, sink) };
        let kind = match word {
            Some(kind) => kind,
            None if called => Kind::Function,
            _ => self.capital(name).unwrap_or(if after_dot { Kind::Property } else { Kind::Name }),
        };
        sink.add(line, at, end, kind);
        end
    }

    /// What a name with a capital first letter is.
    pub(super) fn capital(&self, name: &str) -> Option<Kind> {
        // `Δx` is a name like any other.
        let glyph = self.language.glyphs && name.starts_with(|c: char| !c.is_ascii());
        if !self.language.capital_types || !name.starts_with(char::is_uppercase) || glyph {
            return None;
        }
        let shouts = name.len() > 1 && !name.contains(char::is_lowercase);
        Some(if shouts { Kind::Constant } else { Kind::Type })
    }

    /// Reads a string with letters before its quote, as in `f"..."` and `r#"..."#`.
    fn prefixed(&self, line: &[u8], at: usize, end: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let prefix = std::str::from_utf8(&line[at..end]).ok()?;
        let lower = prefix.to_ascii_lowercase();
        if !self.language.prefixes.split_whitespace().any(|p| p == lower) {
            return None;
        }
        if self.language.dialect == Dialect::Sql {
            return (line[end] == b'\'').then(|| self.open_quote(line, at, end + 1, SQL_ESCAPED, 0, state, sink));
        }
        let raw = lower.contains('r');
        if self.language.raw_delimiters && raw {
            let open = near(line, end + 1, MAX_DELIMITER).bytes.iter().position(|&b| b == b'(')? + end + 1;
            let delimiter = hash(&line[end + 1..open]) as u8;
            if line[end] != b'"' || !state.push(RAW, delimiter) {
                return None;
            }
            return Some(in_raw(line, at, open + 1, delimiter, state, sink));
        }
        let hashes =
            if self.language.hashed_strings { line[end..].iter().take_while(|&&b| b == b'#').count() } else { 0 };
        if self.language.raw_names && hashes == 1 && prefix == "r" && self.class(line, end + 1) == Class::Name {
            return Some(self.whole_name(line, at, self.name_end(line, end + 1), sink));
        }
        let rest = &line[end + hashes..];
        let tag = self.language.quotes.iter().position(|q| rest.starts_with(q.open.as_bytes()))?;
        if hashes > 0x3F {
            return None;
        }
        let code = match self.language.quotes[tag].interpolation {
            Interpolation::PrefixedBraces => lower.contains('f'),
            Interpolation::Format => state.formats(),
            _ => false,
        };
        let value = u8::from(raw) << 7 | u8::from(code) << 6 | hashes as u8;
        let open = end + hashes + self.language.quotes[tag].open.len();
        Some(self.open_quote(line, at, open, tag, value, state, sink))
    }

    pub(super) fn number(&self, line: &[u8], at: usize, sink: &mut Sink) -> usize {
        let calculates = matches!(self.language.dialect, Dialect::Batch | Dialect::PowerShell | Dialect::Terraform);
        let mut end = at + 1;
        while end < line.len() {
            let byte = line[end];
            let goes_on = match self.classes[byte as usize] {
                Class::Digit => true,
                // A dash may be part of a name, but `10-5` calculates.
                Class::Name if !(matches!(byte, b'$' | 0x80..) || byte == b'-' && calculates) => true,
                _ if self.class(line, end + 1) != Class::Digit => false,
                _ => match byte {
                    b'.' | b'\'' => true,
                    b'+' | b'-' => {
                        matches!(line[end - 1], b'e' | b'E') && !matches!(line[at..], [b'0', b'x' | b'X', ..])
                    }
                    _ => false,
                },
            };
            if !goes_on {
                break;
            }
            end += 1;
        }
        sink.add(line, at, end, Kind::Number);
        end
    }

    fn mark(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> usize {
        let byte = line[at];
        let next = self.class(line, at + 1);
        match byte {
            0x80.. => {
                let end = at + 1 + line[at + 1..].iter().take_while(|&&b| b & 0xC0 == 0x80).count();
                let word = std::str::from_utf8(&line[at..end]).ok().and_then(|mark| self.word(mark));
                sink.add(line, at, end, word.unwrap_or(Kind::Operator));
                end
            }
            b'{' | b'}' => {
                if let Some((false, depth)) = state.code() {
                    if byte == b'}' && depth == 0 {
                        state.close_code();
                    } else {
                        state.set_brackets(if byte == b'{' { depth.saturating_add(1) } else { depth - 1 });
                    }
                }
                sink.add(line, at, at + 1, Kind::Punctuation);
                at + 1
            }
            b'(' | b')' | b'[' | b']' | b',' | b';' => {
                if at > 0 && line[at - 1] == b'!' && self.is_format(line, at) && state.push(PARENS, 0) {
                    // The brackets in it are counted on their own.
                } else if let (b'(' | b')', Some((true, depth))) = (byte, state.code()) {
                    if byte == b')' && depth == 0 {
                        state.close_code();
                    } else {
                        state.set_brackets(if byte == b'(' { depth.saturating_add(1) } else { depth - 1 });
                    }
                }
                sink.add(line, at, at + 1, Kind::Punctuation);
                at + 1
            }
            b'@' if self.language.annotations && next == Class::Name => {
                let end = self.name_end(line, at + 1);
                sink.add(line, at, end, Kind::Annotation);
                end
            }
            b'#' if self.language.directives && line[..at].iter().rev().all(|b| matches!(b, b' ' | b'\t')) => {
                let word = at + 1 + line[at + 1..].iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
                let end = self.name_end(line, word);
                sink.add(line, at, end, Kind::Directive);
                end
            }
            b'\\' if self.language.escapes && at + 1 < line.len() => {
                let end = at + 2 + line[at + 2..].iter().take_while(|&&b| b & 0xC0 == 0x80).count();
                sink.add(line, at, end, Kind::Escape);
                end
            }
            b'\'' if self.language.lifetimes && next == Class::Name => {
                let end = self.name_end(line, at + 1);
                sink.add(line, at, end, Kind::Annotation);
                end
            }
            b'<' if self.language.elements
                && starts_value(sink.previous)
                && self.starts_element(line, at, state, sink) =>
            {
                self.open_element(line, at, state, sink)
            }
            b'/' if self.language.regexes && starts_value(sink.previous) => match regex_end(line, at, sink) {
                Some(end) => {
                    let end = self.name_end(line, end);
                    sink.add(line, at, end, Kind::String);
                    end
                }
                None => {
                    sink.add(line, at, at + 1, Kind::Operator);
                    at + 1
                }
            },
            _ => {
                sink.add(line, at, at + 1, Kind::Operator);
                at + 1
            }
        }
    }
}

/// The brace that ends what stands in one from `at` on in a string.
fn closing_brace(line: &[u8], at: usize) -> Option<usize> {
    let near = near(line, at, MAX_PLACEHOLDER).bytes;
    near.iter().position(|b| b"}\"".contains(b)).filter(|&i| near[i] == b'}').map(|i| at + i)
}

/// Reads `''$` or `'''` at `at` in a text of Nix, which stand for what is behind the first quotes, or for these.
#[inline(never)]
fn nix_escape(line: &[u8], from: usize, at: usize, sink: &mut Sink) -> Option<usize> {
    let next = line.get(at + 2).filter(|next| matches!(next, b'$' | b'\'' | b'\\'))?;
    let end = after_character(line, at + 2 + usize::from(*next == b'\\' && line.len() > at + 3));
    sink.add(line, from, at, Kind::String);
    sink.add(line, at, end, Kind::Escape);
    Some(end)
}

/// Whether a bracket follows the name that ends at `end`.
pub(super) fn is_called(line: &[u8], end: usize) -> bool {
    first_mark(&ahead(line, end)) == Some(b'(')
}

/// Whether the keyword of a script that ends at `end` may be a name for what follows, as in `{ delete: 1 }` and
/// `{ delete() {} }`. Only a mark that is seen settles that it is none: a blank of another kind may be in front of it.
fn may_be_member(line: &[u8], end: usize) -> bool {
    let look = ahead(line, end);
    match first_mark(&look) {
        Some(mark) => matches!(mark, b':' | b'(' | b'<' | b'?') || !mark.is_ascii_graphic(),
        None => look.is_cut,
    }
}

/// The first byte that is neither a space nor a tab.
fn first_mark(look: &Look) -> Option<u8> {
    look.bytes.iter().copied().find(|b| !matches!(b, b' ' | b'\t'))
}

/// Passes markup up to the next tag that starts code.
fn in_markup(line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> usize {
    let mut from = at;
    while let Some(tag) = line[from..].windows(2).position(|w| w == b"<?").map(|i| from + i) {
        let word = &line[tag + 2..];
        let letters = word.iter().take_while(|b| b.is_ascii_alphabetic()).count();
        let length = if word.starts_with(b"=") { 1 } else { letters };
        // `<?xml` is markup.
        if letters == 0 || word[..letters].eq_ignore_ascii_case(b"php") {
            state.push(TAGGED, 0);
            sink.add(line, tag, tag + 2 + length, Kind::Directive);
            return tag + 2 + length;
        }
        from = tag + 2;
    }
    line.len()
}

/// Bytes of the mark that opens code inside a string, when `rest` starts with one.
fn interpolation(style: Interpolation, enabled: bool, rest: &[u8]) -> Option<usize> {
    match style {
        Interpolation::DollarBraces | Interpolation::Dollar => rest.starts_with(b"${").then_some(2),
        Interpolation::Hash => rest.starts_with(b"#{").then_some(2),
        Interpolation::Shell => (rest.starts_with(b"${") || rest.starts_with(b"$(")).then_some(2),
        Interpolation::Parens => rest.starts_with(b"$(").then_some(2),
        Interpolation::Backslash => rest.starts_with(b"\\(").then_some(2),
        Interpolation::Template => (rest.starts_with(b"${") || rest.starts_with(b"%{")).then_some(2),
        Interpolation::Braces | Interpolation::PrefixedBraces if enabled => {
            (rest[0] == b'{' && rest.get(1) != Some(&b'{')).then_some(1)
        }
        _ => None,
    }
}

fn in_raw(line: &[u8], from: usize, mut at: usize, delimiter: u8, state: &mut State, sink: &mut Sink) -> usize {
    while let Some(close) = line[at..].iter().position(|&b| b == b')') {
        at += close;
        if sink.leaves(from, at, Kind::String) {
            return at;
        }
        at += 1;
        let end = near(line, at, MAX_DELIMITER).bytes.iter().position(|&b| b == b'"');
        if let Some(end) = end
            && hash(&line[at..at + end]) as u8 == delimiter
        {
            state.pop();
            sink.add(line, from, at + end + 1, Kind::String);
            return at + end + 1;
        }
    }
    sink.add(line, from, line.len(), Kind::String);
    line.len()
}

/// Whether a value may start after `previous`, so that a slash opens a regular expression and does not divide.
pub(super) fn starts_value(previous: Option<(Kind, u8)>) -> bool {
    match previous {
        None | Some((Kind::Operator | Kind::Keyword, _)) => true,
        Some((Kind::Punctuation, byte)) => !matches!(byte, b')' | b']' | b'}'),
        _ => false,
    }
}

/// Where the regular expression ends that starts at `at`. Without a limit, a line of slashes would be searched once for
/// each.
pub(super) fn regex_end(line: &[u8], at: usize, sink: &mut Sink) -> Option<usize> {
    if !sink.may_look(at) {
        return None;
    }
    let line = up_to(line, at + LOOK).bytes;
    let (mut i, mut set) = (at + 1, false);
    while i < line.len() {
        match line[i] {
            b'\\' => i += 1,
            b'[' => set = true,
            b']' => set = false,
            b'/' if !set => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    sink.looks_in_vain(at, line.len() - at);
    None
}

#[cfg(test)]
mod tests {
    use super::super::{documents, languages, spans};
    use super::*;

    /// A frame with a number that means two things would be read as the wrong one.
    #[test]
    fn a_frame_is_of_one_kind() {
        for tag in 0..=u8::MAX {
            let kinds = [
                tag < JOINED_QUOTES,
                tag == GOES_ON,
                tag == PROPERTY,
                tag == documents::RAW_TEXT,
                tag == TICKS,
                elements::is_element(tag) || elements::parted((tag, 0)).is_some(),
                is_text(tag),
                joined(tag).is_some(),
                dollars::is_code(tag),
                tag == spans::SPAN,
                tag == BATCH,
                tag >= LOWEST,
            ];
            assert!(kinds.iter().filter(|&&is| is).count() <= 1, "{tag}: {kinds:?}");
        }
        for language in languages() {
            assert!(language.quotes.len() <= JOINED_QUOTES as usize, "{}", language.name);
        }
    }
}
