//! Strings, characters and names that some languages write in ways the tables cannot say. What is read wrongly here
//! would color the rest of a file as a string, so where a mark may mean two things, it opens nothing.

use super::Kind;
use super::documents::{RAW_TEXT, blanks, is_blank_byte as is_blank};
use super::dollars;
use super::elements::LAST_PAIR;
use super::languages::{Dialect, Interpolation};
use super::lexer::{
    Class, DEPTH, JOINED, Lexer, PARENS, Sink, State, WITH_CODE, hash, is_called, regex_end, starts_value,
};
use super::parts::{LOOK, Look, ahead, before, gap_end, near, up_to};

// Frame tags, below those of `lexer.rs` and above every index of a quote.
const DELIMITED: u8 = PARENS - 1; // `q{...}` and `~w(...)`; value: the mark in DELIMITERS, with the depth of brackets
const SIGIL: u8 = PARENS - 2; // the same with `#{code}` inside
const FIRST: u8 = PARENS - 3; // the first of the two parts of `s/.../.../`
const NAMED: u8 = PARENS - 4; // the same as DELIMITED with `$name` inside
const HERE: u8 = PARENS - 5; // PowerShell's `@"`; value: its quote
const RAW: u8 = PARENS - 6; // R's `r"---(`; value: dashes, with bits for the bracket and the quote
const QUASI: u8 = PARENS - 7; // Haskell's `[name|...|]`
pub(super) const POD: u8 = PARENS - 8; // documentation between `=word` and `=cut`, or `=begin` and `=end`
pub(super) const END: u8 = PARENS - 9; // what follows `__END__`
const NAMED_FIRST: u8 = PARENS - 10; // the same as FIRST with `$name` inside, before a NAMED
pub(super) const LOWEST: u8 = NAMED_FIRST; // of those above
// A command of a shell in backticks inside a string; value: whether reading it has started.
pub(super) const TICKS: u8 = RAW_TEXT + 1;
pub(super) const NEW_TICKS: (u8, u8) = (TICKS, 0);
// Lines up to one with a word on it. The tags from here on hold a part of the word's hash, whose rest is the value, and:
const TEXT: u8 = 64;
const INDENTED: u8 = 64; // blanks may stand before the word
pub(super) const PLAIN: u8 = 32; // no code and no names are in the lines
const LAST_TEXT: u8 = TEXT + (INDENTED | PLAIN | (PLAIN - 1));
// Those of `elements.rs` end below, and those of strings with code start above.
const _: () = assert!(LAST_PAIR < TEXT && LAST_TEXT < JOINED);

/// Whether a frame with this tag is a text up to a line with a word on it.
pub(super) fn is_text(tag: u8) -> bool {
    (TEXT..=LAST_TEXT).contains(&tag)
}

/// What the frame of a text remembers of the word that ends it. One word in 8,192 passes for another.
pub(super) fn text_frame(word: &[u8], bits: u8) -> (u8, u8) {
    let hash = hash(word) % (u32::from(PLAIN) << 8);
    (TEXT + (bits | (hash >> 8) as u8), hash as u8)
}

/// Bytes before `<<` searched for the brackets of a calculation in shells.
const CALCULATION: usize = 200;

/// What may stand around a string in Perl and Elixir. Those from the comma on also follow a short name, as in `y => 1`,
/// and count only where Perl expects a pattern.
const DELIMITERS: &[u8] = b"/|\"'`([{<!#~%@^,:;=.-+*&?";
const COMMA: u8 = 15;
const DELIMITER: u8 = 0x1F;
const DEPTH_STEP: u8 = 0x20;

const DASHES: u8 = 0x1F;
const BRACKETS: [(u8, u8); 3] = [(b'(', b')'), (b'[', b']'), (b'{', b'}')];

/// Bytes a character such as `'\x10FFFF'` takes at most.
const MAX_CHARACTER: usize = 16;

/// Bytes searched for what tells a quotation from a list in Haskell, and a string from a division in Groovy.
const NEAR: usize = 1000;

/// Bytes of a name in quotes in SQL.
pub(crate) const MAX_SQL_NAME: usize = 128;
/// The place of the strings of SQL in which a backslash means something among its quotes.
pub(super) const SQL_ESCAPED: usize = 2;

/// The bits that hold how many quotes more than three a string of C# has.
const MORE_QUOTES: u8 = 0x0F;

fn closing(open: u8) -> u8 {
    match open {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        same => same,
    }
}

fn delimiter(byte: u8) -> Option<u8> {
    DELIMITERS.iter().position(|&b| b == byte).map(|i| i as u8)
}

/// The end of the character at `at`.
pub(super) fn after_character(line: &[u8], at: usize) -> usize {
    at + 1 + line[at + 1..].iter().take_while(|&&b| b & 0xC0 == 0x80).count()
}

fn find(line: &[u8], from: usize, mark: &[u8]) -> Option<usize> {
    line.get(from..)?.windows(mark.len()).position(|w| w == mark).map(|i| from + i)
}

/// The mark that closes a string of ordinary length on the same line, past those behind a backslash.
fn close_of(line: &[u8], from: usize, close: u8) -> Option<usize> {
    let line = up_to(line, from + LOOK).bytes;
    let mut at = from;
    while at < line.len() && line[at] != close {
        at += 1 + usize::from(line[at] == b'\\');
    }
    (at < line.len()).then_some(at)
}

/// Marks that Haskell's operators are made of.
fn is_symbol(byte: u8) -> bool {
    b"!#$%&*+./<=>?@\\^|-~:".contains(&byte)
}

impl Lexer {
    /// Reads what starts at `at` and is the language's own; nothing when the tables say how to read it.
    pub(super) fn literal(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let byte = line[at];
        match self.language.dialect {
            Dialect::None | Dialect::Batch | Dialect::Groovy | Dialect::Nix | Dialect::Properties => None,
            Dialect::Sql if byte != b'\'' => self.sql_name(line, at, sink),
            Dialect::Sql => None,
            Dialect::CSharp => self.csharp(line, at, state, sink),
            Dialect::Haskell => self.haskell(line, at, state, sink),
            // `is empty` between two of them is one name.
            Dialect::Kotlin | Dialect::Swift if byte == b'`' => {
                let length = ahead(line, at + 1).bytes.iter().position(|&b| b == b'`').filter(|&length| length > 0)?;
                Some(self.whole_name(line, at, at + length + 2, sink))
            }
            Dialect::Swift if byte == b'#' => self.swift_string(line, at, state, sink),
            Dialect::Kotlin | Dialect::Swift => None,
            Dialect::Zig if line[at..].starts_with(b"\\\\") => add(line, at, line.len(), Kind::String, sink),
            Dialect::Zig if line[at..].starts_with(b"@\"") => {
                add(line, at, close_of(line, at + 2, b'"')? + 1, Kind::Name, sink)
            }
            Dialect::Zig => None,
            Dialect::R if byte == b'`' => {
                let end = ahead(line, at + 1).bytes.iter().position(|&b| b == b'`').map_or(at + 1, |i| at + i + 2);
                add(line, at, end, if end > at + 1 { Kind::Name } else { Kind::Operator }, sink)
            }
            // `.5`; in other places a dot starts a name.
            Dialect::R if byte == b'.' => {
                (self.class(line, at + 1) == Class::Digit).then(|| self.number(line, at, sink))
            }
            Dialect::R => None,
            Dialect::Elixir => self.elixir(line, at, state, sink),
            Dialect::Perl => self.perl(line, at, state, sink),
            Dialect::PowerShell => self.powershell(line, at, state, sink),
            // A dash inside a name is part of it, but none starts one.
            Dialect::Terraform if byte == b'-' => add(line, at, at + 1, Kind::Operator, sink),
            Dialect::Terraform => heredoc(line, at, sink),
            Dialect::Docker => shell_text(line, at, false, sink),
            // `#size` is a private member.
            Dialect::Script => (byte == b'#' && self.class(line, at + 1) == Class::Name)
                .then(|| self.whole_name(line, at, self.name_end(line, at + 1), sink)),
            Dialect::Shell => shell_text(line, at, true, sink),
            Dialect::Php => php_text(line, at, sink),
            Dialect::Ruby => self.ruby(line, at, state, sink),
        }
    }

    /// Reads on from the name between `at` and `end`, when it opens a string or goes on in a way of its own.
    pub(super) fn literal_after(
        &self,
        line: &[u8],
        at: usize,
        end: &mut usize,
        state: &mut State,
        sink: &mut Sink,
    ) -> Option<usize> {
        match self.language.dialect {
            Dialect::Elixir => *end = tail(line, *end),
            // Commands have dashes in their names, and members have not: `$a.Count-1`.
            Dialect::PowerShell if at > 0 && line[at - 1] == b'.' => {
                *end = at + line[at..*end].iter().position(|&b| b == b'-').unwrap_or(*end - at);
            }
            Dialect::R if matches!(line[at..*end], [b'r' | b'R']) => return raw(line, at, *end, state, sink),
            Dialect::Perl | Dialect::Ruby if at == 0 && ends_code(line, self.language.dialect) => {
                sink.after.push(END, 0);
                return add(line, at, *end, Kind::Directive, sink);
            }
            // `{y}` and `y =>` are keys, whatever the word means elsewhere.
            Dialect::Perl
                if (at > 0 && line[at - 1] == b'{' && line.get(*end) == Some(&b'}'))
                    || gap_end(line, *end).is_some_and(|next| line[next..].starts_with(b"=>")) =>
            {
                return add(line, at, *end, Kind::Name, sink);
            }
            Dialect::Perl => return self.perl_string(line, at, *end, state, sink),
            _ => {}
        }
        None
    }

    /// Adds a name with marks of its own, in which no word means something else.
    pub(super) fn whole_name(&self, line: &[u8], at: usize, end: usize, sink: &mut Sink) -> usize {
        let kind = if is_called(line, end) {
            Kind::Function
        } else if sink.is_after_dot() {
            Kind::Property
        } else {
            Kind::Name
        };
        sink.add(line, at, end, kind);
        end
    }

    /// `#"a "b" \(c)"#`, in which neither quotes nor code mean anything.
    fn swift_string(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        // More than fit into a state open nothing, and are not counted again at each of them.
        let hashes = near(line, at, 0x40).run(|b| b == b'#')?;
        let rest = &line[at + hashes..];
        let tag = self.language.quotes.iter().position(|quote| rest.starts_with(quote.open.as_bytes()))?;
        let open = at + hashes + self.language.quotes[tag].open.len();
        Some(self.open_quote(line, at, open, tag, 0x80 | hashes as u8, state, sink))
    }

    /// `@"a\"`, `$@"a\{b}"`, `"""a"b"""` and `$$"""{a {{b}}}"""`; the tables know the others.
    #[inline(never)]
    fn csharp(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        // The first of these marks was looked at with all of them.
        if at > 0 && matches!(line[at - 1], b'$' | b'@') {
            return None;
        }
        let marks = ahead(line, at).run(|b| matches!(b, b'$' | b'@'))?;
        let (open, dollars) = (at + marks, line[at..at + marks].iter().filter(|&&b| b == b'$').count());
        let quotes = line[open..].iter().take_while(|&&b| b == b'"').count();
        if dollars < marks && quotes > 0 {
            return Some(self.open_quote(line, at, open + 1, 1, u8::from(dollars > 0) * WITH_CODE, state, sink));
        }
        if quotes < 3 {
            return None;
        }
        // As many as a state can tell apart.
        let code = if dollars > 0 { WITH_CODE | ((dollars - 1).min(3) as u8) << 4 } else { 0 };
        let value = (quotes - 3).min(usize::from(MORE_QUOTES)) as u8 | code;
        Some(self.open_quote(line, at, open + quotes, 0, value, state, sink))
    }

    /// Reads on in a string of C# between three quotes or more, which as many end. As many braces as it has dollars in
    /// front open code, and those before them are text.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    pub(super) fn in_raw_quotes(
        &self,
        line: &[u8],
        mut from: usize,
        mut at: usize,
        value: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        let quotes = usize::from(value & MORE_QUOTES) + 3;
        let braces = if value & WITH_CODE == 0 { usize::MAX } else { usize::from(value >> 4 & 3) + 1 };
        loop {
            at = sink.next_mark(line, at, |b| matches!(b, b'"' | b'{'));
            if at == line.len() {
                break;
            }
            if sink.leaves(from, at, Kind::String) {
                return at;
            }
            let mark = line[at];
            let run = line[at..].iter().take_while(|&&b| b == mark).count();
            at += run;
            if mark == b'"' && run >= quotes {
                state.pop();
                sink.add(line, from, at, Kind::String);
                return at;
            }
            if mark == b'{'
                && run >= braces
                && let Some((end, opened)) =
                    self.interpolated(Interpolation::Braces, true, line, from, at - 1, state, sink)
            {
                if opened {
                    return end;
                }
                from = end;
            }
        }
        sink.add(line, from, line.len(), Kind::String);
        line.len()
    }

    /// Opens the command in backticks at `at` in a string whose text before it starts at `from`.
    #[inline(never)]
    pub(super) fn open_ticks(
        &self,
        line: &[u8],
        from: usize,
        at: usize,
        state: &mut State,
        sink: &mut Sink,
    ) -> Option<(usize, bool)> {
        if self.language.dialect != Dialect::Shell || next_tick(line, at + 1, sink).is_none() {
            return None;
        }
        // A string in it takes a place too.
        if sink.outer + state.depth() + 2 > DEPTH || !state.push(NEW_TICKS.0, NEW_TICKS.1) {
            sink.deep.get_or_insert(at + 1);
            return None;
        }
        sink.add(line, from, at, Kind::String);
        sink.add(line, at, at + 1, Kind::Operator);
        Some((at + 1, true))
    }

    /// `"a b"`, `` `a b` `` and `[a b]` are names, as far as they look like one: MySQL has strings in double quotes, and
    /// brackets behind a value choose one of a list.
    #[inline(never)]
    fn sql_name(&self, line: &[u8], at: usize, sink: &mut Sink) -> Option<usize> {
        let (open, start) = (line[at], at + 1);
        let near = near(line, start, MAX_SQL_NAME + 1).bytes;
        let name = &near[..near.iter().position(|&b| b == closing(open))?];
        let end = start + name.len();
        let is_part = |&b: &u8| is_word(b) || b" -$#@".contains(&b);
        let is_plain = name.iter().all(is_part) && name.iter().any(|&b| is_word(b) && !b.is_ascii_digit());
        // A mark that stands twice stands for itself.
        if !is_plain || name.trim_ascii().len() < name.len() || line.get(end + 1) == Some(&open) {
            return None;
        }
        if open == b'[' {
            let touches = at > 0 && (is_word(line[at - 1]) || b")]\"`".contains(&line[at - 1]));
            if touches || !starts_value(sink.previous) {
                return None;
            }
        }
        let marks = if open == b'[' { Kind::Punctuation } else { Kind::String };
        let kind = match () {
            () if is_called(line, end + 1) => Kind::Function,
            () if sink.is_after_dot() => Kind::Property,
            () => Kind::Name,
        };
        sink.add(line, at, start, marks);
        sink.add(line, start, end, kind);
        add(line, end, end + 1, marks, sink)
    }

    /// Reads on in what is open; what came before on this line starts at `from`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn in_literal(
        &self,
        line: &[u8],
        from: usize,
        at: usize,
        tag: u8,
        value: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        // A code block in a Markdown quote has its mark before the line.
        let starts = from == at && at == sink.parts.start;
        let embedded = sink.outer > 0;
        if is_text(tag) && self.language.dialect == Dialect::Sql {
            let (frame, depth) = ((tag, value), state.depth() - 1);
            let end = sink.search(line, at, (depth, frame), || dollars::end_of(line, at, frame));
            if end.is_some() {
                state.pop();
            }
            let end = end.map_or(line.len(), |end| end.end);
            sink.add(line, from, end, Kind::String);
            return end;
        }
        let mut close = |mark: Option<usize>, kind: Kind| {
            let end = mark.unwrap_or(line.len());
            if mark.is_some() {
                state.pop();
            }
            sink.add(line, from, end, kind);
            end
        };
        if is_text(tag) {
            let end = if starts { self.text_end(line, at, tag, value, embedded) } else { None };
            if end.is_some() || (tag - TEXT) & PLAIN != 0 {
                return close(end, Kind::String);
            }
            let (escape, style) = match self.language.dialect {
                Dialect::Terraform => (None, Interpolation::Template),
                Dialect::Ruby => (Some(b'\\'), Interpolation::Hash),
                Dialect::Perl => (Some(b'\\'), Interpolation::Names),
                Dialect::Php => (Some(b'\\'), Interpolation::Dollar),
                _ => (Some(b'\\'), Interpolation::Shell),
            };
            return self.in_text(line, from, at, escape, style, state, sink);
        }
        match tag {
            END => close(None, Kind::Comment),
            POD => {
                let end: &[u8] = if self.language.dialect == Dialect::Ruby { b"=end" } else { b"=cut" };
                let ends = starts && line[at..].starts_with(end) && self.class(line, at + 4) != Class::Name;
                close(ends.then_some(line.len()), Kind::Comment)
            }
            QUASI => close(find(line, at, b"|]").map(|i| i + 2), Kind::String),
            RAW => in_raw(line, from, at, value, state, sink),
            HERE if starts && line[at..].starts_with(&[value, b'@']) => close(Some(at + 2), Kind::String),
            HERE if value == b'"' => self.in_text(line, from, at, Some(b'`'), Interpolation::Parens, state, sink),
            HERE => close(None, Kind::String),
            _ => self.in_delimited(line, from, at, tag, value, state, sink),
        }
    }

    /// Where the word ends that ends a text, if it stands at `at`, where its line starts.
    fn text_end(&self, line: &[u8], at: usize, tag: u8, value: u8, embedded: bool) -> Option<usize> {
        let dialect = self.language.dialect;
        let bits = (tag - TEXT) & (INDENTED | PLAIN);
        let from = at
            + if bits & INDENTED == 0 && !embedded {
                0
            } else if matches!(dialect, Dialect::Shell | Dialect::Docker) && !embedded {
                line[at..].iter().take_while(|&&b| b == b'\t').count()
            } else {
                blanks(&line[at..])
            };
        let end = match dialect {
            // Code goes on behind it, but never with another word.
            Dialect::Php => {
                let end = from + line[from..].iter().take_while(|&&b| is_word(b)).count();
                let next = line.get(gap_end(line, end)?);
                next.is_none_or(|&b| !is_word(b) && !matches!(b, b'$' | b'"' | b'\'')).then_some(end)?
            }
            Dialect::Terraform => from + line[from..].trim_ascii_end().len(),
            _ => line.len(),
        };
        let is_end = (1..=LOOK).contains(&(end - from)) && text_frame(&line[from..end], bits) == (tag, value);
        is_end.then_some(if dialect == Dialect::Terraform { line.len() } else { end })
    }

    /// Reads a line of text that may hold code and names.
    #[allow(clippy::too_many_arguments)]
    fn in_text(
        &self,
        line: &[u8],
        mut from: usize,
        mut at: usize,
        escape: Option<u8>,
        style: Interpolation,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        let leads = style.leads();
        loop {
            at = sink.next_mark(line, at, |b| Some(b) == escape || leads.contains(&b));
            if at == line.len() {
                break;
            }
            if sink.leaves(from, at, Kind::String) {
                return at;
            }
            if Some(line[at]) == escape && at + 1 < line.len() {
                sink.add(line, from, at, Kind::String);
                from = after_character(line, at + 1);
                sink.add(line, at, from, Kind::Escape);
                at = from;
            } else if Some(line[at]) != escape
                && let Some((end, opened)) = self.interpolated(style, false, line, from, at, state, sink)
            {
                if opened {
                    return end;
                }
                (from, at) = (end, end);
            } else {
                at += 1;
            }
        }
        sink.add(line, from, at, Kind::String);
        at
    }

    /// Opens a string with the mark at `at`, whose letters start at `from`.
    fn open_delimited(
        &self,
        line: &[u8],
        from: usize,
        at: usize,
        tag: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> Option<usize> {
        let value = delimiter(*line.get(at)?)?;
        // Too deep to be remembered; coloring nothing is better than losing the end.
        state.push(tag, value).then(|| self.in_delimited(line, from, at + 1, tag, value, state, sink))
    }

    #[allow(clippy::too_many_arguments)]
    fn in_delimited(
        &self,
        line: &[u8],
        mut from: usize,
        mut at: usize,
        mut tag: u8,
        mut value: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        // Elixir does not count brackets inside of brackets.
        let nests = self.language.dialect != Dialect::Elixir;
        while at < line.len() {
            let open = DELIMITERS[usize::from(value & DELIMITER) % DELIMITERS.len()];
            let (byte, close) = (line[at], closing(open));
            if sink.leaves(from, at, Kind::String) {
                state.pop();
                state.push(tag, value);
                return at;
            }
            if byte == b'\\' {
                at = (at + 2).min(line.len());
            } else if byte == close && value >= DEPTH_STEP {
                value -= DEPTH_STEP;
                at += 1;
            } else if byte == close && matches!(tag, FIRST | NAMED_FIRST) && open == close {
                tag = second_of(tag);
                at += 1;
            } else if byte == close {
                at += 1;
                state.pop();
                if matches!(tag, FIRST | NAMED_FIRST) {
                    // `s{...} {...}`: the second part has marks of its own.
                    if let Some(next) = gap_end(line, at)
                        && let Some(second) = line.get(next).and_then(|&b| delimiter(b))
                        && state.push(second_of(tag), second)
                    {
                        (tag, value, at) = (second_of(tag), second, next + 1);
                        continue;
                    }
                }
                let end = self.name_end(line, at);
                sink.add(line, from, end, Kind::String);
                return end;
            } else if byte == open && nests {
                // Deeper brackets than fit are not counted.
                value = if value >= 0xE0 { value } else { value + DEPTH_STEP };
                at += 1;
            } else if tag == SIGIL && byte == b'#' {
                state.set(value);
                if let Some((end, _)) = self.interpolated(Interpolation::Hash, false, line, from, at, state, sink) {
                    return end;
                }
                at += 1;
            } else if byte == b'$'
                && open != b'\''
                && matches!(tag, NAMED | NAMED_FIRST)
                && let Some((end, _)) = self.interpolated(Interpolation::Names, false, line, from, at, state, sink)
            {
                (from, at) = (end, end);
            } else {
                at += 1;
            }
        }
        state.pop();
        state.push(tag, value);
        sink.add(line, from, at, Kind::String);
        at
    }

    fn haskell(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let rest = &line[at..];
        match rest[0] {
            b'-' => {
                // `-->` and `|--` are operators.
                let dashes = rest.iter().take_while(|&&b| b == b'-').count();
                if dashes == 1 {
                    return None;
                }
                let marks = rest.iter().take_while(|&&b| is_symbol(b)).count();
                let alone = dashes == marks && !(at > 0 && is_symbol(line[at - 1]));
                let (end, kind) = if alone { (line.len(), Kind::Comment) } else { (at + marks, Kind::Operator) };
                add(line, at, end, kind, sink)
            }
            b'\'' => {
                // An apostrophe is also part of a name, and stands before the names of types and in templates.
                let escaped = rest.get(1) == Some(&b'\\') && rest.len() > 2;
                let from = if escaped { after_character(line, at + 2) } else { at + 1 };
                let near = up_to(line, from + MAX_CHARACTER).bytes;
                let end = if escaped {
                    near.get(from..)?.iter().position(|b| !b.is_ascii_alphanumeric()).map(|i| from + i)
                } else {
                    rest.get(1).filter(|&&b| b != b'\'').map(|_| after_character(line, from))
                };
                let Some(end) = end.filter(|&end| line.get(end) == Some(&b'\'')) else {
                    return add(line, at, at + 1, Kind::Operator, sink);
                };
                if !escaped {
                    return add(line, at, end + 1, Kind::String, sink);
                }
                sink.add(line, at, at + 1, Kind::String);
                sink.add(line, at + 1, end, Kind::Escape);
                add(line, end, end + 1, Kind::String, sink)
            }
            b'{' if rest.starts_with(b"{-#") => {
                add(line, at, at + find(ahead(line, at).bytes, 0, b"#-}")? + 3, Kind::Directive, sink)
            }
            b'#' if at == 0 && rest.starts_with(b"#!") => add(line, at, line.len(), Kind::Comment, sink),
            b'[' => {
                let name = ahead(line, at + 1).run(|b| b.is_ascii_alphanumeric() || b"_.'".contains(&b))?;
                let body = at + name + 2;
                if !rest.get(1).is_some_and(u8::is_ascii_alphabetic) || line.get(body - 1) != Some(&b'|') {
                    return None;
                }
                // `[x|x<-xs]` is a list.
                let look = up_to(line, body + NEAR);
                let near = look.bytes;
                let last = body.max(near.len() - 1);
                let is_quote = sink.near.quote.find(body..last, |at| near[at..].starts_with(b"|]")) < last;
                let list = !is_quote && (near[body..].contains(&b']') || look.is_cut);
                if list || !state.push(QUASI, 0) {
                    return None;
                }
                Some(self.in_literal(line, at, body, QUASI, 0, state, sink))
            }
            _ => None,
        }
    }

    fn elixir(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let (before, next) = (at.checked_sub(1).map_or(b' ', |i| line[i]), *line.get(at + 1)?);
        match line[at] {
            b':' if before != b':' && self.class(line, at + 1) == Class::Name => {
                add(line, at, tail(line, self.name_end(line, at + 1)), Kind::Constant, sink)
            }
            // `?a` is a character, and so is `?"`.
            b'?' if !is_blank(next) => {
                let escaped = next == b'\\' && at + 2 < line.len();
                add(line, at, after_character(line, at + 1 + usize::from(escaped)), Kind::String, sink)
            }
            b'~' if next.is_ascii_alphabetic() => {
                let raw = next.is_ascii_uppercase();
                let more = |b: &&u8| raw && (b.is_ascii_uppercase() || b.is_ascii_digit());
                let open = at + 2 + line[at + 2..].iter().take_while(more).count();
                let rest = &line[open..];
                if let Some(tag) = [b"\"\"\"", b"'''"].iter().position(|mark| rest.starts_with(*mark)) {
                    return Some(self.open_quote(line, at, open + 3, tag, u8::from(raw) << 7, state, sink));
                }
                let fits = rest.first().is_some_and(|b| b"/|\"'([{<".contains(b));
                let tag = if raw { DELIMITED } else { SIGIL };
                if fits { self.open_delimited(line, at, open, tag, state, sink) } else { None }
            }
            _ => None,
        }
    }

    /// Ruby's texts, `%w[...]`, `/.../`, `$/`, `?"` and lines of documentation.
    fn ruby(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let (byte, next) = (line[at], line.get(at + 1).copied().unwrap_or(b' '));
        match byte {
            b'=' => {
                let opens = at == 0 && line.starts_with(b"=begin") && self.class(line, 6) != Class::Name;
                (opens && state.push(POD, 0)).then(|| add(line, at, line.len(), Kind::Comment, sink))?
            }
            b'$' => b"/\"'`\\,;.!&+-<>:?@~=*$".contains(&next).then(|| add(line, at, at + 2, Kind::Name, sink))?,
            b'?' => {
                let opens = starts_value(sink.previous) && b"\"'`/%#<\\".contains(&next);
                let last = at + 1 + usize::from(next == b'\\' && at + 2 < line.len());
                opens.then(|| add(line, at, after_character(line, last), Kind::String, sink))?
            }
            _ => {
                // `puts <<EOS`, `puts /a/`: behind a name, only blanks on one side tell it from `a << b` and `a / b`.
                let apart = at > 0 && is_blank(line[at - 1]) && !is_blank(next);
                let argument = !starts_value(sink.previous);
                if argument && !apart || self.is_ruby_value(line, at, sink.previous) {
                    return None;
                }
                match byte {
                    // `list <<item` appends more often than it opens a text, whose word has capitals.
                    b'<' if argument && line.get(at + 2).is_some_and(u8::is_ascii_lowercase) && !prints(line, at) => {
                        None
                    }
                    b'<' => ruby_text(line, at, sink),
                    b'%' => {
                        let letter = b"wWiIqQrxs".contains(&next);
                        let open = at + 1 + usize::from(letter);
                        let fits =
                            line.get(open).is_some_and(|b| b"([{<".contains(b) || letter && b"|!/^-%@~\"'".contains(b));
                        let tag = if b"wiqs".contains(&next) { DELIMITED } else { SIGIL };
                        if fits { self.open_delimited(line, at, open, tag, state, sink) } else { None }
                    }
                    // One that goes over several lines looks like a division behind some words.
                    b'/' if regex_end(line, at, sink).is_some() && !(argument && next == b'=')
                        || matches!(sink.previous, Some((Kind::Operator | Kind::Punctuation, _)))
                        || matches!(
                            word_before(line, at),
                            Some(b"when" | b"if" | b"unless" | b"and" | b"or" | b"not" | b"in")
                        ) =>
                    {
                        self.open_delimited(line, at, at, SIGIL, state, sink)
                    }
                    _ => None,
                }
            }
        }
    }

    /// Whether what is before `at` can only be a value or a name of its own, so that a mark there is an operator. A name
    /// with a capital letter or behind a dot may be that of a method.
    fn is_ruby_value(&self, line: &[u8], at: usize, previous: Option<(Kind, u8)>) -> bool {
        let before = before(line, at).trimmed();
        let word = before.as_ref().and_then(Look::word).unwrap_or_default();
        let sign = before.and_then(|look| look.bytes.iter().rev().nth(word.len()).copied());
        match previous {
            Some((Kind::Number | Kind::String | Kind::Escape | Kind::Constant, _)) => true,
            Some((Kind::Punctuation, byte)) => matches!(byte, b')' | b']' | b'}'),
            // `class << self`, and `def /(other)`
            Some((Kind::Keyword, _)) => matches!(word, b"class" | b"self" | b"end" | b"def"),
            // `:/`, `x./(y)` and `?/`
            Some((Kind::Operator, byte)) => {
                at > 0 && !line[at - 1].is_ascii_whitespace() && matches!(byte, b':' | b'.' | b'?')
            }
            Some(_) => matches!(sign, Some(b'@' | b'$')),
            None => false,
        }
    }

    fn perl(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let (byte, next) = (line[at], line.get(at + 1).copied().unwrap_or(b' '));
        let names = |byte: u8| matches!(self.classes[byte as usize], Class::Name | Class::Digit);
        match byte {
            b'=' if at == 0 && next.is_ascii_alphabetic() => {
                if !line.starts_with(b"=cut") {
                    state.push(POD, 0);
                }
                add(line, at, line.len(), Kind::Comment, sink)
            }
            b'<' if next == b'<' => {
                // `1 << BITS` and `$x<<BITS` shift.
                let blank = at == 0 || !names(line[at - 1]) && !matches!(line[at - 1], b')' | b']' | b'}');
                if blank && !matches!(sink.previous, Some((Kind::Number, _))) { heredoc(line, at, sink) } else { None }
            }
            // `$x{a} // 1` has a default, and no empty pattern.
            b'/' if next == b'/' && !starts_value(sink.previous) => add(line, at, at + 2, Kind::Operator, sink),
            // `*" = *,` names variables.
            b'*' if matches!(next, b'"' | b'\'' | b'`') && starts_value(sink.previous) => {
                add(line, at, at + 2, Kind::Name, sink)
            }
            b'$' | b'@' | b'%' | b'&' => {
                // `$#list` and `$#{$list}`
                if byte == b'$' && next == b'#' && line.get(at + 2).is_some_and(|&b| names(b) || b == b'{' || b == b'$')
                {
                    sink.add(line, at, at + 2, Kind::Operator);
                    return Some(self.after_sign(line, at + 2, sink));
                }
                if names(next) {
                    // `$a%b` calculates; `keys %b` does not.
                    let apart = at > 0 && is_blank(line[at - 1]);
                    let calculates = matches!(byte, b'%' | b'&') && !apart && !starts_value(sink.previous);
                    if calculates {
                        return None;
                    }
                    sink.add(line, at, at + 1, Kind::Operator);
                    return Some(self.after_sign(line, at + 1, sink));
                }
                // `$'`, `$"` and `$/` open nothing.
                let follows = line.get(at + 2).is_some_and(|&b| names(b) || matches!(b, b'{' | b'$'));
                let own = b"\"'`/\\,;.!&+-<>|:?@[]~=^%".contains(&next) || (next == b'$' && !follows);
                (byte == b'$' && own).then(|| {
                    sink.add(line, at, at + 2, Kind::Name);
                    at + 2
                })
            }
            _ => None,
        }
    }

    /// A name behind a sign is one whatever the word means elsewhere: `$y`, `@map`.
    fn after_sign(&self, line: &[u8], at: usize, sink: &mut Sink) -> usize {
        let end = self.name_end(line, at);
        sink.add(line, at, end, Kind::Name);
        end
    }

    /// `q(...)`, `qw/.../`, `m{...}x`, `s/.../.../g` and the like.
    fn perl_string(&self, line: &[u8], at: usize, end: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let tag = match &line[at..end] {
            b"q" | b"qw" => DELIMITED,
            b"qq" | b"qx" | b"qr" | b"m" => NAMED,
            b"s" => NAMED_FIRST,
            b"tr" | b"y" => FIRST,
            _ => return None,
        };
        // `$h{y}`, `$x->s(1)`, `Foo::s(1)`, `-s $file` and `sub s {` have names.
        let look = before(line, at).trimmed();
        let before = look.as_ref().map(|look| look.bytes).unwrap_or_default();
        if at > 0 && matches!(line[at - 1], b'-' | b':') || before.ends_with(b"->") || before.ends_with(b"sub") {
            return None;
        }
        let gap = gap_end(line, end)? - end;
        let open = *line.get(end + gap)?;
        let fits = match delimiter(open) {
            _ if gap > 0 => matches!(open, b'(' | b'[' | b'{' | b'<' | b'/'),
            // `$x =~ m,a,` and the statements `s,a,b,` and `m,a,`
            Some(COMMA..) => {
                let statement = look.is_some() && before.last().is_none_or(|b| matches!(b, b';' | b'{'));
                let word = &line[at..end];
                let comma = word == b"qw" || (statement && matches!(word, b"s" | b"m"));
                before.ends_with(b"~") || (open == b',' && comma)
            }
            _ => true,
        };
        if fits { self.open_delimited(line, at, end + gap, tag, state, sink) } else { None }
    }

    fn powershell(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
        let (byte, next) = (line[at], line.get(at + 1).copied().unwrap_or(b' '));
        match byte {
            b'`' => add(
                line,
                at,
                if at + 1 < line.len() { after_character(line, at + 1) } else { at + 1 },
                Kind::Escape,
                sink,
            ),
            // `-eq` is an operator and `-Path` names a parameter; both are read as a whole.
            b'-' if next.is_ascii_alphabetic() => {
                let end = self.name_end(line, at);
                let word = std::str::from_utf8(&line[at..end]).ok().and_then(|word| self.word(word));
                add(line, at, end, word.unwrap_or(Kind::Property), sink)
            }
            b'-' => add(line, at, at + 1, Kind::Operator, sink),
            // Only at the end of its line does it open a text.
            b'@' if matches!(next, b'"' | b'\'') => {
                let ends = ahead(line, at + 2).all(is_blank);
                if !ends || !state.push(HERE, next) {
                    return add(line, at, at + 1, Kind::Operator, sink);
                }
                // The blanks behind it belong to it, so that the line ends in a string.
                add(line, at, line.len(), Kind::String, sink)
            }
            b'$' if matches!(next, b'$' | b'?' | b'^') => add(line, at, at + 2, Kind::Name, sink),
            b'$' | b'@' => {
                let end = self.variable_end(line, at + 1)?;
                let word = std::str::from_utf8(&line[at..end]).ok().and_then(|word| self.word(word));
                if let Some(kind) = word {
                    return add(line, at, end, kind, sink);
                }
                sink.add(line, at, at + 1, Kind::Operator);
                let mut from = at + 1;
                let mut end = end;
                // `$script:count` has its scope before the name.
                if line.get(end) == Some(&b':')
                    && let Some(name) = self.variable_end(line, end + 1)
                {
                    sink.add(line, from, end, Kind::Type);
                    sink.add(line, end, end + 1, Kind::Operator);
                    (from, end) = (end + 1, name);
                }
                add(line, from, end, Kind::Name, sink)
            }
            _ => None,
        }
    }
}

/// Whether a line says that no code follows.
fn ends_code(line: &[u8], dialect: Dialect) -> bool {
    let line = if line.len() > LOOK { line } else { line.trim_ascii_end() };
    line == b"__END__" || (line == b"__DATA__" && dialect == Dialect::Perl)
}

/// The tag of the second part of `s/.../.../`.
fn second_of(first: u8) -> u8 {
    if first == NAMED_FIRST { NAMED } else { DELIMITED }
}

/// The word in front of `at`, past blanks.
fn word_before(line: &[u8], at: usize) -> Option<&[u8]> {
    before(line, at).trimmed()?.word()
}

/// Whether the method in front of `at` is one that is given texts.
fn prints(line: &[u8], at: usize) -> bool {
    matches!(word_before(line, at), Some(b"puts" | b"print" | b"p" | b"raise" | b"warn" | b"eval"))
}

fn add(line: &[u8], start: usize, end: usize, kind: Kind, sink: &mut Sink) -> Option<usize> {
    sink.add(line, start, end, kind);
    Some(end)
}

/// Whether the mark of a string at `at` opens one in Groovy. A slash behind a value divides, and one that nothing on its
/// line closes opens a string over lines only where a value has to follow.
#[inline(never)]
pub(super) fn opens_groovy(line: &[u8], at: usize, sink: &Sink) -> bool {
    let is_dollar = line[at] == b'$';
    if matches!(line[at], b'"' | b'\'') {
        return true;
    }
    let before = before(line, at).trimmed();
    let is_value = before.is_none_or(|look| look.bytes.ends_with(b"++") || look.bytes.ends_with(b"--"))
        || matches!(word_before(line, at), Some(b"this" | b"super"))
        || is_dollar && at > 0 && is_word(line[at - 1]);
    if is_value || !starts_value(sink.previous) {
        return false;
    }
    // A line may go on with a division.
    let touches = line.get(at + 1).is_some_and(|&b| !is_blank(b));
    let is_closed = close_of(up_to(line, at + NEAR).bytes, at + 1, b'/').is_some();
    is_dollar || if sink.previous.is_some() { touches || is_closed } else { touches && is_closed }
}

/// Reads `\/` when its slash is the one at `at` in a string of Groovy. `\\/` ends one, unless another slash follows.
#[inline(never)]
pub(super) fn slash_escape(line: &[u8], from: usize, at: usize, sink: &mut Sink) -> Option<usize> {
    let marks = before(line, at).last_run(|b| b == b'\\')?;
    if marks == 0 || marks % 2 == 0 && !ahead(line, at + 1).bytes.contains(&b'/') {
        return None;
    }
    sink.add(line, from, at - 1, Kind::String);
    sink.add(line, at - 1, at + 1, Kind::Escape);
    Some(at + 1)
}

/// Where the next backtick stands that no backslash takes away.
pub(super) fn next_tick(line: &[u8], at: usize, sink: &mut Sink) -> Option<usize> {
    let is_free = |at: usize| before(line, at).last_run(|b| b == b'\\').is_some_and(|length| length % 2 == 0);
    let end = up_to(line, at + LOOK).bytes.len();
    Some(sink.near.tick.find(at..end, |at| line[at] == b'`' && is_free(at))).filter(|&tick| tick < end)
}

/// `empty?` and `read!` are names; `a!=b` is none.
fn tail(line: &[u8], end: usize) -> usize {
    let marked = matches!(line.get(end), Some(b'?' | b'!')) && !matches!(line.get(end + 1), Some(b'='));
    end + usize::from(marked)
}

/// `<<EOF`, `<<-EOF`, `<<~"EOF"`: the text starts on the next line.
fn heredoc(line: &[u8], at: usize, sink: &mut Sink) -> Option<usize> {
    let rest = line[at..].strip_prefix(b"<<")?;
    let sign = rest.first().copied().filter(|b| matches!(b, b'-' | b'~'));
    let from = at + 2 + usize::from(sign.is_some());
    let (word, end) = text_word(line, from)?;
    // More than one word is seldom meant as one, unless it shouts.
    if word.contains(&b' ') && word.iter().any(u8::is_ascii_lowercase) {
        return None;
    }
    let bits = if sign.is_some() { INDENTED } else { 0 } | if line[from] == b'\'' { PLAIN } else { 0 };
    announce(line, at, end, word, bits, sink)
}

/// `<<~EOS`, `<<-'EOS'` and `<<EOS`
fn ruby_text(line: &[u8], at: usize, sink: &mut Sink) -> Option<usize> {
    let rest = line[at..].strip_prefix(b"<<")?;
    let indented = matches!(rest.first(), Some(b'-' | b'~'));
    let from = at + 2 + usize::from(indented);
    let (word, end) = text_word(line, from)?;
    let bits = if indented { INDENTED } else { 0 } | if line[from] == b'\'' { PLAIN } else { 0 };
    announce(line, at, end, word, bits, sink)
}

/// The word of a text at `from`, in quotes or without, and where that ends.
fn text_word(line: &[u8], from: usize) -> Option<(&[u8], usize)> {
    match *line.get(from)? {
        quote @ (b'"' | b'\'' | b'`') => {
            let end = close_of(line, from + 1, quote)?;
            Some((&line[from + 1..end], end + 1))
        }
        first => {
            let end = from + ahead(line, from).run(is_word)?;
            (is_word(first) && !first.is_ascii_digit()).then(|| (&line[from..end], end))
        }
    }
}

/// Remembers that a text up to `word` starts on the next line. `at` and `end` are where the mark for it is.
fn announce(line: &[u8], at: usize, end: usize, word: &[u8], bits: u8, sink: &mut Sink) -> Option<usize> {
    let (tag, value) = text_frame(word, bits);
    let fits = !word.is_empty() && sink.after.push(tag, value);
    fits.then(|| add(line, at, end, Kind::String, sink))?
}

pub(super) fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// `<<EOF`, `<<-'EOF'`, `<< \EOF` in shells, and without the blank in Dockerfiles. `<<<` puts in a string, and between
/// `((` and `))` it shifts.
fn shell_text(line: &[u8], at: usize, blank: bool, sink: &mut Sink) -> Option<usize> {
    // What is longer than this is no word that somebody writes twice.
    let Look { bytes: line, is_cut } = up_to(line, at + LOOK);
    let rest = line[at..].strip_prefix(b"<<")?;
    if matches!(rest.first(), Some(b'<' | b'=')) || (at > 0 && line[at - 1] == b'<') {
        return None;
    }
    // A quote on the way shows that the brackets are in a string, as those of `"f(()" ` are. `a[b << c]` calculates too.
    let marks = |i: &usize| match line[i - 1..=*i] {
        [_, b'"' | b'\'' | b']'] | [b'(', b'('] | [b')', b')'] => true,
        [before, b'['] => is_word(before) || before == b'$',
        _ => false,
    };
    if (at.saturating_sub(CALCULATION).max(1)..at).rfind(marks).is_some_and(|i| matches!(line[i], b'(' | b'[')) {
        return None;
    }
    let indented = rest.first() == Some(&b'-');
    let mut end = at + 2 + usize::from(indented);
    end += if blank { blanks(&line[end..]) } else { 0 };
    if line.get(end).is_none_or(u8::is_ascii_digit) {
        return None;
    }
    let (mut word, mut plain) = (Vec::new(), false);
    while let Some(&byte) = line.get(end) {
        match byte {
            b'"' | b'\'' => {
                let close = close_of(line, end + 1, byte)?;
                word.extend_from_slice(&line[end + 1..close]);
                (end, plain) = (close + 1, true);
            }
            b'\\' if end + 1 < line.len() => {
                word.push(line[end + 1]);
                (end, plain) = (end + 2, true);
            }
            b' ' | b'\t' | b'\r' | b';' | b'&' | b'|' | b'<' | b'>' | b'(' | b')' | b'`' => break,
            _ => {
                word.push(byte);
                end += 1;
            }
        }
    }
    if is_cut && end == line.len() {
        return None;
    }
    let bits = if indented { INDENTED } else { 0 } | if plain { PLAIN } else { 0 };
    announce(line, at, end, &word, bits, sink)
}

/// `<<<EOT`, `<<<"EOT"` and `<<<'EOT'`
fn php_text(line: &[u8], at: usize, sink: &mut Sink) -> Option<usize> {
    let rest = line[at..].strip_prefix(b"<<<")?;
    let from = at + 3 + ahead(rest, 0).run(is_blank)?;
    let (word, end) = text_word(line, from)?;
    let bits = INDENTED | if line[from] == b'\'' { PLAIN } else { 0 };
    word.iter().all(|&b| is_word(b)).then(|| announce(line, at, end, word, bits, sink))?
}

/// `r"(...)"`, `r'--[...]--'`
fn raw(line: &[u8], at: usize, end: usize, state: &mut State, sink: &mut Sink) -> Option<usize> {
    let quote = *line.get(end).filter(|b| matches!(b, b'"' | b'\''))?;
    let dashes = line[end + 1..].iter().take_while(|&&b| b == b'-').count();
    let open = end + 1 + dashes;
    let bracket = BRACKETS.iter().position(|b| line.get(open) == Some(&b.0))?;
    let value = dashes as u8 | (bracket as u8) << 5 | u8::from(quote == b'\'') << 7;
    if dashes > DASHES as usize || !state.push(RAW, value) {
        return None;
    }
    Some(in_raw(line, at, open + 1, value, state, sink))
}

/// Reads on in one of these.
fn in_raw(line: &[u8], from: usize, mut at: usize, value: u8, state: &mut State, sink: &mut Sink) -> usize {
    let close = BRACKETS[usize::from(value >> 5 & 3) % BRACKETS.len()].1;
    let quote = if value & 0x80 == 0 { b'"' } else { b'\'' };
    let dashes = usize::from(value & DASHES);
    while let Some(next) = line[at..].iter().position(|&b| b == close) {
        at += next;
        if sink.leaves(from, at, Kind::String) {
            return at;
        }
        let quoted = at + 1 + dashes;
        at += 1;
        if line.get(quoted) == Some(&quote) && line[at..quoted].iter().all(|&b| b == b'-') {
            state.pop();
            sink.add(line, from, quoted + 1, Kind::String);
            return quoted + 1;
        }
    }
    sink.add(line, from, line.len(), Kind::String);
    line.len()
}
