//! The words of a file as the outline reads them: names, keywords and marks, with each bracket joined to its partner.

use super::is_name;
use crate::syntax::{Grammar, Highlighter, Kind, Language, Lexer, State, Token};
use crate::text::{Text, floor_char_boundary};
use std::ops::Range;

/// A token of the file; comments, strings and numbers are left out. There are millions of them in a large file, so it
/// is small: a file is under 4 GiB, as its size on the wire is.
#[derive(Clone, Copy)]
struct Word {
    start: u32,
    /// Where it ends. A bracket needs no end, so this is the index of its partner, or its own when it has none.
    end: u32,
    kind: Kind,
    /// Whether it is the first of its line.
    first: bool,
    /// Whether a string or a number is right before it.
    literal: bool,
    /// The byte of a word of one byte; `$` for the `${`, `#{` or `%{` that opens code in a string.
    mark: u8,
}

/// How far a closing bracket looks for its opening one past others that are not closed.
const UNCLOSED: usize = 8;
/// Tokens that count as one line of work, and the bytes of a line that cost as much to read as one token.
const TOKENS: usize = 20;
const BYTES: usize = 6;

fn is_bracket(kind: Kind, mark: u8) -> bool {
    kind == Kind::Punctuation && matches!(mark, b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'$')
}

#[derive(Default)]
pub(super) struct Words {
    // The text up to the end of the last line read, in one piece.
    all: String,
    list: Vec<Word>,
    // Brackets that are open where reading stopped, and how many of them are braces.
    open: Vec<u32>,
    braces: usize,
    next_line: usize,
    // The line being read, where it starts, its tokens, and the next of them.
    line: String,
    start: usize,
    tokens: Vec<Token>,
    token: usize,
    first: bool,
    literal: bool,
    in_string: bool,
}

impl Words {
    pub(super) fn new(text: &Text) -> Self {
        Self { all: String::with_capacity(text.len()), ..Self::default() }
    }

    /// For a text whose lines [`Self::take_line`] is given.
    pub(super) fn over(text: &str) -> Self {
        Self { all: String::with_capacity(text.len()), ..Self::default() }
    }

    /// Reads the next line, given with its line break and its softened tokens.
    pub(super) fn take_line(&mut self, line: &str, tokens: &[Token]) {
        self.start = self.all.len();
        self.all.push_str(line);
        (self.first, self.in_string) = (true, false);
        tokens.iter().for_each(|&t| self.add(t));
    }

    /// Reads about `amount` lines more; true at the end of the text. The tokens of a line are read as a whole.
    pub(super) fn read(&mut self, text: &Text, highlighter: &Highlighter, amount: usize) -> bool {
        let mut lines = text.lines_from(self.next_line);
        let mut left = amount.saturating_mul(TOKENS);
        while left > 0 {
            if self.token < self.tokens.len() {
                let end = self.token.saturating_add(left).min(self.tokens.len());
                left -= end - self.token;
                while self.token < end {
                    soften(highlighter.language().name, &self.line, &mut self.tokens, self.token);
                    self.add(self.tokens[self.token]);
                    self.token += 1;
                }
                continue;
            }
            if self.next_line >= text.line_count() {
                (self.open, self.line, self.tokens, self.token) = Default::default();
                return true;
            }
            self.start = self.all.len();
            lines.next_into(&mut self.line);
            highlighter.tokens(self.next_line, &self.line, &mut self.tokens);
            self.all.push_str(&self.line);
            self.all.push_str(match lines.offset() - self.all.len() {
                0 => "",
                1 => "\n",
                _ => "\r\n",
            });
            (self.token, self.first, self.in_string) = (0, true, false);
            self.next_line += 1;
            left = left.saturating_sub(1 + self.line.len() / BYTES);
        }
        false
    }

    fn add(&mut self, t: Token) {
        // A name in a string, as in `"$name"`, never declares.
        let skipped = std::mem::replace(&mut self.in_string, false);
        let bytes = &self.all.as_bytes()[self.start + t.start as usize..self.start + t.end as usize];
        let tag = t.kind == Kind::Directive && (bytes.starts_with(b"<?") || bytes == b"?>");
        self.literal |= matches!(t.kind, Kind::String | Kind::Number);
        if skipped || tag || matches!(t.kind, Kind::Comment | Kind::String | Kind::Escape | Kind::Number) {
            return;
        }
        if t.kind == Kind::Punctuation && bytes == b"$" {
            self.in_string = true;
            return;
        }
        let mark = match bytes {
            [byte] => *byte,
            [b'$' | b'#' | b'%', b'{'] => b'$',
            _ => 0,
        };
        let start = self.start as u32;
        let end = if is_bracket(t.kind, mark) { self.join(mark) } else { start + t.end };
        let (first, literal) = (self.first, self.literal);
        self.list.push(Word { start: start + t.start, end, kind: t.kind, first, literal, mark });
        (self.first, self.literal) = (false, false);
    }

    /// Opens or closes the bracket that comes next; returns the index of its partner, or its own.
    fn join(&mut self, mark: u8) -> u32 {
        let own = self.list.len() as u32;
        let opening = match mark {
            b')' => b'(',
            b']' => b'[',
            b'}' => b'{',
            _ => {
                self.braces += usize::from(matches!(mark, b'{' | b'$'));
                self.open.push(own);
                return own;
            }
        };
        let is_brace = |mark: u8| matches!(mark, b'{' | b'$');
        // A brace closes over any other bracket; those do not close over a brace.
        if opening == b'{' && self.braces > 0 {
            while let Some(at) = self.open.pop() {
                if is_brace(self.list[at as usize].mark) {
                    self.braces -= 1;
                    self.list[at as usize].end = own;
                    return at;
                }
            }
        } else if opening != b'{' {
            let near = self.open.iter().rev().take(UNCLOSED).map(|&at| self.list[at as usize].mark);
            if let Some(back) = near.take_while(|&m| !is_brace(m)).position(|m| m == opening) {
                self.open.truncate(self.open.len() - back);
                let at = self.open.pop().unwrap_or(own);
                self.list[at as usize].end = own;
                return at;
            }
        }
        own
    }

    pub(super) fn len(&self) -> usize {
        self.list.len()
    }

    /// The text of a word; empty when there is none.
    pub(super) fn text(&self, at: usize) -> &str {
        if at < self.list.len() { &self.all[self.start(at)..self.end(at)] } else { "" }
    }

    pub(super) fn slice(&self, range: Range<usize>) -> &str {
        &self.all[range]
    }

    /// Up to `most` bytes from `start` on.
    pub(super) fn after(&self, start: usize, most: usize) -> &[u8] {
        let rest = &self.all.as_bytes()[start..];
        &rest[..rest.len().min(most)]
    }

    pub(super) fn start(&self, at: usize) -> usize {
        self.list[at].start as usize
    }

    pub(super) fn end(&self, at: usize) -> usize {
        let word = &self.list[at];
        if is_bracket(word.kind, word.mark) {
            return word.start as usize + 1 + usize::from(word.mark == b'$');
        }
        word.end as usize
    }

    pub(super) fn is(&self, at: usize, text: &str) -> bool {
        self.text(at) == text
    }

    /// The byte of a word of one byte; zero for other words and when there is none.
    pub(super) fn mark(&self, at: usize) -> u8 {
        self.list.get(at).map_or(0, |w| w.mark)
    }

    pub(super) fn kind(&self, at: usize) -> Option<Kind> {
        self.list.get(at).map(|w| w.kind)
    }

    pub(super) fn is_first(&self, at: usize) -> bool {
        self.list.get(at).is_none_or(|w| w.first)
    }

    /// The bracket that closes or opens the one at `at`.
    pub(super) fn partner(&self, at: usize) -> Option<usize> {
        let word = self.list.get(at)?;
        (is_bracket(word.kind, word.mark) && word.end as usize != at).then_some(word.end as usize)
    }

    /// Whether two words touch.
    pub(super) fn touch(&self, at: usize) -> bool {
        at + 1 < self.list.len() && self.end(at) == self.start(at + 1)
    }

    /// Whether the two bytes of `mark` stand at `at`.
    pub(super) fn is_pair(&self, at: usize, mark: &str) -> bool {
        let mark = mark.as_bytes();
        self.mark(at) == mark[0] && self.mark(at + 1) == mark[1] && self.touch(at)
    }

    /// Whether `text` stands at the offset `start`.
    pub(super) fn starts_with(&self, start: usize, text: &str) -> bool {
        self.all.as_bytes()[start..].starts_with(text.as_bytes())
    }

    /// Where the line of the first word of a line starts.
    pub(super) fn line_start(&self, at: usize) -> usize {
        self.all.as_bytes()[..self.start(at)].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1)
    }

    /// `end`, or where the line of `start` ends before it.
    pub(super) fn end_of_line(&self, start: usize, end: usize) -> usize {
        self.all[start..end].lines().next().map_or(end, |line| start + line.trim_ascii_end().len())
    }

    /// The rest of the line behind a word.
    pub(super) fn rest_of_line(&self, at: usize) -> &str {
        self.all[self.end(at)..].lines().next().unwrap_or("")
    }

    /// Whether a string or a number is right before a word, which is not among the words.
    pub(super) fn follows_literal(&self, at: usize) -> bool {
        self.list.get(at).is_some_and(|w| w.literal)
    }

    /// The bytes right before and after a word; blanks where the text ends.
    pub(super) fn around(&self, at: usize) -> (u8, u8) {
        let all = self.all.as_bytes();
        let before = self.start(at).checked_sub(1).map_or(b' ', |i| all[i]);
        (before, all.get(self.end(at)).copied().unwrap_or(b' '))
    }

    /// Lets go of up to `amount` words; true when none are left.
    pub(super) fn release(&mut self, amount: usize) -> bool {
        self.list.truncate(self.list.len().saturating_sub(amount));
        self.list.shrink_to_fit();
        self.list.is_empty()
    }

    /// Lets go of the text from `at` on, and returns the line breaks in it.
    pub(super) fn release_text(&mut self, at: usize) -> usize {
        let breaks = self.all.as_bytes()[at..].iter().filter(|&&b| b == b'\n').count();
        self.all.truncate(at);
        if self.all.capacity() - at > 1 << 20 {
            self.all.shrink_to_fit();
        }
        breaks
    }

    pub(super) fn text_len(&self) -> usize {
        self.all.len()
    }

    pub(super) fn boundary(&self, at: usize) -> usize {
        floor_char_boundary(&self.all, at)
    }
}

/// The tokens of a line, with the kind of a name where they stand for one, and only there.
pub(crate) fn tokens_of(highlighter: &Highlighter, number: usize, line: &str, tokens: &mut Vec<Token>) {
    tokens_in(highlighter, number, line, 0..usize::MAX, tokens);
}

/// The same of `part` of a line, of which some are left out while its colors are not known.
pub(crate) fn tokens_in(
    highlighter: &Highlighter,
    number: usize,
    line: &str,
    part: Range<usize>,
    tokens: &mut Vec<Token>,
) {
    if part.end >= line.len() && part.start == 0 {
        highlighter.tokens(number, line, tokens);
    } else {
        highlighter.tokens_in(number, line, part, tokens);
    }
    let code = behind_quotes(highlighter.language(), line, tokens);
    soften_all(highlighter.language_of(number, line).name, highlighter.is_text(number, line), line, code);
}

/// The same of a line that is read by itself. Gives how the next one starts.
pub(super) fn follow(lexer: &Lexer, line: &str, state: State, tokens: &mut Vec<Token>) -> State {
    let next = lexer.follow(line, state, Some(tokens));
    let code = behind_quotes(lexer.language(), line, tokens);
    soften_all(lexer.language_of(line, state).name, lexer.is_text(line, state), line, code);
    next
}

/// Whether a keyword of the language is a name in some places.
#[rustfmt::skip]
pub(crate) fn is_soft(language: &str, word: &str) -> bool {
    match language {
        "C#" => matches!(
            word,
            "async" | "get" | "init" | "partial" | "record" | "required" | "set" | "value" | "when" | "where" | "yield"
        ),
        "C++" => matches!(word, "import" | "module"),
        // The language's own list of words that are names elsewhere.
        "Dart" => matches!(
            word,
            "async" | "base" | "covariant" | "deferred" | "export" | "extension" | "external" | "factory" | "get"
                | "implements" | "import" | "interface" | "late" | "library" | "mixin" | "on" | "part" | "required"
                | "sealed" | "set" | "static" | "sync" | "typedef" | "when"
        ),
        "Java" => matches!(word, "permits" | "record" | "sealed" | "var" | "with" | "yield"),
        "JavaScript" | "TypeScript" => matches!(
            word,
            "abstract" | "accessor" | "as" | "asserts" | "async" | "declare" | "delete" | "from" | "get" | "infer"
                | "is" | "keyof" | "module" | "namespace" | "of" | "out" | "override" | "readonly" | "satisfies" | "set"
                | "static" | "type"
        ),
        "Kotlin" => matches!(
            word,
            "abstract" | "actual" | "annotation" | "companion" | "data" | "enum" | "expect" | "external" | "final"
                | "infix" | "inline" | "inner" | "lateinit" | "open" | "operator" | "out" | "sealed" | "tailrec"
                | "value" | "where"
        ),
        "Python" => matches!(word, "case" | "match" | "type"),
        "Swift" => matches!(word, "actor" | "lazy" | "open" | "required"),
        "PHP" | "Protobuf" | "Shell" => true,
        _ => false,
    }
}

/// Makes names of the keywords of a line that stand for one, so that it has the colors of what `uses` finds.
pub(crate) fn show_names(language: &str, line: &str, tokens: &mut [Token]) {
    let mut from = 0;
    while let Some(next) = tokens[from..].iter().position(|t| t.kind == Kind::Keyword) {
        let at = from + next;
        if (Neighbors { line, tokens, at, or_else: false }).show_a_name(language) {
            let is_called = tokens.get(at + 1).is_some_and(|t| line[t.start as usize..].starts_with('('));
            tokens[at].kind = if is_called { Kind::Function } else { Kind::Name };
        }
        from = at + 1;
    }
}

/// The tokens of a line behind the marks of quotes in Markdown, where a line of code starts.
pub(crate) fn behind_quotes<'a>(document: &Language, line: &str, tokens: &'a mut [Token]) -> &'a mut [Token] {
    if document.grammar != Grammar::Markdown {
        return tokens;
    }
    let is_mark = |t: &&Token| line.as_bytes()[t.start as usize..t.end as usize] == *b">";
    let marks = tokens.iter().take_while(is_mark).count();
    &mut tokens[marks..]
}

fn soften_all(language: &str, is_text: bool, line: &str, tokens: &mut [Token]) {
    if !is_text {
        return (0..tokens.len()).for_each(|at| soften(language, line, tokens, at));
    }
    // A color of Markdown text covers a heading, a link or emphasis as a whole, and is no name.
    let covers = |kind: Kind| is_name(kind) || kind == Kind::Keyword;
    tokens.iter_mut().filter(|t| covers(t.kind)).for_each(|t| t.kind = Kind::Annotation);
}

/// Gives the token at `at` the kind of a name when it is a keyword that stands for one here.
fn soften(language: &str, line: &str, tokens: &mut [Token], at: usize) {
    let is_dot = |t: &Token| &line[t.start as usize..t.end as usize] == ".";
    let name = match tokens[at].kind {
        Kind::Keyword => (Neighbors { line, tokens, at, or_else: true }).show_a_name(language),
        Kind::String if language == "Terraform" => return soften_label(line, tokens, at),
        // `@limit` names a value, `@doc` does not.
        Kind::Annotation if language == "Elixir" => {
            let name = &line[tokens[at].start as usize + 1..tokens[at].end as usize];
            !RESERVED.contains(&name)
        }
        Kind::Name if language == "PHP" && is_property(line, tokens, at) => {
            tokens[at].start += 1;
            return;
        }
        // `...rest` is a name after dots, not a member.
        Kind::Property => at > 1 && is_dot(&tokens[at - 1]) && is_dot(&tokens[at - 2]),
        _ => false,
    };
    if name {
        tokens[at].kind = Kind::Name;
    }
}

/// Attributes that mean something to Elixir itself.
#[rustfmt::skip]
const RESERVED: &[&str] = &[
    "after_compile", "before_compile", "behaviour", "callback", "compile", "deprecated", "derive", "dialyzer", "doc",
    "enforce_keys", "external_resource", "impl", "macrocallback", "moduledoc", "on_definition", "on_load", "opaque",
    "optional_callbacks", "spec", "type", "typedoc", "typep", "vsn",
];

/// How far in front of a property in PHP a word such as `private` is looked for.
const NEAR: usize = 12;

/// Whether `$name` is a property where it is declared, as in `private int $name`, or behind `::`. It is `name` then, as
/// it is behind `->`.
fn is_property(line: &str, tokens: &[Token], at: usize) -> bool {
    let text = |at: usize| tokens.get(at).map_or("", |t| &line[t.start as usize..t.end as usize]);
    if at == 0 || !text(at).starts_with('$') || text(at).len() < 2 {
        return false;
    }
    if at > 1 && text(at - 1) == ":" && text(at - 2) == ":" {
        return true;
    }
    // In `private $a, $b;` the word leads both, but not in `(private $a, $b)`. Far into a line it is not known.
    let (mut lists, mut leads) = (false, false);
    for before in (at.saturating_sub(NEAR)..at).rev() {
        match text(before) {
            "function" => return false,
            ";" | "{" | "}" => return leads,
            "," => lists = true,
            "public" | "private" | "protected" | "readonly" | "var" if !lists => return true,
            "public" | "private" | "protected" | "readonly" | "var" => leads = true,
            _ => {}
        }
    }
    leads && at <= NEAR
}

/// Makes a name of the last label of a block: `web` in `resource "aws_instance" "web" {`.
fn soften_label(line: &str, tokens: &mut [Token], at: usize) {
    let text = |t: &Token| &line[t.start as usize..t.end as usize];
    let is_block = matches!(at, 1..=3)
        && tokens[1..at].iter().all(|t| t.kind == Kind::String)
        && tokens.get(at + 1).is_some_and(|t| text(t) == "{");
    let label = text(&tokens[at]).strip_prefix('"').and_then(|rest| rest.strip_suffix('"'));
    let is_word =
        |label: &str| !label.is_empty() && label.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
    if is_block && label.is_some_and(is_word) {
        let t = &mut tokens[at];
        (t.start, t.end, t.kind) = (t.start + 1, t.end - 1, Kind::Name);
    }
}

/// A keyword and what stands around it on its line.
struct Neighbors<'a> {
    line: &'a str,
    tokens: &'a [Token],
    at: usize,
    /// What to say of a keyword that ends its line, so that the line does not tell what it is.
    or_else: bool,
}

impl<'a> Neighbors<'a> {
    fn token(&self, at: usize) -> &'a str {
        self.tokens.get(at).map_or("", |t| &self.line[t.start as usize..t.end as usize])
    }

    fn kind(&self, at: usize) -> Option<Kind> {
        self.tokens.get(at).map(|t| t.kind).filter(|&k| k != Kind::Comment)
    }

    fn before(&self, step: usize) -> &'a str {
        self.at.checked_sub(step).map_or("", |at| self.token(at))
    }

    /// The last mark of the line, comments aside.
    fn last(&self) -> &'a str {
        let last = self.tokens.iter().rposition(|t| t.kind != Kind::Comment);
        last.map_or("", |at| self.token(at))
    }

    /// Whether the word before the keyword is one a value ends with.
    fn after_value(&self) -> bool {
        self.at.checked_sub(1).is_some_and(|at| {
            self.kind(at).is_some_and(|k| is_name(k) || matches!(k, Kind::String | Kind::Number))
                || matches!(self.token(at), ")" | "]" | "}" | ">")
        })
    }

    /// Whether a value has to stand where the keyword is, by what is in front of it.
    fn is_value(&self) -> bool {
        // Some lead a type or a function there, or a parameter.
        let word = self.token(self.at);
        if matches!(word, "abstract" | "asserts" | "async" | "infer" | "keyof" | "readonly" | "where" | "yield") {
            return false;
        }
        match self.before(1) {
            "(" | "[" | "," => !matches!(word, "final" | "open" | "out" | "override" | "required" | "static"),
            ">" => matches!(self.before(2), "=" | "-"),
            mark => {
                matches!(
                    mark,
                    "=" | ":" | "?" | "!" | "+" | "-" | "*" | "/" | "%" | "&" | "|" | "else" | "return" | "throw"
                )
            }
        }
    }

    /// Whether the keyword is a name in this place. Only words that are common names are looked at.
    fn show_a_name(&self, language: &str) -> bool {
        let word = self.token(self.at);
        let next = self.token(self.at + 1);
        let is_script = matches!(language, "JavaScript" | "TypeScript");
        // For most words the ones around need not be looked at.
        if !is_soft(language, word) && !(is_script && next == ":") {
            return false;
        }
        let kind = self.kind(self.at + 1);
        let first = self.at == 0;
        let at_end = kind.is_none() && (self.or_else || self.is_value());
        // Nothing that a keyword leads to follows, be it an expression with a sign in front.
        let closes = at_end || matches!(next, "=" | "." | "," | ")" | "]" | "}" | ":" | ";" | "?");
        let ends = closes || matches!(next, "!" | "+" | "-" | "/" | "%" | "&" | "|" | ">");
        let name_follows = kind.is_some_and(|k| is_name(k) || k == Kind::Keyword);
        match language {
            "Python" => match word {
                "match" | "case" if first => match next {
                    // `match += 1`
                    "-" | "+" | "*" if matches!(self.token(self.at + 2), "=" | "*") => true,
                    // `match (a,` may go on as either, but a call has no blank.
                    "(" | "[" | "{" | "-" | "+" | "*" => {
                        self.last() != ":" && (self.or_else || self.tokens[0].end == self.tokens[1].start)
                    }
                    _ => ends,
                },
                "match" | "case" => true,
                _ => !first || if kind.is_none() { at_end } else { !name_follows },
            },
            "Kotlin" => {
                let is_infix = matches!(next, "as" | "in" | "is" | "else");
                match (word, kind) {
                    (_, Some(Kind::Annotation)) => false,
                    ("out" | "where", None) => at_end,
                    ("out" | "where", _) => !name_follows || is_infix,
                    (_, None) => at_end && !first,
                    _ => kind != Some(Kind::Keyword) || is_infix,
                }
            }
            "JavaScript" | "TypeScript" => self.shows_a_script_name(word, next, kind, closes, ends),
            "Java" => match word {
                "var" | "yield" => matches!(next, "=" | "." | "," | ")" | ";"),
                _ if kind.is_none() => at_end,
                _ => !name_follows && kind != Some(Kind::Annotation),
            },
            "Dart" => {
                let is_arrow = next == "=" && self.token(self.at + 2) == ">";
                let is_whole = first && word == "library" && next == ";";
                !is_arrow && !is_whole && matches!(next, "=" | "." | "," | ")" | "]" | ";" | ":" | "?")
            }
            "C#" => match word {
                "value" => true,
                "get" | "set" | "init" => ends && next != ";" && !(next == "=" && self.token(self.at + 2) == ">"),
                // `when !a.b`
                "when" | "where" | "yield" => closes || (self.or_else && ends),
                _ => ends,
            },
            // `module;` and `module :private;`
            "C++" => ends && !(first && word == "module" && matches!(next, ";" | ":")),
            "Swift" => ends || next == "(",
            // `string message = 1;`, but not `syntax = "proto3";`
            "Protobuf" => {
                let says = matches!(word, "edition" | "syntax")
                    && self.kind(self.at + 2).is_none_or(|kind| kind == Kind::String);
                next == "=" && !says
            }
            "PHP" => {
                let pair = (self.before(2), self.before(1));
                pair == ("-", ">") || (pair == (":", ":") && word != "class") || pair.1 == "function"
            }
            "Shell" => {
                let assigned = next == "=" && self.tokens[self.at].end == self.tokens[self.at + 1].start;
                assigned || matches!(self.before(1), "$" | "${") || (self.before(1) == "{" && self.before(2) == "$")
            }
            _ => false,
        }
    }

    fn shows_a_script_name(&self, word: &str, next: &str, kind: Option<Kind>, closes: bool, ends: bool) -> bool {
        let first = self.at == 0;
        // `{ delete: f }` and a method named `delete`.
        if next == ":" && !matches!(word, "default" | "case") && (first || matches!(self.before(1), "{" | ",")) {
            return true;
        }
        if word == "delete" {
            return next == "(" && self.last() == "{" && (first || self.before(1) == "async");
        }
        if !is_soft("TypeScript", word) {
            return false;
        }
        let is_infix = matches!(word, "as" | "is" | "of") && self.after_value();
        match next {
            _ if kind.is_none() => {
                if self.or_else {
                    !first && self.before(1) != "}"
                } else {
                    closes
                }
            }
            "(" => {
                let leads = matches!(word, "async" | "asserts" | "infer" | "keyof" | "readonly" | "satisfies");
                !leads && !is_infix
            }
            "<" => matches!(word, "get" | "set" | "type" | "from" | "of"),
            "[" => matches!(word, "type" | "from" | "module"),
            "in" | "instanceof" | "as" | "satisfies" if kind == Some(Kind::Keyword) => {
                matches!(word, "from" | "module" | "namespace" | "out" | "type")
            }
            _ => closes || (ends && !is_infix),
        }
    }
}
