//! What one keystroke does: partners for brackets and quotes, and the indentation of new lines.

use crate::brackets::{Partner, REACH, opener_before, opens, partner_of};
use crate::document::{Document, Kind as Step, LineEdit, Selection, is_word, outgrow};
use crate::marks::Moved;
use crate::syntax::{COLORED, Grammar, Highlighter, Kind, LONG_LINE, Token};
use crate::text::Text;
use std::ops::Range;

/// Partners remembered at once.
const MAX_PAIRS: usize = 1_000;
/// Bytes of a long line in front of a cursor that are read to see what it is in.
const BEFORE: usize = 1000;
/// Bytes of a long line that are moved in the time that one byte is read for its colors.
const MOVED: usize = 256;
/// Bytes read behind a cursor for the text that goes to the next line.
const TAIL: usize = 256;
/// Blanks in front of a line that go to the next one, and between a bracket and the cursor. More of them would soon fill
/// the memory at many cursors.
const MAX_BLANKS: usize = 20_000;
/// Stands for the cursor in a line being read, to see what it is in.
const PROBE: char = '\u{1}';

/// What a cursor is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Code,
    /// The running text of a document.
    Prose,
    /// A comment or string.
    Inside,
    /// Right behind the mark that makes the next character part of a string.
    Escaped,
    Unknown,
}

/// Reads the lines the cursors are on.
struct Reader<'a> {
    text: &'a Text,
    highlighter: &'a Highlighter,
    line: usize,
    start: usize,
    body: String,
    probed: String,
    tokens: Vec<Token>,
    // Bytes that may still be read to see what a cursor is in, and to find brackets.
    left: usize,
    reach: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a Text, highlighter: &'a Highlighter) -> Self {
        Self {
            text,
            highlighter,
            line: usize::MAX,
            start: 0,
            body: String::new(),
            probed: String::new(),
            tokens: Vec::new(),
            left: REACH,
            reach: REACH,
        }
    }

    /// Reads the line of `at` and gives the place in it; nothing when that is too far along the line.
    fn go_to(&mut self, at: usize) -> Option<usize> {
        let line = self.text.line_of(at);
        if line != self.line {
            (self.line, self.start) = (line, self.text.line_start(line));
            let end = self.text.line_end(line);
            // Not all of every long line, as there may be a cursor in each of many.
            let most = COLORED.min(self.left.saturating_mul(MOVED)).max(LONG_LINE);
            if end - self.start > LONG_LINE {
                self.left = self.left.saturating_sub((end - self.start).min(most) / MOVED);
            }
            self.body = self.text.slice(self.start..self.text.clamp(end.min(self.start + most)));
            self.body.truncate(self.body.trim_end_matches('\r').len());
        }
        (at - self.start <= self.body.len()).then_some(at - self.start)
    }

    /// Whether the character at `at` of the line, of which only `before` is looked at, is a mark of the language.
    fn is_mark(&mut self, before: &str, at: usize) -> bool {
        if self.left < before.len() {
            return false;
        }
        self.left -= before.len();
        self.highlighter.read(before, self.highlighter.start(self.line), &mut self.tokens);
        let next = self.tokens.partition_point(|t| t.end as usize <= at);
        let token = self.tokens.get(next).filter(|t| t.start as usize <= at);
        token.is_none_or(|t| matches!(t.kind, Kind::Punctuation | Kind::Operator))
    }

    /// The start of the line without a comment at its end.
    fn without_comment<'b>(&mut self, before: &'b str) -> &'b str {
        if self.left < before.len() {
            return before;
        }
        self.left -= before.len();
        self.highlighter.read(before, self.highlighter.start(self.line), &mut self.tokens);
        let comment = self.tokens.last().filter(|t| t.kind == Kind::Comment);
        comment.map_or(before, |t| &before[..t.start as usize])
    }

    /// Whether nothing follows in a block of Python after the statement that ends at `end`, which is `before` on its
    /// line: `return x`, but not `return f(` or `return \\`.
    fn leaves_block(&mut self, before: &str, end: usize) -> bool {
        let rest = self.text.slice(end..self.text.clamp(end + TAIL));
        if self.left < before.len() || !rest[blanks(&rest)..].bytes().next().is_none_or(|b| matches!(b, b'\n' | b'\r'))
        {
            return false;
        }
        self.left -= before.len();
        let state = self.highlighter.read(before, self.highlighter.start(self.line), &mut self.tokens);
        let text = |t: &Token| &before[t.start as usize..t.end as usize];
        let leaves = |t: &Token| matches!(text(t), "return" | "pass" | "break" | "continue" | "raise");
        let marks = |all: [&str; 3]| {
            self.tokens.iter().filter(|t| t.kind == Kind::Punctuation && all.contains(&text(t))).count()
        };
        self.tokens.first().is_some_and(leaves)
            && !state.is_open()
            && marks(["(", "[", "{"]) == marks([")", "]", "}"])
            && !before.ends_with('\\')
    }

    fn place(&mut self, local: usize) -> Place {
        let is_long = self.body.len() > LONG_LINE;
        let cost = if is_long { BEFORE + LONG_LINE + self.body.len() / MOVED } else { self.body.len() };
        if self.left < cost {
            return Place::Unknown;
        }
        self.left -= cost;
        self.probed.clear();
        self.probed.push_str(&self.body);
        self.probed.insert(local, PROBE);
        let state = self.highlighter.start(self.line);
        if is_long {
            let near = local.saturating_sub(BEFORE)..local + 1;
            if !self.highlighter.tokens_in(self.line, &self.probed, near, &mut self.tokens) {
                return Place::Unknown;
            }
        } else {
            self.highlighter.read(&self.probed, state, &mut self.tokens);
        }
        let next = self.tokens.partition_point(|t| t.end as usize <= local);
        let Some(token) = self.tokens.get(next).filter(|t| t.start as usize <= local) else { return Place::Prose };
        let escape = next > 0 && self.tokens[next - 1].kind == Kind::Escape;
        // In these a value without quotes is colored as a string, and the cursor may be where one would start.
        let bare = match self.highlighter.language().grammar {
            Grammar::Yaml => !state.is_open(),
            Grammar::Markup => local > 0,
            _ => false,
        };
        match token.kind {
            Kind::String if bare && !escape && token.start as usize == local => Place::Code,
            Kind::Escape => Place::Escaped,
            Kind::Comment | Kind::String => Place::Inside,
            _ => Place::Code,
        }
    }

    /// The marks that a quote typed at `local` puts behind the cursor, if it gets any.
    fn quote_partner(&self, key: &str, local: usize, place: Place) -> Option<&'static str> {
        let language = self.highlighter.language();
        let before = &self.body[..local];
        if place != Place::Code && (place != Place::Prose || matches!(language.grammar, Grammar::Markup)) {
            return None;
        }
        // The third quote of `"""`.
        let long = language.quotes.iter().find(|q| {
            q.open.len() > key.len() && q.open.strip_suffix(key).is_some_and(|start| before.ends_with(start))
        });
        if let Some(quote) = long {
            return Some(quote.close);
        }
        let quote = language.quotes.iter().find(|q| q.open == key)?;
        let start = before.trim_end_matches(is_word).len();
        let word = before[start..].to_ascii_lowercase();
        // Letters before a quote may be part of it, as in `f"..."`; otherwise it is an apostrophe.
        let prefix = word.is_empty() || language.prefixes.split(' ').any(|p| p == word);
        let alone = before.ends_with(key) || (language.lifetimes && key == "'");
        (prefix && !alone).then_some(quote.close)
    }

    /// Whether the bracket behind the cursor is one that `key` itself would open: it has no other partner, so the
    /// key needs none.
    fn closes_nothing(&mut self, key: u8, local: usize, added: bool) -> bool {
        let close = partner_of(key);
        !added
            && self.body.as_bytes().get(local) == Some(&close)
            && opener_before(self.text, self.highlighter, self.start + local, close, &mut self.reach) == Partner::None
    }

    /// Whether a partner is welcome in front of what follows the cursor.
    fn has_room(&self, local: usize) -> bool {
        self.body[local..].chars().next().is_none_or(|c| c.is_whitespace() || ")]},;:.>=".contains(c))
    }
}

/// Whether what is typed at `at` is a word of a comment, a string or running text, and not of code.
pub(crate) fn is_in_words(text: &Text, highlighter: &Highlighter, at: usize) -> bool {
    let mut reader = Reader::new(text, highlighter);
    let Some(local) = reader.go_to(at) else { return false };
    highlighter.is_text(reader.line, &reader.body)
        || matches!(reader.place(local), Place::Inside | Place::Escaped | Place::Prose)
}

/// The edits of a keystroke, and how far they move what comes after them.
#[derive(Default)]
struct Edits {
    list: Vec<(Range<usize>, String)>,
    grown: usize,
    gone: usize,
}

impl Edits {
    /// Adds an edit and gives where its text will start.
    fn put(&mut self, range: Range<usize>, text: String) -> usize {
        let start = range.start + self.grown - self.gone;
        self.grown += text.len();
        self.gone += range.len();
        self.list.push((range, text));
        start
    }
}

fn blanks(text: &str) -> usize {
    text.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count()
}

/// Keeps `pairs` on their marks through `changes`, and forgets those whose mark is gone or that no cursor is in.
pub(crate) fn follow(pairs: &mut Vec<(usize, usize)>, changes: impl Iterator<Item = Moved>, selections: &[Selection]) {
    if pairs.is_empty() {
        return;
    }
    let changes: Vec<_> = changes.collect();
    let mut moved = Vec::with_capacity(changes.len() + 1);
    moved.push(0isize);
    for change in &changes {
        moved.push(moved[moved.len() - 1] + change.inserted as isize - change.removed as isize);
    }
    let place = |at: usize| {
        let before = changes.partition_point(|c| c.at <= at);
        let gone = before > 0 && changes[before - 1].at + changes[before - 1].removed > at;
        (!gone).then(|| at.wrapping_add_signed(moved[before]))
    };
    pairs.retain_mut(|pair| {
        let (Some(open), Some(close)) = (place(pair.0), place(pair.1)) else { return false };
        *pair = (open, close);
        let next = selections.partition_point(|s| s.head <= open);
        selections.get(next).is_some_and(|s| s.head <= close)
    });
}

impl Document {
    /// Does what one key does at every cursor. `text` is what the key stands for, a line break for Enter. A bracket
    /// or quote gets its partner where that helps, goes around selected text, and steps over a partner that typing
    /// added. `highlighter` must know the text as it is before the edit. Nothing when the text would grow by more than
    /// `room`.
    pub fn type_text(
        &mut self,
        text: &str,
        highlighter: &Highlighter,
        room: usize,
        now_ms: u64,
    ) -> Option<Vec<LineEdit>> {
        let enter = matches!(text, "\n" | "\r\n" | "\r");
        let key = if text.len() == 1 { text.as_bytes()[0] } else { 0 };
        let quote = matches!(key, b'"' | b'\'' | b'`');
        let bracket = matches!(key, b'(' | b')' | b'[' | b']' | b'{' | b'}');
        if !enter && !quote && !bracket {
            return self.insert_within(text, room, now_ms);
        }
        let opening = bracket && opens(key);
        let unit = if enter { self.indent_unit() } else { String::new() };
        let mut reader = Reader::new(self.text(), highlighter);
        let (mut edits, mut after, mut pairs) = (Edits::default(), Vec::new(), Vec::new());
        let selections = self.selections();
        for (i, s) in selections.iter().enumerate() {
            let range = s.range();
            if enter {
                let room = selections.get(i + 1).map_or(self.text().len(), |next| next.range().start);
                let head = self.break_line(&mut reader, &mut edits, range, room, &unit);
                after.push(Selection::cursor(head));
                continue;
            }
            if !s.is_empty() && (quote || opening) {
                let close = if quote { key } else { partner_of(key) };
                let start = edits.put(range.start..range.start, text.to_owned()) + 1;
                let end = edits.put(range.end..range.end, char::from(close).to_string());
                let forward = s.anchor < s.head;
                after.push(if forward {
                    Selection { anchor: start, head: end }
                } else {
                    Selection { anchor: end, head: start }
                });
                continue;
            }
            let (mut range, mut typed, mut partners) = (range, text.to_owned(), 0);
            if s.is_empty()
                && let Some(local) = reader.go_to(s.head)
            {
                let place = reader.place(local);
                let added = self.pairs.iter().any(|p| p.1 == s.head);
                if added && reader.body.as_bytes().get(local) == Some(&key) && !(quote && place == Place::Escaped) {
                    range.end += 1;
                } else if bracket && !opening {
                    let done = edits.list.last().map_or(0, |(last, _)| last.end);
                    let next = selections.get(i + 1).map_or(usize::MAX, |next| next.range().start);
                    let alone = done <= reader.start && next > reader.start + reader.body.len();
                    if alone && let Some(indent) = self.outdented(&mut reader, key, place) {
                        range = reader.start..reader.start + reader.body.len();
                        typed.insert_str(0, &indent);
                    }
                } else if reader.has_room(local) {
                    let partner = if quote {
                        reader.quote_partner(text, local, place)
                    } else if matches!(place, Place::Code | Place::Prose) && !reader.closes_nothing(key, local, added) {
                        Some(if key == b'(' {
                            ")"
                        } else if key == b'[' {
                            "]"
                        } else {
                            "}"
                        })
                    } else {
                        None
                    };
                    if let Some(partner) = partner {
                        typed.push_str(partner);
                        partners = partner.len();
                    }
                }
            }
            let head = typed.len() - partners;
            let head = edits.put(range, typed) + head;
            pairs.extend((0..partners).map(|i| (head - 1, head + i)));
            after.push(Selection::cursor(head));
        }
        if outgrow(&edits.list, room) {
            return None;
        }
        let typing = !enter && selections.iter().all(|s| s.is_empty());
        let primary = self.primary();
        let lines = self.apply(edits.list, if typing { Step::Typing } else { Step::Other }, now_ms);
        self.land(after, primary, !lines.is_empty());
        if lines.is_empty() {
            self.go_on_typing(now_ms);
        }
        for pair in pairs {
            if self.pairs.len() < MAX_PAIRS {
                self.pairs.insert(self.pairs.partition_point(|p| *p < pair), pair);
            }
        }
        Some(lines)
    }

    /// Breaks the line, and gives where the cursor goes. `room` is where the next cursor is.
    fn break_line(
        &self,
        reader: &mut Reader,
        edits: &mut Edits,
        mut range: Range<usize>,
        room: usize,
        unit: &str,
    ) -> usize {
        let local = reader.go_to(range.start);
        let before = &reader.body[..local.unwrap_or(reader.body.len())];
        let is_blank = |b: &u8| matches!(b, b' ' | b'\t');
        let indent = before.bytes().take(MAX_BLANKS + 1).take_while(is_blank).count();
        let indent = if indent > MAX_BLANKS { 0 } else { indent };
        let mut text = format!("{}{}", self.line_break(), &before[..indent]);
        let open = before.bytes().rev().take(MAX_BLANKS).find(|b| !is_blank(b)).filter(|&b| opens(b));
        if let (Some(open), Some(local)) = (open, local)
            && matches!(reader.place(local), Place::Code | Place::Prose)
        {
            let outer = text.clone();
            text.push_str(unit);
            let tail = self.text().slice(range.end..self.text().clamp((range.end + TAIL).min(room)));
            let swallowed = blanks(&tail);
            let head = text.len();
            if tail.as_bytes().get(swallowed) == Some(&partner_of(open)) {
                text.push_str(&outer);
            }
            range.end += swallowed;
            return edits.put(range, text) + head;
        }
        // What follows a colon at the end of a line belongs to it and is indented.
        let is_python = reader.highlighter.language().name == "Python";
        let is_read = local.is_some_and(|local| local <= reader.left);
        let before = if is_read { reader.body[..local.unwrap_or(0)].to_owned() } else { String::new() };
        let code = if is_python { reader.without_comment(&before) } else { &before[..] };
        if (is_python || reader.highlighter.language().name == "YAML")
            && let Some(colon) = code.trim_end_matches([' ', '\t']).strip_suffix(':')
            && reader.is_mark(&before, colon.len())
        {
            // In YAML, the key of a list item starts after its dash.
            let mut key = blanks(&before);
            while reader.highlighter.language().name == "YAML" && before[key..].starts_with("- ") {
                key += 1 + blanks(&before[key + 1..]);
            }
            text.push_str(&" ".repeat(key - blanks(&before)));
            text.push_str(unit);
        } else if is_python && text.ends_with(unit) && reader.leaves_block(&before, range.end) {
            text.truncate(text.len() - unit.len());
        }
        let head = text.len();
        edits.put(range, text) + head
    }

    /// The indentation a closing bracket takes on a line with nothing else on it: that of the line of its opening
    /// one. Nothing when the line holds more.
    fn outdented(&self, reader: &mut Reader, key: u8, place: Place) -> Option<String> {
        let blank = !reader.body.is_empty() && blanks(&reader.body) == reader.body.len();
        if !blank || !matches!(place, Place::Code | Place::Prose) {
            return None;
        }
        match opener_before(reader.text, reader.highlighter, reader.start, key, &mut reader.reach) {
            Partner::At(open) => {
                let start = reader.text.line_start(reader.text.line_of(open));
                let line = reader.text.slice(start..reader.text.clamp(open.min(start + LONG_LINE)));
                Some(line[..blanks(&line)].to_owned())
            }
            // Its opening bracket is far up, so it goes one step back.
            Partner::Unknown => {
                let unit = self.indent_unit();
                Some(reader.body.strip_suffix(unit.as_str()).unwrap_or(&reader.body).to_owned())
            }
            Partner::None => None,
        }
    }
}
