//! Finds what a name without a dot is declared as in the function around it: a variable, a parameter, a function.

use super::Work;
use super::read::{
    Body, Function, bare, before_angles, behind, behind_angles, behind_annotation, behind_marks, goes_on,
    is_annotation, is_keyword, is_word, may_declare, next_part, opens, path_start, type_at,
};
use super::record::Tongue;
use crate::navigation::SymbolKind;
use crate::navigation::words::Words;
use crate::syntax::Kind;
use std::cell::Cell;

/// How many words a list of parameters of a lambda may have.
const MAX_PARAMS: usize = 100;
/// How many heads of loops may be in each other, which only broken code has.
const MAX_HEADS: usize = 8;

/// Where the type of a name comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// It is written at a word.
    Written(usize),
    /// An array of the type that is written at a word: `Foo a[]`.
    Array(usize),
    /// It is that of the value that starts at a word.
    Value(usize),
    Unknown,
    /// Whether the name is declared there, and for the place asked about, is not known either.
    Unsure,
}

/// What stands between a place and what may declare a name for it.
#[derive(Clone, Copy, Default)]
struct Passed {
    /// The end of a statement.
    end: bool,
    /// `||`, `?` or `:`, behind which what a pattern declares is not known any more.
    split: bool,
    /// The label of a `switch`.
    case: bool,
}

/// What a function declares.
#[derive(Clone, Copy, Debug)]
pub(super) struct Local {
    pub(super) word: usize,
    pub(super) kind: SymbolKind,
    pub(super) source: Source,
}

/// What may have members that are known without a dot in Kotlin and Groovy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Implicit {
    /// The lambda that opens at a word.
    Lambda(usize),
    /// A function that extends the type at a word.
    Extension(usize),
    /// `context(Foo)` before a function.
    Context,
}

pub(super) struct Scopes<'a> {
    pub(super) w: &'a Words,
    pub(super) tongue: Tongue,
    pub(super) bodies: &'a [Body],
    pub(super) parents: &'a [usize],
    pub(super) functions: &'a [Function],
    /// The word behind the text that a name is asked about in, which belongs to what is before that word.
    pub(super) behind_text: Cell<usize>,
    pub(super) brackets: &'a Brackets,
    /// How many heads of loops are looked into, each in the one before it.
    pub(super) heads: Cell<usize>,
    pub(super) work: &'a Work<'a>,
}

/// The brackets that have a partner, in order, each with the place in this list of the one around it.
#[derive(Default)]
pub(super) struct Brackets(Vec<(u32, u32)>);

impl Brackets {
    pub(super) fn of(w: &Words) -> Self {
        let (mut all, mut around) = (Vec::new(), u32::MAX);
        for at in (0..w.len()).filter(|&at| opens(w.mark(at))) {
            let Some(close) = w.partner(at).filter(|&close| close > at) else { continue };
            around = Self::open_at(&all, w, around, at);
            // One that closes behind the bracket around it does so by mistake.
            all.push((at as u32, around));
            around = if close > at + 1 { all.len() as u32 - 1 } else { around };
        }
        Self(all)
    }

    /// The first of a bracket and those around it that is still open at a word.
    fn open_at(all: &[(u32, u32)], w: &Words, mut at: u32, word: usize) -> u32 {
        while let Some(&(open, around)) = all.get(at as usize) {
            if w.partner(open as usize).is_some_and(|close| close >= word) {
                break;
            }
            at = around;
        }
        at
    }

    fn around(&self, w: &Words, word: usize) -> impl Iterator<Item = usize> {
        let last = self.0.partition_point(|bracket| (bracket.0 as usize) < word).wrapping_sub(1);
        let mut next = Self::open_at(&self.0, w, last as u32, word);
        std::iter::from_fn(move || {
            let &(open, around) = self.0.get(next as usize)?;
            next = Self::open_at(&self.0, w, around, word);
            Some(open as usize)
        })
    }
}

pub(super) const NONE: usize = usize::MAX;

/// Whether `context(Foo)` or `context(foo: Foo)` stands before a declaration of Kotlin, among its modifiers.
pub(super) fn has_context(w: &Words, declaration: usize) -> bool {
    let mut at = declaration;
    for _ in 0..MAX_PARAMS {
        let Some(last) = at.checked_sub(1) else { break };
        let open = w.partner(last).filter(|&open| w.mark(last) == b')' && open < last);
        at = open.map_or(last, |open| open.saturating_sub(1));
        let kind = w.kind(at);
        // `val a = context(b)` calls a function.
        let is_called = !w.is_first(at) && matches!(w.mark(at.wrapping_sub(1)), b'=' | b'.');
        if open.is_some() && w.is(at, "context") && !is_called {
            return true;
        }
        if kind != Some(Kind::Annotation) && (open.is_some() || kind != Some(Kind::Keyword)) {
            break;
        }
    }
    false
}

impl Scopes<'_> {
    /// The innermost body of a type around a word, by its place in the list; [`NONE`] outside of all.
    pub(super) fn body_around(&self, at: usize) -> usize {
        // A text may be the last there is in a body.
        let end = if at == self.behind_text.get() { at.saturating_sub(1) } else { at };
        let mut body = self.bodies.partition_point(|b| b.open < at).wrapping_sub(1);
        while body != NONE && self.bodies[body].close <= end && self.work.spend(1) {
            body = self.parents[body];
        }
        body
    }

    /// The body whose head a word stands in.
    pub(super) fn head_around(&self, at: usize) -> Option<usize> {
        let next = self.bodies.partition_point(|b| b.open < at);
        self.bodies.get(next).filter(|body| body.head <= at).map(|_| next)
    }

    /// The brackets that are open at a word, from the innermost to the one at `floor`, which is not among them.
    fn brackets(&self, at: usize, floor: usize) -> impl Iterator<Item = usize> {
        self.brackets.around(self.w, at).take_while(move |&open| (floor == NONE || open > floor) && self.work.spend(2))
    }

    /// The bracket that a word stands in.
    pub(super) fn bracket_around(&self, at: usize) -> Option<usize> {
        self.brackets(at, NONE).next()
    }

    /// The word before the brackets in which a word stands.
    pub(super) fn before_brackets(&self, at: usize) -> Option<usize> {
        self.bracket_around(at)?.checked_sub(1)
    }

    /// What is declared at a word that only what comes behind it knows, or something before it.
    pub(super) fn declared_at(&self, at: usize) -> Option<Local> {
        let w = self.w;
        let name = bare(w.text(at));
        let sees = |from: usize| self.find(name, from, &mut Vec::new()).filter(|local| local.word == at);
        let of_class = self.head_around(at).filter(|_| self.tongue == Tongue::Kotlin && w.mark(at + 1) == b':');
        let of_class = of_class.and_then(|body| self.constructed(name, body));
        let found = of_class.filter(|local| local.word == at).or_else(|| sees(at + 1));
        if found.is_some_and(|found| found.source != Source::Unsure) {
            return found;
        }
        // `(a, b) -> c`, `val (a, b) = c`, `for (Foo a : b)`
        let mut i = at + 1;
        for _ in 0..MAX_PARAMS {
            match w.mark(i) {
                b';' | b'{' | b'}' | 0
                    if !is_word(w, i) && !is_annotation(w, i) && !matches!(w.text(i), "in" | "this" | "super") =>
                {
                    break;
                }
                b'-' if w.is_pair(i, "->") => return sees(i + 2).or(found),
                b')' if w.is_pair(i + 1, "->") => return sees(i + 3).or(found),
                b')' => match sees(i + 1) {
                    // `for ((a, b) in c)`
                    None if w.mark(at.wrapping_sub(1)) != b'.' => i += 1,
                    seen => return seen.or(found),
                },
                b'(' | b'[' => i = behind(w, i),
                _ => i += 1,
            }
        }
        found
    }

    /// Looks for the nearest declaration of `name` before a word, up to the start of the member it is in. An empty name
    /// is found nowhere. Puts what is passed on the way into `implicit`.
    pub(super) fn find(&self, name: &str, from: usize, implicit: &mut Vec<Implicit>) -> Option<Local> {
        let w = self.w;
        if !self.work.spend(1) {
            return None;
        }
        let body = self.body_around(from.min(w.len().saturating_sub(1)));
        let floor = if body == NONE { NONE } else { self.bodies[body].open };
        let (mut at, mut in_function) = (from, false);
        for open in self.brackets(from, floor) {
            let is_list = self.is_list(open);
            if let Some(found) = self.level(name, open, at, is_list, false, implicit, &mut in_function) {
                return Some(found);
            }
            if let Some(found) = self.header(name, open, implicit, &mut at, &mut in_function) {
                return Some(found);
            }
        }
        // A method of a script does not know the variables of the script.
        if in_function && (self.tongue == Tongue::Kotlin || (self.tongue == Tongue::Groovy && floor == NONE)) {
            return None;
        }
        let start = if floor == NONE { 0 } else { floor + 1 };
        let in_script = floor == NONE && self.tongue == Tongue::Groovy;
        if let Some(found) = self.level(name, start.wrapping_sub(1), at, true, !in_script, implicit, &mut in_function) {
            return Some(found);
        }
        if body != NONE && self.tongue == Tongue::Kotlin && !in_function {
            return self.constructed(name, body);
        }
        None
    }

    /// Notes whose members a function knows without a dot.
    fn pass(&self, function: &Function, implicit: &mut Vec<Implicit>) {
        implicit.extend(function.receiver.map(Implicit::Extension));
        if has_context(self.w, function.keyword) {
            implicit.push(Implicit::Context);
        }
    }

    /// The function with a word such as `fun` at `keyword`.
    fn function_at(&self, keyword: usize) -> Option<&Function> {
        let at = self.functions.partition_point(|f| f.keyword < keyword);
        self.functions.get(at).filter(|f| f.keyword == keyword)
    }

    /// The function that has something at `open`, which is behind its name.
    fn function_with(&self, open: usize, is_it: impl Fn(&&Function) -> bool) -> Option<&Function> {
        let end = self.functions.partition_point(|f| f.keyword < open);
        self.functions[..end].iter().rev().take(MAX_PARAMS).filter(|_| self.work.look(1)).find(is_it)
    }

    /// Whether names behind commas may be declared right in the bracket at `open`.
    fn is_list(&self, open: usize) -> bool {
        self.w.mark(open) != b'(' || (open > 0 && matches!(self.w.text(open - 1), "for" | "try"))
    }

    /// Whether a word is one of Kotlin that declares something.
    fn declares(&self, at: usize, is_member: bool) -> bool {
        let w = self.w;
        is_keyword(w, at)
            && matches!(w.text(at), "fun" | "val" | "var" | "init" | "constructor" | "object" | "class")
            && (is_member || !w.is(at, "object"))
    }

    /// Looks through the words right in a bracket at `open` that stand before `at`.
    #[allow(clippy::too_many_arguments)]
    fn level(
        &self,
        name: &str,
        open: usize,
        at: usize,
        is_list: bool,
        is_member: bool,
        implicit: &mut Vec<Implicit>,
        in_function: &mut bool,
    ) -> Option<Local> {
        let (w, tongue) = (self.w, self.tongue);
        let floor = open.wrapping_add(1);
        // `${a}` may be first in a line of a text that began before.
        let is_in_text = |at: usize| w.mark(at) == b'$' && !w.slice(w.line_start(at)..w.start(at)).contains('"');
        let starts = |at: usize| {
            w.is_first(at)
                && !goes_on(w, at)
                && !(at > 0 && w.kind(at - 1) == Some(Kind::Annotation))
                && !is_in_text(at)
        };
        // Whether a lambda whose arrow comes next is one that `at` is in, and whether the statement of `at` is left.
        let is_start = at < w.len() && starts(at) && at != self.behind_text.get();
        let (mut has_arrow, mut is_left) = (tongue == Tongue::Java || !is_start, tongue != Tongue::Java && is_start);
        let mut passed = Passed::default();
        // Whether `at` is in what reads or writes a property.
        let accesses = |at: usize| {
            let follows = |at: usize| is_word(w, at) || matches!(w.mark(at), b'?' | b'>' | b';');
            let is_due = |at: usize| matches!(w.mark(behind(w, at + 1)), b'{' | b':' | b'=');
            is_member
                && tongue == Tongue::Kotlin
                && matches!(w.text(at), "get" | "set")
                && w.mark(at + 1) == b'('
                && (w.is_first(at) || (at > 0 && follows(at - 1) && is_due(at)))
        };
        let mut is_accessor = accesses(at);
        let mut i = at;
        while i > floor && self.work.look(1) {
            i -= 1;
            if accesses(i) {
                // `set(value) = put(value)`
                if !is_accessor
                    && w.is(i, "set")
                    && at >= behind(w, i + 1)
                    && let Some(found) = self.parameters(name, i + 1)
                {
                    return Some(found);
                }
                is_accessor = true;
            }
            match w.mark(i) {
                b')' | b']' | b'}' => {
                    let start = w.partner(i).filter(|&start| start < i).unwrap_or(i);
                    if w.mark(i) == b')' {
                        if let Some(found) = self.closed(name, start, i, Passed { end: is_left, ..passed }) {
                            return Some(found);
                        }
                    } else if w.mark(i) == b'}' && tongue != Tongue::Kotlin {
                        if is_member {
                            return None;
                        }
                        is_left = true;
                    }
                    i = start;
                }
                b';' if is_member && tongue != Tongue::Kotlin => return None,
                b';' => (has_arrow, is_left) = (false, true),
                b',' => has_arrow = false,
                b'?' | b':' => passed.split = true,
                b'|' if w.is_pair(i, "||") => passed.split = true,
                _ if tongue == Tongue::Java && w.kind(i) == Some(Kind::Keyword) => match w.text(i) {
                    "case" | "default" => (has_arrow, passed.case) = (false, true),
                    "else" => is_left = true,
                    _ => {}
                },
                b'>' if has_arrow && tongue != Tongue::Kotlin && i > floor && w.is_pair(i - 1, "->") => {
                    if let Some(found) = self.arrow(name, floor, i - 1) {
                        return Some(found);
                    }
                    i -= 1;
                }
                _ if tongue == Tongue::Kotlin && self.declares(i, is_member) => {
                    if w.is(i, "class")
                        && !is_left
                        && let Some(found) = self.constructor(i, at).and_then(|open| self.parameters(name, open))
                    {
                        return Some(found);
                    }
                    if let Some(function) = self.function_at(i) {
                        if (is_member || !is_left) && at > function.params {
                            *in_function = true;
                            if let Some(found) = self.parameter(name, function) {
                                return Some(found);
                            }
                            self.pass(function, implicit);
                        }
                        let own = function.params - 1;
                        if !is_member && own > i && bare(w.text(own)) == name {
                            let gives = behind(w, function.params);
                            let source = match w.mark(gives) {
                                b':' => Source::Written(gives + 1),
                                b'=' => Source::Value(gives + 1),
                                _ => Source::Unknown,
                            };
                            return Some(Local { word: own, kind: SymbolKind::Function, source });
                        }
                    }
                    if is_member {
                        *in_function |= is_accessor;
                        return None;
                    }
                }
                _ if !is_member && !name.is_empty() && is_word(w, i) && bare(w.text(i)) == name => {
                    let source = match tongue {
                        // `val a = a.b()` reads another one.
                        Tongue::Kotlin if !is_left && at > i + 1 => None,
                        Tongue::Kotlin => self.kotlin_variable(i),
                        _ => self.typed(i, floor, is_list, Passed { end: is_left, ..passed }),
                    };
                    if let Some(source) = source {
                        return Some(Local { word: i, kind: SymbolKind::Variable, source });
                    }
                }
                _ => {}
            }
            if starts(i) {
                is_left |= tongue != Tongue::Java;
                has_arrow &= tongue == Tongue::Java;
            }
        }
        None
    }

    /// Looks into a bracket that is closed before the place asked about.
    fn closed(&self, name: &str, open: usize, close: usize, passed: Passed) -> Option<Local> {
        let w = self.w;
        if name.is_empty() || open == close {
            return None;
        }
        let word = open.wrapping_sub(1);
        let leads = if open == 0 { "" } else { w.text(word) };
        if self.tongue == Tongue::Kotlin && matches!(leads, "val" | "var") || (leads == "def") {
            // `val (a, b) = c`
            return self.named(name, open, close, SymbolKind::Variable);
        }
        if matches!(leads, "for" | "catch" | "try") {
            return if passed.end { None } else { self.heads(name, open, close) };
        }
        if self.tongue == Tongue::Kotlin { None } else { self.bound(name, open, close, passed) }
    }

    /// What a pattern in closed brackets declares: `if (a instanceof Foo foo)`, `case Point(int x, int y)`.
    fn bound(&self, name: &str, open: usize, close: usize, passed: Passed) -> Option<Local> {
        let (w, floor) = (self.w, open + 1);
        let (mut found, mut is_split, mut has_not, mut i) = (None, false, false, floor);
        while i < close && self.work.look(1) {
            match w.mark(i) {
                b'{' => {
                    i = behind(w, i);
                    continue;
                }
                b'!' if w.mark(i + 1) != b'=' => has_not = true,
                b'?' => is_split = true,
                b'|' if w.is_pair(i, "||") => is_split = true,
                _ if found.is_none() && is_word(w, i) && w.is(i, name) && self.work.spend(14) => {
                    found = self.type_before(i, floor).filter(|&start| self.is_pattern(start)).map(|start| (i, start));
                }
                _ => {}
            }
            i += 1;
        }
        let (word, start) = found?;
        let source = if w.is(start, "var") { Source::Unknown } else { Source::Written(start) };
        let is_label = open > 0 && is_word(w, open - 1) && w.is(path_start(w, open - 1).wrapping_sub(1), "case");
        let is_plain = open > 0 && matches!(w.text(open - 1), "if" | "while") && !is_split && !has_not;
        let source = match passed {
            Passed { case, .. } if is_label => (!case).then_some(source),
            // Only what is not so is known behind a statement.
            Passed { end: true, .. } => has_not.then_some(Source::Unsure),
            _ => Some(if is_plain { source } else { Source::Unsure }),
        };
        source.map(|source| Local { word, kind: SymbolKind::Variable, source })
    }

    /// Whether a type in brackets belongs to a pattern.
    fn is_pattern(&self, start: usize) -> bool {
        let (w, before) = (self.w, start.wrapping_sub(1));
        let before = if w.is(before, "final") { before.wrapping_sub(1) } else { before };
        matches!(w.text(before), "instanceof" | "case")
            || (self.tongue == Tongue::Java
                && matches!(w.mark(before), b'(' | b',')
                && self.bracket_around(start).is_some_and(|open| open > 0 && is_word(w, open - 1)))
    }

    /// A name that stands by itself in a list.
    fn named(&self, name: &str, open: usize, close: usize, kind: SymbolKind) -> Option<Local> {
        let is_it = |&i: &usize| self.work.look(1) && bare(self.w.text(i)) == name && is_word(self.w, i);
        let word = if self.tongue == Tongue::Kotlin {
            // Behind a colon stands a type.
            let mut part = open + 1;
            loop {
                if part >= close {
                    return None;
                }
                let next = if self.w.mark(part) == b'(' { part + 1 } else { next_part(self.w, part, close) };
                let end = (part..next).find(|&at| self.w.mark(at) == b':').unwrap_or(next);
                if let Some(word) = (part..end).find(is_it) {
                    break word;
                }
                part = next;
            }
        } else {
            // `def (Foo a, b) = c`
            let mut part = open + 1;
            loop {
                if part >= close {
                    return None;
                }
                let next = next_part(self.w, part, close);
                let last = if next == close { close - 1 } else { next - 2 };
                if is_it(&last) {
                    break last;
                }
                part = next;
            }
        };
        let is_typed = self.tongue == Tongue::Kotlin && self.w.mark(word + 1) == b':';
        Some(Local { word, kind, source: if is_typed { Source::Written(word + 2) } else { Source::Unknown } })
    }

    /// What the head of a loop, a `catch` or a `try` declares.
    fn heads(&self, name: &str, open: usize, close: usize) -> Option<Local> {
        let w = self.w;
        if self.tongue == Tongue::Kotlin {
            // `for (a in b)`, `catch (e: Foo)`, `when (val a = b)`
            if w.is(open.wrapping_sub(1), "when") && !w.is(open + 1, "val") {
                return None;
            }
            let end = (open + 1..close).find(|&i| w.is(i, "in") || w.mark(i) == b'=').unwrap_or(close);
            let mut found = self.named(name, open, end, SymbolKind::Variable)?;
            if w.mark(found.word + 1) == b'=' && w.is(found.word.wrapping_sub(1), "val") {
                found.source = Source::Value(found.word + 2);
            }
            return Some(found);
        }
        if self.heads.get() == MAX_HEADS {
            self.work.give_up();
            return None;
        }
        self.heads.set(self.heads.get() + 1);
        let found = self.level(name, open, close, true, false, &mut Vec::new(), &mut false);
        self.heads.set(self.heads.get() - 1);
        found
    }

    /// The parameters of a lambda whose arrow is at `arrow`.
    fn arrow(&self, name: &str, floor: usize, arrow: usize) -> Option<Local> {
        let w = self.w;
        let last = arrow.checked_sub(1).filter(|&last| last >= floor)?;
        let first = if w.mark(last) == b')' { w.partner(last).filter(|&open| open < last)? } else { last };
        let before = first.checked_sub(1).filter(|&before| before >= floor);
        let leads = before.map_or("", |before| w.text(before));
        let is_lambda = matches!(leads, "" | "(" | "," | "=" | "?" | ":" | ")" | "return")
            || w.is_pair(first.wrapping_sub(2), "->");
        if !is_lambda || self.is_label(floor, first) {
            return None;
        }
        if first < last {
            return self.list(name, first, last);
        }
        let is_it = is_word(w, last) && w.is(last, name);
        is_it.then_some(Local { word: last, kind: SymbolKind::Parameter, source: Source::Unknown })
    }

    /// Whether the arrow behind the word at `last` ends a label: `case FOO, BAR ->`, `case Foo a when a.b() == BAR ->`.
    fn is_label(&self, floor: usize, last: usize) -> bool {
        let (w, mut i, mut colons) = (self.w, last, 0_usize);
        while i > floor && self.work.look(1) {
            i -= 1;
            match w.mark(i) {
                b')' | b']' | b'}' => i = w.partner(i).filter(|&open| open < i).unwrap_or(i),
                b';' => return false,
                b':' => colons += 1,
                b'?' if !matches!(w.mark(i.wrapping_sub(1)), b'<' | b',') => colons = colons.saturating_sub(1),
                b'>' if i > floor && w.is_pair(i - 1, "->") => return false,
                _ if w.is(i, "case") && w.kind(i) == Some(Kind::Keyword) => return colons == 0,
                _ => {}
            }
        }
        false
    }

    /// The parameters in the brackets at `open`, of Java or Groovy.
    fn list(&self, name: &str, open: usize, close: usize) -> Option<Local> {
        let w = self.w;
        let mut i = open + 1;
        while i < close && self.work.spend(1) {
            let from = behind_marks(w, i);
            let next = next_part(w, i, close);
            let end = if next == close { close } else { next - 1 };
            if let Some(t) = type_at(w, from, self.tongue).filter(|_| from < end) {
                // `a` stands by itself, and `Foo a` has its type.
                let (word, source) = if t.next < end && is_word(w, t.next) {
                    (t.next, self.sized(t.next, from))
                } else {
                    (from, Source::Unknown)
                };
                if w.is(word, name) {
                    let source = if matches!(w.text(from), "var" | "def") { Source::Unknown } else { source };
                    return Some(Local { word, kind: SymbolKind::Parameter, source });
                }
            } else if matches!(w.text(from), "var" | "def") && w.is(from + 1, name) {
                return Some(Local { word: from + 1, kind: SymbolKind::Parameter, source: Source::Unknown });
            }
            i = next;
        }
        None
    }

    /// What stands before the open bracket at `open` and declares for what is in it. Moves `at` to before it.
    fn header(
        &self,
        name: &str,
        open: usize,
        implicit: &mut Vec<Implicit>,
        at: &mut usize,
        in_function: &mut bool,
    ) -> Option<Local> {
        let w = self.w;
        *at = open;
        let kotlin = self.tongue == Tongue::Kotlin;
        if w.mark(open) != b'{' {
            // `fun size(a: Foo, b: Bar = a.b())`
            if let Some(function) = self.function_with(open, |f| f.params == open) {
                *in_function = true;
                *at = function.keyword;
                let found = self.parameter(name, function);
                if found.is_none() {
                    self.pass(function, implicit);
                }
                return found;
            }
            // `class Size(a: Foo, b: Bar = a.b())`
            let body = &self.bodies[self.head_around(open).filter(|_| kotlin)?];
            return self
                .constructor(body.head, body.open)
                .filter(|&own| own == open)
                .and_then(|_| self.parameters(name, open));
        }
        if kotlin && let Some(function) = self.function_with(open, |f| f.body == open) {
            // What writes a property goes on with that.
            *in_function = !w.is(function.keyword, "set");
            *at = function.keyword;
            if let Some(found) = self.parameter(name, function) {
                return Some(found);
            }
            self.pass(function, implicit);
            return None;
        }
        let before = open.checked_sub(1)?;
        let group = w.partner(before).filter(|&start| w.mark(before) == b')' && start < before);
        let leads = group.and_then(|start| start.checked_sub(1)).map_or("", |word| w.text(word));
        if matches!(leads, "for" | "catch" | "try" | "if" | "while" | "when" | "switch" | "synchronized") {
            let start = group.unwrap_or(before);
            // The rest is read with what is around it.
            return if matches!(leads, "for" | "catch" | "try" | "when") {
                self.heads(name, start, before)
            } else {
                None
            };
        }
        if !kotlin && let Some(start) = self.declared_before(before) {
            // `void size(Foo a) throws B {`
            *at = start - 1;
            *in_function = true;
            return self.list(name, start, w.partner(start).unwrap_or(start));
        }
        // Those of a property stand right in the body of a type or in none; others are calls with a lambda.
        let is_accessor = matches!(leads, "get" | "set")
            && self.bracket_around(open) == self.bodies.get(self.body_around(open)).map(|body| body.open);
        let is_block =
            matches!(w.text(before), "else" | "try" | "do" | "finally" | "init" | "static" | "when" | ";" | "{")
                || w.is_pair(before.saturating_sub(1), "->")
                || (kotlin && is_accessor);
        if self.tongue == Tongue::Java || is_block {
            return None;
        }
        let found = self.closure(name, open);
        if found.is_none() {
            implicit.push(Implicit::Lambda(open));
        }
        found
    }

    /// The bracket of the parameters of the method whose head ends at a word.
    fn declared_before(&self, last: usize) -> Option<usize> {
        let (w, mut last) = (self.w, last);
        if w.mark(last) != b')' {
            for _ in 0..MAX_PARAMS {
                if last == 0 || !(is_word(w, last) || matches!(w.mark(last), b',' | b'.')) {
                    break;
                }
                last -= 1;
            }
            last = last.checked_sub(1).filter(|_| w.is(last, "throws"))?;
        }
        w.partner(last).filter(|&start| w.mark(last) == b')' && start < last && self.is_declared(start))
    }

    /// Whether the brackets at `open` hold the parameters of a method, by the type or the modifier before its name.
    pub(super) fn is_declared(&self, open: usize) -> bool {
        let w = self.w;
        if self.tongue == Tongue::Groovy && w.follows_literal(open) {
            // `def "a name in quotes"() {`
            return open > 0 && matches!(w.text(open - 1), "def" | "void");
        }
        let Some(before) = open.checked_sub(2) else { return false };
        if self.tongue == Tongue::Groovy && (w.is_first(open - 1) || matches!(w.mark(before), b'{' | b'}' | b';')) {
            // `Size(int a) {` in the class of that name, or a method whose type stands in the line before.
            let body = self.body_around(open);
            if body == NONE || self.bracket_around(open) != Some(self.bodies[body].open) {
                return false;
            }
            let Body { head, open: end, .. } = self.bodies[body];
            let is_it = |&at: &usize| self.work.look(1) && w.is(at, w.text(open - 1)) && is_word(w, at);
            let is_built =
                (head..end).find(|&at| !self.work.look(1) || matches!(w.text(at), "class" | "enum")).map(|at| at + 1);
            if is_built.filter(is_it).is_some() {
                return true;
            }
        }
        is_word(w, open - 1)
            && (matches!(w.mark(before), b'>' | b']')
                || is_word(w, before)
                || matches!(
                    w.text(before),
                    "def" | "public" | "private" | "protected" | "static" | "final" | "synchronized" | "abstract"
                )
                // A constructor.
                || (matches!(w.mark(before), b'{' | b'}' | b';' | b')')
                    && self.tongue == Tongue::Java
                    && matches!(w.text(behind(w, open)), "{" | "throws"))
                || w.kind(before) == Some(Kind::Annotation))
            && !w.follows_literal(open - 1)
    }

    /// The parameters that a lambda in braces names before its arrow.
    fn closure(&self, name: &str, open: usize) -> Option<Local> {
        let w = self.w;
        let mut arrow = open + 1;
        loop {
            if w.is_pair(arrow, "->") {
                break;
            }
            let mark = w.mark(arrow);
            let goes_on =
                is_word(w, arrow) || is_annotation(w, arrow) || matches!(mark, b',' | b':' | b'.' | b'?' | b'=');
            arrow = match mark {
                b'(' | b'[' => behind(w, arrow),
                b'<' => behind_angles(w, arrow).unwrap_or(arrow + MAX_PARAMS),
                _ if goes_on || matches!(w.text(arrow), "final" | "def") => arrow + 1,
                _ => arrow + MAX_PARAMS,
            };
            if arrow >= (open + MAX_PARAMS).min(w.len()) {
                // One without a name.
                let is_it = name == "it";
                return is_it.then_some(Local { word: open, kind: SymbolKind::Parameter, source: Source::Unknown });
            }
        }
        if self.tongue != Tongue::Kotlin {
            return self.list(name, open, arrow);
        }
        let mut i = open + 1;
        while i < arrow {
            let next = next_part(w, i, arrow);
            if w.mark(i) == b'(' {
                if let Some(found) = self.named(name, i, behind(w, i) - 1, SymbolKind::Parameter) {
                    return Some(found);
                }
            } else if bare(w.text(i)) == name {
                let source = if w.mark(i + 1) == b':' { Source::Written(i + 2) } else { Source::Unknown };
                return Some(Local { word: i, kind: SymbolKind::Parameter, source });
            }
            i = next;
        }
        None
    }

    /// A parameter of a function of Kotlin.
    fn parameter(&self, name: &str, function: &Function) -> Option<Local> {
        self.parameters(name, function.params)
    }

    fn parameters(&self, name: &str, open: usize) -> Option<Local> {
        let w = self.w;
        let close = behind(w, open) - 1;
        let mut i = open + 1;
        while i < close && !name.is_empty() && self.work.spend(1) {
            let mut word = i;
            while word < close && !is_word(w, word) && w.mark(word) != b',' {
                word = if is_annotation(w, word) { behind_annotation(w, word) } else { word + 1 };
            }
            if word < close && bare(w.text(word)) == name {
                // Several values may come as one.
                let is_typed = w.mark(word + 1) == b':' && !(i..word).any(|i| w.is(i, "vararg"));
                let source = if is_typed { Source::Written(word + 2) } else { Source::Unknown };
                return Some(Local { word, kind: SymbolKind::Parameter, source });
            }
            i = next_part(w, i, close);
        }
        None
    }

    /// Whether a type of Kotlin that is declared in another one knows the object of that.
    pub(super) fn is_inner(&self, body: usize) -> bool {
        let Body { head, open, .. } = self.bodies[body];
        let mut i = head;
        while i < open && !matches!(self.w.text(i), "class" | "object" | "interface") && self.work.look(1) {
            if self.w.is(i, "inner") {
                return true;
            }
            i = if is_annotation(self.w, i) { behind_annotation(self.w, i) } else { i + 1 };
        }
        false
    }

    /// A parameter of the constructor in the head of a class.
    fn constructed(&self, name: &str, body: usize) -> Option<Local> {
        let Body { head, open, .. } = self.bodies[body];
        self.parameters(name, self.constructor(head, open)?)
    }

    /// The bracket of the parameters in the head of a class.
    fn constructor(&self, head: usize, end: usize) -> Option<usize> {
        let mut i = head;
        while i < end {
            let is_head = is_word(self.w, i.wrapping_sub(1))
                || self.w.is(i.wrapping_sub(1), "constructor")
                || self.w.mark(i.wrapping_sub(1)) == b'>';
            match self.w.mark(i) {
                b'(' if is_head => return Some(i),
                // What it inherits from is built behind the colon.
                b':' => return None,
                b'(' => i = behind(self.w, i),
                b'<' => i = behind_angles(self.w, i).unwrap_or(i + 1),
                _ if is_annotation(self.w, i) => i = behind_annotation(self.w, i),
                _ => i += 1,
            }
        }
        None
    }

    /// The type of a variable of Kotlin, when a word declares one.
    fn kotlin_variable(&self, at: usize) -> Option<Source> {
        let w = self.w;
        if at == 0 || !matches!(w.text(at - 1), "val" | "var") || w.kind(at - 1) != Some(Kind::Keyword) {
            return None;
        }
        Some(match w.mark(at + 1) {
            b':' => Source::Written(at + 2),
            b'=' => Source::Value(at + 2),
            _ => Source::Unknown,
        })
    }

    /// The type of a variable of Java or Groovy, when a word declares one: `Foo a = b`, `var a`, `int a, b;`
    fn typed(&self, at: usize, floor: usize, is_list: bool, passed: Passed) -> Option<Source> {
        let (w, groovy, next) = (self.w, self.tongue == Tongue::Groovy, at + 1);
        if groovy && at == floor && at > 1 && matches!(w.text(at - 2), "for" | "catch") {
            // `for (a in b)`, but `for (Foo a in b)`
            let is_it = w.is(next, "in") || w.mark(next) == b')' || (w.mark(next) == b':' && !w.is_pair(next, "::"));
            return is_it.then_some(Source::Unknown);
        }
        let before = at.checked_sub(1).filter(|&before| before >= floor && !w.follows_literal(at))?;
        if w.mark(before) == b',' {
            let ends = matches!(w.mark(next), b'=' | b',' | b';' | b'[' | b':' | b')' | b'}')
                || w.is_first(next)
                || w.is(next, "in");
            return if is_list && ends { self.listed(before, floor) } else { None };
        }
        let start = self.type_before(at, floor).filter(|_| !(groovy && w.is_first(at)))?;
        let source = match w.text(start) {
            "var" | "def" | "final" if w.mark(next) == b'=' => Source::Value(next + 1),
            "var" | "def" | "final" => Source::Unknown,
            _ => self.sized(at, start),
        };
        let mut lead = start.wrapping_sub(1);
        if start > floor && w.is(lead, "final") {
            lead = lead.wrapping_sub(1);
        }
        let leads = if lead == NONE || lead < floor { "" } else { w.text(lead) };
        match leads {
            "instanceof" => return (!passed.end).then_some(if passed.split { Source::Unsure } else { source }),
            "case" => return (!passed.case).then_some(source),
            // `catch (A | B e)`
            "|" => return (floor > 1 && w.is(floor - 2, "catch")).then_some(Source::Unknown),
            _ => {}
        }
        let is_last = groovy && (w.is_first(next) || w.mark(next) == b'}');
        let ends = match w.mark(next) {
            b'=' => !w.is_pair(next, "=="),
            b':' => !w.is_pair(next, "::"),
            // `int a[]`, but `final Foo[] a`
            b'[' => w.mark(next + 1) == b']' && !(is_word(w, next + 2) && !w.is_first(next + 2)),
            b';' | b',' | b')' => true,
            _ => is_last || next == w.len() || w.is(next, "in"),
        };
        // `(A a, B b)` holds parameters, but `(a < b, c > d)` may be two values.
        let has_params = || floor > 0 && (self.is_declared(floor - 1) || w.is_pair(behind(w, floor - 1), "->"));
        let is_start = matches!(leads, ";" | "{" | "}" | ":")
            || (matches!(leads, "" | ",") && (is_list || w.mark(before) != b'>' || has_params()))
            || w.kind(lead) == Some(Kind::Annotation)
            || w.is_pair(lead.wrapping_sub(1), "->")
            || (w.mark(lead) == b')' && w.partner(lead).is_some_and(|open| self.is_annotation_at(open)))
            || (groovy && w.is_first(start));
        // In Groovy, `print foo` calls.
        let is_type = !groovy
            || matches!(w.kind(before), Some(Kind::Type | Kind::Constant | Kind::Keyword))
            || matches!(w.mark(before), b'>' | b']' | b'.');
        match (is_type && ends, is_start) {
            (true, true) => Some(source),
            (true, false) => Some(Source::Unsure),
            (false, _) => (is_start && w.mark(next) == b'=' && ends).then_some(Source::Unsure),
        }
    }

    /// The type of a name at a word, which is written before it and may go on behind it.
    fn sized(&self, name: usize, start: usize) -> Source {
        match (self.w.mark(name + 1), self.w.mark(name + 3)) {
            (b'[', b'[') => Source::Unknown,
            (b'[', _) => Source::Array(start),
            _ => Source::Written(start),
        }
    }

    fn is_annotation_at(&self, open: usize) -> bool {
        open > 0 && self.w.kind(open - 1) == Some(Kind::Annotation)
    }

    /// The first word of what stands right before the name at `at` and may be its type.
    fn type_before(&self, at: usize, floor: usize) -> Option<usize> {
        let w = self.w;
        let mut start = at.checked_sub(1).filter(|&start| start >= floor)?;
        if matches!(w.text(start), "var" | "def") || (self.tongue == Tongue::Groovy && w.is(start, "final")) {
            return Some(start);
        }
        while start > floor && w.mark(start) == b']' && w.mark(start - 1) == b'[' {
            start = start.checked_sub(2)?;
        }
        if start > floor + 1 && w.mark(start) == b'.' && w.is_pair(start - 1, "..") {
            start = start.checked_sub(3)?;
        }
        loop {
            if w.mark(start) == b'>' {
                start = before_angles(w, start)?.checked_sub(1)?;
            }
            start = path_start(w, start);
            // `Outer<A>.Inner a`
            if start < 2 || w.mark(start - 1) != b'.' || w.mark(start - 2) != b'>' {
                break;
            }
            start -= 2;
        }
        let is_name = start >= floor && is_word(w, start) && !matches!(w.text(start), "when" | "null");
        (is_name && type_at(w, start, self.tongue).is_some_and(|t| t.next == at)).then_some(start)
    }

    /// The type at the start of the list of declarations that goes on behind the comma at `comma`.
    fn listed(&self, comma: usize, floor: usize) -> Option<Source> {
        let w = self.w;
        let (mut start, mut is_unclear) = (comma, false);
        while start > floor && self.work.look(1) {
            match w.mark(start - 1) {
                _ if self.tongue == Tongue::Groovy && w.is_first(start) && !goes_on(w, start) => break,
                b')' | b']' => start = w.partner(start - 1).filter(|&open| open < start)?,
                b'}' if goes_on(w, start) || w.mark(start) == b',' => start = w.partner(start - 1)?,
                b';' | b'{' | b'}' | b'(' => break,
                b'<' => match behind_angles(w, start - 1) {
                    Some(end) if end > comma => return None,
                    own => (start, is_unclear) = (start - 1, is_unclear || own.is_none()),
                },
                _ => start -= 1,
            }
        }
        while matches!(w.text(start), "case" | "default") && start < comma {
            // `case RED: int size, count;`
            let is_end = |&at: &usize| w.mark(at) == b':' && !w.is_pair(at, "::") && !w.is_pair(at - 1, "::");
            start = (start + 1..comma).filter(|_| self.work.look(1)).find(is_end)? + 1;
        }
        let start = behind_marks(w, start);
        let t = type_at(w, start, self.tongue).filter(|t| t.next < comma)?;
        // In Groovy, `print foo, bar` calls.
        let last = t.next - 1;
        let is_type =
            matches!(w.kind(last), Some(Kind::Type | Kind::Constant | Kind::Keyword)) && !w.text(last).contains('_');
        if self.tongue == Tongue::Groovy && !is_type && !matches!(w.mark(last), b'>' | b']') {
            return None;
        }
        let is_list = is_word(w, t.next)
            && !w.follows_literal(t.next)
            && matches!(w.mark(t.next + 1), b'=' | b',' | b'[')
            && !w.is(start, "when");
        let is_unsure = is_unclear && !may_declare(w, comma + 1);
        is_list.then(|| if is_unsure { Source::Unsure } else { self.sized(comma + 1, start) })
    }
}
