//! Finds the declarations of a file from its words, in one pass that can stop anywhere and go on later.

mod bodies;
mod groovy;
mod kotlin;
mod markup;
mod unnamed;

pub(super) use markup::{TEXT, is_code, kind_of};

use super::reserved::{Role, is_reserved};
use super::words::Words;
use super::{Outline, Symbol, SymbolKind, hash, is_name};
use crate::sort::by_key;
use crate::syntax::{Highlighter, Kind, Language, Shape};
use crate::text::Text;
use std::collections::HashSet;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ScopeKind {
    File,
    Module,
    /// `namespace {` and `extern "C" {`, whose names are known around them.
    Unnamed,
    Type,
    Enum,
    /// An object written out in JavaScript, which has members as a type does.
    Object,
    Function,
    Block,
    /// A lambda, up to where its expression ends.
    Lambda,
}

/// Offsets are under 4 GiB, as in [`Words`].
pub(super) struct Scope {
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) parent: u32,
    pub(super) kind: ScopeKind,
    indent: u32,
}

/// A scope the reader is in.
struct Open {
    scope: u32,
    /// The bracket depth outside of it.
    brackets: u32,
    /// How many types, functions and modules there are up to here.
    depth: u32,
    /// The word its body starts at.
    body: u32,
    /// The bracket depth of a list of declarations, `int a = 1, b`, that may go on.
    list: Option<u32>,
    /// Whether an arrow was seen right in it.
    arrow: bool,
    /// Whether it counts as a bracket, as what it stands in still waits for its own body or end.
    nested: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Words,
    Declarations,
    Release,
    Lines,
    Scopes,
    Done,
}

/// Words that count as one line of work.
const WORDS: usize = 12;
/// How far a type or a pattern is followed past marks that say nothing about its end.
const REACH: usize = 64;
/// How far back a declaration is put in its place; a list out of order by more is sorted at the end.
const NEAR: usize = 64;

const NONE: usize = usize::MAX;
/// Bytes of an option of a command in a shell.
const MAX_OPTION: usize = 100;

/// Reads the declarations of a file in steps, so that typing never waits for them. The text and its colors must stay
/// as they are until the last step; after an edit, start again.
pub struct OutlineReader {
    language: &'static Language,
    // Which languages it is, as far as their declarations differ from others of their shape.
    script: bool,
    java: bool,
    csharp: bool,
    go: bool,
    rust: bool,
    php: bool,
    shell: bool,
    fish: bool,
    kotlin: bool,
    swift: bool,
    groovy: bool,
    dart: bool,
    elixir: bool,
    perl: bool,
    powershell: bool,
    r: bool,
    zig: bool,
    c_like: bool,
    /// `Row?` is a type.
    has_optional_types: bool,
    /// Its keywords go to [`Self::own_word`] first.
    has_own_words: bool,
    indented: bool,
    step: Step,
    /// The word, symbol or scope the current step goes on with.
    at: usize,
    words: Words,
    symbols: Vec<Symbol>,
    sorted: bool,
    scopes: Vec<Scope>,
    // Innermost last.
    open: Vec<Open>,
    // Scopes of declarations whose bodies have not started, and the bracket depth each was declared at.
    pending: Vec<(u32, u32)>,
    brackets: u32,
    // In Elixir, the columns of the blocks around that hold lines with arrows, and whether those start with patterns.
    arms: Vec<(u32, bool)>,
    // The bracket depth inside the last `for (`.
    loops: u32,
    // In Groovy, the names of the script outside of its functions and classes, as numbers.
    known: HashSet<u64>,
    // In Go, what the words that start lines declare inside `var (`, with the bracket depth and count of open scopes.
    group: Option<(SymbolKind, u32, usize)>,
    // In SQL, whether statements declare names, between `declare` and `begin` in code between dollar quotes.
    declaring: bool,
    elements: markup::Elements,
    indent: u32,
    line: usize,
}

impl OutlineReader {
    /// Every line must be known to the highlighter.
    pub fn new(text: &Text, highlighter: &Highlighter) -> Self {
        let language = highlighter.language();
        let words = if language.shape == Shape::None { Words::default() } else { Words::new(text) };
        Self::with(language, words, Step::Words, text.len())
    }

    /// What a text declares, by all of its words, in the order it appears. No symbol knows its line.
    pub(super) fn declared(language: &'static Language, words: Words) -> Vec<Symbol> {
        let end = words.text_len();
        let mut reader = Self::with(language, words, Step::Declarations, end);
        if reader.step == Step::Declarations {
            reader.declarations(usize::MAX);
        }
        reader.symbols
    }

    fn with(language: &'static Language, words: Words, step: Step, end: usize) -> Self {
        let is = |names: &[&str]| names.contains(&language.name);
        let file = Scope { start: 0, end: end as u32, parent: 0, kind: ScopeKind::File, indent: 0 };
        Self {
            language,
            script: is(&["JavaScript", "TypeScript"]),
            java: is(&["Java"]),
            csharp: is(&["C#"]),
            go: is(&["Go"]),
            rust: is(&["Rust", "Sigil"]),
            php: is(&["PHP"]),
            shell: is(&["Shell"]),
            fish: is(&["Fish"]),
            kotlin: is(&["Kotlin"]),
            swift: is(&["Swift"]),
            groovy: is(&["Groovy"]),
            dart: is(&["Dart"]),
            elixir: is(&["Elixir"]),
            perl: is(&["Perl"]),
            powershell: is(&["PowerShell"]),
            r: is(&["R"]),
            zig: is(&["Zig"]),
            c_like: is(&["C", "C++", "GLSL"]),
            has_optional_types: is(&["C#", "Dart"]),
            has_own_words: is(&["C", "C++", "C#", "GLSL", "JavaScript", "Kotlin", "PHP", "Swift", "TypeScript"]),
            indented: language.shape == Shape::Indented,
            step: if language.shape == Shape::None { Step::Done } else { step },
            at: 0,
            words,
            symbols: Vec::new(),
            sorted: true,
            scopes: vec![file],
            open: vec![Open { scope: 0, brackets: 0, depth: 0, body: 0, list: None, arrow: false, nested: false }],
            pending: Vec::new(),
            brackets: 0,
            arms: Vec::new(),
            loops: 0,
            known: HashSet::new(),
            group: None,
            declaring: false,
            elements: markup::Elements::default(),
            indent: 0,
            line: 0,
        }
    }

    /// Does the work of about `amount` ordinary lines; true when nothing is left to do. One line is read as a whole,
    /// however long it is, and so is one list of parameters.
    pub fn advance(&mut self, text: &Text, highlighter: &Highlighter, amount: usize) -> bool {
        let next = match self.step {
            Step::Words => self.words.read(text, highlighter, amount).then_some(Step::Declarations),
            Step::Declarations => self.declarations(amount.saturating_mul(WORDS)).then_some(Step::Release),
            Step::Release => self.words.release(amount.saturating_mul(500)).then_some(Step::Lines),
            Step::Lines => self.lines(amount.saturating_mul(8)).then_some(Step::Scopes),
            Step::Scopes => self.end_scopes(text, amount.saturating_mul(100)).then_some(Step::Done),
            Step::Done => None,
        };
        if let Some(next) = next {
            self.step = next;
            self.at = match next {
                Step::Lines => self.symbols.len(),
                Step::Scopes => 1,
                _ => 0,
            };
            self.line = text.line_count() - 1;
        }
        self.step == Step::Done
    }

    /// What was found; call it once [`Self::advance`] says that nothing is left to do.
    pub fn finish(self) -> Outline {
        Outline { language: self.language, symbols: self.symbols, scopes: self.scopes }
    }

    fn declarations(&mut self, amount: usize) -> bool {
        let stop = self.at.saturating_add(amount).min(self.words.len());
        while self.at < stop {
            let at = self.at;
            if self.language.shape == Shape::Elements {
                self.markup(at);
                self.at += 1;
                continue;
            }
            if self.words.is_first(at) {
                if !self.indented {
                    self.new_line(at);
                } else if self.brackets == 0 {
                    self.leave_indented(at);
                }
            }
            self.word(at);
            self.bracket(at);
            self.at += 1;
        }
        let done = stop == self.words.len();
        if done && self.language.shape == Shape::Elements {
            self.end_markup();
        }
        if done && !self.sorted {
            by_key(&mut self.symbols, |s| s.start as u64);
            self.symbols.dedup_by_key(|s| s.start);
        }
        done
    }

    /// Finds the lines of the symbols, from the last one to the first, and lets go of the text on the way.
    fn lines(&mut self, amount: usize) -> bool {
        // Counting is cheap, but symbols may be far apart.
        let floor = self.words.boundary(self.words.text_len().saturating_sub(amount.saturating_mul(32)));
        for _ in 0..amount {
            let Some(at) = self.at.checked_sub(1) else { return true };
            let start = self.symbols[at].start;
            if start < floor {
                break;
            }
            self.line -= self.words.release_text(start);
            self.symbols[at].line = self.line;
            self.at = at;
        }
        if self.at > 0 && self.symbols[self.at - 1].start < floor {
            self.line -= self.words.release_text(floor);
        }
        self.at == 0
    }

    fn end_scopes(&mut self, text: &Text, amount: usize) -> bool {
        // A name declared in a scope that ended early is still visible around it, not outside its parent.
        let stop = self.at.saturating_add(amount).min(self.scopes.len());
        for i in self.at..stop {
            let parent = self.scopes[self.scopes[i].parent as usize].end;
            self.scopes[i].end = self.scopes[i].end.min(parent).min(text.len() as u32);
        }
        self.at = stop;
        stop == self.scopes.len()
    }

    fn mark(&self, at: usize) -> u8 {
        self.words.mark(at)
    }

    /// The mark before `at`; zero for a longer word and at the start.
    fn mark_before(&self, at: usize) -> u8 {
        if at == 0 { 0 } else { self.words.mark(at - 1) }
    }

    /// Whether the `>` at `at` ends an arrow, and no angle bracket: `=>` or `->`.
    fn ends_arrow(&self, at: usize) -> bool {
        // Of `<T = 1>` the number is not among the words.
        matches!(self.mark_before(at), b'-' | b'=') && self.words.touch(at - 1)
    }

    fn is(&self, at: usize, text: &str) -> bool {
        self.words.is(at, text)
    }

    fn is_name(&self, at: usize) -> bool {
        self.words.kind(at).is_some_and(is_name)
    }

    fn is_plain(&self, at: usize) -> bool {
        matches!(self.words.kind(at), Some(Kind::Name | Kind::Function))
    }

    fn is_keyword(&self, at: usize) -> bool {
        self.words.kind(at) == Some(Kind::Keyword)
    }

    /// The text of a keyword; empty for any other word.
    fn keyword(&self, at: usize) -> &str {
        if self.is_keyword(at) { self.words.text(at) } else { "" }
    }

    fn is_keyword_before(&self, at: usize) -> bool {
        at > 0 && self.is_keyword(at - 1)
    }

    /// Whether `::` ends right before `at`.
    fn is_after_path(&self, at: usize) -> bool {
        at > 1 && self.words.is_pair(at - 2, "::")
    }

    fn is_arrow(&self, at: usize) -> bool {
        !self.language.arrow.is_empty() && self.words.is_pair(at, self.language.arrow)
    }

    fn top(&self) -> &Open {
        &self.open[self.open.len() - 1]
    }

    fn top_mut(&mut self) -> &mut Open {
        let last = self.open.len() - 1;
        &mut self.open[last]
    }

    fn scope(&self) -> u32 {
        self.top().scope
    }

    fn scope_kind(&self) -> ScopeKind {
        self.scopes[self.scope() as usize].kind
    }

    fn in_type(&self) -> bool {
        matches!(self.scope_kind(), ScopeKind::Type | ScopeKind::Enum)
    }

    fn in_code(&self) -> bool {
        matches!(self.scope_kind(), ScopeKind::Function | ScopeKind::Block | ScopeKind::Lambda)
    }

    fn at_bracket_depth(&self) -> bool {
        self.brackets == self.top().brackets
    }

    /// The function or type whose body has not started, when the brackets around it are closed.
    fn is_pending_here(&self) -> bool {
        self.pending.last().is_some_and(|&(_, depth)| depth == self.brackets)
    }

    fn is_class_pending(&self) -> bool {
        let owner = self.pending.last().map(|p| self.scopes[p.0 as usize].kind);
        self.is_pending_here() && matches!(owner, Some(ScopeKind::Type | ScopeKind::Enum))
    }

    /// Every name that a word is comes here, so nothing is declared by a word that cannot be a name.
    fn add(&mut self, at: usize, kind: SymbolKind, scope: u32) {
        let is_word = match self.words.kind(at) {
            // Blocks of Terraform are named by keywords.
            Some(Kind::Keyword) => self.language.shape != Shape::Blocks,
            Some(Kind::Type | Kind::Constant | Kind::Property) => {
                let owner = self.scopes[scope as usize].kind;
                let is_member = matches!(owner, ScopeKind::Type | ScopeKind::Enum | ScopeKind::Object);
                let role = match kind {
                    SymbolKind::Function if !is_member => Role::Function,
                    _ if is_member => Role::Member,
                    _ => Role::Plain,
                };
                is_reserved(self.language, self.words.text(at), role)
            }
            _ => false,
        };
        if is_word {
            return;
        }
        self.add_range(self.words.start(at)..self.words.end(at), kind, scope);
    }

    fn add_range(&mut self, Range { start, end }: Range<usize>, kind: SymbolKind, mut scope: u32) {
        while self.scopes[scope as usize].kind == ScopeKind::Unnamed {
            scope = self.scopes[scope as usize].parent;
        }
        if self.groovy && scope == 0 {
            self.known.insert(groovy::hash(self.words.slice(start..end)));
        }
        let symbol = Symbol {
            start,
            end,
            line: 0,
            kind,
            depth: self.top().depth as usize,
            scope,
            hash: hash(self.words.slice(start..end)),
        };
        // Nearly all of them come in order.
        let near = self.symbols.iter().rev().take(NEAR).take_while(|s| s.start > start).count();
        let place = self.symbols.len() - near;
        if near == NEAR {
            self.sorted = false;
            self.symbols.push(symbol);
        } else if place == 0 || self.symbols[place - 1].start != start {
            self.symbols.insert(place, symbol);
        }
    }

    /// A value declared in the current scope: a member of a type, or a variable.
    fn add_value(&mut self, at: usize) {
        // `class Point(val x: Int)` declares members before the body starts.
        if let Some(&(scope, depth)) = self.pending.last()
            && depth < self.brackets
            && matches!(self.scopes[scope as usize].kind, ScopeKind::Type | ScopeKind::Enum)
        {
            self.add(at, SymbolKind::Member, scope);
            return;
        }
        let kind = if self.in_type() { SymbolKind::Member } else { SymbolKind::Variable };
        self.add(at, kind, self.scope());
    }

    fn new_scope(&mut self, start: usize, kind: ScopeKind) -> u32 {
        let (parent, indent) = (self.scope(), self.indent);
        self.scopes.push(Scope { start: start as u32, end: u32::MAX, parent, kind, indent });
        self.scopes.len() as u32 - 1
    }

    fn enter(&mut self, scope: u32, body: usize) {
        let kind = self.scopes[scope as usize].kind;
        let counts = !matches!(kind, ScopeKind::Block | ScopeKind::Lambda | ScopeKind::Unnamed);
        let depth = self.top().depth + u32::from(counts);
        let nested = kind != ScopeKind::Lambda && self.is_pending_here();
        self.brackets += u32::from(nested);
        let (brackets, body) = (self.brackets, body as u32);
        self.open.push(Open { scope, brackets, depth, body, list: None, arrow: false, nested });
    }

    /// Declares something with a body, which starts at the next brace or is what is indented below.
    fn add_owner(&mut self, at: usize, kind: SymbolKind, body: ScopeKind) {
        self.add(at, kind, self.scope());
        self.start_pending(self.words.start(at), body);
        if self.indented
            && let Some((scope, _)) = self.pending.pop()
        {
            self.enter(scope, at);
        }
    }

    fn start_pending(&mut self, start: usize, kind: ScopeKind) {
        self.end_pending(start);
        let scope = self.new_scope(start, kind);
        self.pending.push((scope, self.brackets));
    }

    /// Ends what was declared in the brackets around `at` and has no body.
    fn end_pending(&mut self, at: usize) {
        while let Some(&(scope, depth)) = self.pending.last()
            && depth >= self.brackets
        {
            self.scopes[scope as usize].end = at as u32;
            self.pending.pop();
        }
    }

    fn leave(&mut self, end: usize) {
        if let Some(open) = self.open.pop() {
            self.scopes[open.scope as usize].end = end as u32;
        }
    }

    /// Ends the lambdas whose expressions end at `at`.
    fn end_lambdas(&mut self, at: usize) {
        while self.scope_kind() == ScopeKind::Lambda && self.at_bracket_depth() {
            // An expression that is a number or a string has no words.
            let body = self.top().body as usize;
            if at < body || (at == body && !self.words.follows_literal(at)) {
                break;
            }
            self.leave(self.words.start(at));
        }
    }

    /// Where no semicolon is needed, a line may end lambdas and lists.
    fn new_line(&mut self, at: usize) {
        let lambda = self.scope_kind() == ScopeKind::Lambda && self.at_bracket_depth();
        let list = self.top().list == Some(self.brackets);
        if (lambda || list) && self.starts_statement(at) {
            self.end_lambdas(at);
            self.top_mut().list = None;
        }
        if self.r && self.is_pending_here() && self.starts_statement(at) && !self.follows_parameters(at) {
            self.end_pending(self.words.start(at));
        }
        if (self.kotlin && self.is_pending_here() && self.starts_declaration(at))
            || (self.groovy && self.is_pending_here() && self.starts_groovy_statement(at))
        {
            self.end_pending(self.words.start(at));
        }
    }

    /// Whether the parameters of the function that waits for its body end right before `at`.
    fn follows_parameters(&self, at: usize) -> bool {
        let open = self.words.partner(at.wrapping_sub(1)).map(|open| self.words.start(open) as u32);
        self.pending.last().is_some_and(|&(scope, _)| open == Some(self.scopes[scope as usize].start))
    }

    /// Whether the first word of a line does not go on with what the line before it said.
    fn starts_statement(&self, at: usize) -> bool {
        let joins = matches!(self.keyword(at), "as" | "in" | "instanceof" | "is" | "else" | "of" | "satisfies");
        if joins || !(self.is_name(at) || self.is_keyword(at) || self.words.kind(at) == Some(Kind::Annotation)) {
            return false;
        }
        let before = at.wrapping_sub(1);
        match self.words.kind(before) {
            _ if self.words.follows_literal(at) => true,
            Some(Kind::Punctuation) => matches!(self.mark(before), b')' | b']' | b'}' | b';'),
            Some(Kind::Operator) => self.mark(before) == b'>' && !self.ends_arrow(before),
            _ => true,
        }
    }

    fn leave_indented(&mut self, at: usize) {
        let start = self.words.start(at);
        self.indent = (start - self.words.line_start(at)) as u32;
        while self.open.len() > 1 && {
            let scope = &self.scopes[self.scope() as usize];
            scope.kind == ScopeKind::Lambda || scope.indent >= self.indent
        } {
            self.leave(start - self.indent as usize);
        }
    }

    fn bracket(&mut self, at: usize) {
        let mark = self.mark(at);
        if !matches!(mark, b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'$' | b',' | b';') {
            return;
        }
        let (start, end) = (self.words.start(at), self.words.end(at));
        let partner = self.words.partner(at);
        match mark {
            b',' if !self.is_type_argument(at) => self.end_lambdas(at),
            b';' => {
                self.end_lambdas(at);
                if self.top().list == Some(self.brackets) {
                    self.top_mut().list = None;
                }
                if self.is_pending_here() {
                    self.end_pending(end);
                }
            }
            b',' => {}
            b'{' if !self.indented => {
                let kind = self.brace_kind(at);
                let owner = self.pending.last().map(|p| self.scopes[p.0 as usize].kind);
                // `func f() struct{} {` has braces before its body.
                let inline = (self.go && kind == ScopeKind::Type && owner == Some(ScopeKind::Function))
                    // `fn f() error{A}!T {`
                    || (self.zig && self.is_keyword_before(at) && self.is(at - 1, "error"))
                    || (self.script && self.is_type_due(at, owner));
                let pending = if self.is_pending_here() && !inline { self.pending.pop() } else { None };
                // The body of a class without a name belongs to the lambda it is in.
                if pending.is_some_and(|p| self.scopes[p.0 as usize].parent != self.scope()) {
                    self.end_lambdas(at);
                }
                let closure = if self.dart && pending.is_none() { self.dart_closure(at) } else { None };
                let scope = closure.or(pending.map(|p| p.0)).unwrap_or_else(|| self.new_scope(start, kind));
                self.enter(scope, at);
            }
            b'}' if !self.indented && self.mark(partner.unwrap_or(NONE)) == b'{' => {
                self.close_brace(partner.unwrap_or(0), start, end);
            }
            // A bracket without a partner says nothing about depth.
            b'(' | b'[' | b'{' | b'$' if partner.is_some() => self.brackets += 1,
            b')' | b']' | b'}' if partner.is_some() => {
                self.end_lambdas(at);
                self.end_pending(start);
                if self.top().list == Some(self.brackets) {
                    self.top_mut().list = None;
                }
                self.loops = if self.loops == self.brackets { 0 } else { self.loops };
                self.brackets = self.brackets.saturating_sub(1);
            }
            _ => {}
        }
    }

    /// Leaves everything that was entered since the brace at `partner`.
    fn close_brace(&mut self, partner: usize, start: usize, end: usize) {
        let from = self.words.start(partner) as u32;
        while let Some(&(scope, _)) = self.pending.last()
            && self.scopes[scope as usize].start > from
        {
            self.scopes[scope as usize].end = start as u32;
            self.pending.pop();
        }
        while self.open.len() > 1 {
            let own = self.top().body as usize == partner && self.scope_kind() != ScopeKind::Lambda;
            self.brackets = self.top().brackets - u32::from(self.top().nested);
            self.leave(if own { end } else { start });
            if own {
                break;
            }
        }
        // `x => { ... }` ends with its body.
        if self.scope_kind() == ScopeKind::Lambda && self.top().body as usize == partner {
            self.leave(end);
        }
    }

    /// Whether the brace at `at` opens a type in the head of a class or a function, as in `<T = {}>` and `(a): { b: 1 } {`,
    /// and not the body.
    fn is_type_due(&self, at: usize, owner: Option<ScopeKind>) -> bool {
        let Some(before) = at.checked_sub(1) else { return false };
        if owner != Some(ScopeKind::Function) || self.mark(before) == b'=' {
            return self.is_in_head(at);
        }
        // `(a): "b" | "c" {` has its body there.
        if self.words.follows_literal(at) {
            return false;
        }
        matches!(self.mark(before), b':' | b',' | b'<' | b'|' | b'&' | b'?')
            || (before > 0 && self.words.is_pair(before - 1, "=>"))
            || matches!(self.keyword(before), "extends" | "is" | "keyof" | "readonly")
    }

    /// Whether `at` is inside of the angle brackets of a head, and not behind the `=` of `type A<T> = B<{ c: 1 }>`.
    fn is_in_head(&self, at: usize) -> bool {
        let (mut at, mut depth, mut is_inside) = (at, 0u32, false);
        for _ in 0..REACH {
            let Some(before) = at.checked_sub(1) else { break };
            at = before;
            match self.mark(at) {
                b'<' if depth == 0 => is_inside = true,
                b'<' => depth -= 1,
                b'>' if !self.ends_arrow(at) => depth += 1,
                b'=' if depth == 0 && !self.words.is_pair(at, "=>") => is_inside = false,
                b')' | b']' | b'}' => at = self.words.partner(at).unwrap_or(at),
                b';' | b'{' | b'(' => break,
                0 if declares(self.keyword(at)).is_some() => break,
                _ => {}
            }
        }
        is_inside
    }

    /// What a brace opens when no declaration waits for its body.
    fn brace_kind(&self, at: usize) -> ScopeKind {
        let Some(before) = at.checked_sub(1) else { return ScopeKind::Block };
        match self.keyword(before) {
            "enum" => return ScopeKind::Enum,
            "namespace" | "extern" => return ScopeKind::Unnamed,
            "struct" | "union" | "class" | "object" | "interface" => return ScopeKind::Type,
            "default" if self.script => return ScopeKind::Object,
            _ => {}
        }
        // `enum(u8) {` and `union(enum) {`
        if self.zig
            && self.mark(before) == b')'
            && let Some(word) = self.words.partner(before).and_then(|open| open.checked_sub(1))
        {
            match self.keyword(word) {
                "enum" => return ScopeKind::Enum,
                "struct" | "union" => return ScopeKind::Type,
                _ => {}
            }
        }
        let nested = self.mark(before) == b':' && self.scope_kind() == ScopeKind::Object && self.at_bracket_depth();
        if nested || (self.script && self.mark(before) == b'=' && !self.is_typed(before)) {
            ScopeKind::Object
        } else if self.leads_unnamed_class(before) {
            ScopeKind::Type
        } else {
            ScopeKind::Block
        }
    }

    /// Whether `= {` gives a value to `name: Type`, whose members the type declares.
    fn is_typed(&self, equals: usize) -> bool {
        let Some(mut at) = equals.checked_sub(1).filter(|&i| self.is_name(i)) else { return true };
        for _ in 0..REACH {
            if self.mark_before(at) != b'.' || at < 2 {
                break;
            }
            at -= 2;
        }
        self.mark_before(at) == b':'
    }

    /// Whether a comma stands in `<A, B>(`, which goes on with the expression around it.
    fn is_type_argument(&self, comma: usize) -> bool {
        if !self.script || self.scope_kind() != ScopeKind::Lambda {
            return false;
        }
        let part =
            |&at: &usize| self.is_name(at) || self.is_keyword(at) || matches!(self.mark(at), b',' | b'.' | b'[' | b']');
        let end = comma + 1 + (comma + 1..comma + 12).take_while(part).count();
        self.mark(end) == b'>' && matches!(self.mark(end + 1), b'(' | b'>')
    }

    fn word(&mut self, at: usize) {
        match self.language.shape {
            Shape::Rules => return self.rule(at),
            Shape::Blocks => return self.block(at),
            Shape::Equations => return self.equation(at),
            Shape::Labels => return self.label(at),
            _ => {}
        }
        match self.words.kind(at) {
            Some(Kind::Keyword) => return self.keyword_word(at),
            Some(Kind::Directive) => return self.directive(at),
            Some(Kind::Annotation) if self.is(at, "@interface") => return self.declaration(at, SymbolKind::Type),
            Some(Kind::Operator | Kind::Punctuation) => return self.mark_word(at),
            _ => {}
        }
        if self.is_in_list(at) {
            return self.list_item(at);
        }
        if let Some((kind, brackets, open)) = self.group
            && self.words.is_first(at)
            && (brackets, open) == (self.brackets, self.open.len())
        {
            if self.starts_statement(at) || self.mark_before(at) == b'(' {
                self.group_item(at, kind);
            }
            return;
        }
        if !self.is_name(at) {
            return;
        }
        match self.language.shape {
            Shape::TypeFirst => self.typed(at),
            Shape::Named => self.member_or_assignment(at),
            Shape::Indented => self.assignment(at),
            Shape::Create if self.declaring && self.starts_sql_declaration(at) => self.add_value(at),
            _ => {}
        }
        if self.scope_kind() == ScopeKind::Enum && self.at_bracket_depth() {
            let ends =
                matches!(self.mark(at + 1), b',' | b'}' | b'(' | b'=' | b';' | b'{') || self.words.is_first(at + 1);
            let ends = ends || (self.c_like && self.mark(at + 1) == b'[');
            if ends && self.starts_constant(at) {
                let scope = if self.is_open_enum() { self.scopes[self.scope() as usize].parent } else { self.scope() };
                self.add(at, SymbolKind::Member, scope);
            }
        }
    }

    /// Whether the names in the enum around are known outside of it, as in C without `enum class`.
    fn is_open_enum(&self) -> bool {
        let brace = self.top().body as usize;
        self.c_like && brace > 1 && (self.is(brace - 1, "enum") || self.is(brace - 2, "enum"))
    }

    /// `:name`, `set name=`, `set /a name+=1` and `for %%i in`, all of which are known in the whole file.
    fn label(&mut self, at: usize) {
        let first = at > 0 && self.words.is_first(at - 1) && self.mark(at - 1) == b':';
        let sets = || self.words.kind(at + 1) == Some(Kind::Operator) && self.words.text(at + 1).ends_with('=');
        match self.words.kind(at) {
            Some(Kind::Function) if first => self.add(at, SymbolKind::Function, 0),
            Some(Kind::Name) if sets() || self.words.text(at + 1).eq_ignore_ascii_case("in") => {
                self.add(at, SymbolKind::Variable, 0);
            }
            _ => {}
        }
    }

    fn keyword_word(&mut self, at: usize) {
        if self.script && self.in_type() && self.at_bracket_depth() && self.leads_member(at) && self.word_member(at) {
            return;
        }
        if self.has_own_words && self.own_word(at) {
            return;
        }
        let folded;
        let word = if self.language.ignores_case {
            folded = self.words.text(at).to_ascii_lowercase();
            folded.as_str()
        } else {
            self.words.text(at)
        };
        let next = self.mark(at + 1);
        match word {
            // `for` walks a list here, and what it binds is not read.
            "for" if self.elixir || self.zig || self.perl => {}
            "alias" if self.elixir => self.import(at),
            "fn" if self.elixir => {
                self.elixir_block(at);
                self.elixir_lambda(at);
            }
            "set" if self.fish => self.set_name(at),
            "case" | "cond" | "receive" | "with" | "try" if self.elixir => self.elixir_block(at),
            "package" if self.perl => self.package(at),
            "my" | "our" | "state" if self.perl => {
                if next == b'(' {
                    self.signed_names(at + 2, self.words.partner(at + 1).unwrap_or(at + 2), None);
                } else {
                    self.signed_names(at + 1, at + 2, None);
                }
            }
            "local" if self.perl => {}
            "static" if self.powershell => {}
            // `[]const u8` and `*const T` are types.
            "const" if self.zig && matches!(self.mark_before(at), b']' | b'*' | b'?' | b')') => {}
            "param" if self.powershell && next == b'(' => {
                if let Some(end) = self.words.partner(at + 1) {
                    self.declare_parameters(at + 2, end, self.scope());
                }
            }
            "foreach" if self.powershell && next == b'(' => self.signed_names(at + 2, at + 3, None),
            "import" if self.dart => self.dart_import(at),
            "final" | "const" | "late" | "get" | "set" | "extension" | "typedef" if self.dart => {
                let word = self.words.text(at).to_owned();
                self.dart_word(at, &word);
            }
            "import" | "use" | "using" | "invoke" => self.import(at),
            "create" if self.language.shape == Shape::Create => self.create(at),
            "declare" | "begin" if self.language.shape == Shape::Create => {
                self.declaring = word == "declare" && self.scope_kind() == ScopeKind::Function;
            }
            // `drop function a()` and `execute function a()` use it.
            "function"
                if self.language.shape == Shape::Create
                    && ["drop", "alter", "on", "execute"]
                        .iter()
                        .any(|word| self.words.text(at.wrapping_sub(1)).eq_ignore_ascii_case(word)) => {}
            // `select 1 union "a"`
            "union" if self.language.shape == Shape::Create => {}
            // `for update` and `for each row` declare nothing.
            "for" if self.language.shape == Shape::Create => {
                let mut end = at + 1;
                while self.is_name(end) && self.mark(end + 1) == b',' {
                    end += 2;
                }
                if self.is_name(end) && self.words.text(end + 1).eq_ignore_ascii_case("in") {
                    (at + 1..=end).step_by(2).for_each(|name| self.add_value(name));
                }
            }
            "typedef" => self.typedef(at),
            "catch" if next == b'(' && !self.zig => {
                self.start_pending(self.words.start(at), ScopeKind::Block);
                self.parameters(at + 1);
            }
            "for" if self.language.shape == Shape::TypeFirst => self.loops = self.brackets + 1,
            "lambda" if self.indented => self.lambda_words(at),
            "as" if self.php && self.brackets > 0 => self.loop_names(at + 1),
            "export" | "readonly" | "declare" | "typeset" | "local" if self.shell => self.shell_names(at),
            "def" if self.groovy && !(self.is_name(at + 1) && self.mark(at + 2) == b'(') => self.pattern(at + 1),
            "const" | "var" | "type" if self.go && next == b'(' => {
                let kind = if word == "type" { SymbolKind::Type } else { SymbolKind::Variable };
                self.group = Some((kind, self.brackets + 1, self.open.len()));
            }
            word => {
                // `x.class` and `class: "a"` are not declarations.
                // Neither are `{ kind: "a" as const, name }` and `using namespace std`.
                if let Some(kind) = declares(word)
                    && next != b':'
                    && !(at > 0 && matches!((self.words.text(at - 1), word), ("as", "const") | ("using", "namespace")))
                {
                    self.declaration(at, kind);
                }
            }
        }
    }

    /// Reads a keyword that declares in few languages only, and says whether it was one.
    fn own_word(&mut self, at: usize) -> bool {
        let next = self.mark(at + 1);
        match self.words.text(at) {
            "class" | "object" if self.is_unnamed_class(at) => {
                let scope = self.new_scope(self.words.start(at), ScopeKind::Type);
                self.pending.push((scope, self.brackets));
            }
            "get" | "set" if self.kotlin && !self.in_code() => self.accessor(at),
            "constructor" if self.kotlin && next == b'(' && self.in_type() && !self.is_class_pending() => {
                self.start_pending(self.words.start(at), ScopeKind::Function);
                self.parameters(at + 1);
            }
            "operator" if self.c_like || self.csharp => {
                let Some(mut open) = (at + 1..at + 6).find(|&i| self.mark(i) == b'(') else { return true };
                // `operator()(int a)`
                if self.mark(open + 1) == b')' && self.mark(open + 2) == b'(' {
                    open += 2;
                }
                if self.mark_before(at) != b'.' && !self.in_code() && self.at_bracket_depth() {
                    self.start_pending(self.words.start(at), ScopeKind::Function);
                    self.parameters(open);
                }
            }
            "init" | "subscript" if self.swift && self.at_bracket_depth() => {
                let open = self.after_angles(at + 1 + usize::from(matches!(next, b'?' | b'!')));
                if self.mark(open) == b'(' {
                    self.start_pending(self.words.start(at), ScopeKind::Function);
                    self.parameters(open);
                }
            }
            "function" | "const" if self.php && self.is(at.wrapping_sub(1), "use") => {}
            _ => return false,
        }
        true
    }

    fn directive(&mut self, at: usize) {
        if self.words.text(at).ends_with("define") && self.is_name(at + 1) {
            let called = self.mark(at + 2) == b'(' && self.words.touch(at + 1);
            self.add(at + 1, if called { SymbolKind::Function } else { SymbolKind::Variable }, 0);
        }
    }

    fn mark_word(&mut self, at: usize) {
        let mark = self.mark(at);
        if mark == 0 && self.language.shape == Shape::Create {
            return self.dollars(at);
        }
        // Most marks say nothing here.
        if matches!(mark, b'(' | b')' | b'.' | b',' | b';' | b':' | b'}' | b']') {
            return;
        }
        if matches!(mark, b'{' | b'[') && self.is_in_list(at) {
            if let Some(end) = self.words.partner(at)
                && self.mark(end + 1) == b'='
            {
                self.names(at, end + 1, None);
            }
        } else if matches!(mark, b'-' | b'=') && !self.language.arrow.is_empty() {
            if self.words.is_pair(at, self.language.arrow) {
                self.lambda(at);
            }
        } else if mark == b'\\' && self.r && self.mark(at + 1) == b'(' && self.words.touch(at) {
            // `\(x) x + 1`
            self.function(at + 1);
        } else if self.elixir && self.words.is_pair(at, "->") {
            self.elixir_arm(at);
        } else if self.elixir && self.words.is_pair(at, "<-") {
            self.elixir_generator(at);
        } else if mark == b'|' && (self.rust || self.zig) {
            self.closure(at);
        } else if mark == b'[' && self.c_like {
            self.cpp_closure(at);
        } else if mark == b'$' && self.powershell && self.is_name(at + 1) {
            let assigns = self.mark(at + 2) == b'=' && !self.words.is_pair(at + 2, "==");
            if self.at_bracket_depth() && (self.in_type() || (self.words.is_first(at) && assigns)) {
                self.add_value(at + 1);
            } else if self.words.is_first(at) && self.mark(at + 2) == b':' && self.mark(at + 4) == b'=' {
                // `$script:count = 0`
                self.add(at + 3, SymbolKind::Variable, 0);
            }
        } else if matches!(mark, b'{' | b'[') && self.elixir && self.words.is_first(at) {
            // `{:ok, name} = f()`
            if let Some(end) = self.words.partner(at)
                && self.brackets == 0
                && self.mark(end + 1) == b'='
                && !self.words.is_pair(end + 1, "==")
            {
                self.elixir_names(at + 1, end, None);
            }
        } else if mark == b'[' && self.php && self.words.is_first(at) {
            // `[$a, $b] = f();`
            if let Some(end) = self.words.partner(at)
                && self.mark(end + 1) == b'='
                && !self.words.is_pair(end + 1, "==")
            {
                self.names(at, end + 1, None);
            }
        }
    }

    /// The index after the angle bracket that closes the one at `at`, or `at` when it is not found nearby.
    fn after_angles(&self, at: usize) -> usize {
        if self.mark(at) != b'<' {
            return at;
        }
        let (mut depth, mut i) = (0, at);
        for _ in 0..REACH * 2 {
            match self.mark(i) {
                b'<' => depth += 1,
                // `->` and `=>` in a type.
                b'>' if !self.ends_arrow(i) => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                b'(' | b'[' | b'{' => match self.words.partner(i) {
                    Some(end) => i = end,
                    None => return at,
                },
                b')' | b']' | b'}' | b';' => return at,
                _ => {}
            }
            i += 1;
            if i >= self.words.len() {
                break;
            }
        }
        at
    }

    /// The name declared after `fun` or `val`, past the type it extends: `List<T>.name`.
    fn after_receiver(&self, from: usize) -> usize {
        let mut name = from;
        loop {
            let mut next = match self.words.partner(name).filter(|_| self.mark(name) == b'(') {
                // `(() -> T).name`
                Some(end) if self.kotlin => end + 1,
                _ if self.is_name(name) => self.after_angles(name + 1),
                _ => break,
            };
            next += usize::from(self.mark(next) == b'?');
            if self.mark(next) != b'.' {
                break;
            }
            name = next + 1;
        }
        name
    }

    fn declaration(&mut self, keyword: usize, kind: SymbolKind) {
        let mut at = keyword + 1;
        match kind {
            SymbolKind::Function => {
                // `func (r *T) name`, `fun <T> List<T>.name`, `function* name`
                if self.go && self.mark(at) == b'(' {
                    return self.go_function(at);
                }
                at += usize::from(self.mark(at) == b'*');
                at = self.after_angles(at);
                self.function(self.after_receiver(at));
            }
            SymbolKind::Type | SymbolKind::Module => {
                // `enum class Name`, `data object Name`
                if declares(self.keyword(at)).is_some() || !self.is_name(at) {
                    return;
                }
                while self.mark(at + 1) == b'.' && self.is_name(at + 2) {
                    at += 2;
                }
                // `struct point p` uses a type; it does not declare one.
                let used = self.is_name(at + 1) || matches!(self.mark(at + 1), b')' | b'*' | b'&' | b',' | b'>' | b'=');
                if self.language.shape == Shape::TypeFirst && used {
                    return;
                }
                let enumerates =
                    matches!(self.words.text(keyword), "enum" | "ᛈ") || (keyword > 0 && self.is(keyword - 1, "enum"));
                let body = match kind {
                    SymbolKind::Module => ScopeKind::Module,
                    _ if enumerates => ScopeKind::Enum,
                    _ => ScopeKind::Type,
                };
                self.add_owner(at, kind, body);
                if self.kotlin {
                    return self.class_parameters(at);
                }
                // `record Point(int x)` and, in C#, `class Point(int x)`
                let is_record = self.is(keyword, "record") || self.is(keyword.wrapping_sub(1), "record");
                let open = self.after_angles(at + 1);
                if self.mark(open) == b'(' && (is_record || self.csharp) {
                    let count = self.symbols.len();
                    self.parameters(open);
                    let parts = self.symbols.iter_mut().skip(count).filter(|_| is_record);
                    parts.for_each(|s| s.kind = SymbolKind::Member);
                }
            }
            _ => self.pattern(at),
        }
    }

    /// `package Foo::Bar;`
    fn package(&mut self, keyword: usize) {
        let mut at = keyword + 1;
        while self.words.is_pair(at + 1, "::") && self.is_name(at + 3) {
            at += 3;
        }
        if self.is_name(at) {
            self.add_owner(at, SymbolKind::Module, ScopeKind::Module);
        }
    }

    /// Declares the names behind `$`, `@` and `%` that start between two words; as parameters of `scope`, or as values.
    fn signed_names(&mut self, from: usize, to: usize, scope: Option<u32>) {
        let mut at = from;
        while at < to {
            match self.mark(at) {
                b'(' | b'[' | b'{' => at = self.words.partner(at).unwrap_or(at),
                b'$' | b'@' | b'%' if self.is_name(at + 1) && self.words.touch(at) => match scope {
                    Some(scope) => return self.add(at + 1, SymbolKind::Parameter, scope),
                    None => self.add_value(at + 1),
                },
                _ => {}
            }
            at += 1;
        }
    }

    /// `import 'a.dart' as a show B, C hide D;`
    fn dart_import(&mut self, keyword: usize) {
        let mut names = false;
        for at in keyword + 1..self.words.len() {
            match self.words.text(at) {
                ";" => return,
                "as" | "show" => names = true,
                "hide" => names = false,
                "import" => return,
                _ if self.words.is_first(at) && self.is_keyword(at) => return,
                _ if names && self.is_name(at) => self.add(at, SymbolKind::Import, self.scope()),
                _ => {}
            }
        }
    }

    /// Words that lead a declaration in Dart only.
    fn dart_word(&mut self, at: usize, word: &str) {
        let (name, next) = (at + 1, self.mark(at + 2));
        // `final (a, b) = f();`
        if word == "final"
            && self.mark(name) == b'('
            && let Some(end) = self.words.partner(name)
            && (self.mark(end + 1) == b'=' || self.is(end + 1, "in"))
        {
            self.names(name, end + 1, None);
        }
        if !self.is_name(name) {
            return;
        }
        let assigns = next == b'=' && !self.words.is_pair(at + 2, "=>") && !self.words.is_pair(at + 2, "==");
        let outside = self.at_bracket_depth();
        match word {
            // With a type before the name, `typed` reads it.
            "final" | "const" | "late" if assigns || next == b';' || self.is(at + 2, "in") => {
                self.add_value(name);
                if outside {
                    self.start_list();
                }
            }
            "get" if outside && !matches!(next, b'(' | b'.') => {
                self.add_owner(name, SymbolKind::Function, ScopeKind::Function);
            }
            "set" if outside && next == b'(' => self.function(name),
            "extension" if self.is(at + 2, "on") || next == b'<' => {
                self.add_owner(name, SymbolKind::Type, ScopeKind::Type);
            }
            // The names in a type such as `void Function(int size)` are not declared.
            "typedef" if assigns || next == b'<' => {
                self.add(name, SymbolKind::Type, self.scope());
                self.start_pending(self.words.start(at), ScopeKind::Block);
            }
            _ => {}
        }
    }

    /// Where a part of a binary in Elixir ends, as in `<<a::8, b::binary>>`.
    fn segment_end(&self, from: usize, to: usize) -> usize {
        let mut at = from;
        while at < to && self.mark(at) != b',' && !self.words.is_pair(at, ">>") {
            at = self.words.partner(at).map_or(at, |end| end.max(at)) + 1;
        }
        at
    }

    /// Declares every name of a pattern in Elixir: `%User{name: name} = user, [first | rest], size \\ 1`.
    fn elixir_names(&mut self, from: usize, to: usize, scope: Option<u32>) {
        let mut at = from;
        while at < to.min(self.words.len()) {
            if self.words.is_pair(at, "\\\\") {
                at = self.part_end(at, to);
                continue;
            }
            // `<<size, rest::binary-size(size)>>`: what a part is like uses names.
            if self.words.is_pair(at, "::") {
                at = self.segment_end(at + 2, to);
                continue;
            }
            let key = self.mark(at + 1) == b':' && !self.words.is_pair(at + 1, "::");
            let size = self.is_after_path(at) || self.mark_before(at) == b'^';
            if self.words.kind(at) == Some(Kind::Name) && !key && !size && !self.is(at, "_") {
                match scope {
                    Some(scope) => self.add(at, SymbolKind::Parameter, scope),
                    None => self.add_value(at),
                }
            }
            at += 1;
        }
    }

    /// The first word of the line of `at`, if that is near.
    fn line_first(&self, at: usize) -> Option<usize> {
        (at.saturating_sub(REACH)..=at).rev().find(|&i| self.words.is_first(i))
    }

    fn column(&self, first: usize) -> u32 {
        (self.words.start(first) - self.words.line_start(first)) as u32
    }

    /// Remembers whether lines with an arrow in the block that starts here hold patterns; in `cond` they do not.
    fn elixir_block(&mut self, keyword: usize) {
        let Some(first) = self.line_first(keyword) else { return };
        self.arms.push((self.column(first), !self.is(keyword, "cond")));
    }

    fn leave_arms(&mut self, column: u32) {
        while self.arms.last().is_some_and(|arms| arms.0 >= column) {
            self.arms.pop();
        }
    }

    /// `{:ok, name} when name > 1 ->` in `case` and the like.
    fn elixir_arm(&mut self, arrow: usize) {
        let Some(mut last) = arrow.checked_sub(1) else { return };
        if matches!(self.mark(last), b')' | b']' | b'}') {
            last = self.words.partner(last).unwrap_or(last);
        }
        let Some(first) = self.line_first(last) else { return };
        let guard = (first..arrow).find(|&at| self.keyword(at) == "when").unwrap_or(arrow);
        // `fn` declares what is behind it.
        if (first..guard).any(|at| self.is_keyword(at)) {
            return;
        }
        let column = self.column(first);
        self.leave_arms(column);
        if self.arms.last().is_some_and(|arms| arms.1) {
            self.elixir_names(first, guard, None);
        }
    }

    /// `{:ok, name} <- value` in `with` and `for`.
    fn elixir_generator(&mut self, arrow: usize) {
        let mut from = arrow;
        for _ in 0..REACH {
            let Some(before) = from.checked_sub(1) else { break };
            from = match self.mark(before) {
                b',' | b'(' | b'[' | b'{' | b'<' | b';' => break,
                b')' | b']' | b'}' => self.words.partner(before).unwrap_or(before),
                b'>' => {
                    let near = before.saturating_sub(REACH)..before;
                    near.rev().find(|&at| self.words.is_pair(at, "<<")).unwrap_or(before)
                }
                _ if matches!(self.keyword(before), "with" | "for") => break,
                _ => before,
            };
        }
        let guard = (from..arrow).find(|&at| self.keyword(at) == "when").unwrap_or(arrow);
        self.elixir_names(from, guard, None);
    }

    /// Whether `@name` stands before the value it gets, and not for its value.
    fn is_attribute_set(&self, at: usize) -> bool {
        let rest = self.words.rest_of_line(at);
        let value = rest.trim_ascii();
        rest.starts_with(' ')
            && !value.is_empty()
            && !value.starts_with(['|', '<', '>', '=', '*', '/', '+', '&', '.', ',', ')', ']', '}', '#'])
            && !["- ", "->"].iter().any(|mark| value.starts_with(mark))
            && !matches!(value.split(' ').next(), Some("and" | "or" | "in" | "not" | "do"))
    }

    /// `fn a, {b, c} -> ... end`
    fn elixir_lambda(&mut self, keyword: usize) {
        let Some(arrow) = (keyword + 1..keyword + REACH).find(|&at| self.words.is_pair(at, "->")) else { return };
        let count = self.symbols.len();
        let scope = self.new_scope(self.words.start(keyword), ScopeKind::Lambda);
        self.elixir_names(keyword + 1, arrow, Some(scope));
        self.keep_lambda(scope, count, arrow + 2);
    }

    fn function(&mut self, name: usize) {
        // The words after `:` of a function type, or a function without a name, have a body all the same.
        let mut open = name;
        if self.is_name(name) {
            self.add_owner(name, SymbolKind::Function, ScopeKind::Function);
            open += 1;
        } else if self.mark(name) == b'(' && self.language.shape == Shape::Named {
            self.start_pending(self.words.start(name), ScopeKind::Function);
        } else {
            return;
        }
        open = self.after_angles(open);
        if self.mark(open) == b'[' {
            open = self.words.partner(open).map_or(open, |end| end + 1);
        }
        if self.mark(open) == b'(' {
            self.parameters(open);
            self.results(open);
        }
    }

    /// Go names what a function returns: `(n int, err error)`.
    fn results(&mut self, open: usize) {
        if self.go
            && let Some(end) = self.words.partner(open)
            && self.mark(end + 1) == b'('
        {
            self.parameters(end + 1);
        }
    }

    /// `func (r *T) name(...)`, or a function without a name when a body follows.
    fn go_function(&mut self, open: usize) {
        let Some(end) = self.words.partner(open) else { return };
        if self.is_name(end + 1) && self.mark(end + 2) == b'(' {
            self.function(end + 1);
            let Some(&(scope, _)) = self.pending.last() else { return };
            if let Some(receiver) = (open + 1..end).take(2).find(|&i| self.is_plain(i) && i + 1 < end) {
                self.scopes[scope as usize].start = self.words.start(receiver) as u32;
                self.add(receiver, SymbolKind::Parameter, scope);
            }
            return;
        }
        // As the type of a result or parameter it has no body, and a body that follows is another's.
        let mut after = end + 1;
        if self.mark(after) == b'(' {
            after = self.words.partner(after).map_or(after, |end| end + 1);
        }
        let in_type = |i: usize| {
            (self.is_name(i) && !self.words.is_first(i))
                || matches!(self.mark(i), b'*' | b'.' | b'[' | b']')
                || matches!(self.keyword(i), "map" | "chan" | "interface" | "struct")
        };
        after += (after..after + REACH).take_while(|&i| in_type(i)).count();
        if self.mark(after) == b'{' && !self.is_pending_here() {
            self.function(open);
        }
    }

    /// Declares the parameters in the brackets at `open`, in the scope of the function just declared.
    fn parameters(&mut self, open: usize) {
        let pending = if self.indented { None } else { self.pending.last().map(|p| p.0) };
        if let Some(end) = self.words.partner(open) {
            self.declare_parameters(open + 1, end, pending.unwrap_or_else(|| self.scope()));
        }
    }

    /// Declares the parameters between two words, which are the inside of the brackets or bars around them.
    fn declare_parameters(&mut self, from: usize, to: usize, scope: u32) {
        // In Go either all of them have names or none has.
        let mut named = !self.go;
        if self.elixir {
            return self.elixir_names(from, to, Some(scope));
        }
        let mut at = from;
        while self.go && !named && at < to {
            let end = self.part_end(at, to);
            named = self.is_name(at) && at + 1 < end && self.mark(at + 1) != b'.';
            at = end + 1;
        }
        at = from;
        while named && at < to {
            let end = self.part_end(at, to);
            self.parameter(at, end, scope);
            at = end + 1;
        }
    }

    /// Where the part of a list that starts at `from` ends: at a comma, or at `to`.
    fn part_end(&self, from: usize, to: usize) -> usize {
        let (mut at, mut angles, mut value) = (from, 0u32, false);
        while at < to {
            match self.mark(at) {
                b',' if angles == 0 || value => return at,
                b'(' | b'[' | b'{' => at = self.words.partner(at).unwrap_or(at),
                b'<' => angles += 1,
                b'>' if !self.ends_arrow(at) => angles = angles.saturating_sub(1),
                b'=' if !self.words.is_pair(at, "=>") => value = true,
                _ => {}
            }
            at += 1;
        }
        to
    }

    fn parameter(&mut self, from: usize, to: usize, scope: u32) {
        if self.perl || self.powershell {
            return self.signed_names(from, to, Some(scope));
        }
        // `f(int a, {required int b, int c = 1})`
        if self.dart
            && matches!(self.mark(from), b'{' | b'[')
            && let Some(end) = self.words.partner(from)
        {
            return self.declare_parameters(from + 1, end, scope);
        }
        if self.language.shape == Shape::TypeFirst {
            if let Some(name) = self.last_name(from, to) {
                self.add(name, SymbolKind::Parameter, scope);
            }
            return;
        }
        let (mut at, mut promoted) = (from, false);
        while at < to {
            match self.words.kind(at) {
                Some(Kind::Annotation) => at = self.after_annotation(at) - 1,
                Some(Kind::Keyword) => match self.words.text(at) {
                    "public" | "private" | "protected" | "readonly" => promoted = true,
                    "mut" | "ref" | "Δ" | "vary" | "val" | "var" | "const" | "override" | "vararg" | "noinline"
                    | "crossinline" | "inout" | "comptime" | "noalias" => {}
                    _ => return,
                },
                _ if self.php && !self.is_variable(at) => {}
                _ if matches!(self.mark(at), b'&' | b'*' | b'.' | b'?' | b'#') => {}
                _ => break,
            }
            at += 1;
        }
        if at >= to {
            return;
        }
        // `func f(with size: Int)` has a name for callers before its own.
        if self.is_name(at) && self.is_name(at + 1) && self.mark(at + 2) == b':' {
            at += 1;
        }
        // `constructor(private name: string)` declares a member of the class.
        if promoted && self.in_type() && self.is_name(at) {
            self.add(at, SymbolKind::Member, self.scope());
        } else if (self.php && self.is_plain(at)) || (self.go && self.is_name(at)) {
            self.add(at, SymbolKind::Parameter, scope);
        } else if !(self.php || self.go) {
            self.names(at, to, Some(scope));
        }
    }

    /// The name of a parameter that is written after its type.
    fn last_name(&self, from: usize, to: usize) -> Option<usize> {
        let (mut at, mut found, mut angles) = (from, None, 0u32);
        while at < to {
            match self.mark(at) {
                b'=' => break,
                // `void (*name)(int)`
                b'(' if matches!(self.mark(at + 1), b'*' | b'&') && self.is_plain(at + 2) => return Some(at + 2),
                b'(' | b'[' | b'{' => at = self.words.partner(at).unwrap_or(at),
                b'<' => angles += 1,
                b'>' => angles = angles.saturating_sub(1),
                _ if angles == 0 && self.is_plain(at) && !self.is(at, "_") => found = Some(at),
                // `f(int ID)`, but not `f(int id UNUSED)`
                _ if angles == 0
                    && self.is_name(at)
                    && at > from
                    && found.is_none_or(|found| found == from || !self.is_type_end(found - 1))
                    && self.is_type_end(at - 1) =>
                {
                    found = Some(at);
                }
                _ => {}
            }
            at += 1;
        }
        // `f(size_t)` in C names no parameter.
        // `(R) => R.x` has no types, and only C and Protobuf let a type stand alone.
        if !self.c_like
            && self.language.name != "Protobuf"
            && from + 1 == to
            && self.is_name(from)
            && !self.is(from, "_")
        {
            return Some(from);
        }
        found.filter(|&at| at > from || !self.c_like)
    }

    /// Declares the names of a pattern: one name, or those in `(a, b)`, `{a, b: c}` and `Some(a)`; as parameters of
    /// `scope`, or as values. Returns the word it stopped at: `to`, or the first that is not part of a pattern.
    fn names(&mut self, from: usize, to: usize, scope: Option<u32>) -> usize {
        // `name: Type` in brackets; elsewhere `key: pattern`.
        let typed = self.kotlin || (self.swift && scope.is_some());
        let (mut at, mut level) = (from, 0usize);
        while at < to.min(self.words.len()) {
            let outside = level == 0;
            match self.mark(at) {
                b'(' | b'[' | b'{' => {
                    if self.words.partner(at).is_none() {
                        return at;
                    }
                    level += 1;
                }
                b')' | b']' | b'}' if outside => return at,
                b')' | b']' | b'}' => level -= 1,
                b';' | b'$' => return at,
                b':' if self.words.is_pair(at, "::") => at += 1,
                b':' | b'=' if outside => return at,
                // `['a' => $b]`
                b'=' if self.php && self.words.is_pair(at, "=>") => at += 1,
                b'=' => {
                    at = self.value_end(at + 1, to);
                    continue;
                }
                b':' if typed => {
                    at = self.value_end(at + 1, to);
                    continue;
                }
                0 if self.is_keyword(at) => {
                    if !matches!(self.words.text(at), "mut" | "ref" | "Δ" | "vary") {
                        return at;
                    }
                }
                _ if self.is_name(at) => {
                    if outside && at > from && self.words.is_first(at) {
                        return at;
                    }
                    if self.binds(at, to, outside, at == from, scope) {
                        match scope {
                            Some(scope) => self.add(at, SymbolKind::Parameter, scope),
                            None => self.add_value(at),
                        }
                    }
                }
                _ => {}
            }
            at += 1;
        }
        at
    }

    /// Whether a name in a pattern is a new one, and not a type, a key or a constant.
    fn binds(&self, at: usize, to: usize, outside: bool, alone: bool, scope: Option<u32>) -> bool {
        let next = self.mark(at + 1);
        let ends = at + 1 == to
            || matches!(next, b',' | b')' | b']' | b'}' | b'=' | b';' | b'?' | b'!' | b'@' | b'|')
            || (next == b':'
                && !self.words.is_pair(at + 1, "::")
                && (outside || self.kotlin || (self.swift && scope.is_some())))
            || matches!(self.words.text(at + 1), "in" | "of" | "∈" | "if");
        // `let LIMIT = 3` has nothing else to mean, and in some languages `object` or `it` has a color and is a name.
        let word = self.words.text(at);
        let colored = matches!(self.words.kind(at), Some(Kind::Type | Kind::Constant));
        let lower = colored && word.starts_with(char::is_lowercase) && !self.rust;
        // Here no pattern holds the name of a type or a constant.
        let is_free = self.script || self.kotlin || self.swift || self.language.shape == Shape::TypeFirst;
        let plain = self.is_plain(at)
            || lower
            || is_free
            || (alone && outside && matches!(next, b':' | b'=') && !self.words.is_pair(at + 1, "=>"));
        let member = self.mark_before(at) == b'.' && !(at > 1 && self.mark(at - 2) == b'.');
        ends && plain && word != "_" && !member && !self.is_after_path(at)
    }

    /// Where the value or type at `from` in a pattern ends: at a comma, a closing bracket or a word that ends the
    /// pattern.
    fn value_end(&self, from: usize, to: usize) -> usize {
        let mut at = from;
        while at < to.min(self.words.len()) {
            match self.mark(at) {
                b'(' | b'[' | b'{' => at = self.words.partner(at).unwrap_or(at),
                b',' | b')' | b']' | b'}' | b';' => return at,
                b'<' => at = self.after_angles(at).max(at + 1) - 1,
                0 if matches!(self.keyword(at), "in" | "let" | "const" | "var" | "val" | "function") => return at,
                _ => {}
            }
            at += 1;
        }
        at
    }

    /// Declares the names between `let` and `=`.
    fn pattern(&mut self, from: usize) {
        let mut at = from;
        let keyword = self.words.text(from - 1);
        let is_for = matches!(keyword, "for" | "∀" | "each");
        let next = self.mark(at + 1);
        if self.language.shape == Shape::TypeFirst {
            // Other declarations start with a type, and `typed` reads them.
            let one = self.is_name(at)
                && (matches!(next, b'=' | b';' | b':' | b',' | b')')
                    || self.words.is_first(at + 1)
                    || self.is(at + 1, "in"));
            if !matches!(keyword, "var" | "def") {
                return;
            }
            if one {
                self.add_value(at);
                self.start_list();
            } else if self.mark(at) == b'('
                && self.words.partner(at).is_some_and(|end| self.mark(end + 1) == b'=' || self.is(end + 1, "in"))
            {
                self.names(at, self.words.partner(at).map_or(at, |end| end + 1), None);
            }
            return;
        }
        // `const string NAME = "a"`
        if self.php && self.is_name(at) && self.is_name(at + 1) {
            at += 1;
        }
        // `for (const x of xs)` declares at its own keyword, and `static f()` at its name.
        if (is_for && (self.script || self.php || self.go)) || (keyword == "static" && self.script) {
            return;
        }
        if self.go {
            return self.go_names(at);
        }
        if self.kotlin && !is_for {
            at = self.after_receiver(self.after_angles(at));
        }
        // `for ((i = 0; i < 9; i++))` in a shell
        if is_for && self.shell && self.mark(at) == b'(' && self.mark(at + 1) == b'(' && self.mark(at + 3) == b'=' {
            return self.add_value(at + 2);
        }
        let next = self.mark(at + 1);
        if is_for {
            let one = matches!(self.words.text(at + 1), "in" | "of" | "∈" | "=" | ";");
            let (count, sorted) = (self.symbols.len(), self.sorted);
            if self.is_name(at) && one {
                self.add_value(at);
            } else {
                let end = self.names(at, self.words.len(), None);
                if !matches!(self.words.text(end), "in" | "of" | "∈") && self.sorted == sorted {
                    // `impl A for B` and the like.
                    self.symbols.truncate(count);
                }
            }
            return;
        }
        if !self.rust && self.is_name(at) && !matches!(next, b'(' | b',') {
            self.add_value(at);
        } else {
            self.names(at, self.words.len(), None);
        }
        if self.script || self.swift || self.php {
            self.start_list();
        }
    }

    fn start_list(&mut self) {
        self.top_mut().list = Some(self.brackets);
    }

    /// Whether `at` stands after a comma of a list of declarations.
    fn is_in_list(&self, at: usize) -> bool {
        let mut before = at;
        while self.language.shape == Shape::TypeFirst && matches!(self.mark_before(before), b'*' | b'&') {
            before -= 1;
        }
        self.mark_before(before) == b',' && self.top().list == Some(self.brackets)
    }

    /// `b` in `int a = 1, b;`
    fn list_item(&mut self, at: usize) {
        let ends = (matches!(self.mark(at + 1), b'=' | b',' | b';' | b'[' | b':' | b'!')
            && !self.words.is_pair(at + 1, "::"))
            || self.words.is_first(at + 1);
        if ends && (self.is_plain(at) || (self.is_name(at) && !self.is_in_angles(at))) {
            self.add_value(at);
        }
    }

    /// Whether `B` is an argument of a type, as in `<A, B, C>`, and not a name, as in `int A = 1, B, C`.
    fn is_in_angles(&self, at: usize) -> bool {
        let mut depth = 0u32;
        for before in (at.saturating_sub(REACH)..at).rev() {
            match self.mark(before) {
                b'<' if depth == 0 => return true,
                b'<' => depth -= 1,
                b'>' => depth += 1,
                b',' | b'.' | b'?' | b'[' | b']' => {}
                _ if self.is_name(before) => {}
                _ => return false,
            }
        }
        false
    }

    /// `a, b int` in Go.
    fn go_names(&mut self, from: usize) {
        let mut at = from;
        while self.is_name(at) {
            if !self.is(at, "_") {
                self.add_value(at);
            }
            if self.mark(at + 1) != b',' {
                break;
            }
            at += 2;
        }
    }

    /// A line in `var (`, `const (` or `type (`.
    fn group_item(&mut self, at: usize, kind: SymbolKind) {
        if !self.is_name(at) {
            return;
        }
        if kind == SymbolKind::Type {
            self.add_owner(at, kind, ScopeKind::Type);
        } else {
            self.go_names(at);
        }
    }

    fn import(&mut self, keyword: usize) {
        // `import("x")`, `using (var x = f())` and `function () use ($x)` bring in no names.
        if self.mark(keyword + 1) == b'(' && !(self.indented || self.go) {
            return;
        }
        // `using Name = Type;`
        if self.is(keyword, "using") && self.is_name(keyword + 1) && self.mark(keyword + 2) == b'=' {
            // Names in a type such as `void(int size)` are not declared.
            self.add(keyword + 1, SymbolKind::Type, self.scope());
            return self.start_pending(self.words.start(keyword), ScopeKind::Block);
        }
        let mut depth = 0usize;
        for at in keyword + 1..self.words.len() {
            // `import Name, only: [size: 1]`
            let options = self.elixir && depth == 0 && self.mark(at) == b',';
            let ends = self.mark(at) == b';' || (depth == 0 && self.words.is_first(at)) || options;
            if ends || matches!(self.keyword(at), "import" | "use" | "using" | "invoke" | "alias") {
                return;
            }
            match self.mark(at) {
                b'{' | b'(' if self.words.partner(at).is_none() => return,
                b'{' | b'(' => depth += 1,
                b'}' | b')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            let last = matches!(self.mark(at + 1), b',' | b'}' | b')' | b';')
                || self.is(at + 1, "from")
                || at + 1 >= self.words.len()
                || (depth == 0 && self.words.is_first(at + 1));
            if self.is_name(at) && last {
                self.add(at, SymbolKind::Import, self.scope());
            }
        }
    }

    fn create(&mut self, keyword: usize) {
        let what = ["table", "view", "function", "procedure", "type", "trigger", "index", "sequence", "package"];
        let same = |at: usize, word: &str| self.words.text(at).eq_ignore_ascii_case(word);
        let Some(kind) = (keyword + 1..keyword + 6).find(|&i| what.iter().any(|w| same(i, w))) else { return };
        let mut name = kind + 1;
        while ["if", "not", "exists", "body", "concurrently"].iter().any(|w| same(name, w)) {
            name += 1;
        }
        // `[shop].[order lines]`
        let inside = |at: usize| at + usize::from(self.mark(at) == b'[');
        name = inside(name);
        loop {
            let next = name + 1 + usize::from(self.mark(name + 1) == b']');
            if self.mark(next) != b'.' || !self.is_name(inside(next + 1)) {
                break;
            }
            name = inside(next + 1);
        }
        if self.is_name(name) {
            let routine = same(kind, "function") || same(kind, "procedure") || same(kind, "trigger");
            self.add(name, if routine { SymbolKind::Function } else { SymbolKind::Type }, 0);
        }
    }

    /// Whether a statement starts at `at`, among those behind `declare`.
    fn starts_sql_declaration(&self, at: usize) -> bool {
        let before = at.wrapping_sub(1);
        self.mark(before) == b';' || self.keyword(before).eq_ignore_ascii_case("declare")
    }

    /// The mark of dollar quotes at `at` starts code, or ends that behind the same one.
    fn dollars(&mut self, at: usize) {
        if self.words.kind(at) != Some(Kind::Punctuation) {
            return;
        }
        self.declaring = false;
        let is_same = |open: &Open| open.body > 0 && self.words.text(open.body as usize) == self.words.text(at);
        let Some(back) = self.open.iter().rev().take(REACH).position(is_same) else {
            let body = self.new_scope(self.words.start(at), ScopeKind::Function);
            return self.enter(body, at);
        };
        let depth = self.open.len() - 1 - back;
        while self.open.len() > depth {
            self.leave(self.words.end(at));
        }
    }

    /// `typedef struct { ... } name;`, `typedef int name;` and `typedef void (*name)(int);`
    fn typedef(&mut self, keyword: usize) {
        let (mut at, mut name, mut pointer) = (keyword + 1, None, None);
        for _ in 0..REACH {
            match self.mark(at) {
                b';' => {
                    if let Some(name) = pointer.or(name) {
                        self.add(name, SymbolKind::Type, self.scope());
                    }
                    return;
                }
                b'(' | b'[' | b'{' => {
                    if self.mark(at) == b'(' && self.mark(at + 1) == b'*' && self.is_name(at + 2) {
                        pointer = pointer.or(Some(at + 2));
                    }
                    let Some(end) = self.words.partner(at) else { return };
                    at = end;
                }
                0 if self.is(at, "typedef") => return,
                _ if self.is_name(at) => name = Some(at),
                _ => {}
            }
            at += 1;
        }
    }

    /// `export A=1 B=2` and `local a b=1`.
    fn shell_names(&mut self, keyword: usize) {
        let word = self.words.text(keyword);
        let (exports, scope) = (word == "export", if matches!(word, "export" | "readonly") { 0 } else { self.scope() });
        let values = matches!(word, "export" | "readonly");
        let mut at = keyword + 1;
        while !self.words.is_first(at) && !self.is_keyword(at) {
            match self.mark(at) {
                b';' | b'&' | b'|' | b')' | b'}' => return,
                b'(' | b'{' | b'$' | b'[' if self.words.partner(at).is_some() => {
                    at = self.words.partner(at).unwrap_or(at);
                }
                _ if self.is_name(at) => {
                    let (before, after) = self.words.around(at);
                    let given = after == b'=' || (after == b'+' && self.mark(at + 2) == b'=');
                    let bare = !values && matches!(after, b' ' | b'\t' | b'\r' | b'\n' | b';');
                    if matches!(before, b' ' | b'\t') && (given || bare) {
                        self.add(at, SymbolKind::Variable, if exports { 0 } else { scope });
                    }
                }
                _ => {}
            }
            at += 1;
        }
    }

    /// Whether a word is the command `read` or one like it.
    fn reads_input(&self, at: usize) -> bool {
        matches!(self.words.text(at), "read" | "mapfile" | "readarray" | "getopts") && self.is_command(at)
    }

    fn is_command(&self, mut at: usize) -> bool {
        for _ in 0..REACH {
            let marks = b"|&;({!";
            if self.words.is_first(at) || self.is_keyword_before(at) || marks.contains(&self.mark_before(at)) {
                return true;
            }
            // `IFS=, read`
            let Some(name) = self.assigned_before(at) else { return false };
            at = name;
        }
        false
    }

    /// The name that is given a value right before the word at `at`.
    fn assigned_before(&self, at: usize) -> Option<usize> {
        let low = at.saturating_sub(NEAR);
        let sign = (low..at).rev().find(|&sign| self.mark(sign) == b'=' && sign > 0 && self.words.touch(sign - 1))?;
        let value = self.words.slice(self.words.start(sign) + 1..self.words.start(at));
        let (mut quote, mut escaped) = (None, false);
        // Blanks end a value outside of quotes.
        let is_part = |c: char| {
            let is_escaped = std::mem::replace(&mut escaped, false);
            let is_blank = c.is_ascii_whitespace() && quote.is_none() && !is_escaped;
            escaped = c == '\\' && !is_escaped && quote != Some('\'');
            match quote {
                _ if is_escaped => {}
                None if matches!(c, '"' | '\'') => quote = Some(c),
                Some(open) if open == c => quote = None,
                _ => {}
            }
            !is_blank
        };
        value.trim_end().chars().all(is_part).then_some(sign - 1)
    }

    /// `set -gx name value` in Fish, where `-q` asks and `-e` erases.
    fn set_name(&mut self, command: usize) {
        let mut before = command;
        for at in (command + 1..self.words.len()).take(REACH) {
            if self.words.is_first(at) || matches!(self.mark(at), b';' | b'&' | b'|' | b'$' | b')') {
                return;
            }
            let word = self.words.text(at);
            let is_long = at > 1 && self.words.is_pair(at - 2, "--");
            if !self.is_name(at) {
                continue;
            } else if self.words.around(at).0 != b'-' {
                // `"$a[1]"` is no word, so what is behind it is the value.
                let between = self.words.slice(self.words.end(before)..self.words.start(at));
                if matches!(between.trim_ascii(), "" | "--") {
                    self.add(at, SymbolKind::Variable, 0);
                }
                return;
            } else if matches!(word, "query" | "erase") || (!is_long && word.contains(['q', 'e'])) {
                return;
            }
            before = at;
        }
    }

    /// `read -r -p "size" width height`, and `getopts ab: option`
    fn input_names(&mut self, command: usize) {
        // Where an option ends whose value comes next, as the letters of `getopts` do behind it.
        let mut taking = self.is(command, "getopts").then_some(self.words.end(command));
        for at in (command + 1..self.words.len()).take(REACH) {
            if self.words.is_first(at) || matches!(self.mark(at), b';' | b'&' | b'|' | b'<' | b'>' | b')' | b'}') {
                return;
            }
            let (before, after) = self.words.around(at);
            let alone = matches!(before, b' ' | b'\t') && matches!(after, b' ' | b'\t' | b'\r' | b'\n' | b';' | b')');
            if taking.is_some_and(|end| self.words.start(at) < end) {
                continue;
            }
            if before == b'-' {
                taking = self.end_before_value(command, at);
            } else if taking.take().is_some_and(|end| self.is_blank(end, at)) {
                // `-d : a`, but not `-p "size" a`.
            } else if self.is_name(at) && alone && !self.is(at, "_") {
                self.add(at, SymbolKind::Variable, 0);
            }
        }
    }

    /// Whether nothing but blanks stands from `end` to a word.
    fn is_blank(&self, end: usize, at: usize) -> bool {
        self.words.slice(end..self.words.start(at)).trim_ascii().is_empty()
    }

    /// The end of an option of `read` or `mapfile` when its value is the next word, as in `-rd ,`.
    fn end_before_value(&self, command: usize, option: usize) -> Option<usize> {
        const LONG: [&str; 6] = ["command", "delimiter", "nchars", "prompt", "prompt-str", "right-prompt"];
        let start = self.words.start(option);
        let length = self.words.after(start, MAX_OPTION).iter().position(|b| b.is_ascii_whitespace())?;
        let word = self.words.slice(start..start + length);
        let letters = match self.words.text(command) {
            "read" if self.fish => "cdnpPR",
            // Only Zsh has these, and no number behind `n`.
            "read" if word.contains(['c', 'l']) => "du",
            "read" => "dinNptu",
            _ => "cCdnOsu",
        };
        let takes = if option > 1 && self.words.is_pair(option - 2, "--") {
            LONG.contains(&word)
        } else {
            // What is behind such a letter is its value.
            word.find(|c| letters.contains(c)) == Some(length - 1)
        };
        takes.then_some(start + length)
    }

    /// `foreach ($all as $key => $value)`
    fn loop_names(&mut self, from: usize) {
        let mut at = from;
        for _ in 0..2 {
            at += usize::from(self.mark(at) == b'&');
            if self.mark(at) == b'[' {
                at = self.names(at, self.words.partner(at).map_or(at, |end| end + 1), None);
            } else if self.words.text(at).starts_with('$') {
                self.add_value(at);
                at += 1;
            }
            if !self.words.is_pair(at, "=>") {
                return;
            }
            at += 2;
        }
    }

    /// Enters a lambda that starts at the word `from`, when it has parameters.
    fn enter_lambda(&mut self, from: usize, to: usize, body: usize) {
        let count = self.symbols.len();
        let scope = self.new_scope(self.words.start(from), ScopeKind::Lambda);
        self.declare_parameters(from + usize::from(self.mark(from) == b'('), to, scope);
        self.keep_lambda(scope, count, body);
    }

    fn keep_lambda(&mut self, scope: u32, symbols: usize, body: usize) {
        if self.symbols.len() > symbols {
            self.enter(scope, body);
        } else {
            self.scopes.pop();
        }
    }

    /// Declares what stands before an arrow: `x ->` or `(a, b) =>`.
    fn lambda(&mut self, arrow: usize) {
        let Some(last) = arrow.checked_sub(1) else { return };
        if self.rust {
            return self.arm(arrow);
        }
        if self.kotlin || (self.groovy && self.mark(last) != b')') {
            return self.brace_lambda(arrow);
        }
        // `int size() => 1;`
        if self.language.shape == Shape::TypeFirst && self.is_pending_here() {
            return;
        }
        let close = if self.mark(last) == b')' { Some(last) } else { self.before_return_type(last) };
        if let Some(close) = close {
            let Some(open) = self.words.partner(close) else { return };
            self.forget_values(open);
            self.enter_lambda(open, close, arrow + 2);
        } else if (self.is_plain(last) || (self.script && self.is_name(last)))
            && self.mark_before(last) != b'.'
            && !self.ends_condition(last)
        {
            let scope = self.new_scope(self.words.start(last), ScopeKind::Lambda);
            self.add(last, SymbolKind::Parameter, scope);
            self.enter(scope, arrow + 2);
        }
    }

    /// Whether the name at `last` ends the condition of a case, as in `case Row a when a.ok && b ->`.
    fn ends_condition(&self, last: usize) -> bool {
        let Some(before) = last.checked_sub(1) else { return false };
        let is_arrow = before > 0 && self.is_arrow(before - 1);
        let compares = matches!(self.mark(before), b'&' | b'|' | b'!' | b'<' | b'>') && !is_arrow;
        compares || self.is(before, "when") || (before > 0 && self.words.is_pair(before - 1, "=="))
    }

    /// Takes back what was declared behind a bracket: `(int a) ->` was read as a declaration of `a`.
    fn forget_values(&mut self, open: usize) {
        let start = self.words.start(open);
        // `(a = { b: 1 }) =>` declares `b` in the object.
        let is_value = |s: &Symbol| {
            matches!(s.kind, SymbolKind::Variable | SymbolKind::Member)
                && self.scopes[s.scope as usize].kind != ScopeKind::Object
        };
        while self.symbols.last().is_some_and(|s| s.start > start && is_value(s)) {
            self.symbols.pop();
        }
    }

    /// `[&](int a) { ... }` where a value is due.
    fn cpp_closure(&mut self, bracket: usize) {
        let Some(before) = bracket.checked_sub(1) else { return };
        let is_value = matches!(self.mark(before), b'(' | b',' | b'=' | b'{' | b';' | b'?' | b':' | b'&' | b'|')
            || self.keyword(before) == "return";
        let open = self.words.partner(bracket).map(|end| end + 1);
        if let Some(open) = open.filter(|&open| is_value && self.mark(open) == b'(') {
            self.start_pending(self.words.start(open), ScopeKind::Function);
            self.parameters(open);
        }
    }

    /// The scope of `(a, b) {` where a value is due, with its parameters.
    fn dart_closure(&mut self, brace: usize) -> Option<u32> {
        let mut close = brace.checked_sub(1)?;
        // `async*`
        close -= usize::from(self.mark(close) == b'*' && close > 0);
        close -= usize::from(matches!(self.words.text(close), "async" | "sync") && close > 0);
        let open = self.words.partner(close).filter(|_| self.mark(close) == b')')?;
        let before = open.checked_sub(1)?;
        let is_value = matches!(self.mark(before), b'(' | b',' | b'=' | b':' | b'[' | b'?' | b'{')
            || self.words.is_pair(before.checked_sub(1)?, "=>")
            || self.keyword(before) == "return";
        if !is_value {
            return None;
        }
        self.forget_values(open);
        let scope = self.new_scope(self.words.start(open), ScopeKind::Block);
        self.declare_parameters(open + 1, close, scope);
        Some(scope)
    }

    /// The bracket that closes the parameters in `(a): Type =>`, where `last` ends the type.
    fn before_return_type(&self, last: usize) -> Option<usize> {
        if !self.script {
            return None;
        }
        let (mut at, mut angles) = (last, 0);
        for _ in 0..REACH {
            match self.mark(at) {
                b')' | b']' | b'}' => at = self.words.partner(at)?,
                b'>' => angles += 1,
                b'<' => angles -= 1,
                b',' if angles > 0 => {}
                b':' => {
                    let close = at.checked_sub(1).filter(|&i| self.mark(i) == b')')?;
                    // `a ? (b) : c => d`
                    let chooses = self.mark_before(self.words.partner(close)?) == b'?';
                    return (!chooses).then_some(close);
                }
                b',' | b'=' | b';' | b'(' | b'{' | b'[' | b'?' => return None,
                _ => {}
            }
            at = at.checked_sub(1)?;
        }
        None
    }

    /// `{ a, (b, c), d: Int -> ... }`
    fn brace_lambda(&mut self, arrow: usize) {
        let from = self.top().body as usize + 1;
        if !matches!(self.scope_kind(), ScopeKind::Block | ScopeKind::Function)
            || !self.at_bracket_depth()
            || self.top().arrow
            || from == 1
        {
            return;
        }
        self.top_mut().arrow = true;
        // `when (x) { a -> ... }`
        let mut before = from - 2;
        if self.mark(before) == b')' {
            before = self.words.partner(before).unwrap_or(1).max(1) - 1;
        }
        let part = |at: usize| {
            self.is_name(at)
                || self.is(at, "def")
                || self.is(at, "final")
                || matches!(self.mark(at), b',' | b':' | b'(' | b')' | b'<' | b'>' | b'?' | b'.' | b'*' | b'[' | b']')
        };
        let fits = (from..arrow).all(|at| part(at) && (at == from || !self.words.is_first(at)));
        if fits && !self.is(before, "when") {
            // `{ Row a, Row b -> ... }` was read as a declaration of `a`.
            self.forget_values(from - 1);
            self.declare_parameters(from, arrow, self.scope());
        }
    }

    /// The names in the pattern before an arrow of a Rust `match`: `Some(a) if a > 1 =>`
    fn arm(&mut self, arrow: usize) {
        self.end_lambdas(arrow);
        let mut from = arrow;
        while from > 0 {
            let before = from - 1;
            match self.mark(before) {
                b',' | b';' | b'{' | b'(' | b'[' => break,
                b'>' if self.ends_arrow(before) => break,
                b')' | b']' | b'}' => {
                    let Some(open) = self.words.partner(before) else { break };
                    // The body of the arm before, unless a name with a capital is before the brace.
                    let named = open > 0 && matches!(self.words.kind(open - 1), Some(Kind::Type | Kind::Constant));
                    if self.mark(before) == b'}' && !named {
                        break;
                    }
                    from = open;
                }
                _ => from = before,
            }
        }
        // `($x:expr) => { ... }` of a macro
        if from == arrow || self.mark(from + 1) == b'$' {
            return;
        }
        let count = self.symbols.len();
        let scope = self.new_scope(self.words.start(from), ScopeKind::Lambda);
        self.names(from, arrow, Some(scope));
        self.keep_lambda(scope, count, arrow + 2);
    }

    /// `|a, b: T| ...`
    fn closure(&mut self, bar: usize) {
        let before = self.mark_before(bar);
        let starts = matches!(before, b'(' | b',' | b'=' | b'{' | b';' | b'&')
            || self.is_keyword_before(bar)
            || (before == b'>' && self.ends_arrow(bar - 1))
            // `if (x) |y| {`
            || (self.zig && before == b')' && self.words.touch(bar));
        // A number or a string before the bar is not among the words.
        if !starts || self.words.follows_literal(bar) {
            return;
        }
        let mut at = bar + 1;
        for _ in 0..REACH {
            match self.mark(at) {
                b'|' => return self.enter_lambda(bar + 1, at, at + 1),
                b'(' | b'[' | b'{' => match self.words.partner(at) {
                    Some(end) => at = end,
                    None => return,
                },
                b')' | b']' | b'}' | b';' => return,
                _ => {}
            }
            at += 1;
        }
    }

    /// `lambda a, b=1: ...`
    fn lambda_words(&mut self, keyword: usize) {
        let count = self.symbols.len();
        let scope = self.new_scope(self.words.start(keyword), ScopeKind::Lambda);
        let mut at = keyword + 1;
        while at < self.words.len() && self.mark(at) != b':' {
            if self.is_name(at) {
                if self.words.kind(at) != Some(Kind::Constant) {
                    self.add(at, SymbolKind::Parameter, scope);
                }
            } else if self.mark(at) == b'=' {
                // The value of a parameter goes on to a comma or the colon.
                while !matches!(self.mark(at), b',' | b':' | b')' | b']' | b'}') && at < self.words.len() {
                    if self.is_keyword(at) && self.is(at, "lambda") {
                        break;
                    }
                    if matches!(self.mark(at), b'(' | b'[' | b'{') {
                        at = self.words.partner(at).unwrap_or(at);
                    }
                    at += 1;
                }
                continue;
            } else if !matches!(self.mark(at), b',' | b'*' | b'/') {
                break;
            }
            at += 1;
        }
        self.keep_lambda(scope, count, at + 1);
    }

    /// `Type name`, `Type name(...)` and constructors.
    fn typed(&mut self, at: usize) {
        if self.groovy {
            return self.groovy_name(at);
        }
        let Some(before) = at.checked_sub(1).filter(|_| !self.words.follows_literal(at)) else { return };
        if self.is(at, "auto") && self.language.name == "C++" {
            return self.bindings(at + 1);
        }
        // Most names stand behind a mark that no type ends with.
        let mark = self.mark(before);
        if matches!(mark, b'(' | b',' | b'=' | b'!' | b'+' | b'|') || (mark == b'.' && !self.dart) {
            return;
        }
        // `int Function(int size)` is a type, and `import 'a' hide Name;` names what is left out.
        if self.dart && (self.is(at, "Function") || matches!(self.words.text(before), "show" | "hide")) {
            return;
        }
        if self.csharp && QUERY.contains(&self.words.text(before)) {
            return;
        }
        let mut open = at + 1;
        let in_code = self.in_code();
        let outside = !in_code && self.at_bracket_depth();
        let next = self.mark(open);
        if outside && next == b'<' && self.language.name != "Java" && self.is_type_end(before) {
            open = self.after_angles(open);
        }
        let called = self.mark(open) == b'(';
        if called && outside {
            let own = self.in_type() && self.is_named_as_owner(at);
            let mut constructs = own && self.mark(before) != b'.' && self.keyword(before) != "new";
            if self.dart {
                // `User.empty()` constructs as well, but `static final one = User();` does not.
                let named = self.in_type() && self.mark(before) == b'.' && before > 0;
                let first = if named { before - 1 } else { at };
                let starts = self.words.is_first(first) || self.is_keyword_before(first);
                constructs = starts && (own || (named && self.is_named_as_owner(first)));
            }
            if constructs || (self.is_after_path(at) && !self.is_value(at)) || self.is_type_end(before) {
                self.add_owner(at, SymbolKind::Function, ScopeKind::Function);
                self.parameters(open);
            }
            return;
        }
        // `record Point(int x) { Point { ... } }`
        if self.java && next == b'{' && outside && self.is_named_as_owner(at) && self.starts_member(at) {
            return self.add_owner(at, SymbolKind::Function, ScopeKind::Function);
        }
        // Brackets in the body of a type hold parameters.
        if !self.is_type_end(before) || (self.in_type() && !self.at_bracket_depth() && self.pending.is_empty()) {
            return;
        }
        let ends = match next {
            b'=' | b':' => !["::", "=="].iter().any(|pair| self.words.is_pair(open, pair)),
            b';' | b',' | b')' | b'{' => true,
            b'[' => !self.is_array_type(at),
            // The arrow of a case declares what is before it.
            _ if self.is_arrow(open) => false,
            _ => matches!(self.words.text(open), "in" | "when") || self.is_tested(before),
        };
        // `return f(x)` and `a b(c)`: only two names in a row declare in code.
        if ends || (called && in_code && self.is_name(before)) {
            // Parameters were declared with their function.
            if self.pending.last().is_none_or(|p| p.1 >= self.brackets) || self.at_bracket_depth() {
                self.add_value(at);
                // `f(int a, b)` has types after the comma, `for (int a = 0, b = 1;` names.
                let lists = self.at_bracket_depth() || self.loops == self.brackets;
                if lists && matches!(next, b'=' | b',' | b'[' | b'(') {
                    self.start_list();
                }
            }
        }
    }

    /// Whether the name at `at` is the first of a member, apart from annotations and what says who sees it.
    fn starts_member(&self, at: usize) -> bool {
        let first = self.before_annotations(at);
        let Some(before) = first.checked_sub(1) else { return false };
        matches!(self.mark(before), b'{' | b';' | b'}')
            || matches!(self.keyword(before), "public" | "protected" | "private")
    }

    /// Whether the brackets behind the name at `at` belong to a type, as in `Row[] all`.
    fn is_array_type(&self, at: usize) -> bool {
        let mut after = at + 1;
        while let Some(end) = self.words.partner(after).filter(|_| self.mark(after) == b'[') {
            after = end + 1;
        }
        let goes_on = self.is_name(after) || self.words.kind(after) == Some(Kind::Annotation);
        !self.words.is_first(after) && (goes_on || matches!(self.mark(after), b'.' | b'?'))
    }

    /// Whether the type that ends at `last` is one that a value is compared with: `a instanceof Row`, `a is Row`.
    fn is_tested(&self, last: usize) -> bool {
        let mut at = last;
        for _ in 0..REACH {
            at = match self.words.partner(at).filter(|_| self.mark(at) == b']') {
                Some(open) => open,
                None => self.before_angles(at),
            };
            let Some(before) = at.checked_sub(1) else { return false };
            if self.mark(before) != b'.' && !matches!(self.mark(at), b'[' | b'?') {
                let before = before - usize::from(self.keyword(before) == "final" && before > 0);
                return matches!(self.keyword(before), "instanceof" | "is" | "not" | "case");
            }
            at = if self.mark(before) == b'.' { before.saturating_sub(1) } else { before };
        }
        false
    }

    /// Whether the path that ends at `at`, `std::limits<float>::max`, is the value of something.
    fn is_value(&self, at: usize) -> bool {
        let (mut from, mut angles) = (at, 0);
        for _ in 0..REACH {
            let Some(before) = from.checked_sub(1) else { return false };
            match self.mark(before) {
                b'>' => angles += 1,
                b'<' if angles > 0 => angles -= 1,
                b':' => {}
                _ if angles > 0 => {}
                _ if self.is_name(before) && self.mark(from) != b':' && self.mark(from) != b'<' => return false,
                _ if self.is_name(before) => {}
                mark => return mark == b'=',
            }
            from = before;
        }
        false
    }

    /// `auto [a, b] = f();`
    fn bindings(&mut self, from: usize) {
        let mut at = from;
        while self.mark(at) == b'&' {
            at += 1;
        }
        if self.mark(at) == b'['
            && let Some(end) = self.words.partner(at)
        {
            self.names(at, end + 1, None);
        }
    }

    /// Whether the type around `at` has the same name, as a constructor does.
    fn is_named_as_owner(&self, at: usize) -> bool {
        self.words.starts_with(self.scopes[self.scope() as usize].start as usize, self.words.text(at))
    }

    /// Whether a type may end at `at`: `Foo`, `int`, `List<Foo>`, `int[]`, `Foo*`.
    fn is_type_end(&self, at: usize) -> bool {
        let before = self.mark_before(at);
        let typed = at > 0 && matches!(self.words.kind(at - 1), Some(Kind::Type | Kind::Constant));
        match self.mark(at) {
            b'>' => (typed || matches!(before, b'>' | b'?' | b']' | b'*' | b')')) && self.before_angles(at) < at,
            b']' => before == b'[',
            // `int Function(int id) name`
            b')' if self.dart => self.words.partner(at).is_some_and(|open| self.is(open.wrapping_sub(1), "Function")),
            // `Row? a`, but not `LIMIT ? a : b`.
            b'?' if self.has_optional_types && self.words.touch(at.wrapping_sub(1)) => {
                typed || (matches!(before, b'>' | b']') && self.is_type_end(at - 1))
            }
            b'?' => false,
            b'*' | b'&' => self.is_pointer(at),
            _ if self.keyword(at) == "restrict" => before == b'*' && self.is_pointer(at - 1),
            _ => self.is_name(at) && !self.is_literal(at),
        }
    }

    /// Whether a word is `null`, `true` or another value of the language's own.
    fn is_literal(&self, at: usize) -> bool {
        let is_own = |own: &str| own == self.words.text(at);
        self.words.kind(at) == Some(Kind::Constant) && self.language.constants.split_ascii_whitespace().any(is_own)
    }

    /// Whether the marks up to `last` belong to a type. `point *p` does at the start of a statement, and `Point *p`
    /// and `point& p` anywhere; `a * b`, `A && b` and `n > 0 && b` calculate.
    fn is_pointer(&self, last: usize) -> bool {
        let mut mark = last;
        while matches!(self.mark_before(mark), b'*' | b'&') {
            mark -= 1;
        }
        let Some(name) = mark.checked_sub(1).filter(|_| !self.words.follows_literal(mark)) else { return false };
        let starts = name == 0
            || matches!(self.mark(name - 1), b';' | b'{' | b'}')
            || matches!(self.words.text(name - 1), "const" | "struct" | "static" | "enum");
        if self.is_name(name) && starts {
            return true;
        }
        let (left, right) = (self.words.touch(name), self.words.touch(last));
        match self.words.kind(name) {
            // `char * p` has blanks on both sides, but so has `A * b`.
            Some(Kind::Type) if self.words.text(name).starts_with(|c: char| c.is_lowercase()) => true,
            Some(Kind::Type | Kind::Constant) => left || right,
            _ if self.mark(name) == b'>' => left || right,
            _ => left && !right && (self.is_name(name) || self.is(name, "auto")),
        }
    }

    /// `name(...) {` and `name: Type` inside a type, `name := value`, and shell's `name()` and `name=value`.
    fn member_or_assignment(&mut self, at: usize) {
        if self.scope_kind() == ScopeKind::Object && self.at_bracket_depth() {
            return self.object_member(at);
        }
        if self.in_type() && self.at_bracket_depth() {
            return self.member(at);
        }
        let first = self.words.is_first(at);
        if self.go && self.words.is_pair(at + 1, ":=") {
            let mut name = at;
            loop {
                if !self.is(name, "_") {
                    self.add_value(name);
                }
                if name < 2 || self.mark(name - 1) != b',' || !self.is_name(name - 2) {
                    break;
                }
                name -= 2;
            }
        } else if (self.shell || self.fish) && self.reads_input(at) {
            self.input_names(at);
        } else if self.shell && first {
            if self.mark(at + 1) == b'(' && self.mark(at + 2) == b')' {
                self.add_owner(at, SymbolKind::Function, ScopeKind::Function);
            } else if self.mark(at + 1) == b'=' && self.words.touch(at) {
                self.add(at, SymbolKind::Variable, 0);
            }
        } else if self.r && first && self.at_bracket_depth() {
            // `name <- value`, `name <<- value` and `name = value`
            let value = if self.words.is_pair(at + 1, "<-") {
                at + 3
            } else if self.words.is_pair(at + 1, "<<") && self.mark(at + 3) == b'-' {
                at + 4
            } else if self.mark(at + 1) == b'=' && !self.words.is_pair(at + 1, "==") {
                at + 2
            } else {
                return;
            };
            if self.keyword(value) == "function" || self.mark(value) == b'\\' {
                self.add(at, SymbolKind::Function, self.scope());
            } else {
                self.add_value(at);
            }
        } else if self.php && first && self.mark(at + 1) == b'=' && !self.words.is_pair(at + 1, "==") {
            self.add_value(at);
        }
    }

    /// Whether a name in PHP has a dollar, which is not part of the name of a property.
    fn is_variable(&self, at: usize) -> bool {
        self.words.text(at).starts_with('$') || self.words.around(at).0 == b'$'
    }

    fn member(&mut self, at: usize) {
        let (before, next) = (self.mark_before(at), self.mark(at + 1));
        let first = self.words.is_first(at);
        if self.go {
            let starts = first || matches!(before, b'{' | b';');
            if !starts || self.words.is_first(at + 1) || matches!(next, b'.' | b'|' | b'}' | b';') {
                return;
            }
            if next == b'(' {
                self.add_owner(at, SymbolKind::Function, ScopeKind::Function);
                self.parameters(at + 1);
                self.results(at + 1);
            } else {
                self.go_names(at);
            }
            return;
        }
        if self.php {
            if self.is_variable(at) && matches!(next, b'=' | b';' | b',' | b'{') {
                self.add(at, SymbolKind::Member, self.scope());
            }
            return;
        }
        if self.script && matches!(next, b'(' | b'<') {
            // `a = 1` ends without a mark.
            let leads = !self.words.follows_literal(at)
                && matches!(before, b'.' | b'@' | b'=' | b':' | b'|' | b'&' | b',')
                || (at > 0 && matches!(self.words.text(at - 1), "new" | "extends" | "implements"));
            let open = self.after_angles(at + 1);
            if !leads && self.mark(open) == b'(' {
                self.add_owner(at, SymbolKind::Function, ScopeKind::Function);
                self.parameters(open);
            }
            return;
        }
        if self.powershell && next == b'(' && (first || before == b']') {
            self.add_owner(at, SymbolKind::Function, ScopeKind::Function);
            return self.parameters(at + 1);
        }
        if self.kotlin {
            return self.accessor(at);
        }
        if self.powershell {
            return;
        }
        // `a: B extends C ? 1 : 2`
        let is_part =
            self.script && matches!(self.keyword(at.wrapping_sub(1)), "extends" | "infer" | "is" | "keyof" | "typeof");
        let after = !is_part
            && (first
                || matches!(before, b'{' | b',' | b';' | b'}' | b')' | b']')
                || matches!(self.words.kind(at.wrapping_sub(1)), Some(Kind::Keyword | Kind::Annotation)));
        // `#name;` declares even without a value: a private member has no other way to be there.
        let private =
            self.words.starts_with(self.words.start(at), "#") && (next == b';' || self.words.is_first(at + 1));
        let marked = matches!(next, b':' | b'?' | b'!') || (self.script && (next == b'=' || private));
        if after && marked && self.scope_kind() == ScopeKind::Type && !self.words.is_pair(at + 1, "::") {
            self.add(at, SymbolKind::Member, self.scope());
        }
    }

    /// Whether a member of a class or an interface of JavaScript may start with the keyword at `at`.
    fn leads_member(&self, at: usize) -> bool {
        let before = at.wrapping_sub(1);
        match self.mark(before) {
            b'{' | b'}' | b';' | b'*' => true,
            // `@A() delete() {`
            b')' if !self.words.is_first(at) => {
                let open = self.words.partner(before).unwrap_or(0);
                open > 0 && self.words.kind(open - 1) == Some(Kind::Annotation)
            }
            _ if self.words.is_first(at) => self.starts_statement(at),
            _ => {
                let is_mark = matches!(
                    self.keyword(before),
                    "abstract" | "async" | "get" | "override" | "private" | "protected" | "public" | "set" | "static"
                );
                is_mark || self.words.kind(before) == Some(Kind::Annotation)
            }
        }
    }

    /// Whether the scope is the body of a class or an interface, and not that of `type A = {`.
    fn is_in_class(&self) -> bool {
        // It starts at the name, or at `class` where there is none.
        let at = self.words.at(self.scopes[self.scope() as usize].start as usize);
        [at, at.wrapping_sub(1)].iter().any(|&at| matches!(self.keyword(at), "class" | "interface"))
    }

    /// Reads the keyword at `at` as the name of a method, as in `delete(id) {`, and says whether it is one.
    fn word_member(&mut self, at: usize) -> bool {
        let open = self.after_angles(at + 1 + usize::from(self.mark(at + 1) == b'?'));
        // `new (a: B): C` in an interface says how an object is made, and `async function (a) {` is a value.
        let is_value = self.is(at, "function") && self.is(at - 1, "async");
        // `static "a"() {`
        let has_text = self.words.follows_literal(at + 1);
        if self.mark(open) != b'(' || has_text || is_value || self.is(at, "new") {
            return false;
        }
        // Behind `type A = B` without a mark at its end, code may look like members.
        let close = self.words.partner(open).unwrap_or(open);
        if self.mark(close + 1) != b':' && !self.is_in_class() {
            return false;
        }
        self.add_range(self.words.start(at)..self.words.end(at), SymbolKind::Function, self.scope());
        self.start_pending(self.words.start(at), ScopeKind::Function);
        self.parameters(open);
        true
    }

    /// `name: value` and `name(...) {` in an object written out. A name by itself is a use of a variable.
    fn object_member(&mut self, at: usize) {
        let starts = matches!(self.mark_before(at), b'{' | b',' | b'*')
            || (at > 0 && matches!(self.keyword(at - 1), "async" | "get" | "set"));
        if !starts {
            return;
        }
        if self.mark(at + 1) == b':' {
            self.add(at, SymbolKind::Member, self.scope());
        } else if self.mark(at + 1) == b'('
            // `<A b={f(x)}>` calls.
            && self.words.partner(at + 1).is_some_and(|end| matches!(self.mark(end + 1), b'{' | b':'))
        {
            self.add_owner(at, SymbolKind::Function, ScopeKind::Function);
            self.parameters(at + 1);
        }
    }

    /// Python: `name = value`, `a, b = value`, `name: Type`, `name := value`, `self.name = value`, `as name`.
    fn assignment(&mut self, at: usize) {
        let next = self.mark(at + 1);
        if self.elixir && self.words.is_first(at) && self.words.text(at).starts_with('@') {
            if self.is_attribute_set(at) {
                self.add_value(at);
            }
            return;
        }
        let matches = self.elixir && self.words.is_pair(at + 1, "=~");
        let assigns = self.brackets == 0 && next == b'=' && !self.words.is_pair(at + 1, "==") && !matches;
        // `name: value` in Elixir is an option of the call above.
        let noted = self.brackets == 0 && next == b':' && !self.elixir;
        if self.words.is_pair(at + 1, ":=") || (self.words.is_first(at) && (assigns || noted)) {
            self.add_value(at);
        } else if self.words.is_first(at) && self.brackets == 0 && next == b',' {
            self.targets(at);
        } else if (assigns || noted) && at > 1 && self.mark(at - 1) == b'.' && self.words.is_first(at - 2) {
            if self.is(at - 2, "self") {
                let is_type = |o: &&Open| self.scopes[o.scope as usize].kind == ScopeKind::Type;
                let scope = self.open.iter().rev().find(is_type).map_or_else(|| self.scope(), |o| o.scope);
                self.add(at, SymbolKind::Member, scope);
            }
        } else if at > 0 && self.keyword(at - 1) == "as" {
            self.add_value(at);
        }
    }

    /// `a, *b = f()`
    fn targets(&mut self, from: usize) {
        let mut end = from;
        while self.mark(end) != b'=' {
            let part = self.is_name(end) || matches!(self.mark(end), b',' | b'*' | b'.' | b'(' | b')' | b'[');
            if !part || (end > from && self.words.is_first(end)) {
                return;
            }
            if self.mark(end) == b'[' {
                end = self.words.partner(end).unwrap_or(end);
            }
            end += 1;
        }
        if self.words.is_pair(end, "==") {
            return;
        }
        let mut at = from;
        while at < end {
            if self.mark(at) == b'[' {
                at = self.words.partner(at).unwrap_or(at);
            } else if self.is_name(at)
                && self.mark_before(at) != b'.'
                && matches!(self.mark(at + 1), b',' | b')' | b'=')
                && !self.is(at, "_")
            {
                self.add_value(at);
            }
            at += 1;
        }
    }
}

/// Words of C# before a value that would read as a type.
const QUERY: [&str; 10] = ["and", "ascending", "by", "descending", "equals", "not", "on", "or", "orderby", "select"];

/// What the word before a name declares, in a language where it is a keyword.
fn declares(word: &str) -> Option<SymbolKind> {
    Some(match word {
        "class" | "interface" | "enum" | "struct" | "trait" | "record" | "object" | "union" | "protocol" | "actor"
        | "type" | "typealias" | "concept" | "sigil" | "Σ" | "ᛈ" | "aspect" | "Θ" | "mixin" | "message" | "service"
        | "oneof" | "defprotocol" => SymbolKind::Type,
        "fun" | "func" | "fn" | "def" | "function" | "rite" | "sub" | "filter" | "rpc" | "defp" | "defmacro"
        | "defmacrop" | "defguard" | "defguardp" | "defdelegate" => SymbolKind::Function,
        "val" | "var" | "let" | "const" | "local" | "static" | "for" | "≔" | "◆" | "∀" | "each" => {
            SymbolKind::Variable
        }
        "namespace" | "module" | "mod" | "scroll" | "defmodule" => SymbolKind::Module,
        _ => return None,
    })
}
