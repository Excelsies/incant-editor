//! Where a name is declared and where it is used in one file. It goes by names and scopes, not by types: members of
//! the same name in different classes are all found.

mod reader;
mod scan;
mod words;

pub use reader::OutlineReader;
pub use scan::{Found, scan};

use crate::syntax::{Highlighter, Kind, Language, Shape};
use crate::text::Text;
use reader::{Scope, ScopeKind};
use std::ops::Range;
pub(crate) use words::tokens_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub fn definitions(&self, text: &Text, word: &Range<usize>) -> Vec<usize> {
        let name = text.slice(word.clone());
        let owner = owner_before(text, word.start, self.language);
        let hash = hash(&name);
        // PHP declares `$name` and reads it as `$this->name`.
        let dollar = usize::from(owner.is_some() && self.language.name == "PHP" && !name.starts_with('$'));
        let named = |s: &Symbol| {
            let same = |skip: usize| {
                s.end - s.start == name.len() + skip
                    && is_same(self.language, &text.slice(s.start + skip..s.end), &name)
            };
            s.hash == hash && (same(0) || (dollar == 1 && same(1) && text.slice(s.start..s.start + 1) == "$"))
        };
        let matching: Vec<usize> = (0..self.symbols.len()).filter(|&i| named(&self.symbols[i])).collect();
        if let Some(own) = matching.iter().find(|&&i| self.symbols[i].start == word.start) {
            return vec![*own];
        }
        if self.language.shape == Shape::Blocks {
            return matching.into_iter().filter(|&i| self.is_block(text, i, owner.as_deref())).collect();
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
            return (0..self.symbols.len()).filter(|&i| self.is_promoted(text, i, word.start, &name[1..])).collect();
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
        let visible: Vec<_> = matching.iter().copied().filter(|&i| sees(i)).collect();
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

    /// Whether a declaration in Terraform is of the kind that `owner` stands for: `var.a`, `local.a`, `type.a`.
    fn is_block(&self, text: &Text, symbol: usize, owner: Option<&str>) -> bool {
        let s = &self.symbols[symbol];
        match owner {
            Some("var") => s.kind == SymbolKind::Variable,
            // An output has its name in quotes.
            Some("local") => {
                s.kind == SymbolKind::Member && !text.slice(text.line_start(s.line)..s.start).ends_with('"')
            }
            Some("module") | None => s.kind == SymbolKind::Module,
            Some(_) => s.kind == SymbolKind::Type,
        }
    }

    fn is_member(&self, symbol: usize) -> bool {
        let s = &self.symbols[symbol];
        let inside = self.has_members(s.scope as usize) || self.scopes[s.scope as usize].kind == ScopeKind::Module;
        s.kind == SymbolKind::Member || inside || matches!(s.kind, SymbolKind::Function | SymbolKind::Type)
    }

    /// Whether a property is declared as a parameter of the function around `at`.
    fn is_promoted(&self, text: &Text, symbol: usize, at: usize, name: &str) -> bool {
        let s = &self.symbols[symbol];
        let around = |scope: &Scope, at: usize| scope.start as usize <= at && at < scope.end as usize;
        s.kind == SymbolKind::Member
            && s.end - s.start == name.len()
            && text.slice(s.start..s.end) == name
            && self.scopes.iter().any(|f| f.kind == ScopeKind::Function && around(f, s.start) && around(f, at))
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

/// The name before the dot, arrow or double colon in front of `at`; empty when something else is before it. In most
/// languages an arrow leads to a type or a body instead.
fn owner_before(text: &Text, at: usize, language: &Language) -> Option<String> {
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
    let name = body.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == '$').len();
    Some(body[name..].to_owned())
}

/// The name at `at`, or just before it; nothing in comments, strings, numbers and marks.
pub fn name_at(text: &Text, highlighter: &Highlighter, at: usize) -> Option<Range<usize>> {
    let line = text.line_of(at);
    let start = text.line_start(line);
    let mut tokens = Vec::new();
    tokens_of(highlighter, line, &text.line(line), &mut tokens);
    let local = (at - start) as u32;
    let mut names = tokens.iter().filter(|t| is_name(t.kind) && t.start <= local && local <= t.end);
    names.next_back().map(|t| start + t.start as usize..start + t.end as usize)
}

/// Whether two words are the same name: PowerShell ignores case.
fn is_same(language: &Language, one: &str, other: &str) -> bool {
    one == other || (names_ignore_case(language) && one.eq_ignore_ascii_case(other))
}

pub fn names_ignore_case(language: &Language) -> bool {
    language.name == "PowerShell"
}

/// The last place `name` stands at in `text`, be it code or not.
fn last_of(language: &Language, text: &str, name: &str) -> Option<usize> {
    if names_ignore_case(language) {
        return text.as_bytes().windows(name.len().max(1)).rposition(|part| part.eq_ignore_ascii_case(name.as_bytes()));
    }
    text.rfind(name)
}

/// Whether `name` stands in a line, be it code or not. Looking for the last place takes longer.
fn holds(language: &Language, line: &str, name: &str) -> bool {
    if names_ignore_case(language) { last_of(language, line, name).is_some() } else { line.contains(name) }
}

/// Every place `name` stands in code, in order.
pub fn uses(text: &Text, highlighter: &Highlighter, name: &str) -> Vec<Use> {
    let (mut found, mut line, mut tokens) = (Vec::new(), String::new(), Vec::new());
    let mut lines = text.lines_from(0);
    let language = highlighter.language();
    let mut start = 0;
    for number in 0..text.line_count() {
        lines.next_into(&mut line);
        // Most lines do not hold the name, and looking for it costs less than reading tokens.
        if holds(language, &line, name) {
            tokens_of(highlighter, number, &line, &mut tokens);
            for t in &tokens {
                let (from, to) = (t.start as usize, t.end as usize);
                if is_name(t.kind) && is_same(language, &line[from..to], name) {
                    found.push(Use { start: start + from, end: start + to, line: number });
                }
            }
        }
        start = lines.offset();
    }
    found
}
