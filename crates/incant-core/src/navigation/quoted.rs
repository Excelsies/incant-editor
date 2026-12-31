//! Names in double quotes, which SQL knows. MySQL has strings there, so a place counts only where none can stand.

use super::{behind_quotes, is_name, names_ignore_case, scan::without_break};
use crate::syntax::{Grammar, Highlighter, Kind, Language, Lexer, State, Token};
use crate::text::Text;
use std::ops::Range;

/// The brackets that are open in a line are looked for in the lines before it, from the start of the block of so many
/// bytes that comes before its own one.
pub(super) const BLOCK: usize = 4 * 1024;

pub(crate) fn is_sql(language: &Language) -> bool {
    language.name == "SQL"
}

/// A name as it stands in a text or as somebody asks for it.
#[derive(Clone, Copy)]
pub(crate) struct Name<'a> {
    pub(crate) text: &'a str,
    /// In double quotes of SQL, where case matters.
    pub(crate) is_quoted: bool,
}

impl<'a> Name<'a> {
    /// The name at `range` of a line.
    pub(crate) fn at(language: &Language, line: &'a str, range: Range<usize>) -> Self {
        let is_quoted = is_sql(language) && line[..range.start].ends_with('"') && line[range.end..].starts_with('"');
        Self { text: &line[range], is_quoted }
    }

    /// One that is asked for, in SQL with its double quotes.
    pub(crate) fn asked(language: &Language, text: &'a str) -> Self {
        let bare = if is_sql(language) { bare(text) } else { text };
        Self { text: bare, is_quoted: bare.len() < text.len() }
    }

    /// Whether both are the same name. Batch, PowerShell and SQL ignore case, but one in double quotes is the same as one
    /// without only when all of its letters are small or all are capital: those are the two ways in which databases keep
    /// a name that has no quotes.
    pub(crate) fn is_same(self, other: Name, language: &Language) -> bool {
        if !names_ignore_case(language) || (self.is_quoted && other.is_quoted) {
            return self.text == other.text;
        }
        self.text.eq_ignore_ascii_case(other.text) && !self.is_mixed() && !other.is_mixed()
    }

    /// Whether it is another name without its quotes.
    pub(crate) fn is_mixed(self) -> bool {
        self.is_quoted && self.text.contains(char::is_uppercase) && self.text.contains(char::is_lowercase)
    }
}

/// A name without the double quotes around it.
pub(super) fn bare(name: &str) -> &str {
    name.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).filter(|name| !name.is_empty()).unwrap_or(name)
}

/// What the next bracket opens.
#[derive(Clone, Copy, Default, PartialEq)]
enum List {
    #[default]
    Other,
    /// Names of columns, once a table is named.
    OfTable,
    /// Names of columns.
    Columns,
}

/// What the code before a place says of a text in double quotes there.
#[derive(Clone, Default)]
pub(super) struct Before {
    /// Whether there are names of columns in each bracket that is open.
    open: Vec<bool>,
    next: List,
    /// Only a name can stand here.
    is_due: bool,
    /// The last word says that something is made or changed, whose kind comes next.
    makes: bool,
    /// The last word is `set`, so that a name stands in front of `=`.
    sets: bool,
}

impl Before {
    /// Reads the tokens of a line, and makes a string of each name in double quotes that may be one if `settles` says so.
    pub(super) fn read(&mut self, line: &str, tokens: &mut [Token], settles: bool) {
        for token in tokens {
            let (kind, range) = (token.kind, token.start as usize..token.end as usize);
            let word = &line[range.clone()];
            match word {
                // The marks of a name.
                "\"" | "`" | "[" | "]" => {}
                _ if kind == Kind::Comment => {}
                "." => self.is_due = true,
                "(" => {
                    let has_names = self.next == List::Columns;
                    self.open.push(has_names);
                    *self = Self { open: std::mem::take(&mut self.open), is_due: has_names, ..Self::default() };
                }
                ")" | "," => {
                    if word == ")" {
                        self.open.pop();
                    }
                    let is_due = word == "," && self.open.last() == Some(&true);
                    *self = Self { open: std::mem::take(&mut self.open), is_due, ..Self::default() };
                }
                ";" => *self = Self::default(),
                _ if is_name(kind) => {
                    let is_quoted = is_quoted(line, &range);
                    let is_owner = line[range.end..].starts_with("\".");
                    let is_set = self.sets && line[range.end..].strip_prefix('"').is_some_and(follows_equals);
                    if settles && is_quoted && !(self.is_due || is_owner || is_set || kind == Kind::Function) {
                        token.kind = Kind::String;
                    }
                    self.sets = false;
                    // `create type "size"`
                    self.is_due = self.makes && !is_quoted;
                    self.makes = false;
                    self.next = match self.next {
                        List::Other => List::Other,
                        _ if word.eq_ignore_ascii_case("value") => List::Other,
                        _ => List::Columns,
                    };
                }
                _ => {
                    let word = if kind == Kind::Keyword { word.to_ascii_lowercase() } else { String::new() };
                    (self.next, self.is_due) = match word.as_str() {
                        "table" | "into" | "references" => (List::OfTable, true),
                        // `table if not exists "size"`
                        "if" | "not" => (self.next, false),
                        "exists" => (self.next, true),
                        "key" | "unique" => (List::Columns, false),
                        "as" | "from" | "join" | "update" | "column" | "constraint" | "function" | "index"
                        | "procedure" | "sequence" | "trigger" | "view" => (List::Other, true),
                        _ => (List::Other, false),
                    };
                    self.makes = matches!(word.as_str(), "alter" | "create" | "drop");
                    self.sets = word == "set";
                }
            }
        }
    }
}

fn follows_equals(rest: &str) -> bool {
    rest.trim_start().starts_with('=')
}

fn is_quoted(line: &str, range: &Range<usize>) -> bool {
    line[..range.start].ends_with('"') && line[range.end..].starts_with('"')
}

/// Whether a line of SQL has a name in double quotes.
pub(super) fn has_quoted(line: &str, tokens: &[Token]) -> bool {
    tokens.iter().any(|t| is_name(t.kind) && is_quoted(line, &(t.start as usize..t.end as usize)))
}

/// Whether a line of SQL has a name in backticks, as MySQL writes them.
pub(super) fn has_ticks(line: &str, tokens: &[Token]) -> bool {
    tokens.iter().any(|t| is_name(t.kind) && line[..t.start as usize].ends_with('`'))
}

/// Makes a string of every name in double quotes, as in a file that has names in backticks.
pub(super) fn make_strings(line: &str, tokens: &mut [Token]) {
    let quoted = |t: &&mut Token| is_name(t.kind) && is_quoted(line, &(t.start as usize..t.end as usize));
    tokens.iter_mut().filter(quoted).for_each(|t| t.kind = Kind::String);
}

/// Tells names in double quotes from strings in the lines of a document, best from the first line to the last.
pub(super) struct Quotes<'a> {
    text: &'a Text,
    highlighter: &'a Highlighter,
    has_ticks: Option<bool>,
    // Where reading for `before` started, and the line it goes on with.
    from: usize,
    next: usize,
    before: Before,
}

impl<'a> Quotes<'a> {
    pub(super) fn new(text: &'a Text, highlighter: &'a Highlighter) -> Self {
        Self { text, highlighter, has_ticks: None, from: 0, next: usize::MAX, before: Before::default() }
    }

    /// Makes a string of every name in double quotes of a line that may be one.
    pub(super) fn settle(&mut self, number: usize, line: &str, tokens: &mut [Token]) {
        if !is_sql(self.highlighter.language_of(number, line)) || !has_quoted(line, tokens) {
            return;
        }
        if *self.has_ticks.get_or_insert_with(|| has_ticks_somewhere(self.text, self.highlighter)) {
            return make_strings(line, tokens);
        }
        self.go_to(number);
        self.before.clone().read(line, behind_quotes(self.highlighter.language(), line, tokens), true);
    }

    fn go_to(&mut self, number: usize) {
        let from = block_before(self.text.line_start(number));
        if from != self.from || self.next > number {
            let first = self.text.line_of(from);
            let is_whole = self.text.line_start(first) == from;
            (self.from, self.next, self.before) = (from, first + usize::from(!is_whole), Before::default());
        }
        let mut tokens = Vec::new();
        for number in self.next..number {
            let line = self.text.line(number);
            if is_sql(self.highlighter.language_of(number, &line)) {
                self.highlighter.tokens(number, &line, &mut tokens);
                self.before.read(&line, behind_quotes(self.highlighter.language(), &line, &mut tokens), false);
            }
        }
        self.next = number;
    }
}

/// The same for the lines of a text that is read once from its start.
pub(super) struct Running {
    // Read from the block before the last line on, and from its own one.
    before: Before,
    own: Before,
    block: usize,
    has_ticks: bool,
}

impl Running {
    /// Nothing for a text without names in double quotes of SQL.
    pub(super) fn new(text: &str, lexer: &Lexer) -> Option<Self> {
        let language = lexer.language();
        let may_hold = (is_sql(language) || language.grammar == Grammar::Markdown) && text.contains('"');
        may_hold.then(|| Self {
            before: Before::default(),
            own: Before::default(),
            block: 0,
            has_ticks: has_ticks_in(text, lexer),
        })
    }

    /// Reads a line of SQL that starts at `start`. Gives its tokens with a string for every name in double quotes that
    /// may be one, if there are any.
    pub(super) fn read(&mut self, start: usize, line: &str, tokens: &mut [Token]) -> Option<Vec<Token>> {
        let block = start / BLOCK;
        if block > self.block {
            let own = std::mem::take(&mut self.own);
            self.before = if block == self.block + 1 { own } else { Before::default() };
            self.block = block;
        }
        let settled = has_quoted(line, tokens).then(|| {
            let mut settled = tokens.to_vec();
            if self.has_ticks {
                make_strings(line, &mut settled);
            } else {
                self.before.clone().read(line, &mut settled, true);
            }
            settled
        });
        self.before.read(line, tokens, false);
        self.own.read(line, tokens, false);
        settled
    }
}

/// Where the lines are read from that come before one that starts at `start`.
pub(super) fn block_before(start: usize) -> usize {
    (start / BLOCK).saturating_sub(1) * BLOCK
}

fn has_ticks_somewhere(text: &Text, highlighter: &Highlighter) -> bool {
    let (mut lines, mut line, mut tokens) = (text.lines_from(0), String::new(), Vec::new());
    (0..text.line_count()).any(|number| {
        lines.next_into(&mut line);
        line.contains('`') && is_sql(highlighter.language_of(number, &line)) && {
            highlighter.tokens(number, &line, &mut tokens);
            has_ticks(&line, &tokens)
        }
    })
}

fn has_ticks_in(text: &str, lexer: &Lexer) -> bool {
    let (mut state, mut tokens) = (State::default(), Vec::new());
    text.contains('`')
        && text.split_inclusive('\n').any(|line| {
            let line = without_break(line);
            let may_hold = line.contains('`') && is_sql(lexer.language_of(line, state));
            state = lexer.follow(line, state, may_hold.then_some(&mut tokens));
            may_hold && has_ticks(line, &tokens)
        })
}
