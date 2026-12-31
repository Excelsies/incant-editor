//! Declarations that no word such as `class` or `val` leads to: rules of style sheets, blocks of Terraform and
//! equations of Haskell. All of them are known in the whole file.

use super::super::{Symbol, SymbolKind};
use super::{NONE, OutlineReader, REACH, ScopeKind};
use crate::syntax::Kind;

/// How many functions one signature is followed over: `a, b :: Int`.
const NEAR_FUNCTIONS: usize = 16;

impl OutlineReader {
    /// `a, .b:hover {` and `@media print {`, read back from the brace.
    pub(super) fn rule(&mut self, brace: usize) {
        if self.mark(brace) != b'{' || self.is_interpolation(brace) {
            return;
        }
        let first = self.rule_start(brace);
        if first == brace {
            return;
        }
        // `font: { family: x; }` groups properties, and `@name: { ... }` is a value.
        let scope = if self.mark_before(brace) == b':' {
            ScopeKind::Block
        } else if self.words.kind(first) == Some(Kind::Annotation) {
            self.at_rule(first, brace)
        } else {
            self.selectors(first, brace);
            ScopeKind::Type
        };
        self.start_pending(self.words.start(first), scope);
    }

    /// Whether a brace belongs to `#{$name}` or `@{name}`.
    fn is_interpolation(&self, brace: usize) -> bool {
        brace > 0 && matches!(self.mark(brace - 1), b'#' | b'@') && self.words.touch(brace - 1)
    }

    /// The first word behind the statement or brace before the one that ends at `brace`.
    fn rule_start(&self, brace: usize) -> usize {
        let mut at = brace;
        while at > 0 {
            let open = self.words.partner(at - 1).unwrap_or(NONE);
            at = match self.mark(at - 1) {
                b'}' if self.mark(open) == b'{' && self.is_interpolation(open) => open,
                // `;` parts what a mixin of Less takes.
                b')' if self.mark(open) == b'(' => open,
                b';' | b'{' | b'}' => break,
                _ => at - 1,
            };
        }
        at
    }

    fn at_rule(&mut self, first: usize, brace: usize) -> ScopeKind {
        let word = self.words.text(first);
        match word {
            "@if" | "@else" | "@each" | "@for" | "@while" | "@include" => ScopeKind::Block,
            _ if self.is_name(first + 1) && (matches!(word, "@mixin" | "@function") || word.ends_with("keyframes")) => {
                self.add_known(first + 1, first + 1, SymbolKind::Function);
                ScopeKind::Function
            }
            _ => {
                self.add_known(first, brace - 1, SymbolKind::Module);
                ScopeKind::Module
            }
        }
    }

    fn selectors(&mut self, first: usize, brace: usize) {
        let (mut start, mut at) = (first, first);
        while at <= brace {
            if at == brace || self.mark(at) == b',' {
                // Steps of an animation are no rules.
                let step = at == start + 1 && matches!(self.words.text(start), "from" | "to" | "%");
                if start < at && !step {
                    // `%base` is extended by its name.
                    let start = start + usize::from(at == start + 2 && self.mark(start) == b'%');
                    self.add_known(start, at - 1, SymbolKind::Type);
                }
                start = at + 1;
            }
            at = match (self.mark(at), self.words.partner(at)) {
                (b'(' | b'[', Some(close)) => close,
                _ => at,
            } + 1;
        }
    }

    /// Declares what the words from `first` to `last` say, up to the end of their first line.
    fn add_known(&mut self, first: usize, last: usize, kind: SymbolKind) {
        let start = self.words.start(first);
        self.add_range(start..self.words.end_of_line(start, self.words.end(last)), kind, 0);
    }

    /// `resource "type" "name" {`, whose last label is a name among the words, as all are without quotes, `locals {` and
    /// what stands in it.
    pub(super) fn block(&mut self, at: usize) {
        if self.mark(at + 1) == b'{' {
            let mut first = at;
            let is_word = |at: usize| self.is_plain(at) || self.is_keyword(at);
            while is_word(at) && !self.words.is_first(first) && is_word(first - 1) && at - first < 3 {
                first -= 1;
            }
            let is_quoted = !self.words.is_first(at) && self.words.around(at).0 == b'"';
            if is_quoted || first < at && self.words.is_first(first) {
                let kind = match self.words.text(first) {
                    "variable" => SymbolKind::Variable,
                    "output" => SymbolKind::Member,
                    "module" | "provider" | "dynamic" => SymbolKind::Module,
                    _ => SymbolKind::Type,
                };
                self.add(at, kind, 0);
                self.start_pending(self.words.start(at), ScopeKind::Type);
            } else if self.words.is_first(at) && self.open.len() == 1 && !self.words.follows_literal(at + 1) {
                self.add(at, SymbolKind::Module, 0);
                let holds_names = self.is(at, "locals");
                let scope = if holds_names { ScopeKind::Module } else { ScopeKind::Type };
                self.start_pending(self.words.start(at), scope);
            }
        } else if self.mark(at + 1) == b'='
            && self.scope_kind() == ScopeKind::Module
            && (self.words.is_first(at) || self.mark_before(at) == b'{')
        {
            self.add(at, SymbolKind::Member, 0);
        }
    }

    /// `name :: type`, `name x = value` and `data Name`, at the start of a line.
    pub(super) fn equation(&mut self, at: usize) {
        if !self.starts_line(at) {
            return;
        }
        if let "data" | "newtype" | "type" | "class" = self.keyword(at) {
            let from = at + 1 + usize::from(self.keyword(at + 1) == "family");
            if let Some(name) = self.type_head(from).filter(|&name| self.words.kind(name) == Some(Kind::Type)) {
                self.add(name, SymbolKind::Type, 0);
            }
        } else if self.is_plain(at)
            // The first name of a list was read with all of them.
            && self.mark_before(at) != b','
            && !(self.is(at, "pattern") && self.words.kind(at + 1) == Some(Kind::Type))
        {
            let mut last = at;
            while self.mark(last + 1) == b',' && self.is_plain(last + 2) {
                last += 2;
            }
            if self.words.is_pair(last + 1, "::") {
                (at..=last).step_by(2).for_each(|name| self.add_function(name));
            } else if last == at && self.is_equation(at + 1) {
                self.add_function(at);
            }
        }
    }

    fn starts_line(&self, at: usize) -> bool {
        self.words.is_first(at) && (self.words.start(at) == 0 || self.words.around(at).0 == b'\n')
    }

    /// Where the name of a type stands: at `from`, or behind `(Eq a) =>`.
    fn type_head(&self, from: usize) -> Option<usize> {
        let mut at = from;
        for _ in 0..REACH {
            if self.words.is_pair(at, "=>") {
                return Some(at + 2);
            }
            if at >= self.words.len()
                || matches!(self.mark(at), b'=' | b'|')
                || self.starts_line(at)
                || self.is(at, "where")
            {
                break;
            }
            at = self.past(at);
        }
        Some(from)
    }

    /// Whether patterns and then `=` or `|` follow, and no operator that would be what the line defines.
    fn is_equation(&self, from: usize) -> bool {
        let mut at = from;
        for _ in 0..REACH {
            match self.mark(at) {
                // `==` and `=<<` are operators.
                b'=' | b'|' => return !(self.words.touch(at) && self.words.kind(at + 1) == Some(Kind::Operator)),
                b'(' | b'[' | b'{' | b'@' | b'!' | b'~' | b'_' => {}
                _ if self.is_name(at) && !self.starts_line(at) => {}
                _ => return false,
            }
            at = self.past(at);
        }
        false
    }

    /// The word behind the one at `at`, or behind the brackets it opens.
    fn past(&self, at: usize) -> usize {
        match self.mark(at) {
            b'(' | b'[' | b'{' => self.words.partner(at).map_or(at, |close| close.max(at)) + 1,
            _ => at + 1,
        }
    }

    /// Declares a function by the first of the lines that say what it is, which may name some more: `a, b :: Int`.
    fn add_function(&mut self, at: usize) {
        let name = self.words.text(at);
        let before = self.symbols.iter().rev().take(NEAR_FUNCTIONS).take_while(|s| s.kind == SymbolKind::Function);
        let is_same = |s: &Symbol| s.end - s.start == name.len() && self.words.starts_with(s.start, name);
        if !before.into_iter().any(is_same) {
            self.add(at, SymbolKind::Function, 0);
        }
    }
}
