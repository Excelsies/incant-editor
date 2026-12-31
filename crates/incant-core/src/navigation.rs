//! Where a name is declared and where it is used in one file. It goes by names and scopes: members of the same name in
//! different classes are all found. `types` goes by types, over the files of a project.

pub(crate) mod markup;
mod quoted;
mod reader;
mod reserved;
mod scan;
mod types;
mod values;
mod words;

pub use reader::OutlineReader;
pub use scan::{Found, scan};
pub use types::{
    ALSO_ELSEWHERE, CodeReader, Family, FamilyReader, HAS_GAPS, IndexReader, IndexWriter, Knowledge, MAX_TYPED_FILE,
    NO_FILE, NO_NAME, StoreError, TypeIndex, TypeReader, TypeSizes, TypedAnswer, TypedPlace, Verdict, has_types,
};
pub use values::{Reference, ReferenceReader};

use crate::syntax::{Grammar, Highlighter, Kind, Language, Shape};
use crate::text::Text;
use quoted::bare;
pub(crate) use quoted::{Name, SHOWN, are_names, is_sql, settle};
use reader::{Scope, ScopeKind};
pub(crate) use reserved::{Role, is_reserved};
use std::ops::Range;
pub(crate) use words::{behind_quotes, is_soft, name_in, names_of, names_of_part, show_names, tokens_in, tokens_of};

/// Bytes of a line that show whether it is in a quote of Markdown.
const MAX_HEAD: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SymbolKind {
    Module,
    Type,
    Function,
    Variable,
    Parameter,
    Member,
    Import,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub kind: SymbolKind,
    /// How many types, objects, functions and modules it is inside of.
    pub depth: usize,
    scope: u32,
    /// Of its name, so that looking for a name reads the text of few others.
    hash: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Use {
    pub start: usize,
    pub end: usize,
    pub line: usize,
}

/// The declarations of a file at one moment.
pub struct Outline {
    language: &'static Language,
    symbols: Vec<Symbol>,
    scopes: Vec<Scope>,
}

/// What a class without a name starts with in Kotlin.
const OBJECT: &str = "object";

fn hash(name: &str) -> u16 {
    let name = name.trim_start_matches('$').bytes();
    // Some languages ignore case.
    let all = name.fold(0x811C_9DC5u32, |h, b| (h ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0193));
    (all ^ (all >> 16)) as u16
}

pub(crate) fn is_name(kind: Kind) -> bool {
    matches!(kind, Kind::Name | Kind::Function | Kind::Type | Kind::Constant | Kind::Property)
}

impl Outline {
    /// Reads the whole text at once; [`OutlineReader`] does so in steps. Every line must be known to the highlighter.
    pub fn read(text: &Text, highlighter: &Highlighter) -> Self {
        let mut reader = OutlineReader::new(text, highlighter);
        while !reader.advance(text, highlighter, usize::MAX) {}
        reader.finish()
    }

    /// In the order they appear.
    pub fn symbols(&self) -> &[Symbol] {
        &self.symbols
    }

    /// The declarations the name at `word` may refer to, as indexes into [`Self::symbols`]: the nearest one around it,
    /// or every member of that name after a dot. Empty when this file does not declare it.
    pub fn definitions(&self, text: &Text, highlighter: &Highlighter, word: &Range<usize>) -> Vec<usize> {
        // Scripts and style sheets in markup declare nothing.
        if self.language.shape == Shape::Elements {
            return Vec::new();
        }
        let name = text.slice(word.clone());
        let own = named(text, self.language, word.clone(), &name);
        let (owner_start, owner) = owner_before(text, word.start, self.language).unzip();
        let hash = hash(&name);
        // PHP declares `$name` and reads it as `$this->name`.
        let dollar = usize::from(owner.is_some() && self.language.name == "PHP" && !name.starts_with('$'));
        let named = |s: &Symbol| {
            let same = |skip: usize| {
                s.end - s.start == name.len() + skip && {
                    let range = s.start + skip..s.end;
                    let there = text.slice(range.clone());
                    let there = named(text, self.language, range, &there);
                    there.is_same(own, self.language) && !is_string(text, highlighter, there)
                }
            };
            s.hash == hash && (same(0) || (dollar == 1 && same(1) && text.slice(s.start..s.start + 1) == "$"))
        };
        let matching: Vec<usize> = (0..self.symbols.len()).filter(|&i| named(&self.symbols[i])).collect();
        if let Some(own) = matching.iter().find(|&&i| self.symbols[i].start == word.start) {
            return vec![*own];
        }
        if self.language.shape == Shape::Blocks {
            let kind = owner_start.and_then(|start| owner_before(text, start, self.language)).map(|(_, kind)| kind);
            let path = owner.as_deref().map(|owner| (kind.as_deref(), owner));
            return matching.into_iter().filter(|&i| self.is_block(text, i, path)).collect();
        }
        let members = || matching.iter().copied().filter(|&i| self.is_member(i));
        if let Some(owner) = &owner {
            if matches!(owner.as_str(), "this" | "self" | "cls" | "Self" | "This" | "$this") {
                let around = self.type_around(word.start);
                let own: Vec<_> =
                    members().filter(|&i| self.type_of(self.symbols[i].scope as usize) == around).collect();
                if !own.is_empty() {
                    return own;
                }
            }
            return members().collect();
        }
        let scope = |i: usize| &self.scopes[self.symbols[i].scope as usize];
        // PHP: `function __construct(private $name)` declares `$name` for its body and a property `name`.
        if self.language.name == "PHP" && name.starts_with('$') && matching.is_empty() {
            return self.promoted(text, word.start, &name[1..]);
        }
        // What is farther than anything else: names of other files, and members that need an owner before them.
        let owned = matches!(self.language.name, "JavaScript" | "TypeScript" | "PHP" | "Python" | "Rust" | "Go");
        let far = |i: usize| match self.symbols[i].kind {
            SymbolKind::Import => 1,
            SymbolKind::Member if owned => 2,
            _ => 0,
        };
        let distance = |i: usize| (far(i), scope(i).end.saturating_sub(scope(i).start));
        let sees = |i: usize| {
            let (start, end) = (scope(i).start as usize, scope(i).end as usize);
            start <= word.start && word.start < end.max(start + 1)
        };
        let mut visible: Vec<_> = matching.iter().copied().filter(|&i| sees(i)).collect();
        // Kotlin: a parameter of a class is known before a property of the same name, but only while an object is made.
        let of_class = |i: usize| {
            let is_parameter = self.symbols[i].kind == SymbolKind::Parameter;
            is_parameter && self.language.name == "Kotlin" && scope(i).kind == ScopeKind::Type
        };
        if let Some(class) = visible.iter().filter(|&&i| of_class(i)).map(|&i| self.symbols[i].scope).max() {
            let is_known = self.makes_object(text, class, word.start);
            visible.retain(|&i| if of_class(i) { is_known } else { !is_known || self.symbols[i].scope != class });
        }
        let Some(nearest) = visible.iter().map(|&i| distance(i)).min() else { return Vec::new() };
        let near: Vec<_> = visible.into_iter().filter(|&i| distance(i) == nearest).collect();
        let variable = |i: usize| matches!(self.symbols[i].kind, SymbolKind::Variable | SymbolKind::Parameter);
        if near.iter().all(|&i| variable(i)) {
            // A name declared twice in one scope means the last one before the use.
            let last = near.iter().rev().find(|&&i| self.symbols[i].start < word.start);
            return vec![*last.unwrap_or(&near[0])];
        }
        near
    }

    /// Whether `at` in the class of `scope` runs while an object of the class is made, and not in a method, an accessor or
    /// a class inside. An object without a name that a property holds knows the same as the property.
    fn makes_object(&self, text: &Text, scope: u32, at: usize) -> bool {
        let is_around = |s: &Scope| s.parent == scope && s.start as usize <= at && at < s.end as usize;
        // Scopes are in the order they start, and the class itself may be the first one.
        let inside = self.scopes.iter().skip(scope as usize + 1).filter(|s| is_around(s));
        let is_apart = |s: &Scope| match s.kind {
            ScopeKind::Function => true,
            ScopeKind::Type | ScopeKind::Enum => {
                let start = s.start as usize;
                let word = text.slice(start..text.clamp(start + OBJECT.len() + 1));
                !word.strip_prefix(OBJECT).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
            }
            _ => false,
        };
        !inside.into_iter().any(is_apart)
    }

    /// Whether a declaration in Terraform is the one that the words before a name lead to: `var.a`, `local.a`,
    /// `module.a`, `type.a` or `data.type.a`.
    fn is_block(&self, text: &Text, symbol: usize, path: Option<(Option<&str>, &str)>) -> bool {
        let s = &self.symbols[symbol];
        let head = text.slice(text.line_start(s.line)..s.start);
        let mut words = head.split([' ', '\t', '"']).filter(|word| !word.is_empty());
        let (block, label) = (words.next().unwrap_or(""), words.next());
        match path {
            None => s.kind == SymbolKind::Module && block != "module",
            Some((None, "var")) => s.kind == SymbolKind::Variable,
            Some((None, "local")) => s.kind == SymbolKind::Member && block != "output",
            Some((None, "module")) => s.kind == SymbolKind::Module && block == "module",
            Some((kind, owner)) => {
                let is_kind = kind.map_or(!matches!(block, "data" | "ephemeral"), |kind| kind == block);
                s.kind == SymbolKind::Type && is_kind && label == Some(owner)
            }
        }
    }

    fn is_member(&self, symbol: usize) -> bool {
        let s = &self.symbols[symbol];
        if s.kind == SymbolKind::Parameter {
            return false;
        }
        let inside = self.has_members(s.scope as usize) || self.scopes[s.scope as usize].kind == ScopeKind::Module;
        s.kind == SymbolKind::Member || inside || matches!(s.kind, SymbolKind::Function | SymbolKind::Type)
    }

    /// The properties of a name that are declared as parameters of the functions around `at`.
    fn promoted(&self, text: &Text, at: usize, name: &str) -> Vec<usize> {
        let is_in = |scope: &Scope, at: usize| scope.start as usize <= at && at < scope.end as usize;
        let around = self.scopes.iter().filter(|scope| scope.kind == ScopeKind::Function && is_in(scope, at));
        let (around, hash): (Vec<_>, _) = (around.collect(), hash(name));
        let is_promoted = |s: &Symbol| {
            s.hash == hash
                && s.kind == SymbolKind::Member
                && around.iter().any(|scope| is_in(scope, s.start))
                && text.slice(s.start..s.end) == name
        };
        (0..self.symbols.len()).filter(|&i| is_promoted(&self.symbols[i])).collect()
    }

    fn has_members(&self, scope: usize) -> bool {
        matches!(self.scopes[scope].kind, ScopeKind::Type | ScopeKind::Enum | ScopeKind::Object)
    }

    /// The innermost type around `at`.
    fn type_around(&self, at: usize) -> Option<usize> {
        let around = |s: &Scope| s.start as usize <= at && at < s.end as usize;
        // Scopes are in the order they start.
        (0..self.scopes.len()).rev().find(|&i| self.has_members(i) && around(&self.scopes[i]))
    }

    /// The type a scope is, or is in.
    fn type_of(&self, scope: usize) -> Option<usize> {
        let mut at = scope;
        while !self.has_members(at) {
            if at == 0 {
                return None;
            }
            at = self.scopes[at].parent as usize;
        }
        Some(at)
    }
}

/// The name before the dot, arrow or double colon in front of `at`, and where it starts; empty when something else is
/// before it. In most languages an arrow leads to a type or a body instead.
fn owner_before(text: &Text, at: usize, language: &Language) -> Option<(usize, String)> {
    let line = text.line_of(at);
    let start = text.line_start(line);
    let before = text.slice(start..at);
    let body = before.trim_end();
    if body.ends_with("->") && !matches!(language.name, "C" | "C++" | "Perl" | "PHP") {
        return None;
    }
    // In PHP a dot joins strings.
    if language.name == "PHP" && !(body.ends_with("->") || body.ends_with("::")) {
        return None;
    }
    let body = ["?.", "!!.", "->", "::", ".", "·"].iter().find_map(|mark| body.strip_suffix(mark))?;
    // `..` and `...` are ranges and spreads.
    if body.ends_with('.') {
        return None;
    }
    let has_dashes = language.name == "Terraform";
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$') || c == '-' && has_dashes;
    let name = body.trim_end_matches(is_part).len();
    // `-a.b` turns a number around.
    let name = name + body[name..].bytes().take_while(|&b| b == b'-').count();
    Some((start + name, body[name..].to_owned()))
}

/// The name at `at`, or just before it; nothing in comments, strings, numbers, marks and the text of Markdown,
/// nor in what may be a string.
pub fn name_at(text: &Text, highlighter: &Highlighter, at: usize) -> Option<Range<usize>> {
    let line = text.line_of(at);
    let start = text.line_start(line);
    let mut tokens = Vec::new();
    let content = text.line(line);
    names_of(highlighter, line, &content, &mut tokens);
    let language = highlighter.language_of(line, &content);
    settle(language, &content, &mut tokens, || highlighter.has_quoted_names(text));
    let local = at - start;
    let mark = content.as_bytes().get(local);
    let names = || tokens.iter().filter_map(|t| name_in(language, &content, t));
    // The dollar of a property in PHP and the mark of an annotation are no part of the name, but belong to it.
    let is_marked = mark == Some(&b'$') && language.name == "PHP" || mark == Some(&b'@') && has_annotations(language);
    let marked = || names().find(|name| name.start == local + 1).filter(|_| is_marked);
    let own = names().rfind(|name| name.start <= local && local <= name.end);
    own.or_else(marked).map(|name| start + name.start..start + name.end)
}

/// The name `name` that stands at `range`.
fn named<'a>(text: &Text, language: &Language, range: Range<usize>, name: &'a str) -> Name<'a> {
    let is_quote = |next: Option<(usize, char)>| next.is_some_and(|(_, c)| c == '"');
    let is_quoted = is_sql(language)
        && is_quote(text.chars_before(range.start).next())
        && is_quote(text.chars_from(range.end).next());
    Name { text: name, is_quoted }
}

/// Whether what looks like a name is a string of SQL.
fn is_string(text: &Text, highlighter: &Highlighter, name: Name) -> bool {
    name.is_quoted && !highlighter.has_quoted_names(text)
}

/// The name at `range` as [`uses`] and [`scan`] take it: in SQL with the double quotes around it.
pub fn name_to_ask(text: &Text, highlighter: &Highlighter, range: Range<usize>) -> String {
    let name = text.slice(range.clone());
    let line = text.line_of(range.start);
    let language = highlighter.language_of(line, &head(text, line));
    if named(text, language, range, &name).is_quoted { format!("\"{name}\"") } else { name }
}

/// Whether `@Name` in a language stands for a name that is declared without the mark, be it called an annotation, an
/// attribute or a decorator. In Elixir and style sheets the mark is a part of the name.
fn has_annotations(language: &Language) -> bool {
    language.annotations && language.grammar == Grammar::Code && !matches!(language.name, "Elixir" | "Zig")
}

pub fn names_ignore_case(language: &Language) -> bool {
    matches!(language.name, "Batch" | "PowerShell" | "SQL")
}

/// The same of any line of a document. In Markdown code may be of every language.
pub fn may_ignore_case(language: &Language) -> bool {
    names_ignore_case(language) || language.grammar == Grammar::Markdown
}

/// Whether what stands at `at` is the same name as `name`, which is as long and differs in the case of its letters. The
/// colors of the line have to be known.
pub fn is_same_at(text: &Text, highlighter: &Highlighter, at: usize, name: &str) -> bool {
    let line = text.line_of(at);
    let language = highlighter.language_of(line, &head(text, line));
    let range = at..at + name.len();
    let there = text.slice(range.clone());
    let there = named(text, language, range, &there);
    there.is_same(Name { text: name, is_quoted: false }, language) && !is_string(text, highlighter, there)
}

/// The start of a line, which shows of what language it is.
fn head(text: &Text, line: usize) -> String {
    let start = text.line_start(line);
    text.slice(start..text.clamp(text.line_end(line).min(start + MAX_HEAD)))
}

/// The last place `name` stands at in `text`, be it code or not.
fn last_of(any_case: bool, text: &str, name: &str) -> Option<usize> {
    if any_case { in_any_case(text, name, |text, name| text.rfind(name)) } else { text.rfind(name) }
}

/// Whether `name` stands in a text, be it code or not. Looking for the last place takes longer.
pub fn holds(any_case: bool, text: &str, name: &str) -> bool {
    if any_case { in_any_case(text, name, |text, name| text.find(name)).is_some() } else { text.contains(name) }
}

/// Looks for a name in a text, both with small letters where ASCII has them. Comparing at every place takes far longer
/// for a long name. The double quotes of one do not count, as it may stand without them.
fn in_any_case(text: &str, name: &str, look: impl Fn(&str, &str) -> Option<usize>) -> Option<usize> {
    let name = bare(name);
    if text.len() < name.len() { None } else { look(&text.to_ascii_lowercase(), &name.to_ascii_lowercase()) }
}

/// Looks for one name in many lines as [`holds`] does, and makes no new texts for each of them.
struct Finder<'a> {
    name: &'a str,
    small: String,
    line: String,
}

impl<'a> Finder<'a> {
    fn new(name: &'a str) -> Self {
        Self { name, small: bare(name).to_ascii_lowercase(), line: String::new() }
    }

    fn is_on(&mut self, any_case: bool, line: &str) -> bool {
        if !any_case {
            return line.contains(self.name);
        }
        self.line.clear();
        self.line.push_str(line);
        self.line.make_ascii_lowercase();
        self.line.contains(&self.small)
    }
}

/// Every place `name` stands in code, in order. In SQL it may have its double quotes.
pub fn uses(text: &Text, highlighter: &Highlighter, name: &str) -> Vec<Use> {
    let (mut found, mut line, mut tokens) = (Vec::new(), String::new(), Vec::new());
    let (mut lines, mut finder) = (text.lines_from(0), Finder::new(name));
    let mut start = 0;
    for number in 0..text.line_count() {
        lines.next_into(&mut line);
        let language = highlighter.language_of(number, &line);
        // Most lines do not hold the name, and looking for it costs less than reading tokens.
        if finder.is_on(names_ignore_case(language), &line) {
            names_of(highlighter, number, &line, &mut tokens);
            settle(language, &line, &mut tokens, || highlighter.has_quoted_names(text));
            let name = Name::asked(language, name);
            let names = tokens.iter().filter_map(|t| name_in(language, &line, t));
            let same = names.filter(|at| Name::at(language, &line, at.clone()).is_same(name, language));
            found.extend(same.map(|at| Use { start: start + at.start, end: start + at.end, line: number }));
        }
        start = lines.offset();
    }
    found
}
