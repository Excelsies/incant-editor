//! Strings, characters and names that some languages write in ways the tables cannot say. What is read wrongly here
//! would color the rest of a file as a string, so where a mark may mean two things, it opens nothing.

use super::Kind;
use super::languages::{Dialect, Interpolation};
use super::lexer::{Class, Lexer, PARENS, Sink, State, hash, starts_value};

// Frame tags, below those of `lexer.rs` and above every index of a quote.
const DELIMITED: u8 = PARENS - 1; // `q{...}` and `~w(...)`; value: the mark in DELIMITERS, with the depth of brackets
const SIGIL: u8 = PARENS - 2; // the same with `#{code}` inside
const FIRST: u8 = PARENS - 3; // the first of the two parts of `s/.../.../`
const HEREDOC: u8 = PARENS - 4; // lines up to one with a word on it; value: from `word_value`
const HERE: u8 = PARENS - 5; // PowerShell's `@"`; value: its quote
const RAW: u8 = PARENS - 6; // R's `r"---(`; value: dashes, with bits for the bracket and the quote
const QUASI: u8 = PARENS - 7; // Haskell's `[name|...|]`
pub(super) const POD: u8 = PARENS - 8; // documentation between `=word` and `=cut`
pub(super) const END: u8 = PARENS - 9; // what follows `__END__`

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

/// Bytes searched for what tells a quotation from a list in Haskell.
const NEAR: usize = 1000;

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

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r')
}

fn blanks(line: &[u8]) -> usize {
    line.iter().take_while(|b| is_blank(**b)).count()
}

/// The end of the character at `at`.
fn after_character(line: &[u8], at: usize) -> usize {
    at + 1 + line[at + 1..].iter().take_while(|&&b| b & 0xC0 == 0x80).count()
}

fn find(line: &[u8], from: usize, mark: &[u8]) -> Option<usize> {
    line.get(from..)?.windows(mark.len()).position(|w| w == mark).map(|i| from + i)
}

/// The mark that closes a string on the same line, past those behind a backslash.
fn close_of(line: &[u8], from: usize, close: u8) -> Option<usize> {
    let mut at = from;
    while at < line.len() && line[at] != close {
        at += 1 + usize::from(line[at] == b'\\');
    }
    (at < line.len()).then_some(at)
}

/// What a frame remembers of the word that ends a text. Another word alone on its line has the same value once in 255.
/// A mark of several words is known by its capitals.
fn word_value(mark: &[u8]) -> Option<u8> {
    if mark.is_empty() {
        return None;
    }
    if mark.contains(&b' ') {
        return (!mark.iter().any(|b| b.is_ascii_lowercase())).then_some(255);
    }
    let word = mark.iter().all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') || b >= 0x80);
    word.then(|| (hash(mark, false) % 255) as u8)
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
            Dialect::None => None,
            Dialect::Haskell => self.haskell(line, at, state, sink),
            Dialect::Zig if line[at..].starts_with(b"\\\\") => add(line, at, line.len(), Kind::String, sink),
            Dialect::Zig if line[at..].starts_with(b"@\"") => {
                add(line, at, close_of(line, at + 2, b'"')? + 1, Kind::Name, sink)
            }
            Dialect::Zig => None,
            Dialect::R if byte == b'`' => {
                let end = line[at + 1..].iter().position(|&b| b == b'`').map_or(at + 1, |i| at + i + 2);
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
            Dialect::R if matches!(line[at..*end], [b'r' | b'R']) => return raw(line, at, *end, state, sink),
            Dialect::Perl if at == 0 && matches!(line.trim_ascii_end(), b"__END__" | b"__DATA__") => {
                sink.after.push(END, 0);
                return add(line, at, *end, Kind::Directive, sink);
            }
            // `{y}` and `y =>` are keys, whatever the word means elsewhere.
            Dialect::Perl
                if (at > 0 && line[at - 1] == b'{' && line.get(*end) == Some(&b'}'))
                    || line[*end + blanks(&line[*end..])..].starts_with(b"=>") =>
            {
                return add(line, at, *end, Kind::Name, sink);
            }
            Dialect::Perl => return self.perl_string(line, at, *end, state, sink),
            _ => {}
        }
        None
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
        let starts = at == 0 || (from == at && matches!(line[at - 1], b' ' | b'>'));
        let mut close = |mark: Option<usize>, kind: Kind| {
            let end = mark.unwrap_or(line.len());
            if mark.is_some() {
                state.pop();
            }
            sink.add(line, from, end, kind);
            end
        };
        match tag {
            END => close(None, Kind::Comment),
            POD => {
                let ends = starts && line[at..].starts_with(b"=cut") && self.class(line, at + 4) != Class::Name;
                close(ends.then_some(line.len()), Kind::Comment)
            }
            QUASI => close(find(line, at, b"|]").map(|i| i + 2), Kind::String),
            RAW => close(raw_end(line, at, value), Kind::String),
            HEREDOC if starts && word_value(line[at..].trim_ascii()) == Some(value) => {
                close(Some(line.len()), Kind::String)
            }
            HERE if starts && line[at..].starts_with(&[value, b'@']) => close(Some(at + 2), Kind::String),
            HEREDOC if self.language.dialect == Dialect::Terraform => {
                self.in_text(line, from, None, Interpolation::Template, state, sink)
            }
            HERE if value == b'"' => self.in_text(line, from, Some(b'`'), Interpolation::Parens, state, sink),
            HEREDOC | HERE => close(None, Kind::String),
            _ => self.in_delimited(line, from, at, tag, value, state, sink),
        }
    }

    /// Reads a line of text that may hold code and names.
    fn in_text(
        &self,
        line: &[u8],
        mut from: usize,
        escape: Option<u8>,
        style: Interpolation,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        let leads = style.leads();
        let mut at = from;
        while at < line.len() {
            if Some(line[at]) == escape && at + 1 < line.len() {
                sink.add(line, from, at, Kind::String);
                from = after_character(line, at + 1);
                sink.add(line, at, from, Kind::Escape);
                at = from;
            } else if leads.contains(&line[at])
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
        from: usize,
        mut at: usize,
        mut tag: u8,
        mut value: u8,
        state: &mut State,
        sink: &mut Sink,
    ) -> usize {
        // Perl counts brackets inside of brackets, Elixir does not.
        let nests = self.language.dialect == Dialect::Perl;
        while at < line.len() {
            let open = DELIMITERS[usize::from(value & DELIMITER) % DELIMITERS.len()];
            let (byte, close) = (line[at], closing(open));
            if byte == b'\\' {
                at = (at + 2).min(line.len());
            } else if byte == close && value >= DEPTH_STEP {
                value -= DEPTH_STEP;
                at += 1;
            } else if byte == close && tag == FIRST && open == close {
                tag = DELIMITED;
                at += 1;
            } else if byte == close {
                at += 1;
                state.pop();
                if tag == FIRST {
                    // `s{...} {...}`: the second part has marks of its own.
                    let next = at + blanks(&line[at..]);
                    if let Some(second) = line.get(next).and_then(|&b| delimiter(b))
                        && state.push(DELIMITED, second)
                    {
                        (tag, value, at) = (DELIMITED, second, next + 1);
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
            } else if tag == SIGIL
                && byte == b'#'
                && let Some((end, _)) = self.interpolated(Interpolation::Hash, false, line, from, at, state, sink)
            {
                return end;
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
                let near = &line[..line.len().min(from + MAX_CHARACTER)];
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
            b'{' if rest.starts_with(b"{-#") => add(line, at, find(line, at, b"#-}")? + 3, Kind::Directive, sink),
            b'#' if at == 0 && rest.starts_with(b"#!") => add(line, at, line.len(), Kind::Comment, sink),
            b'[' => {
                let name = rest[1..].iter().take_while(|&&b| b.is_ascii_alphanumeric() || b"_.'".contains(&b)).count();
                let body = at + name + 2;
                if !rest.get(1).is_some_and(u8::is_ascii_alphabetic) || line.get(body - 1) != Some(&b'|') {
                    return None;
                }
                // `[x|x<-xs]` is a list.
                let near = &line[body..line.len().min(body + NEAR)];
                let list = find(near, 0, b"|]").is_none() && (near.contains(&b']') || near.len() == NEAR);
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
            b"q" | b"qq" | b"qw" | b"qx" | b"qr" | b"m" => DELIMITED,
            b"s" | b"tr" | b"y" => FIRST,
            _ => return None,
        };
        // `$h{y}`, `$x->s(1)`, `Foo::s(1)`, `-s $file` and `sub s {` have names.
        let before = line[..at].trim_ascii_end();
        if at > 0 && matches!(line[at - 1], b'-' | b':') || before.ends_with(b"->") || before.ends_with(b"sub") {
            return None;
        }
        let gap = blanks(&line[end..]);
        let open = *line.get(end + gap)?;
        let fits = match delimiter(open) {
            _ if gap > 0 => matches!(open, b'(' | b'[' | b'{' | b'<' | b'/'),
            // `$x =~ m,a,` and the statements `s,a,b,` and `m,a,`
            Some(COMMA..) => {
                let statement = before.last().is_none_or(|b| matches!(b, b';' | b'{'));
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
                let ends = line[at + 2..].iter().all(|&b| is_blank(b));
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

fn add(line: &[u8], start: usize, end: usize, kind: Kind, sink: &mut Sink) -> Option<usize> {
    sink.add(line, start, end, kind);
    Some(end)
}

/// `empty?` and `read!` are names; `a!=b` is none.
fn tail(line: &[u8], end: usize) -> usize {
    let marked = matches!(line.get(end), Some(b'?' | b'!')) && !matches!(line.get(end + 1), Some(b'='));
    end + usize::from(marked)
}

/// `<<EOF`, `<<-EOF`, `<<~"EOF"`: the text starts on the next line.
fn heredoc(line: &[u8], at: usize, sink: &mut Sink) -> Option<usize> {
    let rest = line[at..].strip_prefix(b"<<")?;
    let from = at + 2 + usize::from(matches!(rest.first(), Some(b'-' | b'~')));
    let quote = line.get(from).filter(|b| matches!(b, b'"' | b'\''));
    let (mark, end) = match quote {
        Some(&quote) => {
            let end = close_of(line, from + 1, quote)?;
            (&line[from + 1..end], end + 1)
        }
        None => {
            let word = |b: &&u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
            let end = from + line[from..].iter().take_while(word).count();
            (&line[from..end], end)
        }
    };
    if quote.is_none() && mark.first().is_none_or(u8::is_ascii_digit) {
        return None;
    }
    sink.after.push(HEREDOC, word_value(mark.trim_ascii())?);
    add(line, at, end, Kind::String, sink)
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
    let close = raw_end(line, open + 1, value);
    if close.is_some() {
        state.pop();
    }
    add(line, at, close.unwrap_or(line.len()), Kind::String, sink)
}

fn raw_end(line: &[u8], from: usize, value: u8) -> Option<usize> {
    let close = BRACKETS[usize::from(value >> 5 & 3) % BRACKETS.len()].1;
    let quote = if value & 0x80 == 0 { b'"' } else { b'\'' };
    let dashes = usize::from(value & DASHES);
    (from..line.len()).filter(|&at| line[at] == close).find_map(|at| {
        let quoted = at + 1 + dashes;
        let fits = line.get(quoted) == Some(&quote) && line[at + 1..quoted].iter().all(|&b| b == b'-');
        fits.then_some(quoted + 1)
    })
}
