//! Names of the document that start like the one at the cursor, and putting one of them there.

use crate::document::{Document, Kind as Step, LineEdit, is_word, outgrows};
use crate::navigation::markup::is_at_attribute;
use crate::navigation::{
    Name, Role, is_name, is_reserved, is_sql, name_in, names_ignore_case, names_of, names_of_part, settle, tokens_in,
    tokens_of,
};
use crate::syntax::{COLORED, Grammar, Highlighter, Kind, Language, MAX_SQL_NAME, Token};
use crate::text::{MAX_CHAR, Text, ceil_char_boundary, floor_char_boundary};
use crate::typing::is_in_words;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

/// Names given at most.
const MAX_NAMES: usize = 50;
/// Bytes looked at before the position, and as many behind it.
const REACH: usize = 1024 * 1024;
/// Bytes of a line that are read: around the position in its own line, and else from its start.
const MAX_LINE: usize = 100_000;
/// Steps of one search, about 10 ns each, so that nobody waits for it.
const MAX_STEPS: usize = 600_000;
/// Steps for a line, for a place where a name may be, and for each byte of a line whose tokens are read.
const LINE: usize = 10;
const PLACE: usize = 6;
const READ: usize = 2;
/// Bytes of a line that are searched, or of a part that is searched for, in one step.
const SEARCHED: usize = 4;
/// Bytes in front of a name that may be marks it has itself.
const MAX_LEAD: usize = 8;
/// Bytes of a name. A longer one is not one that somebody types, and is neither completed nor given.
const MAX_NAME: usize = 1000;

/// The marks of all scripts. Between those of one stretch there are only letters, digits and places not in use.
#[rustfmt::skip]
const MARKS: [(u32, u32); 62] = [
    (0x300, 0x36F), (0x483, 0x489), (0x591, 0x5BD), (0x5BF, 0x5BF), (0x5C1, 0x5C2), (0x5C4, 0x5C5), (0x5C7, 0x5C7),
    (0x610, 0x61A), (0x64B, 0x65F), (0x670, 0x670), (0x6D6, 0x6DC), (0x6DF, 0x6E8), (0x6EA, 0x6ED), (0x711, 0x7F3),
    (0x7FD, 0x7FD), (0x816, 0x82D), (0x859, 0x85B), (0x897, 0x963), (0x981, 0x9E3), (0x9FE, 0xA75), (0xA81, 0xAE3),
    (0xAFA, 0xB63), (0xB82, 0xBD7), (0xC00, 0xC63), (0xC81, 0xC83), (0xCBC, 0xD4D), (0xD57, 0xD63), (0xD81, 0xDF3),
    (0xE31, 0xE3A), (0xE47, 0xE4E), (0xEB1, 0xECE), (0xF18, 0xF19), (0xF35, 0xF35), (0xF37, 0xF37), (0xF39, 0xF39),
    (0xF3E, 0xF84), (0xF86, 0xFBC), (0xFC6, 0xFC6), (0x102B, 0x103E), (0x1056, 0x109D), (0x135D, 0x135F),
    (0x1712, 0x1734), (0x1752, 0x17D3), (0x17DD, 0x17DD), (0x180B, 0x193B), (0x1A17, 0x1A1B), (0x1A55, 0x1A7F),
    (0x1AB0, 0x1B44), (0x1B6B, 0x1B73), (0x1B80, 0x1BF3), (0x1C24, 0x1C37), (0x1CD0, 0x1CD2), (0x1CD4, 0x1DFF),
    (0x200C, 0x200D), (0x20D0, 0x20F0), (0x2CEF, 0x2CF1), (0x2D7F, 0x2DFF), (0x302A, 0x302F), (0x3099, 0x309A),
    (0xFE00, 0xFE0F), (0xFE20, 0xFE2F), (0xE0100, 0xE01EF),
];

/// Whether a character that is not ASCII is one of a name. The languages take in all of them, but nobody who completes
/// a word means the dash or the quotation mark before it.
fn is_in_name(c: char) -> bool {
    let place = c as u32;
    is_word(c)
        || !c.is_ascii() && {
            let next = MARKS.partition_point(|&(_, last)| last < place);
            MARKS.get(next).is_some_and(|&(first, _)| first <= place)
        }
}

/// Whether a character is none of a name, though the languages would take it for one.
fn ends_name(c: char) -> bool {
    !c.is_ascii() && !is_in_name(c)
}

/// Whether a name that starts with `mark` ends with one too.
fn is_quote(mark: &str) -> bool {
    mark.ends_with(['`', '"'])
}

/// The names in a token, as ranges. What starts like a number behind another one is none.
fn names_in(token: &str) -> impl Iterator<Item = Range<usize>> {
    let mut at = 0;
    token.split_inclusive(ends_name).filter_map(move |part| {
        let (name, start) = (part.trim_end_matches(ends_name), at);
        at += part.len();
        let is_name = !name.is_empty() && (start == 0 || !name.starts_with(char::is_numeric));
        is_name.then(|| start..start + name.len())
    })
}

/// Whether a name is a text in quotes that no code could hold, as in `def "adds two"()` of Groovy.
fn is_sentence(line: &str, name: &Range<usize>) -> bool {
    line[..name.start].ends_with(['"', '\'']) && line[name.clone()].contains(|c| !is_in_name(c) && c != '-')
}

/// Whether the token at `at` stands where something with a name of its own gives one to a part of itself: `null: 1`,
/// `true() {` or `bool inf = 1;`.
fn names_a_member(line: &str, tokens: &[Token], at: usize) -> bool {
    let text = |at: usize| tokens.get(at).map_or("", |t| &line[t.start as usize..t.end as usize]);
    let is_given = match (text(at + 1), text(at + 2)) {
        (":" | "(", _) | ("?", ":") => true,
        (next, after) => next == "=" && !matches!(after, "=" | ">"),
    };
    is_given && !matches!(at.checked_sub(1).map_or("", text), "?" | ":" | "=" | "(" | "case" | "return")
}

/// What may take the place of the part of a name before a position.
pub struct Completion {
    pub part: Range<usize>,
    /// Nearest first, each with what it is there.
    pub names: Vec<(String, Kind)>,
}

/// A line with its tokens.
#[derive(Default)]
struct Line {
    number: Option<usize>,
    start: usize,
    text: String,
    // Where the last whole word of the text ends.
    end: usize,
    tokens: Vec<Token>,
    // The part that was read.
    part: Range<usize>,
    is_text: bool,
    language: Option<&'static Language>,
}

impl Line {
    /// Reads what is around `at`. Places in one line come in order.
    fn go_to(&mut self, text: &Text, highlighter: &Highlighter, at: usize) {
        let number = text.line_of(at);
        let is_new = self.number != Some(number);
        if is_new {
            (self.number, self.start) = (Some(number), text.line_start(number));
            text.lines_from(number).next_start(&mut self.text, COLORED);
            let language = *self.language.insert(highlighter.language_of(number, &self.text));
            self.end = start_of(&self.text, COLORED, is_sql(language)).len();
            self.text.truncate(floor_char_boundary(&self.text, COLORED));
            self.is_text = highlighter.is_text(number, &self.text);
        }
        let local = (at - self.start).min(self.end);
        if !is_new && (self.text.len() <= MAX_LINE || local <= self.part.end) {
            return;
        }
        let Some(language) = self.language else { return };
        if self.text.len() <= MAX_LINE {
            self.part = 0..self.text.len();
            names_of(highlighter, number, &self.text, &mut self.tokens);
        } else {
            // A word in front that is cut is left out, and one behind is read to its end or until it is too long.
            let start = floor_char_boundary(&self.text, local.saturating_sub(MAX_LINE / 2));
            let start = start + if start == 0 { 0 } else { self.text[start..local].find(ends_word).unwrap_or(0) };
            let end = floor_char_boundary(&self.text, local + MAX_LINE / 2);
            let rest = &self.text[end..floor_char_boundary(&self.text, end + MAX_NAME + MAX_CHAR)];
            self.part = start..self.end.min(end + rest.find(ends_word).unwrap_or(rest.len()));
            names_of_part(highlighter, number, &self.text, self.part.clone(), &mut self.tokens);
        }
        settle(language, &self.text, &mut self.tokens, || highlighter.has_quoted_names(text));
    }

    /// Where the part of a name before `at`, a place in this line, starts: `at` itself when there is none, and nothing
    /// in a number, where no name can be, and behind too long a name.
    fn part(&self, text: &Text, at: usize) -> Option<usize> {
        let start = self.name_before(text, at).filter(|start| at - start <= MAX_NAME)?;
        Some(self.with_mark(start - self.start, at - self.start) + self.start)
    }

    /// Whether a place in this line is read as a part of a name.
    fn is_name(&self, range: Range<usize>) -> bool {
        let (start, end) = (range.start - self.start, range.end - self.start);
        let next = self.tokens.partition_point(|t| (t.end as usize) < end);
        self.tokens.get(next).is_some_and(|t| t.start as usize <= start && is_name(t.kind))
    }

    /// The same, where a name that is too long starts anywhere that shows it.
    fn name_before(&self, text: &Text, at: usize) -> Option<usize> {
        let local = at - self.start;
        // One character more than a name has.
        let reach = MAX_NAME + MAX_CHAR;
        if local <= self.text.len() {
            let next = self.tokens.partition_point(|t| (t.end as usize) < local);
            // A keyword may be the start of a name.
            let named = |t: &&Token| {
                let is_named = is_name(t.kind) || t.kind == Kind::Keyword;
                (t.start as usize) < local && is_named && !is_sentence(&self.text, &(t.start as usize..t.end as usize))
            };
            if let Some(token) = self.tokens.get(next).filter(named) {
                let start = ceil_char_boundary(&self.text, local.saturating_sub(reach)).max(token.start as usize);
                let name = &self.text[start..local];
                let from = name.char_indices().rfind(|&(_, c)| ends_name(c)).map_or(0, |(at, c)| at + c.len_utf8());
                let is_number = from > 0 && name[from..].starts_with(char::is_numeric);
                return (!is_number).then_some(self.start + start + from);
            }
        }
        let from = text.clamp(at.saturating_sub(reach)).max(self.start);
        let before = text.slice(from..at);
        let part = &before[before.trim_end_matches(is_in_name).len()..];
        (!part.starts_with(char::is_numeric)).then_some(at - part.len())
    }

    /// `start`, or where the mark in front of it starts that names have, as in `#size`: what is typed up to `end` may be
    /// too little to be read as one.
    fn with_mark(&self, start: usize, end: usize) -> usize {
        let Some(language) = self.language.filter(|_| start <= self.text.len()) else { return start };
        let before = &self.text[..start];
        // `$total` is `total` behind `self::`.
        if language.name == "PHP" && before.ends_with("::") && self.text[start..].starts_with('$') && start < end {
            return start + 1;
        }
        // The token at a mark that starts nothing yet is the mark, or a letter of it, and else the name, up to `to`.
        let is_mark = |from: usize, to: usize| {
            let next = self.tokens.partition_point(|t| t.end as usize <= from);
            self.tokens.get(next).is_none_or(|t| match t.kind {
                Kind::Operator | Kind::Punctuation => true,
                Kind::String | Kind::Comment | Kind::Escape => false,
                _ => t.start as usize == from && t.end as usize >= to,
            })
        };
        // A name in quotes may hold blanks and marks: `` `is em ``.
        let quoted = language.name_leads.iter().filter(|mark| is_quote(mark));
        let near = floor_char_boundary(before, start.saturating_sub(MAX_NAME));
        if let Some(from) =
            quoted.filter_map(|mark| before[near..].rfind(mark)).max().filter(|&at| is_mark(near + at, end))
        {
            return near + from;
        }
        let Some(mark) = language.name_leads.iter().find(|mark| before.ends_with(**mark)) else { return start };
        let from = start - mark.len();
        // `a.b` and `a#b` are two names in style sheets.
        let last = before[..from].chars().next_back();
        let joins = last.is_some_and(|c| mark.starts_with(c) || is_in_name(c) && !matches!(*mark, "." | "#"));
        if joins || !is_mark(from, from) { start } else { from }
    }

    /// What ends a name whose mark is typed from `start` to `end`, as in `` `is empty` ``.
    fn closing(&self, start: usize, end: usize) -> Option<&'static str> {
        let typed = self.text.get(start - self.start..end - self.start)?;
        let mark = self.language?.name_leads.iter().find(|mark| is_quote(mark) && typed.starts_with(**mark))?;
        Some(&mark[mark.len() - 1..])
    }
}

/// The nearest place of a name.
struct Found {
    // As it is written there.
    name: String,
    // Bytes between it and the position.
    far: usize,
    kind: Kind,
    // The characters that ended the name where it was seen, as those do so everywhere. A name may have marks in it, so
    // the letters alone do not tell where it ends.
    ends: String,
    // It is a word such as `null`, which is only kept so that its places are not read again.
    is_reserved: bool,
}

/// Looks for names from a position outward.
struct Search<'a> {
    text: &'a Text,
    highlighter: &'a Highlighter,
    at: usize,
    part: String,
    // The end of what stands before the part.
    before: String,
    // Whether words of comments, strings and running text count as well.
    words: bool,
    // Whether what belongs to something is looked for, as behind a dot.
    members: bool,
    // Whether the names of attributes count as well.
    attributes: bool,
    // Whether names are the same in any case.
    any_case: bool,
    // The language where it is SQL, whose names in quotes may hold what no other name does, and whether the part is in
    // double quotes there.
    sql: Option<&'static Language>,
    is_quoted: bool,
    // By their letters, which are small ones where case does not count.
    found: HashMap<String, Found>,
    // Names as far away as this are not among the nearest.
    limit: usize,
    tokens: Vec<Token>,
    steps: usize,
}

impl Search<'_> {
    fn distance(&self, start: usize, end: usize) -> usize {
        start.saturating_sub(self.at).max(self.at.saturating_sub(end))
    }

    /// Takes the name at `range` of a line that starts at `start`.
    fn take(&mut self, line: &str, range: Range<usize>, start: usize, kind: Kind) {
        self.take_word(line, range, start, kind, false);
    }

    /// The same of a word that may be no name.
    fn take_word(&mut self, line: &str, range: Range<usize>, start: usize, kind: Kind, is_reserved: bool) {
        let name = &line[range.clone()];
        let starts = if self.any_case {
            name.as_bytes().get(..self.part.len()).is_some_and(|start| start.eq_ignore_ascii_case(self.part.as_bytes()))
        } else {
            name.starts_with(self.part.as_str())
        };
        if name.len() > MAX_NAME || !starts || !self.is_same_here(line, range.clone()) {
            return;
        }
        let (from, to) = (start + range.start, start + range.end);
        let far = self.distance(from, to);
        let itself = from <= self.at && self.at <= to;
        if itself || far >= self.limit || self.has_lead(name) {
            return;
        }
        let next = line[range.end..].chars().next().unwrap_or('\n');
        let letters = self.letters(name);
        if let Some(known) = self.found.get_mut(letters.as_ref()) {
            if !known.ends.contains(next) {
                known.ends.push(next);
            }
            if (is_reserved, far) < (known.is_reserved, known.far) {
                (known.far, known.kind) = (far, kind);
                if known.name != name {
                    name.clone_into(&mut known.name);
                }
            }
            known.is_reserved &= is_reserved;
        } else {
            let found = Found { name: name.to_owned(), far, kind, ends: next.to_string(), is_reserved };
            self.found.insert(letters.into_owned(), found);
        }
        // Not at every name, as a line may have many.
        if self.found.len() > 2 * MAX_NAMES {
            self.forget_far_ones();
        }
    }

    /// Whether the name at `range` of a line would be the same where the part is.
    fn is_same_here(&self, line: &str, range: Range<usize>) -> bool {
        let Some(language) = self.sql else { return true };
        let text = &line[range.clone()];
        !text.contains([' ', '-'])
            && (self.words
                || Name { text, is_quoted: self.is_quoted }.is_same(Name::at(language, line, range), language))
    }

    /// What names that are the same have in common.
    fn letters<'n>(&self, name: &'n str) -> Cow<'n, str> {
        if (Name { text: name, is_quoted: self.is_quoted }).is_mixed() { name.into() } else { self.folded(name) }
    }

    fn folded<'n>(&self, text: &'n str) -> Cow<'n, str> {
        if self.any_case { text.to_ascii_lowercase().into() } else { text.into() }
    }

    /// Whether the marks that a name starts with stand before the part already, so that they would be there twice.
    fn has_lead(&self, name: &str) -> bool {
        let lead = name.len() - name.trim_start_matches(|c: char| !is_in_name(c)).len();
        lead > 0 && self.before.ends_with(&name[..lead])
    }

    /// Keeps the nearest names only.
    fn forget_far_ones(&mut self) {
        let mut all: Vec<_> = self.found.values().filter(|name| !name.is_reserved).map(|name| name.far).collect();
        if all.len() >= MAX_NAMES {
            self.limit = *all.select_nth_unstable(MAX_NAMES - 1).1 + 1;
            self.found.retain(|_, name| name.far < self.limit);
        }
    }

    /// Whether the letters at `at` of a line, which are not inside of a word, may be a name that is not known yet, or
    /// nearer than it was.
    fn is_news(&mut self, line: &str, at: usize, start: usize) -> bool {
        self.steps += PLACE;
        let rest = &line[at..];
        let end = rest[self.part.len()..].find(|c| !is_in_name(c)).map_or(rest.len(), |end| self.part.len() + end);
        let next = rest[end..].chars().next().unwrap_or('\n');
        let far = self.distance(start + at, start + at + end);
        far < self.limit
            && self.found.get(self.letters(&rest[..end]).as_ref()).is_none_or(|known| {
                known.far > far || !known.ends.contains(next) || (known.is_reserved && (self.words || self.members))
            })
    }

    /// Whether a line may hold a name to take. Finding that out costs less than reading tokens.
    fn is_worth_reading(&mut self, line: &str, start: usize) -> bool {
        self.steps += LINE;
        if line.len() < self.part.len() {
            return false;
        }
        self.steps += (line.len() + self.part.len()) / SEARCHED;
        let part = self.folded(&self.part).into_owned();
        if part.is_empty() {
            let mut inside = false;
            return line.char_indices().any(|(at, c)| {
                let starts = is_in_name(c) && !inside;
                inside = is_in_name(c);
                starts && !c.is_numeric() && self.is_news(line, at, start)
            });
        }
        // In Markdown a `_` may be a mark, and the word starts behind it.
        let marks = self.highlighter.language().grammar == Grammar::Markdown;
        let goes_on = |c: char| is_in_name(c) && !(marks && c == '_');
        let inside = |at: usize| part.starts_with(is_in_name) && line[..at].chars().next_back().is_some_and(goes_on);
        let letters = self.folded(line);
        letters.match_indices(&part).any(|(at, _)| !inside(at) && self.is_news(line, at, start))
    }

    /// Takes the names of a line, given its first `MAX_LINE` bytes at most.
    fn read(&mut self, number: usize, line: &str, start: usize) {
        if !self.is_worth_reading(line, start) {
            return;
        }
        let mut tokens = std::mem::take(&mut self.tokens);
        let read = if self.attributes { tokens_of } else { names_of };
        read(self.highlighter, number, line, &mut tokens);
        let language = self.highlighter.language_of(number, line);
        settle(language, line, &mut tokens, || self.highlighter.has_quoted_names(self.text));
        self.take_all(language, line, 0..line.len(), start, &tokens, self.highlighter.is_text(number, line));
        self.tokens = tokens;
    }

    /// Takes the names among the tokens of `part` of a line.
    fn take_all(
        &mut self,
        language: &Language,
        line: &str,
        part: Range<usize>,
        start: usize,
        tokens: &[Token],
        is_text: bool,
    ) {
        self.steps += READ * part.len();
        let (mut end, mut next) = (part.start, 0);
        for (i, token) in tokens.iter().enumerate() {
            // In the text of a document a color may cover a sentence, or a part of a word.
            if is_text && token.kind == Kind::Annotation {
                continue;
            }
            let range = (token.start as usize).max(part.start)..(token.end as usize).min(part.end);
            if self.words {
                self.take_words(line, end..range.start, start, Kind::Name, &tokens[next..i]);
            }
            let name = name_in(language, line, token);
            // `@string` in C#, where `@s` is typed: until it is a keyword, the mark is no part of it.
            let is_marked = language.name == "C#" && self.before.ends_with('@');
            let name =
                name.map(|name| name.start + usize::from(is_marked && line[name.clone()].starts_with('@'))..name.end);
            let is_sentence = name.as_ref().is_some_and(|name| is_sentence(line, name));
            if let Some(range) = name.filter(|_| !is_sentence) {
                for name in names_in(&line[range.clone()]) {
                    let name = range.start + name.start..range.start + name.end;
                    let (may_be_own, is_member) = match token.kind {
                        Kind::Type | Kind::Constant => (true, self.members && names_a_member(line, tokens, i)),
                        // `row.null`
                        Kind::Property | Kind::Function => (!self.members, false),
                        // `"null"` of SQL is a name only with its quotes.
                        _ => (self.sql.is_some() && !self.is_quoted, false),
                    };
                    let role = if is_member { Role::Member } else { Role::Plain };
                    let is_reserved = may_be_own && is_reserved(language, &line[name.clone()], role);
                    self.take_word(line, name, start, token.kind, is_reserved);
                }
                // PHP declares a property as `$name`, and with it a variable where it is a parameter as well.
                if self.part.starts_with('$') && line[..range.start].ends_with('$') {
                    self.take(line, range.start - 1..range.end, start, token.kind);
                }
            } else if self.words && (is_sentence || matches!(token.kind, Kind::Comment | Kind::String)) {
                let kind = if is_sentence { Kind::String } else { token.kind };
                self.take_words(line, range.clone(), start, kind, &[]);
            }
            (end, next) = (range.end, i + 1);
        }
        if self.words {
            self.take_words(line, end..part.end, start, Kind::Name, &tokens[next..]);
        }
        self.forget_far_ones();
    }

    /// Takes the words of a stretch of a line. Around one that is in one of the `colors`, `_` is a mark, unless it is
    /// what somebody types.
    fn take_words(&mut self, line: &str, range: Range<usize>, start: usize, kind: Kind, colors: &[Token]) {
        let mut from = range.start;
        let mut next = 0;
        for part in line[range].split_inclusive(|c| !is_in_name(c)) {
            let whole = part.trim_end_matches(|c| !is_in_name(c));
            let (mut at, mut word) = (from, whole);
            if (word.starts_with('_') || word.ends_with('_')) && !self.part.starts_with('_') {
                next += colors[next..].iter().take_while(|t| t.end as usize <= from).count();
                if colors.get(next).is_some_and(|t| t.start as usize <= from) {
                    word = whole.trim_start_matches('_');
                    at += whole.len() - word.len();
                    word = word.trim_end_matches('_');
                }
            }
            if !word.is_empty() && !word.starts_with(char::is_numeric) {
                self.take(line, at..at + word.len(), start, kind);
            }
            from += part.len();
        }
    }
}

/// Whether neither a word nor a name of any language goes on with a character.
fn ends_word(c: char) -> bool {
    !is_in_name(c) && c != '-'
}

/// The first `most` bytes of a line, without a name that may go on behind them.
fn start_of(line: &str, most: usize, is_sql: bool) -> &str {
    let end = floor_char_boundary(line, most);
    if is_sql && end < line.len() {
        // `[a b]` is one name.
        let near = floor_char_boundary(line, end.saturating_sub(MAX_SQL_NAME));
        if let Some(open) = line[near..end].rfind('[').filter(|&open| !line[near + open..end].contains(']')) {
            return &line[..near + open];
        }
    }
    let goes_on = |c: char| !ends_word(c);
    if line[end..].starts_with(goes_on) { line[..end].trim_end_matches(goes_on) } else { &line[..end] }
}

/// The part of a name before `at` and the names of the document that start with it.
pub fn complete(text: &Text, highlighter: &Highlighter, at: usize) -> Completion {
    let at = text.clamp(at);
    let mut line = Line::default();
    line.go_to(text, highlighter, at);
    let Some(from) = line.part(text, at) else { return Completion { part: at..at, names: Vec::new() } };
    let before = text.slice(text.clamp(from.saturating_sub(MAX_LEAD)).max(line.start)..from);
    let sql = line.language.filter(|language| is_sql(language));
    let is_quoted = sql.is_some() && before.ends_with('"') && line.is_name(from..at);
    let words = is_in_words(text, highlighter, at) && !is_quoted;
    let own = text.line_of(at);
    let attributes = !words && is_at_attribute(highlighter, own, &line.text, from - line.start);
    if attributes {
        tokens_in(highlighter, own, &line.text, line.part.clone(), &mut line.tokens);
    }
    let mut search = Search {
        text,
        highlighter,
        at,
        part: text.slice(from..at),
        members: [".", "->", "::"].iter().any(|mark| before.trim_ascii_end().ends_with(mark)),
        is_quoted,
        before,
        words,
        attributes,
        any_case: line.language.is_some_and(names_ignore_case),
        sql,
        found: HashMap::new(),
        limit: usize::MAX,
        tokens: Vec::new(),
        steps: 0,
    };
    if let Some(language) = line.language {
        search.take_all(language, &line.text, line.part.clone(), line.start, &line.tokens, line.is_text);
    }
    let first = text.clamp(at.saturating_sub(REACH)).min(line.start);
    let before = text.slice(first..line.start);
    let mut left = before.as_str();
    let mut lines = text.lines_from(own + 1);
    let (mut above, mut below) = (own, own + 1);
    let mut body = String::new();
    while search.steps < MAX_STEPS {
        // How far away the next line is on either side.
        let up = (!left.is_empty()).then(|| at - (first + left.len()));
        let down = (below < text.line_count()).then(|| lines.offset() - at).filter(|&far| far < REACH);
        let nearest = up.into_iter().chain(down).min();
        let Some(nearest) = nearest.filter(|&far| far < search.limit) else { break };
        if up == Some(nearest) {
            above -= 1;
            let own = left.strip_suffix('\n').unwrap_or(left);
            let start = own.rfind('\n').map_or(0, |at| at + 1);
            left = &left[..start];
            // The first one may lack its start.
            if start == 0 && first > 0 {
                continue;
            }
            let line = own[start..].strip_suffix('\r').unwrap_or(&own[start..]);
            search.read(above, start_of(line, MAX_LINE, sql.is_some()), first + start);
        } else {
            let start = lines.offset();
            lines.next_start(&mut body, MAX_LINE);
            search.read(below, start_of(&body, MAX_LINE, sql.is_some()), start);
            below += 1;
        }
    }
    let names = search.found.into_values().filter(|at| !at.is_reserved);
    let mut names: Vec<_> = names.map(|at| (at.far, at.name, at.kind)).collect();
    names.sort_unstable_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    names.truncate(MAX_NAMES);
    Completion { part: from..at, names: names.into_iter().map(|(_, name, kind)| (name, kind)).collect() }
}

impl Document {
    /// Puts `name` in place of the part of a name before every cursor, and of what is selected. Nothing when the text
    /// would grow by more than `room`.
    pub fn put_name(
        &mut self,
        name: &str,
        highlighter: &Highlighter,
        room: usize,
        now_ms: u64,
    ) -> Option<Vec<LineEdit>> {
        let name = self.with_line_breaks(name);
        let mut line = Line::default();
        let mut ranges: Vec<Range<usize>> = Vec::with_capacity(self.selections().len());
        for range in self.selections().iter().map(|s| s.range()) {
            line.go_to(self.text(), highlighter, range.start);
            let start = line.part(self.text(), range.start).unwrap_or(range.start);
            // Two cursors may be in one name.
            let done = ranges.last().map_or(0, |last| last.end);
            let next = || self.text().slice(range.end..self.text().clamp(range.end + MAX_CHAR));
            let is_closed = line.closing(start, range.start).is_some_and(|mark| next().starts_with(mark));
            ranges.push(start.max(done)..range.end + usize::from(is_closed));
        }
        // Before there is a copy for each cursor.
        if outgrows(ranges.iter().map(|range| (range.len(), name.len())), room) {
            return None;
        }
        let edits = ranges.into_iter().map(|range| (range, name.clone())).collect();
        Some(self.apply(edits, Step::Other, now_ms))
    }
}
