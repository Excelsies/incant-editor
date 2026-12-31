//! Names in double quotes, which SQL knows. MySQL has strings there, so they count only in a file that shows that it has
//! names.

use super::scan::{lines_with_breaks, without_break};
use super::{behind_quotes, is_name, names_ignore_case};
use crate::document::is_word;
use crate::syntax::{Kind, Language, Lexer, State, Token};
use std::ops::Range;

/// The start of a file that shows what it has in double quotes, in bytes.
pub(crate) const SHOWN: usize = 1024 * 1024;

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
    name.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).unwrap_or(name)
}

/// Makes strings of the names in double quotes of a line, unless the file has names there.
pub(crate) fn settle(language: &Language, line: &str, tokens: &mut [Token], are_names: impl FnOnce() -> bool) {
    let quoted = |t: &Token| is_name(t.kind) && is_quoted(line, &(t.start as usize..t.end as usize));
    if is_sql(language) && tokens.iter().any(quoted) && !are_names() {
        tokens.iter_mut().filter(|t| quoted(t)).for_each(|t| t.kind = Kind::String);
    }
}

fn is_quoted(line: &str, range: &Range<usize>) -> bool {
    line[..range.start].ends_with('"') && line[range.end..].starts_with('"')
}

/// Whether a file has names in double quotes, which it has when one stands where no string can. With a name in backticks
/// or a string that goes on behind `\'` it is one of MySQL, which has strings there. `text` is its start, up to
/// [`SHOWN`] bytes.
pub(crate) fn are_names(text: &str, lexer: &Lexer) -> bool {
    if !text.contains('"') {
        return false;
    }
    let may_be_mysql = text.contains('`') || text.contains("\\'");
    let (mut state, mut tokens) = (State::default(), Vec::new());
    let (mut statement, mut found) = (Statement::default(), false);
    for line in lines_with_breaks(text).map(without_break) {
        let (is_sql, quotes) = (is_sql(lexer.language_of(line, state)), lexer.quotes(state));
        state = lexer.follow(line, state, is_sql.then_some(&mut tokens)).0;
        if !is_sql {
            statement = Statement::default();
            continue;
        }
        let is_mysql = |t: &Token| {
            let before = &line[..t.start as usize];
            before.ends_with('`') || is_name(t.kind) && before.ends_with("\\'")
        };
        if may_be_mysql && tokens.iter().any(is_mysql) {
            return false;
        }
        found = found || statement.names_one(line, behind_quotes(quotes, line, &mut tokens));
        if found && !may_be_mysql {
            break;
        }
    }
    found
}

/// Whether the name in double quotes at `range` is a part of a longer one. A full stop beside it does not make it one.
fn is_beside_dot(line: &str, range: Range<usize>) -> bool {
    let before = line[..range.start].strip_suffix(".\"");
    let behind = line[range.end..].strip_prefix("\".");
    before.is_some_and(|text| text.ends_with(|c| is_word(c) || matches!(c, '"' | ']')))
        || behind.is_some_and(|text| text.starts_with(|c| is_word(c) || matches!(c, '"' | '[' | '*')))
}

/// The statement in which a list of columns may follow.
#[derive(Default, PartialEq)]
enum Verb {
    #[default]
    Other,
    Create,
    CreateIndex,
    Insert,
    Update,
}

/// Where a list of columns is.
#[derive(Clone, Copy, Default, PartialEq)]
enum List {
    #[default]
    None,
    /// Behind the name of its table, which comes next.
    BehindName,
    /// In the next bracket.
    Next,
    /// In so many brackets.
    In(usize),
}

/// What the code read so far says of a text in double quotes that comes next.
#[derive(Default)]
struct Statement {
    verb: Verb,
    list: List,
    /// No string can stand here.
    is_due: bool,
}

impl Statement {
    /// Reads on in a line. Whether it has a name in double quotes where no string can stand.
    fn names_one(&mut self, line: &str, tokens: &[Token]) -> bool {
        tokens.iter().any(|token| {
            let range = token.start as usize..token.end as usize;
            let word = &line[range.clone()];
            match word {
                // The marks of a name.
                "\"" | "`" | "[" | "]" => return false,
                _ if token.kind == Kind::Comment => return false,
                "(" => {
                    self.list = match self.list {
                        List::Next => List::In(1),
                        List::In(depth) => List::In(depth + 1),
                        _ => List::None,
                    };
                    self.is_due = self.list == List::In(1);
                }
                ")" => {
                    self.list = match self.list {
                        List::In(depth @ 2..) => List::In(depth - 1),
                        _ => List::None,
                    };
                }
                "," if self.list == List::In(1) => self.is_due = true,
                "." if self.list == List::Next => self.list = List::BehindName,
                "." => {}
                ";" => *self = Self::default(),
                _ if is_name(token.kind) => {
                    if is_quoted(line, &range) && (self.is_due || is_beside_dot(line, range)) {
                        return true;
                    }
                    self.list = match self.list {
                        // These take strings and give a table.
                        List::BehindName if !word.to_ascii_lowercase().starts_with("open") => List::Next,
                        list @ List::In(_) => list,
                        _ => List::None,
                    };
                    self.is_due = false;
                }
                _ if token.kind == Kind::Keyword => self.read_keyword(&word.to_ascii_lowercase()),
                _ => self.leave(),
            }
            false
        })
    }

    fn read_keyword(&mut self, word: &str) {
        let is_create = self.verb == Verb::Create;
        match word {
            "create" => *self = Self { verb: Verb::Create, ..Self::default() },
            "insert" => *self = Self { verb: Verb::Insert, ..Self::default() },
            "index" if is_create => self.verb = Verb::CreateIndex,
            "on" if self.verb == Verb::CreateIndex => {
                *self = Self { list: List::BehindName, ..Self::default() };
            }
            "table" => {
                let list = if is_create { List::BehindName } else { List::None };
                *self = Self { list, is_due: true, ..Self::default() };
            }
            "into" => {
                let list = if self.verb == Verb::Insert { List::BehindName } else { List::None };
                *self = Self { list, is_due: true, ..Self::default() };
            }
            "join" | "references" | "update" => {
                self.leave();
                self.is_due = true;
                self.verb = if word == "update" { Verb::Update } else { Verb::Other };
            }
            "set" if self.verb == Verb::Update && !self.is_due => *self = Self { is_due: true, ..Self::default() },
            // `create table if not exists "size"`
            "exists" | "if" | "not" if self.is_due => {}
            // `create unique index if not exists`, `create or replace table`, `create temp table`
            "exists" | "if" | "not" | "or" | "replace" | "temp" | "temporary" | "unique"
                if self.verb != Verb::Other => {}
            // `insert into size (select "a", "b")`
            "select" | "with" => *self = Self::default(),
            _ => self.leave(),
        }
    }

    /// Goes on behind something that is neither a name nor leads to one. A list goes on.
    fn leave(&mut self) {
        let list = if matches!(self.list, List::In(_)) { self.list } else { List::None };
        *self = Self { list, ..Self::default() };
    }
}
