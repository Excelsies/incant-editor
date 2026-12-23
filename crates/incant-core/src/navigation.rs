//! Where a name is declared and where it is used in one file. It goes by names and scopes, not by types: members of
//! the same name in different classes are all found.

use crate::syntax::{Highlighter, Kind, Language, Shape, Token};
use crate::text::Text;
use std::ops::Range;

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
    /// How many types, functions and modules it is inside of.
    pub depth: usize,
    scope: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Use {
    pub start: usize,
    pub end: usize,
    pub line: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    File,
    Module,
    Type,
    Enum,
    Function,
    Block,
}

struct Scope {
    start: usize,
    end: usize,
    parent: usize,
    kind: ScopeKind,
    indent: usize,
}

/// The declarations of a file at one moment.
pub struct Outline {
    language: &'static Language,
    symbols: Vec<Symbol>,
    names: Vec<String>,
    scopes: Vec<Scope>,
}

/// A token of the file with its text; comments and strings are left out.
struct Word {
    start: usize,
    end: usize,
    line: usize,
    kind: Kind,
    text: String,
}

fn read_words(text: &Text, highlighter: &Highlighter) -> Vec<Word> {
    let (mut words, mut line, mut tokens) = (Vec::new(), String::new(), Vec::<Token>::new());
    let mut lines = text.lines_from(0);
    let mut start = 0;
    for number in 0..text.line_count() {
        lines.next_into(&mut line);
        highlighter.tokens(number, &line, &mut tokens);
        for t in &tokens {
            if !matches!(t.kind, Kind::Comment | Kind::String | Kind::Escape | Kind::Number) {
                let (from, to) = (t.start as usize, t.end as usize);
                let word = line[from..to].to_owned();
                words.push(Word { start: start + from, end: start + to, line: number, kind: t.kind, text: word });
            }
        }
        start = lines.offset();
    }
    words
}

fn is_name(kind: Kind) -> bool {
    matches!(kind, Kind::Name | Kind::Function | Kind::Type | Kind::Constant | Kind::Property)
}

/// What the word before a name declares, in a language where it is a keyword.
fn declares(word: &str) -> Option<SymbolKind> {
    Some(match word {
        "class" | "interface" | "enum" | "struct" | "trait" | "record" | "object" | "union" | "protocol" | "actor"
        | "type" | "typealias" | "concept" | "sigil" | "Σ" | "ᛈ" | "aspect" | "Θ" => SymbolKind::Type,
        "fun" | "func" | "fn" | "def" | "function" | "rite" => SymbolKind::Function,
        "val" | "var" | "let" | "const" | "local" | "static" | "for" | "chan" | "≔" | "◆" | "∀" | "each" => {
            SymbolKind::Variable
        }
        "namespace" | "module" | "mod" | "scroll" => SymbolKind::Module,
        _ => return None,
    })
}

struct Reader<'a> {
    words: &'a [Word],
    language: &'static Language,
    symbols: Vec<Symbol>,
    scopes: Vec<Scope>,
    // Open scopes, innermost last, and the bracket depth outside of each.
    open: Vec<(usize, usize)>,
    // The scope of a declaration whose body has not started, and the bracket depth it was declared at.
    pending: Option<(usize, usize)>,
    brackets: usize,
}

impl Outline {
    /// Reads the whole text, so call it when typing pauses. Every line must be known to the highlighter.
    pub fn read(text: &Text, highlighter: &Highlighter) -> Self {
        let none = highlighter.language().shape == Shape::None;
        let words = if none { Vec::new() } else { read_words(text, highlighter) };
        let file = Scope { start: 0, end: text.len(), parent: 0, kind: ScopeKind::File, indent: 0 };
        let mut reader = Reader {
            words: &words,
            language: highlighter.language(),
            symbols: Vec::new(),
            scopes: vec![file],
            open: vec![(0, 0)],
            pending: None,
            brackets: 0,
        };
        reader.read(text);
        let mut symbols = reader.symbols;
        symbols.sort_by_key(|s| s.start);
        symbols.dedup_by_key(|s| s.start);
        let names = symbols.iter().map(|s| text.slice(s.start..s.end)).collect();
        Self { language: highlighter.language(), symbols, names, scopes: reader.scopes }
    }

    /// In the order they appear.
    pub fn symbols(&self) -> &[Symbol] {
        &self.symbols
    }

    pub fn name(&self, symbol: usize) -> &str {
        &self.names[symbol]
    }

    /// The declarations the name at `word` may refer to, as indexes into [`Self::symbols`]: the nearest one around it,
    /// or every member of that name after a dot. Empty when this file does not declare it.
    pub fn definitions(&self, text: &Text, word: &Range<usize>) -> Vec<usize> {
        let name = text.slice(word.clone());
        let matching: Vec<usize> = (0..self.symbols.len()).filter(|&i| self.names[i] == name).collect();
        if let Some(own) = matching.iter().find(|&&i| self.symbols[i].start == word.start) {
            return vec![*own];
        }
        let owner = owner_before(text, word.start, self.language.arrow == "->");
        let members = || matching.iter().copied().filter(|&i| self.is_member(i));
        if let Some(owner) = &owner {
            if matches!(owner.as_str(), "this" | "self" | "cls" | "Self" | "This") {
                let own: Vec<_> = members()
                    .filter(|&i| self.type_around(self.symbols[i].start) == self.type_around(word.start))
                    .collect();
                if !own.is_empty() {
                    return own;
                }
            }
            return members().collect();
        }
        let size = |i: usize| {
            let scope = &self.scopes[self.symbols[i].scope];
            scope.end - scope.start
        };
        let import = |i: usize| self.symbols[i].kind == SymbolKind::Import;
        let visible = matching.iter().copied().filter(|&i| {
            let scope = &self.scopes[self.symbols[i].scope];
            scope.start <= word.start && word.start < scope.end.max(scope.start + 1)
        });
        let visible: Vec<_> = visible.collect();
        let Some(nearest) = visible.iter().map(|&i| (import(i), size(i))).min() else { return Vec::new() };
        let near: Vec<_> = visible.into_iter().filter(|&i| (import(i), size(i)) == nearest).collect();
        let variable = |i: usize| matches!(self.symbols[i].kind, SymbolKind::Variable | SymbolKind::Parameter);
        if near.iter().all(|&i| variable(i)) {
            // A name declared twice in one scope means the last one before the use.
            let last = near.iter().rev().find(|&&i| self.symbols[i].start < word.start);
            return vec![*last.unwrap_or(&near[0])];
        }
        near
    }

    fn is_member(&self, symbol: usize) -> bool {
        let s = &self.symbols[symbol];
        let inside = matches!(self.scopes[s.scope].kind, ScopeKind::Type | ScopeKind::Enum | ScopeKind::Module);
        s.kind == SymbolKind::Member || inside || matches!(s.kind, SymbolKind::Function | SymbolKind::Type)
    }

    /// The innermost type around `at`.
    fn type_around(&self, at: usize) -> Option<usize> {
        let around = |s: &Scope| matches!(s.kind, ScopeKind::Type | ScopeKind::Enum) && s.start <= at && at < s.end;
        (0..self.scopes.len()).filter(|&i| around(&self.scopes[i])).max_by_key(|&i| self.scopes[i].start)
    }
}

/// The name before the dot, arrow or double colon in front of `at`; empty when something else is before it. In some
/// languages an arrow starts the body of a lambda instead.
fn owner_before(text: &Text, at: usize, arrow_is_lambda: bool) -> Option<String> {
    let line = text.line_of(at);
    let start = text.line_start(line);
    let before = text.slice(start..at);
    let body = before.trim_end();
    if arrow_is_lambda && body.ends_with("->") {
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
    highlighter.tokens(line, &text.line(line), &mut tokens);
    let local = (at - start) as u32;
    let mut names = tokens.iter().filter(|t| is_name(t.kind) && t.start <= local && local <= t.end);
    names.next_back().map(|t| start + t.start as usize..start + t.end as usize)
}

/// Every place `name` stands in code, in order.
pub fn uses(text: &Text, highlighter: &Highlighter, name: &str) -> Vec<Use> {
    let (mut found, mut line, mut tokens) = (Vec::new(), String::new(), Vec::new());
    let mut lines = text.lines_from(0);
    let mut start = 0;
    for number in 0..text.line_count() {
        lines.next_into(&mut line);
        // Most lines do not hold the name, and looking for it costs less than reading tokens.
        if line.contains(name) {
            highlighter.tokens(number, &line, &mut tokens);
            for t in &tokens {
                let (from, to) = (t.start as usize, t.end as usize);
                if is_name(t.kind) && &line[from..to] == name {
                    found.push(Use { start: start + from, end: start + to, line: number });
                }
            }
        }
        start = lines.offset();
    }
    found
}

impl Reader<'_> {
    fn is(&self, at: usize, text: &str) -> bool {
        self.words.get(at).is_some_and(|w| w.text == text)
    }

    fn is_name(&self, at: usize) -> bool {
        self.words.get(at).is_some_and(|w| is_name(w.kind))
    }

    fn is_plain(&self, at: usize) -> bool {
        self.words.get(at).is_some_and(|w| matches!(w.kind, Kind::Name | Kind::Function))
    }

    fn keyword(&self, at: usize) -> Option<&str> {
        self.words.get(at).filter(|w| w.kind == Kind::Keyword).map(|w| w.text.as_str())
    }

    fn scope(&self) -> usize {
        self.open[self.open.len() - 1].0
    }

    fn scope_kind(&self) -> ScopeKind {
        self.scopes[self.scope()].kind
    }

    fn in_type(&self) -> bool {
        matches!(self.scope_kind(), ScopeKind::Type | ScopeKind::Enum)
    }

    fn at_bracket_depth(&self) -> bool {
        self.brackets == self.open[self.open.len() - 1].1
    }

    fn starts_line(&self, at: usize) -> bool {
        at == 0 || self.words[at - 1].line != self.words[at].line
    }

    fn add(&mut self, at: usize, kind: SymbolKind, scope: usize) {
        let w = &self.words[at];
        let depth = self
            .open
            .iter()
            .filter(|(s, _)| !matches!(self.scopes[*s].kind, ScopeKind::File | ScopeKind::Block))
            .count();
        self.symbols.push(Symbol { start: w.start, end: w.end, line: w.line, kind, depth, scope });
    }

    /// A value declared in the current scope: a member of a type, or a variable.
    fn add_value(&mut self, at: usize) {
        // `class Point(val x: Int)` declares members before the body starts.
        if let Some((scope, depth)) = self.pending
            && depth < self.brackets
            && matches!(self.scopes[scope].kind, ScopeKind::Type | ScopeKind::Enum)
        {
            self.add(at, SymbolKind::Member, scope);
            return;
        }
        let kind = if self.in_type() { SymbolKind::Member } else { SymbolKind::Variable };
        self.add(at, kind, self.scope());
    }

    /// Declares something with a body, which starts at the next brace or is what is indented below.
    fn add_owner(&mut self, at: usize, kind: SymbolKind, body: ScopeKind, indent: usize) {
        self.add(at, kind, self.scope());
        self.end_pending(self.words[at].start);
        let (start, parent) = (self.words[at].start, self.scope());
        self.scopes.push(Scope { start, end: usize::MAX, parent, kind: body, indent });
        let scope = self.scopes.len() - 1;
        if self.language.shape == Shape::Indented {
            self.open.push((scope, self.brackets));
        } else {
            self.pending = Some((scope, self.brackets));
        }
    }

    fn end_pending(&mut self, at: usize) {
        if let Some((scope, _)) = self.pending.take() {
            self.scopes[scope].end = at;
        }
    }

    fn read(&mut self, text: &Text) {
        let mut at = 0;
        while at < self.words.len() {
            if self.language.shape == Shape::Indented && self.starts_line(at) && self.brackets == 0 {
                self.leave_indented(text, at);
            }
            self.word(text, at);
            self.bracket(at);
            at += 1;
        }
        for scope in &mut self.scopes {
            scope.end = scope.end.min(text.len());
        }
        // A name declared in a scope that ended early is still visible around it, not outside its parent.
        for i in 1..self.scopes.len() {
            let parent = self.scopes[i].parent;
            self.scopes[i].end = self.scopes[i].end.min(self.scopes[parent].end);
        }
    }

    fn leave_indented(&mut self, text: &Text, at: usize) {
        let (start, line) = (self.words[at].start, self.words[at].line);
        let indent = start - text.line_start(line);
        while self.open.len() > 1 && self.scopes[self.scope()].indent >= indent {
            let scope = self.scope();
            self.scopes[scope].end = text.line_start(line);
            self.open.pop();
        }
    }

    fn bracket(&mut self, at: usize) {
        let word = &self.words[at];
        let (start, end) = (word.start, word.end);
        match word.text.as_str() {
            "(" | "[" => self.brackets += 1,
            ")" | "]" => self.brackets = self.brackets.saturating_sub(1),
            "{" if self.language.shape != Shape::Indented => {
                let scope = match self.pending {
                    Some((scope, depth)) if depth == self.brackets => {
                        self.pending = None;
                        scope
                    }
                    _ => {
                        let parent = self.scope();
                        self.scopes.push(Scope { start, end: usize::MAX, parent, kind: ScopeKind::Block, indent: 0 });
                        self.scopes.len() - 1
                    }
                };
                self.open.push((scope, self.brackets));
            }
            "}" if self.language.shape != Shape::Indented && self.open.len() > 1 => {
                self.end_pending(start);
                let (scope, brackets) = self.open[self.open.len() - 1];
                self.scopes[scope].end = end;
                self.brackets = brackets;
                self.open.pop();
            }
            ";" if self.pending.is_some_and(|(_, depth)| depth == self.brackets) => self.end_pending(end),
            _ => {}
        }
    }

    fn word(&mut self, text: &Text, at: usize) {
        let word = &self.words[at];
        if word.kind == Kind::Keyword {
            match word.text.to_ascii_lowercase().as_str() {
                "import" | "use" | "using" | "invoke" => self.import(at),
                "create" if self.language.shape == Shape::Create => self.create(at),
                keyword => {
                    // `x.class` and `class: "a"` are not declarations.
                    if let Some(kind) = declares(keyword)
                        && !self.is(at + 1, ":")
                    {
                        self.declaration(text, at, kind);
                    }
                }
            }
            return;
        }
        if !self.language.arrow.is_empty() && self.is_mark(at, self.language.arrow) {
            self.lambda(at);
        }
        if !is_name(word.kind) {
            return;
        }
        match self.language.shape {
            Shape::TypeFirst => self.typed(at),
            Shape::Named => self.member_or_assignment(at),
            Shape::Indented => self.assignment(at),
            Shape::Create | Shape::None => {}
        }
        let first = matches!(self.words.get(at.wrapping_sub(1)).map(|w| w.text.as_str()), Some("{" | "," | ";"));
        let ends = [",", "}", "(", "=", ";", "{"].iter().any(|t| self.is(at + 1, t));
        if self.scope_kind() == ScopeKind::Enum && self.at_bracket_depth() && first && ends {
            self.add(at, SymbolKind::Member, self.scope());
        }
    }

    /// Whether the two marks of `mark` start at `at`.
    fn is_mark(&self, at: usize, mark: &str) -> bool {
        self.is(at, &mark[..1]) && self.is(at + 1, &mark[1..]) && self.words[at].end == self.words[at + 1].start
    }

    /// The index after the bracket that closes the one at `at`.
    fn skip(&self, at: usize, open: &str, close: &str) -> usize {
        let mut depth = 0;
        for i in at..self.words.len() {
            if self.is(i, open) {
                depth += 1;
            } else if self.is(i, close) {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
        }
        self.words.len()
    }

    fn declaration(&mut self, text: &Text, keyword: usize, kind: SymbolKind) {
        let mut at = keyword + 1;
        match kind {
            SymbolKind::Function => {
                // `func (r *T) name`, `fun <T> List<T>.name`, `function* name`
                if self.language.name == "Go" && self.is(at, "(") {
                    let end = self.skip(at, "(", ")");
                    let receiver = (at + 1..end).find(|&i| self.is_plain(i));
                    self.function(text, keyword, end);
                    if let (Some(receiver), Some((scope, _))) = (receiver, self.pending) {
                        self.scopes[scope].start = self.words[receiver].start;
                        self.add(receiver, SymbolKind::Parameter, scope);
                    }
                    return;
                }
                if self.is(at, "*") {
                    at += 1;
                }
                if self.is(at, "<") {
                    at = self.skip(at, "<", ">");
                }
                let mut name = at;
                while self.is_name(name) {
                    let next = if self.is(name + 1, "<") { self.skip(name + 1, "<", ">") } else { name + 1 };
                    let next = if self.is(next, "?") { next + 1 } else { next };
                    if !self.is(next, ".") {
                        break;
                    }
                    name = next + 1;
                }
                self.function(text, keyword, name);
            }
            SymbolKind::Type | SymbolKind::Module => {
                // `enum class Name`, `data object Name`
                if self.keyword(at).is_some_and(|k| declares(k).is_some()) || !self.is_name(at) {
                    return;
                }
                while self.is(at + 1, ".") && self.is_name(at + 2) {
                    at += 2;
                }
                // `struct point p` uses a type; it does not declare one.
                let used = self.is_name(at + 1) || [")", "*", "&", ",", ">", "="].iter().any(|t| self.is(at + 1, t));
                if self.language.shape == Shape::TypeFirst && used {
                    return;
                }
                let body = match kind {
                    SymbolKind::Module => ScopeKind::Module,
                    _ if self.is(keyword, "enum")
                        || self.is(keyword, "ᛈ")
                        || (keyword > 0 && self.is(keyword - 1, "enum")) =>
                    {
                        ScopeKind::Enum
                    }
                    _ => ScopeKind::Type,
                };
                self.add_owner(at, kind, body, self.indent(text, keyword));
                if self.is(at + 1, "(") && self.is(keyword, "record") {
                    self.parameters(at + 1);
                }
            }
            _ => self.pattern(at),
        }
    }

    fn indent(&self, text: &Text, at: usize) -> usize {
        let line = self.words[at].line;
        let body = text.line(line);
        body.len() - body.trim_start().len()
    }

    fn function(&mut self, text: &Text, keyword: usize, name: usize) {
        // The words after `:` of a function type, or a function without a name, have a body all the same.
        let named = self.is_name(name);
        if named {
            self.add_owner(name, SymbolKind::Function, ScopeKind::Function, self.indent(text, keyword));
        } else if self.is(name, "(") && self.language.shape == Shape::Named {
            self.end_pending(self.words[name].start);
            let (start, parent) = (self.words[name].start, self.scope());
            self.scopes.push(Scope { start, end: usize::MAX, parent, kind: ScopeKind::Function, indent: 0 });
            self.pending = Some((self.scopes.len() - 1, self.brackets));
        } else {
            return;
        }
        let mut open = if named { name + 1 } else { name };
        for (from, to) in [("<", ">"), ("[", "]")] {
            if self.is(open, from) {
                open = self.skip(open, from, to);
            }
        }
        if self.is(open, "(") {
            self.parameters(open);
        }
    }

    /// Declares the parameters in the brackets at `open`, in the scope of the function just declared.
    fn parameters(&mut self, open: usize) {
        let scope = match self.pending {
            Some((scope, _)) => scope,
            None => self.scope(),
        };
        let end = self.skip(open, "(", ")") - 1;
        let type_first = self.language.shape == Shape::TypeFirst;
        let (mut depth, mut found) = (0usize, None);
        for at in open + 1..=end.min(self.words.len() - 1) {
            let word = &self.words[at];
            let done = at == end || (depth == 0 && word.text == ",");
            match word.text.as_str() {
                "(" | "[" | "{" | "<" => depth += 1,
                ")" | "]" | "}" | ">" => depth = depth.saturating_sub(1),
                _ => {}
            }
            if done {
                if let Some(at) = found.take() {
                    self.add(at, SymbolKind::Parameter, scope);
                }
            } else if depth == 0 && self.is_plain(at) && word.text != "_" {
                let value = (open + 1..at)
                    .rev()
                    .take_while(|&i| !self.is(i, ","))
                    .any(|i| self.is(i, "=") || (!type_first && self.is(i, ":")));
                // The name is last after a type, and first before one. PHP writes `Type $name`.
                if !value && (found.is_none() || type_first || word.text.starts_with('$')) {
                    found = Some(at);
                }
            }
        }
    }

    /// Declares the names between `let` and `=`: one name, or those in `(a, b)`, `{a, b: c}` and `Some(a)`.
    fn pattern(&mut self, from: usize) {
        let mut at = from;
        while self
            .keyword(at)
            .is_some_and(|k| matches!(k, "mut" | "ref" | "const" | "val" | "var" | "let" | "vary" | "Δ"))
        {
            at += 1;
        }
        // `for (const x of xs)` declares at its own keyword, and `static void f()` at its name.
        let grouped = ["(", "{", "["].iter().any(|t| self.is(at, t));
        let is_for = matches!(self.keyword(from - 1), Some("for" | "∀" | "each"));
        if is_for && self.language.shape == Shape::TypeFirst {
            return;
        }
        if self.language.shape == Shape::TypeFirst
            && !(self.is_name(at) && !self.is_name(at + 1) && !self.is(at + 1, "<"))
        {
            return;
        }
        if self.is(from - 1, "static") && self.language.name != "Rust" {
            return;
        }
        if !grouped && self.is_name(at) && !self.is(at + 1, "(") && !self.is(at + 1, ",") {
            if ["in", "of", "∈", ":", "=", ";", "?", "!"].iter().any(|t| self.is(at + 1, t)) || !is_for {
                self.add_value(at);
            }
            return;
        }
        for i in at..self.words.len().min(at + 60) {
            let next = self.words.get(i + 1).map_or("", |w| w.text.as_str());
            if matches!(self.words[i].text.as_str(), "=" | "in" | "of" | "∈" | ";") {
                break;
            }
            let ends = matches!(next, "," | ")" | "}" | "]" | "=" | "in" | "of" | "∈" | "|");
            if self.is_plain(i)
                && self.words[i].text != "_"
                && (ends || (next == ":" && self.language.name == "Kotlin"))
            {
                self.add_value(i);
            }
        }
    }

    fn import(&mut self, keyword: usize) {
        let mut depth = 0usize;
        for at in keyword + 1..self.words.len() {
            let word = &self.words[at];
            if word.text == ";" || (depth == 0 && word.line != self.words[at - 1].line) {
                return;
            }
            match word.text.as_str() {
                "{" | "(" => depth += 1,
                "}" | ")" => depth = depth.saturating_sub(1),
                _ => {}
            }
            let last = self.words.get(at + 1).is_none_or(|next| {
                matches!(next.text.as_str(), "," | "}" | ")" | ";" | "from") || (depth == 0 && next.line != word.line)
            });
            if is_name(word.kind) && last {
                self.add(at, SymbolKind::Import, self.scope());
            }
        }
    }

    fn create(&mut self, keyword: usize) {
        let what = ["table", "view", "function", "procedure", "type", "trigger", "index", "sequence", "package"];
        let same = |at: usize, word: &str| self.words.get(at).is_some_and(|w| w.text.eq_ignore_ascii_case(word));
        let Some(kind) = (keyword + 1..keyword + 6).find(|&i| what.iter().any(|w| same(i, w))) else { return };
        let mut name = kind + 1;
        while ["if", "not", "exists", "body", "concurrently"].iter().any(|w| same(name, w)) {
            name += 1;
        }
        while self.is(name + 1, ".") && self.is_name(name + 2) {
            name += 2;
        }
        if self.is_name(name) {
            let routine = same(kind, "function") || same(kind, "procedure") || same(kind, "trigger");
            self.add(name, if routine { SymbolKind::Function } else { SymbolKind::Type }, 0);
        }
    }

    /// Declares what stands before an arrow: `x ->` or `(a, b) =>`.
    fn lambda(&mut self, arrow: usize) {
        let Some(last) = arrow.checked_sub(1) else { return };
        let mut first = last;
        if self.is(last, ")") {
            let mut depth = 0;
            loop {
                depth += usize::from(self.is(first, ")"));
                depth -= usize::from(self.is(first, "("));
                if depth == 0 || first == 0 {
                    break;
                }
                first -= 1;
            }
        } else {
            while self.is_plain(first) && first >= 2 && self.is(first - 1, ",") {
                first -= 2;
            }
        }
        for at in first..=last {
            let next = self.words.get(at + 1).map_or("", |w| w.text.as_str());
            let typed = next == ":" || next == "?";
            if self.is_plain(at) && (at == last || typed || matches!(next, "," | ")" | "=" | "}")) {
                let after_colon = at > 0 && self.is(at - 1, ":") && self.language.name == "TypeScript";
                if !after_colon {
                    self.add(at, SymbolKind::Parameter, self.scope());
                }
            }
        }
    }

    /// `Type name`, `Type name(...)` and constructors.
    fn typed(&mut self, at: usize) {
        let Some(before) = at.checked_sub(1) else { return };
        let called = self.is(at + 1, "(");
        let in_code = matches!(self.scope_kind(), ScopeKind::Function | ScopeKind::Block);
        let own = self.in_type() && self.owner_name() == Some(self.words[at].text.as_str());
        let after_scope = before > 0 && self.is(before, ":") && self.is(before - 1, ":");
        let constructs = own && !self.is(before, ".") && self.keyword(before) != Some("new");
        if called && !in_code && self.at_bracket_depth() && (constructs || after_scope) {
            self.typed_function(at);
            return;
        }
        if !self.is_type_end(before) {
            return;
        }
        if called && !in_code && self.at_bracket_depth() {
            self.typed_function(at);
        } else if ["=", ";", ",", ")", ":", "[", "{"].iter().any(|t| self.is(at + 1, t))
            || (called && in_code && !self.is_call(at))
        {
            // Parameters were declared with their function.
            if self.pending.is_none() || self.at_bracket_depth() {
                self.add_value(at);
            }
        }
    }

    fn is_call(&self, at: usize) -> bool {
        // `return f(x)` and `a b(c)`: only two names in a row declare in code.
        !self.is_name(at - 1)
    }

    fn typed_function(&mut self, at: usize) {
        self.add_owner(at, SymbolKind::Function, ScopeKind::Function, 0);
        self.parameters(at + 1);
    }

    fn owner_name(&self) -> Option<&str> {
        let start = self.scopes[self.scope()].start;
        self.words.binary_search_by_key(&start, |w| w.start).ok().map(|i| self.words[i].text.as_str())
    }

    /// Whether a type may end at `at`: `Foo`, `int`, `List<Foo>`, `int[]`, `Foo*`.
    fn is_type_end(&self, at: usize) -> bool {
        let previous = |step: usize| at.checked_sub(step).map(|i| &self.words[i]);
        let typed = |w: &Word| matches!(w.kind, Kind::Type | Kind::Constant);
        let word = &self.words[at];
        match word.text.as_str() {
            ">" => previous(1).is_some_and(|w| typed(w) || matches!(w.text.as_str(), ">" | "?" | "]" | "*")),
            "]" => previous(1).is_some_and(|w| w.text == "["),
            "?" => previous(1).is_some_and(typed),
            "*" | "&" => {
                previous(1).is_some_and(|w| typed(w) || matches!(w.text.as_str(), "*" | "&" | ">"))
                    || self.starts_statement(at)
            }
            _ => is_name(word.kind) && !matches!(word.text.as_str(), "null" | "true" | "false" | "NULL" | "nullptr"),
        }
    }

    /// `point *p` at the start of a statement or parameter declares; `a * b` elsewhere multiplies.
    fn starts_statement(&self, mark: usize) -> bool {
        let Some(name) = mark.checked_sub(1) else { return false };
        let before = name.checked_sub(1).map_or(";", |i| self.words[i].text.as_str());
        is_name(self.words[name].kind) && matches!(before, ";" | "{" | "}" | "const" | "struct" | "static" | "enum")
    }

    /// `name(...) {` and `name: Type` inside a type, `name := value`, and shell's `name()` and `name=value`.
    fn member_or_assignment(&mut self, at: usize) {
        let first = self.starts_line(at);
        let before = at.checked_sub(1).map_or("", |i| self.words[i].text.as_str());
        if self.in_type() && self.at_bracket_depth() {
            let (called, generic) = (self.is(at + 1, "("), self.is(at + 1, "<"));
            let script = matches!(self.language.name, "JavaScript" | "TypeScript");
            if script
                && (called || generic)
                && !matches!(before, "." | "new" | "@" | "=" | ":" | "|" | "&" | "extends" | "implements" | ",")
            {
                let open = if generic { self.skip(at + 1, "<", ">") } else { at + 1 };
                if self.is(open, "(") {
                    self.add_owner(at, SymbolKind::Function, ScopeKind::Function, 0);
                    self.parameters(open);
                }
                return;
            }
            let after = matches!(before, "{" | "," | ";" | "}" | ")" | "]")
                || first
                || at.checked_sub(1).is_some_and(|i| self.keyword(i).is_some());
            let marked = [":", "?", "!"].iter().any(|t| self.is(at + 1, t)) || (script && self.is(at + 1, "="));
            let field = self.language.name == "Go"
                && first
                && (self.is_name(at + 1) || self.is(at + 1, "*") || self.is(at + 1, "["));
            if after && self.scope_kind() == ScopeKind::Type && (marked || field) && !self.is_mark(at + 1, "::") {
                self.add(at, SymbolKind::Member, self.scope());
            }
            return;
        }
        if self.language.name == "Go" && self.is_mark(at + 1, ":=") {
            let mut name = at;
            self.add_value(name);
            while name >= 2 && self.is(name - 1, ",") && self.is_name(name - 2) {
                name -= 2;
                self.add_value(name);
            }
        }
        if self.language.name == "Shell" && first {
            if self.is(at + 1, "(") && self.is(at + 2, ")") {
                self.add_owner(at, SymbolKind::Function, ScopeKind::Function, 0);
            } else if self.is(at + 1, "=") && self.words[at + 1].start == self.words[at].end {
                self.add(at, SymbolKind::Variable, 0);
            }
        }
        if self.language.name == "PHP" && first && self.is(at + 1, "=") && !self.is(at + 2, "=") {
            self.add_value(at);
        }
    }

    /// Python: `name = value`, `name: Type`, `self.name = value`, `for name in`, `as name`.
    fn assignment(&mut self, at: usize) {
        let assigns = self.brackets == 0 && self.is(at + 1, "=") && !self.is(at + 2, "=");
        let noted = self.brackets == 0 && self.is(at + 1, ":");
        let before = |step: usize| at.checked_sub(step).map_or("", |i| self.words[i].text.as_str());
        if self.starts_line(at) && (assigns || noted) {
            self.add_value(at);
        } else if assigns && before(1) == "." && before(2) == "self" && self.starts_line(at - 2) {
            let owner = self.open.iter().rev().find(|(s, _)| self.scopes[*s].kind == ScopeKind::Type);
            let scope = owner.map_or_else(|| self.scope(), |(s, _)| *s);
            self.add(at, SymbolKind::Member, scope);
        } else if before(1) == "as" && self.symbols.last().is_none_or(|s| s.start != self.words[at].start) {
            self.add_value(at);
        }
    }
}
