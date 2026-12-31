//! Batch files. What a word is goes by its place in a command, so a line is read command by command and not word by
//! word: `if` is a keyword at the start of one, and text in `echo if`.

use super::Kind;
use super::lexer::{Class, Lexer, Sink, State};
use super::literals::LOWEST;
use super::parts::{Items, NO_ITEMS, ahead, near};
use super::spans::SPAN;

/// What a line leaves open for the next one; value: a [`Mode`], and above it how many blocks are open.
pub(super) const BATCH: u8 = SPAN + 1;
const _: () = assert!(BATCH < LOWEST);

const BLOCK: u8 = MODES.len() as u8;
const MAX_BLOCKS: u8 = u8::MAX / BLOCK - 1;

/// Bytes that a variable takes at most, with what it is changed by.
const MAX_VARIABLE: usize = 200;

/// What comes next, also in the next line when a caret joins it to this one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Command,
    /// What a command is given.
    Arguments,
    /// The same without numbers and constants.
    Text,
    /// What follows `for`, up to `do`.
    For,
    /// What stands in its brackets.
    List,
    /// What `if` asks for.
    Condition,
    /// What stands between two values.
    Comparison,
    /// The last value of a condition.
    Value,
    /// The name that `set` sets.
    Set,
    /// What `set /a` calculates.
    Calculation,
}

const MODES: [Mode; 10] = [
    Mode::Command,
    Mode::Arguments,
    Mode::Text,
    Mode::For,
    Mode::List,
    Mode::Condition,
    Mode::Comparison,
    Mode::Value,
    Mode::Set,
    Mode::Calculation,
];

/// A variable from where it is looked at to `end`. What is in front of its name are marks, what is behind it says how it
/// is changed, up to a mark at the end.
struct Variable {
    kind: Kind,
    name: usize,
    name_end: usize,
    end: usize,
}

struct Reader<'a, 'b, 'c> {
    lexer: &'a Lexer,
    line: &'a [u8],
    at: usize,
    mode: Mode,
    blocks: u8,
    /// A caret at the end of the line joins the next one to it.
    goes_on: bool,
    sink: &'b mut Sink<'c>,
}

impl Lexer {
    /// Reads the rest of a line, or up to where a place is due.
    #[inline(never)]
    pub(super) fn batch(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> usize {
        let open = state.top().filter(|frame| frame.0 == BATCH).map(|frame| frame.1);
        if open.is_some() {
            state.pop();
        }
        let open = open.unwrap_or(0);
        let mode = MODES[usize::from(open % BLOCK)];
        let mut reader = Reader { lexer: self, line, at, mode, blocks: open / BLOCK, goes_on: false, sink };
        if reader.is_in_string() {
            let from = reader.sink.token_start(at);
            let name_end = at + reader.sink.parts.items.depth as usize;
            reader.string(from);
            if reader.mode == Mode::Set {
                reader.name_with_marks(name_end);
            }
        }
        while reader.at < line.len() {
            // What the last step stopped in goes on at the next place.
            if reader.is_in_string() || reader.sink.leaves(reader.at, reader.at, Kind::Name) {
                return reader.leave(state);
            }
            match reader.mode {
                Mode::Calculation if reader.sink.parts.items != NO_ITEMS => reader.calculation(),
                _ if reader.sink.parts.items != NO_ITEMS => reader.operand(),
                // A caret here says that what comes next stands in the next line.
                _ if &line[reader.at..] == b"^" => reader.part(),
                Mode::Command => reader.command(),
                Mode::Condition | Mode::Comparison | Mode::Value => reader.condition(),
                Mode::Set => reader.set(),
                Mode::Calculation => reader.calculation(),
                Mode::Arguments | Mode::Text | Mode::For | Mode::List => reader.part(),
            }
        }
        if !reader.goes_on && reader.mode != Mode::List {
            reader.mode = Mode::Command;
        }
        reader.leave(state)
    }
}

/// Whether a byte ends the word that a command, a label or a value is.
fn ends_word(byte: u8) -> bool {
    byte.is_ascii_whitespace() || b"&|<>(),;=\"".contains(&byte)
}

/// The variable at `at`, in one of the forms `%name%`, `%name:a=b%`, `!name!`, `%1`, `%~dp0`, `%%i` and `%%~nxi`; also
/// `%%`, which is a percent sign.
fn variable(line: &[u8], at: usize) -> Option<Variable> {
    let count = |from: usize, is: &dyn Fn(u8) -> bool| near(line, from, MAX_VARIABLE).run(is);
    let is_change = |byte: u8| b"fdpnxsatz".contains(&byte.to_ascii_lowercase());
    let letter = |at: usize| line.get(at).is_some_and(u8::is_ascii_alphabetic);
    let mark = line[at];
    if mark == b'%' {
        let double = usize::from(line.get(at + 1) == Some(&b'%'));
        let from = at + 1 + double;
        let is_changed = line.get(from) == Some(&b'~');
        let changes = if is_changed { 1 + count(from + 1, &is_change).unwrap_or(0) } else { 0 };
        let next = from + changes;
        if double == 0 && line.get(next).is_some_and(|&b| b.is_ascii_digit() || b == b'*' && !is_changed) {
            return Some(Variable { kind: Kind::Constant, name: at, name_end: next + 1, end: next + 1 });
        }
        if double == 1 {
            // `%%name%%` is written for another file, which has it as `%name%`.
            let word = if is_changed { 0 } else { count(from, &|byte| byte.is_ascii_alphanumeric()).unwrap_or(0) };
            let is_other = word > 1 && line[from + word..].starts_with(b"%%");
            let name = if letter(next) { next } else { next - usize::from(changes > 1) };
            if letter(name) && !is_other {
                return Some(Variable { kind: Kind::Name, name, name_end: name + 1, end: name + 1 });
            }
            return Some(Variable { kind: Kind::Escape, name: at, name_end: from, end: from });
        }
    }
    let part = |byte: u8| !byte.is_ascii_whitespace() && !b"%!:\"<>|&^=*/\\,;~".contains(&byte);
    let name_end = at + 1 + count(at + 1, &part)?;
    let changes = if line.get(name_end) == Some(&b':') { count(name_end, &|b| b != mark)? } else { 0 };
    let end = name_end + changes;
    let is_one = name_end > at + 1 && line.get(end) == Some(&mark);
    is_one.then_some(Variable { kind: Kind::Name, name: at + 1, name_end, end: end + 1 })
}

impl Reader<'_, '_, '_> {
    /// Notes what is open where reading ends, and gives that place.
    fn leave(self, state: &mut State) -> usize {
        let open = self.blocks * BLOCK + self.mode as u8;
        if open > 0 {
            state.push(BATCH, open);
        }
        self.at
    }

    /// Whether reading stopped in a string.
    fn is_in_string(&self) -> bool {
        self.sink.parts.token.is_some()
    }

    fn byte(&self) -> u8 {
        self.line.get(self.at).copied().unwrap_or(0)
    }

    fn add(&mut self, end: usize, kind: Kind) {
        self.sink.add(self.line, self.at, end, kind);
        self.at = end;
    }

    fn skip_blanks(&mut self) {
        self.at += self.line[self.at..].iter().take_while(|byte| byte.is_ascii_whitespace()).count();
    }

    /// Where the letters, digits and marks of a word end that is here.
    fn name_end(&self) -> usize {
        self.lexer.name_end(self.line, self.at)
    }

    /// What the word up to `end` is anywhere, and in small letters if it has a meaning.
    fn word(&self, end: usize) -> (Option<Kind>, &'static str) {
        let known = std::str::from_utf8(&self.line[self.at..end]).ok().and_then(|word| self.lexer.known_word(word));
        known.map_or((None, ""), |(word, kind, _)| (Some(kind), word))
    }

    fn command(&mut self) {
        match self.byte() {
            b' ' | b'\t' | b'\r' | 0x0B | 0x0C | b',' | b';' | b'=' => self.at += 1,
            b'@' => self.add(self.at + 1, Kind::Operator),
            b'(' => {
                self.blocks = (self.blocks + 1).min(MAX_BLOCKS);
                self.add(self.at + 1, Kind::Punctuation);
            }
            b')' => self.close_block(),
            b':' => {
                self.label();
                // What is behind a label is never read.
                self.add(self.line.len(), Kind::Comment);
            }
            b'<' | b'>' => {
                self.part();
                self.skip_blanks();
                self.operand();
            }
            b'"' | b'%' | b'!' | b'^' | b'&' | b'|' => {
                self.mode = Mode::Arguments;
                self.part();
            }
            _ => self.command_word(),
        }
    }

    fn close_block(&mut self) {
        self.blocks = self.blocks.saturating_sub(1);
        self.add(self.at + 1, Kind::Punctuation);
        self.mode = Mode::Command;
    }

    fn command_word(&mut self) {
        let end = self.name_end();
        let (kind, word) = self.word(end);
        self.mode = Mode::Arguments;
        if kind != Some(Kind::Keyword) {
            // The rest of a path is none.
            let end = self.at + self.line[self.at..].iter().take_while(|&&byte| !ends_word(byte)).count();
            let is_name = |byte: &u8| {
                *byte == b'.' || matches!(self.lexer.classes[usize::from(*byte)], Class::Name | Class::Digit)
            };
            let is_whole = self.line[self.at..end].iter().all(is_name);
            return if is_whole { self.add(end.max(self.at + 1), Kind::Function) } else { self.operand() };
        }
        if word == "rem" && self.line.get(end).is_none_or(u8::is_ascii_whitespace) {
            return self.add(self.line.len(), Kind::Comment);
        }
        self.add(end, Kind::Keyword);
        match word {
            "if" => self.mode = Mode::Condition,
            "else" => self.mode = Mode::Command,
            "for" => self.mode = Mode::For,
            "set" => self.mode = Mode::Set,
            "goto" => {
                self.skip_blanks();
                self.label();
            }
            "call" => {
                self.skip_blanks();
                if self.byte() == b':' { self.label() } else { self.mode = Mode::Command }
            }
            "echo" | "title" | "prompt" => {
                self.mode = Mode::Text;
                self.skip_blanks();
                let end = self.name_end();
                let next =
                    ahead(self.line, end).run(|byte| byte.is_ascii_whitespace()).map(|gap| self.line.get(end + gap));
                let is_alone = next.is_some_and(|next| next.is_none_or(|&byte| ends_word(byte)));
                if is_alone && matches!(self.word(end).1, "on" | "off") {
                    self.add(end, Kind::Constant);
                }
            }
            _ => {}
        }
    }

    /// Reads a label with or without its colon, unless a part of it is a variable.
    fn label(&mut self) {
        let colon = usize::from(self.byte() == b':');
        let name = ahead(self.line, self.at + colon);
        let length = name.run(|byte| !ends_word(byte) && !b":+%!^".contains(&byte));
        let Some(length) = length.filter(|&length| length > 0) else { return };
        let name = name.bytes;
        if matches!(name.get(length), Some(b'%' | b'!')) {
            return;
        }
        if colon > 0 && name[..length].eq_ignore_ascii_case(b"eof") {
            return self.add(self.at + 1 + length, Kind::Constant);
        }
        self.add(self.at + colon, Kind::Punctuation);
        self.add(self.at + length, Kind::Function);
    }

    /// Reads `/a`, and gives its letter.
    fn option(&mut self) -> Option<u8> {
        let letter = self.line.get(self.at + 1).filter(|byte| self.byte() == b'/' && byte.is_ascii_alphabetic());
        let letter = letter.map(u8::to_ascii_lowercase)?;
        self.at += 2;
        Some(letter)
    }

    /// Reads the next step of what follows `if` up to the command.
    fn condition(&mut self) {
        if self.byte().is_ascii_whitespace() {
            return self.skip_blanks();
        }
        let end = self.name_end();
        let word = self.word(end).1;
        match self.mode {
            Mode::Condition => match word {
                _ if self.option().is_some() => {}
                "not" => self.add(end, Kind::Keyword),
                "exist" | "errorlevel" | "cmdextversion" => {
                    self.add(end, Kind::Keyword);
                    self.mode = Mode::Value;
                }
                "defined" => {
                    self.add(end, Kind::Keyword);
                    self.skip_blanks();
                    let length = ahead(self.line, self.at).run(|byte| !ends_word(byte));
                    self.mode = Mode::Value;
                    if let Some(length) = length.filter(|&length| length > 0)
                        && !self.line[self.at..self.at + length].iter().any(|byte| b"%!^".contains(byte))
                    {
                        self.add(self.at + length, Kind::Name);
                        self.mode = Mode::Command;
                    }
                }
                _ => self.operand(),
            },
            Mode::Comparison => {
                self.mode = Mode::Value;
                if self.line[self.at..].starts_with(b"==") {
                    self.add(self.at + 2, Kind::Operator);
                } else if matches!(word, "equ" | "neq" | "lss" | "leq" | "gtr" | "geq") {
                    self.add(end, Kind::Keyword);
                } else {
                    self.mode = Mode::Command;
                }
            }
            _ => self.operand(),
        }
    }

    /// Reads one word with the strings and variables in it, also `(%1)`. When it stops in one, the items say so, and
    /// whether a bracket is open.
    fn operand(&mut self) {
        let mode = std::mem::replace(&mut self.mode, Mode::Arguments);
        let mut open = std::mem::replace(&mut self.sink.parts.items, NO_ITEMS).depth > 1;
        while self.at < self.line.len() {
            if self.is_in_string() || self.sink.leaves(self.at, self.at, Kind::Name) {
                self.sink.parts.items.depth = 1 + u32::from(open);
                self.mode = mode;
                return;
            }
            match self.byte() {
                b'(' => (open, self.at) = (true, self.at + 1),
                b')' if open => (open, self.at) = (false, self.at + 1),
                byte if byte != b'"' && ends_word(byte) => break,
                _ => self.part(),
            }
        }
        self.mode = match mode {
            Mode::Condition => Mode::Comparison,
            Mode::Value => Mode::Command,
            _ => mode,
        };
    }

    fn set(&mut self) {
        self.skip_blanks();
        let option = self.option();
        self.skip_blanks();
        if option == Some(b'a') {
            self.mode = Mode::Calculation;
        }
        // What is set stands in the next line.
        if option == Some(b'a') || &self.line[self.at..] == b"^" {
            return;
        }
        let is_quoted = self.byte() == b'"';
        let from = self.at + usize::from(is_quoted);
        let rest = ahead(self.line, from).bytes;
        let ends: &[u8] = match () {
            () if is_quoted => b"=\"",
            () if self.blocks > 0 => b"=&|<>)",
            () => b"=&|<>",
        };
        let stops = |byte: &u8| ends.contains(byte);
        let length = rest.iter().position(stops).filter(|&end| rest[end] == b'=');
        self.mode = Mode::Text;
        let Some(length) = length else { return };
        if is_quoted {
            self.add(from, Kind::String);
        }
        let name = &rest[..length];
        if name.iter().any(|byte| b"%!^".contains(byte)) {
            self.name_with_marks(from + length);
        } else {
            self.skip_blanks();
            self.add(from + name.trim_ascii_end().len().max(self.at - from), Kind::Name);
            self.at = from + length;
            self.add(self.at + 1, Kind::Operator);
        }
        if is_quoted {
            self.string(self.at);
        }
    }

    /// Reads a name that is set up to `end`, with the strings and variables in it, and the sign behind it. When it stops
    /// in a string, the items say how much is left of the name.
    fn name_with_marks(&mut self, end: usize) {
        self.sink.parts.items = NO_ITEMS;
        self.mode = Mode::Text;
        while self.at < end && !self.is_in_string() {
            self.part();
        }
        if self.is_in_string() {
            self.sink.parts.items.depth = end.saturating_sub(self.at) as u32;
            self.mode = Mode::Set;
        } else if self.byte() == b'=' {
            self.add(self.at + 1, Kind::Operator);
        }
    }

    /// Reads what `set /a` calculates.
    fn calculation(&mut self) {
        let Items { indent: quotes, depth: mut open, .. } = std::mem::replace(&mut self.sink.parts.items, NO_ITEMS);
        let mut is_quoted = quotes > 0;
        while self.at < self.line.len() {
            if self.sink.leaves(self.at, self.at, Kind::Name) {
                self.sink.parts.items = Items { indent: u8::from(is_quoted), depth: open, ..NO_ITEMS };
                return;
            }
            let byte = self.byte();
            let found = if matches!(byte, b'%' | b'!') { variable(self.line, self.at) } else { None };
            match byte {
                b'"' => {
                    is_quoted = !is_quoted;
                    self.add(self.at + 1, Kind::String);
                }
                b'&' | b'|' | b'<' | b'>' if !is_quoted => break,
                b')' if open == 0 && !is_quoted => break,
                b'^' if !is_quoted => {
                    self.part();
                    if self.goes_on {
                        return;
                    }
                }
                b'(' | b')' => {
                    open = if byte == b'(' { open + 1 } else { open.saturating_sub(1) };
                    self.add(self.at + 1, Kind::Punctuation);
                }
                _ if byte.is_ascii_whitespace() => self.at += 1,
                _ if byte.is_ascii_digit() => self.at = self.lexer.number(self.line, self.at, self.sink),
                _ => match found {
                    Some(found) if found.kind != Kind::Escape => self.add_variable(&found),
                    _ if self.lexer.class(self.line, self.at) == Class::Name && byte != b'-' => {
                        let length = self.line[self.at..].iter();
                        let length = length.take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || **b >= 0x80);
                        self.add(self.at + length.count(), Kind::Name);
                    }
                    _ => {
                        let same = self.line[self.at..].iter().take(2).take_while(|&&b| b == byte).count();
                        let end = self.at + same;
                        self.add(end + usize::from(self.line.get(end) == Some(&b'=')), Kind::Operator);
                    }
                },
            }
        }
        self.mode = Mode::Arguments;
    }

    /// Reads on in a string whose first bytes, from `from` on, were looked at.
    fn string(&mut self, from: usize) {
        let mut plain = from;
        while self.at < self.line.len() {
            if self.sink.leaves(plain, self.at, Kind::String) {
                self.sink.parts.token = Some((plain, Kind::String));
                return;
            }
            let found = if matches!(self.byte(), b'%' | b'!') { variable(self.line, self.at) } else { None };
            if let Some(found) = found {
                self.sink.add(self.line, plain, self.at, Kind::String);
                self.add_variable(&found);
                plain = self.at;
                continue;
            }
            self.at += 1;
            if self.line[self.at - 1] == b'"' {
                break;
            }
        }
        self.sink.add(self.line, plain, self.at, Kind::String);
    }

    fn add_variable(&mut self, found: &Variable) {
        self.add(found.name, Kind::Punctuation);
        self.add(found.name_end, found.kind);
        if found.end > found.name_end {
            self.add(found.end - 1, Kind::Escape);
            self.add(found.end, Kind::Punctuation);
        }
    }

    /// Reads the next piece of what a command is given.
    fn part(&mut self) {
        let byte = self.byte();
        match byte {
            b'"' => {
                self.at += 1;
                self.string(self.at - 1);
            }
            b'%' | b'!' => match variable(self.line, self.at) {
                Some(found) => self.add_variable(&found),
                None => self.at += 1,
            },
            b'^' => {
                self.goes_on = self.at + 1 == self.line.len();
                let next = self.line[self.at + 1..].iter().skip(1).take_while(|&&b| b & 0xC0 == 0x80).count();
                self.add((self.at + 2 + next).min(self.line.len()), Kind::Escape);
            }
            b'&' | b'|' => {
                let same = self.line[self.at..].iter().take(2).take_while(|&&b| b == byte).count();
                self.add(self.at + same, Kind::Operator);
                self.mode = Mode::Command;
            }
            b'<' | b'>' => {
                let same = self.line[self.at..].iter().take(2).take_while(|&&b| b == byte).count();
                let end = self.at + same;
                self.add(end + usize::from(self.line.get(end) == Some(&b'&')), Kind::Operator);
                self.skip_blanks();
                let end = self.name_end();
                if self.word(end).0 == Some(Kind::Constant) {
                    self.add(end, Kind::Constant);
                }
            }
            b'(' if self.mode == Mode::For => {
                self.mode = Mode::List;
                self.add(self.at + 1, Kind::Punctuation);
            }
            b')' if self.mode == Mode::List => {
                self.mode = Mode::For;
                self.add(self.at + 1, Kind::Punctuation);
            }
            b')' if self.blocks > 0 && self.mode != Mode::For => self.close_block(),
            _ => self.argument(),
        }
    }

    /// Reads a word that is no more than that, or a mark.
    fn argument(&mut self) {
        let end = self.name_end();
        if end == self.at {
            self.at += 1;
            return;
        }
        let (kind, word) = self.word(end);
        let ends = |byte: Option<&u8>| byte.is_none_or(|&byte| ends_word(byte));
        let is_whole = ends(self.at.checked_sub(1).map(|at| &self.line[at])) && ends(self.line.get(end));
        match self.mode {
            Mode::For if is_whole && matches!(word, "in" | "do") => {
                self.add(end, Kind::Keyword);
                self.mode = if word == "do" { Mode::Command } else { Mode::For };
            }
            Mode::Text => {}
            _ if is_whole && kind == Some(Kind::Constant) => self.add(end, Kind::Constant),
            _ if is_whole && self.line[self.at..end].iter().all(u8::is_ascii_digit) => self.add(end, Kind::Number),
            _ => {}
        }
        self.at = end;
    }
}
