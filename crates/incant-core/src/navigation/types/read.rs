//! Reads the types of a file and what they declare, in one pass over its words that can stop anywhere.

use super::record::{
    ANY_COUNT, Draft, DraftType, Import, Member, MemberKind, SIGNATURE, Spelled, Tongue, TypeKind, Written,
};
use super::scope::has_context;
use crate::navigation::words::Words;
use crate::syntax::Kind;
use crate::text::count_breaks;
use std::borrow::Cow;
use std::ops::Range;

/// How many words a list in angle brackets may have, and how many names a path.
const MAX_ANGLES: usize = 120;
const MAX_PATH: usize = 60;
/// How deep types are in each other.
const MAX_DEPTH: usize = 8;
/// How many words the end of an expression is looked for in.
const MAX_EXPRESSION: usize = 200;
const STRIDE: usize = 1024;
const NONE: usize = usize::MAX;
/// Stands for the type that an argument such as `Foo.class` names.
pub(super) const BY_CLASS: &str = "<class>";

/// What the number for the types of parameters starts with.
const NO_PARAMS: u32 = 0x811C_9DC5;

/// The number for one more parameter, of the type with this last name.
fn with_param(hash: u32, name: &str, arrays: u8) -> u32 {
    let bytes = name.bytes().chain([b',', arrays]);
    bytes.fold(hash, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

/// The first bits are not kept, and 0 has a meaning of its own.
fn kept(hash: u32) -> u32 {
    (hash & SIGNATURE).max(1)
}

/// The number for one parameter of a type that is no array.
pub(super) fn one_param(name: &str) -> u32 {
    kept(with_param(NO_PARAMS, name, 0))
}

/// A type as it stands at a word.
pub(super) struct TypeAt<'w> {
    /// Its path without what is in angle brackets; empty for a type of a function.
    pub(super) path: Cow<'w, str>,
    /// How often it is an array.
    pub(super) arrays: u8,
    /// The word behind it.
    pub(super) next: usize,
}

/// A name without the backticks around it.
pub(super) fn bare(name: &str) -> &str {
    name.strip_prefix('`').and_then(|name| name.strip_suffix('`')).unwrap_or(name)
}

/// Whether a word may be a name, also one that means something elsewhere in a language.
pub(super) fn is_word(w: &Words, at: usize) -> bool {
    matches!(w.kind(at), Some(Kind::Name | Kind::Function | Kind::Type | Kind::Constant | Kind::Property))
}

/// Whether a keyword means what it says, which it does not in `Foo::class`.
pub(super) fn is_keyword(w: &Words, at: usize) -> bool {
    let follows = at > 0 && matches!(w.mark(at - 1), b':' | b'.') && !w.follows_literal(at);
    w.kind(at) == Some(Kind::Keyword) && !follows
}

/// Whether a literal stands before a word in its line.
fn is_behind_literal(w: &Words, at: usize) -> bool {
    w.follows_literal(at) && !w.is_first(at)
}

fn is_dots(w: &Words, at: usize) -> bool {
    w.is_pair(at, "..") && w.is_pair(at + 1, "..")
}

/// Whether a mark opens a bracket; `$` stands for the one of code in a string.
pub(super) fn opens(mark: u8) -> bool {
    matches!(mark, b'(' | b'[' | b'{' | b'$')
}

/// The word behind the bracket that closes the one at `at`; the next one when none does.
pub(super) fn behind(w: &Words, at: usize) -> usize {
    w.partner(at).filter(|&end| end > at).map_or(at + 1, |end| end + 1)
}

/// The word behind `<...>`; nothing when that is no list of types, as in `a < b && c > d`.
pub(super) fn behind_angles(w: &Words, at: usize) -> Option<usize> {
    let (mut depth, mut i) = (0usize, at);
    // Whether a type is due, and whether one before it has limits: `T extends A & B`.
    let (mut is_due, mut has_limits) = (true, false);
    // `class Foo<T : A>`, `fun <T : A> size()`, but not `a ? b < c : d > e`.
    let declares = |before: usize| {
        let word = at.checked_sub(before).map_or("", |word| w.text(word));
        matches!(word, "fun" | "val" | "var" | "class" | "interface" | "typealias")
    };
    while i < (at + MAX_ANGLES).min(w.len()) && (i == at || !w.follows_literal(i)) {
        let before = if i > at { w.mark(i - 1) } else { 0 };
        let opens = matches!(before, b'<' | b',');
        match w.mark(i) {
            b'<' if i == at || !is_due => (depth, is_due) = (depth + 1, true),
            b'>' if before == b'-' && w.touch(i - 1) => is_due = true,
            b'>' if !is_due || before == b'<' || before == b'*' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
                is_due = false;
            }
            b',' if !is_due => (is_due, has_limits) = (true, false),
            b'.' if !is_due && !w.is_pair(i, "..") => is_due = true,
            b'?' if opens || (!is_due && w.touch(i - 1)) => is_due = false,
            b'*' if opens => is_due = false,
            b':' if !is_due && !w.is_pair(i, "::") && (declares(1) || declares(2)) => {
                (is_due, has_limits) = (true, true)
            }
            b'&' if !is_due && !w.is_pair(i, "&&") && (has_limits || w.is(i + 1, "Any")) => is_due = true,
            b'-' if !is_due && w.is_pair(i, "->") => {}
            b'[' if !is_due && w.mark(i + 1) == b']' => i += 1,
            b'(' => {
                // `(A) -> B`, `(A)?`, or what an annotation says.
                let next = behind(w, i);
                let is_type = matches!(w.mark(next), b'-' | b'>' | b',' | b'?' | b'.') && (is_due || before == b'.');
                if !is_type && w.kind(i - 1) != Some(Kind::Annotation) {
                    return None;
                }
                is_due &= !is_type;
                i = next;
                continue;
            }
            _ if w.kind(i) == Some(Kind::Annotation) => {}
            _ if matches!(w.text(i), "extends" | "super") && !is_due => (is_due, has_limits) = (true, true),
            _ if matches!(w.text(i), "in" | "out" | "suspend" | "reified") && is_due => {}
            _ if is_due && is_word(w, i) => is_due = false,
            _ => return None,
        }
        i += 1;
    }
    None
}

/// The word that opens the angle brackets closed at `at`.
pub(super) fn before_angles(w: &Words, at: usize) -> Option<usize> {
    let (mut depth, mut i) = (0usize, at);
    for _ in 0..MAX_ANGLES {
        match w.mark(i) {
            b'>' if i > 0 && w.is_pair(i - 1, "->") => {}
            b'>' => depth += 1,
            b'<' => {
                // It may be the end of an arrow.
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i).filter(|&open| behind_angles(w, open) == Some(at + 1));
                }
            }
            b')' | b']' => i = w.partner(i).filter(|&open| open < i)?,
            b'{' | b'}' | b';' | b'(' | b'[' | b'=' => return None,
            _ => {}
        }
        i = i.checked_sub(1)?;
    }
    None
}

/// The first word of the path that goes on up to the name at `at`: `a` of `a.b.c`.
pub(super) fn path_start(w: &Words, at: usize) -> usize {
    let mut first = at;
    for _ in 0..MAX_PATH {
        if first < 2 || w.mark(first - 1) != b'.' || !is_word(w, first - 2) || w.follows_literal(first - 1) {
            break;
        }
        first -= 2;
    }
    first
}

/// Whether a file of Java imports something of Lombok that makes methods from fields, or has its annotation with the full
/// path. It goes by the words alone, also in code that is broken.
fn uses_lombok(w: &Words) -> bool {
    w.text_so_far().match_indices("lombok").any(|(start, _)| {
        let annotation = start.checked_sub(1).and_then(|start| w.position(start)).filter(|&at| w.is(at, "@lombok"));
        let is_imported = |&at: &usize| w.is(at, "lombok") && at > 0 && w.is(at - 1, "import");
        let Some(at) = annotation.or_else(|| w.position(start).filter(is_imported)) else { return false };
        let name = |at: usize| if w.mark(at - 1) == b'.' { w.text(at) } else { "" };
        match (name(at + 2), name(at + 4)) {
            ("" | "Cleanup" | "Generated" | "NonNull" | "SneakyThrows" | "Synchronized" | "val" | "var", _) => false,
            (package, inner) => inner.is_empty() || package == "experimental",
        }
    })
}

/// The word behind an annotation and what is in its brackets.
pub(super) fn behind_annotation(w: &Words, at: usize) -> usize {
    let mut at = at + 1;
    // `@get:Size`, `@file:[A B]`
    if w.mark(at) == b':' && w.touch(at - 1) && !w.is_pair(at, "::") {
        at += 1;
        if w.mark(at) == b'[' {
            return behind(w, at);
        }
        at += usize::from(is_word(w, at));
    }
    while w.mark(at) == b'.' && is_word(w, at + 1) && w.touch(at) {
        at += 2;
    }
    if w.mark(at) == b'<' && w.touch(at - 1) {
        at = behind_angles(w, at).unwrap_or(at);
    }
    // In Kotlin a blank ends it: `@Inject (a: Foo) -> Bar`.
    if w.mark(at) == b'(' && !(w.is_first(at) || w.around(at).0 == b' ' && w.around(at - 1).1 != b' ') {
        at = behind(w, at);
    }
    at
}

pub(super) fn is_annotation(w: &Words, at: usize) -> bool {
    w.kind(at) == Some(Kind::Annotation) && !w.is(at, "@interface")
}

/// The type at `at`; nothing when none starts there.
pub(super) fn type_at<'w>(w: &'w Words, at: usize, tongue: Tongue) -> Option<TypeAt<'w>> {
    type_in(w, at, tongue, 0)
}

fn type_in<'w>(w: &'w Words, at: usize, tongue: Tongue, depth: usize) -> Option<TypeAt<'w>> {
    if depth > MAX_DEPTH {
        return None;
    }
    let kotlin = tongue == Tongue::Kotlin;
    let mut i = at;
    while is_annotation(w, i) || (kotlin && matches!(w.text(i), "suspend" | "in" | "out")) {
        i = if is_annotation(w, i) { behind_annotation(w, i) } else { i + 1 };
    }
    if kotlin && w.mark(i) == b'(' {
        let mut next = behind(w, i);
        while w.mark(next) == b'?' && w.touch(next - 1) {
            next += 1;
        }
        // `(A, B) -> C`, or a type in brackets.
        if !w.is_pair(next, "->") {
            let inner = type_in(w, i + 1, tongue, depth + 1).filter(|t| t.next + 1 == behind(w, i));
            return Some(TypeAt { path: inner.map_or(Cow::Borrowed(""), |t| t.path), arrays: 0, next });
        }
        return Some(TypeAt { path: Cow::Borrowed(""), arrays: 0, next: behind_result(w, next + 2, tongue, depth) });
    }
    if !is_word(w, i) || is_behind_literal(w, i) {
        return None;
    }
    let (first, mut last, mut whole) = (i, i, None::<String>);
    let mut next = i + 1;
    for _ in 0..MAX_PATH {
        if w.mark(next) == b'<'
            && let Some(end) = behind_angles(w, next)
        {
            next = end;
        }
        if w.mark(next) != b'.' || !is_word(w, next + 1) || w.follows_literal(next) {
            break;
        }
        let plain = next == last + 1 && w.touch(last) && w.touch(next);
        if !plain && whole.is_none() {
            whole = Some(w.slice(w.start(first)..w.end(last)).to_owned());
        }
        if let Some(whole) = &mut whole {
            whole.push('.');
            whole.push_str(w.text(next + 1));
        }
        (last, next) = (next + 1, next + 2);
    }
    let path = whole.map_or_else(|| Cow::Borrowed(w.slice(w.start(first)..w.end(last))), Cow::Owned);
    let path = if path.contains('`') { Cow::Owned(path.replace('`', "")) } else { path };
    let mut arrays = 0_u8;
    if kotlin {
        while w.mark(next) == b'?' && w.touch(next - 1) && !matches!(w.mark(next + 1), b'.' | b':') {
            next += 1;
        }
        // `Foo.() -> Bar`
        if w.mark(next) == b'.' && w.mark(next + 1) == b'(' && w.is_pair(behind(w, next + 1), "->") {
            let end = behind_result(w, behind(w, next + 1) + 2, tongue, depth);
            return Some(TypeAt { path: Cow::Borrowed(""), arrays, next: end });
        }
    } else {
        while is_annotation(w, next) && w.mark(behind_annotation(w, next)) == b'[' {
            next = behind_annotation(w, next);
        }
        while w.mark(next) == b'[' && w.mark(next + 1) == b']' && !w.follows_literal(next + 1) {
            (next, arrays) = (next + 2, arrays.saturating_add(1));
        }
        if is_dots(w, next) {
            (next, arrays) = (next + 3, arrays.saturating_add(1));
        }
    }
    Some(TypeAt { path, arrays, next })
}

/// The word behind what a type of a function gives, which may be such a type again.
fn behind_result(w: &Words, mut at: usize, tongue: Tongue, depth: usize) -> usize {
    while w.mark(at) == b'(' && w.is_pair(behind(w, at), "->") {
        at = behind(w, at) + 2;
    }
    if w.mark(at) == b'(' {
        return behind(w, at);
    }
    type_in(w, at, tongue, depth + 1).map_or(at, |t| t.next)
}

/// Whether a value may start at a word, as one does behind a sign that compares.
pub(super) fn starts_value(w: &Words, at: usize) -> bool {
    is_word(w, at)
        || w.follows_literal(at)
        || matches!(w.mark(at), b'(' | b'-' | b'+' | b'!' | b'~')
        || matches!(w.text(at), "new" | "this" | "super" | "switch" | "if" | "when" | "it")
}

/// How many parameters or arguments there are in the brackets at `open`.
pub(super) fn count(w: &Words, open: usize, declares: bool, tongue: Tongue) -> u8 {
    let Some(close) = w.partner(open).filter(|&close| close > open) else { return ANY_COUNT };
    if close == open + 1 {
        return u8::from(w.follows_literal(close));
    }
    let (mut i, mut commas) = (open + 1, 0);
    while i < close {
        match w.mark(i) {
            mark if opens(mark) => {
                i = behind(w, i);
                continue;
            }
            // `a < b, c > (d)` is no list of types but in Kotlin, and `new Map<A, B>()` holds one.
            b'<' => {
                let leads = |at: usize, word: &str| at > 0 && w.is(path_start(w, at - 1).wrapping_sub(1), word);
                let (is_built, is_asked) = (|at| leads(at, "new"), |at| leads(at, "instanceof"));
                if let Some(end) = behind_angles(w, i)
                    && (declares
                        || is_built(i)
                        || w.mark(i - 1) == b'.'
                        || w.is_pair(end, "::")
                        || !starts_value(w, end)
                        || is_asked(i)
                        || (tongue == Tongue::Kotlin && matches!(w.mark(end), b'(' | b'{')))
                {
                    i = end;
                    continue;
                }
            }
            // One at the end is no argument more.
            b',' if i + 1 < close || w.follows_literal(close) => commas += 1,
            b'=' if declares => return ANY_COUNT,
            b'.' if declares && is_dots(w, i) => return ANY_COUNT,
            // `*list` spreads its items.
            b'*' if !declares && matches!(w.mark(i - 1), b',' | b'(') => return ANY_COUNT,
            0 if declares && w.is(i, "vararg") => return ANY_COUNT,
            _ => {}
        }
        i += 1;
    }
    (commas + 1).min(usize::from(ANY_COUNT)) as u8
}

/// What a part of the file is made of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Members,
    /// The constants an enum starts with.
    Constants,
    Code,
}

/// A part of the file that the reader is in.
struct Open {
    what: What,
    /// The type it is in, or `NONE`.
    owner: usize,
    end: usize,
    /// Whether it ends with a bracket, which belongs to it.
    is_closed: bool,
}

/// The body of a type, which is empty at the end of its head when it has none.
#[derive(Clone, Copy, Debug)]
pub(super) struct Body {
    pub(super) open: usize,
    pub(super) close: usize,
    pub(super) owner: usize,
    /// The first word of what declares it.
    pub(super) head: usize,
}

/// A function of Kotlin or something else there that has parameters and a body.
#[derive(Clone, Copy, Debug)]
pub(super) struct Function {
    pub(super) keyword: usize,
    pub(super) params: usize,
    /// Its opening brace, or the first word behind the equals sign.
    pub(super) body: usize,
    /// Where the type stands that it extends.
    pub(super) receiver: Option<usize>,
}

/// A type that is a parameter, as the `T` of `List<T>`, and where it is known.
pub(super) struct Generic {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) name: usize,
}

#[derive(Clone, Copy, Default)]
struct Marks {
    is_static: bool,
    is_field: bool,
    is_private: bool,
    is_public: bool,
    is_protected: bool,
    is_enum: bool,
    is_companion: bool,
    is_override: bool,
    has_receiver: bool,
    any: bool,
}

pub(super) struct Reader {
    tongue: Tongue,
    pub(super) draft: Draft,
    file: String,
    file_type: Option<usize>,
    open: Vec<Open>,
    at: usize,
    // The offset up to which lines are counted, and how many there are.
    counted: usize,
    line: usize,
    // How many there are up to each `STRIDE` bytes, once an offset was asked for that is before the last one.
    lines: Vec<usize>,
    pub(super) bodies: Vec<Body>,
    /// The number of the body around each, or `usize::MAX`.
    pub(super) parents: Vec<usize>,
    pub(super) functions: Vec<Function>,
    pub(super) generics: Vec<Generic>,
    // How many of `generics` were added, and those that are still known.
    known: Vec<(usize, usize)>,
    // Words among which no type of a lambda is that knows members, up to one or as far as was looked.
    plain: Range<usize>,
}

impl Reader {
    /// `file` is the name of the file.
    pub(super) fn new(tongue: Tongue, file: &str) -> Self {
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        Self {
            tongue,
            draft: Draft::new(tongue),
            file: name.split('.').next().unwrap_or("").to_owned(),
            file_type: None,
            open: vec![Open { what: What::Members, owner: NONE, end: NONE, is_closed: false }],
            at: 0,
            counted: 0,
            line: 0,
            lines: Vec::new(),
            bodies: Vec::new(),
            parents: Vec::new(),
            functions: Vec::new(),
            generics: Vec::new(),
            known: Vec::new(),
            plain: 0..0,
        }
    }

    /// Reads about `amount` words more; true when none are left.
    pub(super) fn advance(&mut self, w: &Words, amount: usize) -> bool {
        if self.at == 0 {
            self.draft.has_made = self.tongue == Tongue::Java && uses_lombok(w);
        }
        let stop = self.at.saturating_add(amount).min(w.len());
        while self.at < stop {
            let at = self.at;
            while self.known.last().is_some_and(|&(_, end)| end <= at) {
                self.known.pop();
            }
            let depth = self.open.len();
            match self.open.last() {
                Some(open) if at >= open.end => {
                    self.at = at.max(open.end + usize::from(open.is_closed));
                    self.open.pop();
                }
                Some(Open { what: What::Members, .. }) => self.member(w),
                Some(Open { what: What::Constants, .. }) => self.constant(w),
                Some(Open { what: What::Code, .. }) => self.code(w),
                None => return true,
            }
            debug_assert!(self.at > at || self.open.len() != depth, "stuck at {:?}", w.text(at));
        }
        self.at >= w.len()
    }

    fn top(&self) -> (usize, usize) {
        self.open.last().map_or((NONE, NONE), |open| (open.owner, open.end))
    }

    /// Goes on inside of the bracket at `open`.
    fn enter(&mut self, w: &Words, open: usize) {
        self.at = open + 1;
        if let Some(end) = w.partner(open).filter(|&end| end > open) {
            self.open.push(Open { what: What::Code, owner: self.top().0, end, is_closed: true });
        }
    }

    /// Reads the words up to `end` as code.
    fn enter_value(&mut self, from: usize, end: usize) {
        self.at = from;
        if from < end {
            self.open.push(Open { what: What::Code, owner: self.top().0, end, is_closed: false });
        }
    }

    fn line_of(&mut self, w: &Words, start: usize) -> usize {
        let breaks = |from: usize, to: usize| count_breaks(w.after(from, to - from));
        if start < self.counted || !self.lines.is_empty() {
            // A value with fields in it is gone back to from what is behind it, and so are the values in it.
            for at in self.lines.len()..=start / STRIDE {
                let last = self.lines.last().map_or(0, |last| last + breaks((at - 1) * STRIDE, at * STRIDE));
                self.lines.push(last);
            }
            (self.counted, self.line) = (start / STRIDE * STRIDE, self.lines[start / STRIDE]);
        }
        self.line += breaks(self.counted, start);
        self.counted = start;
        self.line
    }

    /// The name of a type, unless it is one of a parameter.
    fn spell(&mut self, w: &Words, t: &TypeAt) -> Written {
        // Of an array of arrays nothing is kept.
        let name = if t.arrays > 1 || self.is_generic(w, &t.path) { 0 } else { self.draft.spell(&t.path) };
        Written { name, is_array: t.arrays > 0, is_call: false }
    }

    /// What a function with the parameters in the brackets at `open` gives, as [`BY_CLASS`] when an argument says so.
    fn given(&mut self, w: &Words, t: &TypeAt, open: usize) -> Written {
        let written = self.spell(w, t);
        if written.name != 0 || t.path.is_empty() || t.arrays > 0 {
            return written;
        }
        // `<T> T get(Class<T> type)`
        let names = |at: usize| w.mark(at + 1) == b'<' && w.is(at + 2, &t.path) && w.mark(at + 3) == b'>';
        let is_class = |&at: &usize| matches!(w.text(at), "Class" | "KClass") && names(at);
        let found = (open + 1..behind(w, open)).take(MAX_ANGLES).any(|at| is_class(&at));
        Written { name: if found { self.draft.spell(BY_CLASS) } else { 0 }, ..written }
    }

    /// Whether a type is a parameter of what is around it.
    fn is_generic(&self, w: &Words, path: &str) -> bool {
        self.known.iter().rev().take(MAX_ANGLES).any(|&(at, _)| bare(w.text(self.generics[at].name)) == path)
    }

    /// Reads `<A, B extends C>` at `at`, which is known up to `end`, and gives the word behind it.
    fn generics(&mut self, w: &Words, at: usize, from: usize, end: usize) -> usize {
        if w.mark(at) != b'<' {
            return at;
        }
        let Some(next) = behind_angles(w, at) else { return at };
        let (mut i, mut starts) = (at + 1, true);
        while i + 1 < next {
            match w.mark(i) {
                b'<' => {
                    i = behind_angles(w, i).unwrap_or(i + 1);
                    continue;
                }
                b',' => starts = true,
                _ if is_annotation(w, i) => {
                    i = behind_annotation(w, i);
                    continue;
                }
                _ if starts && is_word(w, i) => {
                    self.known.push((self.generics.len(), end));
                    self.generics.push(Generic { from, to: end, name: i });
                    starts = false;
                }
                _ => {}
            }
            i += 1;
        }
        next
    }

    /// Adds a member of the type that is read. Its parameters are in the brackets behind its name when it has some.
    fn add(&mut self, w: &Words, at: usize, kind: MemberKind, marks: &Marks, written: Written) {
        self.add_to(w, self.top().0, at, kind, marks, written, None);
    }

    #[allow(clippy::too_many_arguments)]
    fn add_to(
        &mut self,
        w: &Words,
        owner: usize,
        at: usize,
        kind: MemberKind,
        marks: &Marks,
        written: Written,
        receiver: Option<Spelled>,
    ) {
        let owner = if owner == NONE { self.file_type() } else { owner };
        let (text, start) = (w.text(at), w.start(at));
        let is_function = matches!(kind, MemberKind::Method | MemberKind::Constructor);
        let (params, signature) =
            if is_function { (count(w, at + 1, true, self.tongue), self.signature(w, at + 1)) } else { (0, 0) };
        let member = Member {
            name: self.draft.spell(bare(text)),
            kind,
            start,
            line: self.line_of(w, start),
            is_quoted: text.starts_with('`'),
            is_static: marks.is_static,
            is_field: marks.is_field,
            is_private: marks.is_private,
            has_receiver: marks.has_receiver,
            is_public: marks.is_public || kind == MemberKind::Constant || self.is_open(owner, marks),
            is_protected: marks.is_protected,
            is_override: marks.is_override,
            params,
            signature,
            written,
            receiver,
        };
        self.draft.add(owner, &member);
    }

    /// A number for the types of the parameters in the brackets at `open`, or 0 when one of them is not known.
    fn signature(&self, w: &Words, open: usize) -> u32 {
        let close = behind(w, open) - 1;
        let (mut hash, mut i) = (NO_PARAMS, open + 1);
        while i < close {
            let next = next_part(w, i, close);
            if self.tongue == Tongue::Kotlin {
                while i < next && w.mark(i) != b':' {
                    // Other functions may be in the brackets.
                    i = match w.mark(i) {
                        mark if opens(mark) => behind(w, i),
                        _ if is_annotation(w, i) => behind_annotation(w, i),
                        _ => i + 1,
                    };
                }
                i += 1;
            }
            i = behind_marks(w, i);
            let Some(t) = type_at(w, i, self.tongue).filter(|t| !t.path.is_empty() && !self.is_generic(w, &t.path))
            else {
                return 0;
            };
            // In Groovy a name may stand by itself.
            if self.tongue != Tongue::Kotlin && !is_word(w, t.next) {
                return 0;
            }
            let mut arrays = t.arrays;
            if self.tongue != Tongue::Kotlin {
                // `Foo a[]`
                arrays += (t.next + 1..next).step_by(2).take_while(|&at| w.mark(at) == b'[').take(9).count() as u8;
            }
            let last = t.path.rsplit('.').next().unwrap_or("");
            hash = with_param(hash, last, arrays);
            i = next;
        }
        kept(hash)
    }

    /// Whether everybody sees a member of which nothing else is said.
    fn is_open(&self, owner: usize, marks: &Marks) -> bool {
        !marks.is_private && (self.tongue != Tongue::Java || self.draft.types[owner].kind == TypeKind::Interface)
    }

    /// The type that stands for what a file declares outside of types.
    fn file_type(&mut self) -> usize {
        if let Some(at) = self.file_type {
            return at;
        }
        // Java knows the functions of `size-tools.kt` as those of `Size_toolsKt`.
        let mut name: String =
            self.file.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect();
        if let Some(first) = name.get(..1) {
            name.replace_range(..1, &first.to_ascii_uppercase());
        }
        let name = if self.tongue == Tongue::Kotlin { name + "Kt" } else { name };
        let own = self.add_type(&name, TypeKind::File, false, 0, 0, false);
        self.file_type = Some(own);
        own
    }

    fn add_type(
        &mut self,
        name: &str,
        kind: TypeKind,
        is_local: bool,
        start: usize,
        line: usize,
        quoted: bool,
    ) -> usize {
        let owner = self.top().0;
        let is_outside = owner == NONE || kind == TypeKind::File;
        let (name, supers) = (self.draft.spell(name), self.draft.supers.len());
        let outer = if is_outside { 0 } else { owner + 1 };
        self.draft.types.push(DraftType { name, kind, is_local, is_quoted: quoted, start, line, outer, supers });
        self.draft.types.len() - 1
    }

    /// Reads what stands at the start of a member.
    fn member(&mut self, w: &Words) {
        let (first, mut at) = (self.at, self.at);
        let (owner, end) = self.top();
        let end = end.min(w.len());
        let mut marks = Marks::default();
        while at < end {
            if is_annotation(w, at) {
                if owner == NONE && w.is(at, "@file") {
                    self.name_of_file(w, at);
                }
                let next = behind_annotation(w, at);
                if self.tongue == Tongue::Kotlin {
                    // `@JvmStatic`, `@get:JvmStatic`, `@kotlin.jvm.JvmStatic`
                    let has = |name: &str| (at..next).any(|at| w.text(at).trim_start_matches('@') == name);
                    marks.is_static |= has("JvmStatic");
                    marks.is_field |= has("JvmField");
                }
                at = next;
                continue;
            }
            match w.text(at) {
                "static" => marks.is_static = true,
                "private" => marks.is_private = true,
                "public" => marks.is_public = true,
                "protected" => marks.is_protected = true,
                "enum" if self.tongue == Tongue::Kotlin => marks.is_enum = true,
                "companion" => marks.is_companion = true,
                "override" if self.tongue == Tongue::Kotlin => marks.is_override = true,
                "const" | "lateinit" if self.tongue == Tongue::Kotlin => marks.is_field = true,
                "final" | "abstract" | "synchronized" | "native" | "transient" | "volatile" | "default"
                | "strictfp" | "sealed" => {}
                "open" | "internal" | "data" | "inner" | "suspend" | "inline" | "operator" | "tailrec" | "infix"
                | "value" | "annotation" | "vararg" | "noinline" | "crossinline" | "actual" | "expect" | "external"
                    if self.tongue == Tongue::Kotlin => {}
                _ => break,
            }
            if !w.kind(at).is_some_and(|kind| kind == Kind::Keyword) {
                break;
            }
            marks.any = true;
            at += 1;
        }
        if at >= end {
            self.at = end;
            return;
        }
        let is_keyword = is_keyword(w, at);
        match w.text(at) {
            "package" if owner == NONE => self.package(w, at),
            "import" if owner == NONE => self.import(w, at),
            "class" | "interface" | "enum" | "object" | "trait" | "record" if is_keyword => {
                self.type_word(w, at, first, &marks, false);
            }
            "@interface" => self.type_word(w, at, first, &marks, false),
            _ if self.tongue == Tongue::Kotlin => self.kotlin_member(w, at, &marks, is_keyword),
            _ => self.typed_member(w, at, first, &marks),
        }
    }

    /// `@file:JvmName("Sizes")`
    fn name_of_file(&mut self, w: &Words, at: usize) {
        if w.is(at + 2, "JvmName") && w.mark(at + 3) == b'(' {
            let named = w.after(w.end(at + 3), 200);
            let name: Vec<u8> =
                named.iter().skip_while(|&&b| b != b'"').skip(1).copied().take_while(|&b| b != b'"').collect();
            let own = self.file_type();
            let name = self.draft.spell(&String::from_utf8_lossy(&name));
            self.draft.types[own].name = name;
        }
    }

    /// The words of a path, up to the end of the statement, and the one behind them.
    fn path(&self, w: &Words, from: usize) -> (String, usize) {
        let (mut path, mut at) = (String::new(), from);
        while at < w.len() && (at == from || !w.is_first(at)) && w.mark(at) != b';' && !w.is(at, "as") {
            path.push_str(bare(w.text(at)));
            at += 1;
        }
        (path, at)
    }

    fn package(&mut self, w: &Words, at: usize) {
        let (path, next) = self.path(w, at + 1);
        self.draft.package = self.draft.spell(&path);
        self.at = next;
    }

    fn import(&mut self, w: &Words, at: usize) {
        let is_static = w.is(at + 1, "static");
        let (path, next) = self.path(w, at + 1 + usize::from(is_static));
        self.at = next.max(at + 1);
        let Some((path, name)) = path.rsplit_once('.') else {
            // One that is in no package.
            let name = self.draft.spell(&path);
            self.draft.imports.push(Import { path: 0, name, alias: name, is_static });
            return;
        };
        let path = self.draft.spell(path);
        let name = if name == "*" { 0 } else { self.draft.spell(name) };
        let mut alias = name;
        if w.is(next, "as") && next + 1 < w.len() {
            alias = self.draft.spell(bare(w.text(next + 1)));
            self.at = next + 2;
        }
        self.draft.imports.push(Import { path, name, alias, is_static });
    }

    /// Reads the type that a word such as `class` at `at` declares, up to the start of its body.
    fn type_word(&mut self, w: &Words, at: usize, first: usize, marks: &Marks, is_local: bool) {
        let kotlin = self.tongue == Tongue::Kotlin;
        let word = w.text(at);
        let mut name = at + 1;
        if word == "enum" && w.is(name, "class") {
            name += 1;
        }
        let kind = match word {
            "enum" => TypeKind::Enum,
            _ if marks.is_enum => TypeKind::Enum,
            "interface" | "@interface" | "trait" => TypeKind::Interface,
            "object" if marks.is_companion => TypeKind::Companion,
            "object" => TypeKind::Object,
            "record" => TypeKind::Record,
            _ => TypeKind::Class,
        };
        let has_name = is_word(w, name) && !w.follows_literal(name);
        let unnamed = word == "object" && !(has_name && (marks.is_companion || !w.is_first(name)));
        if word == "record" && !matches!(w.mark(name + 1), b'(' | b'<') {
            return self.typed_member(w, at, first, marks);
        }
        if !has_name && !unnamed {
            self.at = at + 1;
            return;
        }
        let place = if unnamed { at } else { name };
        let (text, start) = (w.text(place), w.start(place));
        let spelled = if !unnamed {
            bare(text)
        } else if marks.is_companion {
            "Companion"
        } else {
            ""
        };
        let line = self.line_of(w, start);
        let is_local = is_local || (unnamed && !marks.is_companion);
        let own = self.add_type(
            spelled,
            kind,
            is_local,
            start,
            line,
            if unnamed { marks.is_companion } else { text.starts_with('`') },
        );
        let mut i = if unnamed { at + 1 } else { name + 1 };
        // Its parameters are known in its body, which is not found yet.
        let (generics, known) = (self.generics.len(), self.known.len());
        i = self.generics(w, i, first, NONE);
        if kotlin {
            i = self.primary_constructor(w, i, own);
        } else if kind == TypeKind::Record && w.mark(i) == b'(' {
            self.components(w, i, own);
            i = behind(w, i);
        }
        i = if kotlin { self.kotlin_supers(w, i) } else { self.supers(w, i, kind == TypeKind::Interface) };
        let close = if w.mark(i) == b'{' { w.partner(i).filter(|&end| end > i) } else { None };
        self.generics[generics..].iter_mut().for_each(|generic| generic.to = close.unwrap_or(i));
        self.at = i;
        if w.mark(i) != b'{' {
            self.known.truncate(known);
            self.add_body(Body { open: i, close: i, owner: own, head: first });
            return;
        }
        // A brace that nothing closes ends with what is around it.
        let close = close.unwrap_or_else(|| self.top().1.min(w.len()));
        self.known[known..].iter_mut().for_each(|known| known.1 = close);
        self.start_body(i, close, own, first, if kind == TypeKind::Enum { What::Constants } else { What::Members });
    }

    fn add_body(&mut self, body: Body) {
        let mut around = self.bodies.len().wrapping_sub(1);
        while around != NONE && self.bodies[around].close <= body.open {
            around = self.parents[around];
        }
        self.parents.push(around);
        self.bodies.push(body);
    }

    fn start_body(&mut self, open: usize, close: usize, owner: usize, head: usize, what: What) {
        self.add_body(Body { open, close, owner, head });
        self.open.push(Open { what, owner, end: close, is_closed: true });
        self.at = open + 1;
    }

    /// `extends A implements B, C`
    fn supers(&mut self, w: &Words, from: usize, is_interface: bool) -> usize {
        let (mut at, mut is_implemented) = (from, is_interface);
        while at < w.len() {
            match w.text(at) {
                "extends" => {}
                "implements" => is_implemented = true,
                "permits" => {
                    while at < w.len() && !matches!(w.mark(at), b'{' | b';' | b'}') {
                        at += 1;
                    }
                    return at;
                }
                "," => {}
                _ => return at,
            }
            at += 1;
            if let Some(t) = type_at(w, at, self.tongue) {
                at = t.next;
                let name = self.draft.spell(&t.path);
                self.draft.supers.push((name, is_implemented));
            }
        }
        at
    }

    /// `: A(1), B by c`
    fn kotlin_supers(&mut self, w: &Words, from: usize) -> usize {
        let mut at = from;
        if w.mark(at) == b':' {
            loop {
                let Some(t) = type_at(w, at + 1, self.tongue) else { return at + 1 };
                at = t.next;
                let name = self.draft.spell(&t.path);
                let is_built = w.mark(at) == b'(';
                self.draft.supers.push((name, !is_built));
                if is_built {
                    at = behind(w, at);
                }
                if w.is(at, "by") {
                    at += 1;
                    while at < w.len() && !matches!(w.mark(at), b',' | b'{' | b'}') && !self.starts_member(w, at) {
                        at = if matches!(w.mark(at), b'(' | b'[') { behind(w, at) } else { at + 1 };
                    }
                }
                if w.mark(at) != b',' {
                    break;
                }
            }
        }
        if w.is(at, "where") {
            while at < w.len() && w.mark(at) != b'{' && !self.starts_member(w, at) {
                at += 1;
            }
        }
        at
    }

    /// Whether a line of Kotlin starts with a word that declares.
    fn starts_member(&self, w: &Words, at: usize) -> bool {
        w.is_first(at) && matches!(w.kind(at), Some(Kind::Keyword | Kind::Annotation)) && !w.is(at, "by")
    }

    /// `private constructor(val a: A, b: B)`
    fn primary_constructor(&mut self, w: &Words, from: usize, own: usize) -> usize {
        let mut at = from;
        while w.kind(at) == Some(Kind::Annotation) || w.kind(at) == Some(Kind::Keyword) {
            if is_annotation(w, at) {
                at = behind_annotation(w, at);
            } else if matches!(w.text(at), "private" | "protected" | "internal" | "public" | "actual" | "expect") {
                at += 1;
            } else {
                break;
            }
        }
        if w.is(at, "constructor") {
            at += 1;
        } else if at != from && w.mark(at) != b'(' {
            // These belong to what comes next.
            return from;
        }
        if w.mark(at) != b'(' {
            return at;
        }
        let close = behind(w, at) - 1;
        let mut i = at + 1;
        while i < close {
            let mut marks = Marks::default();
            let mut is_member = false;
            while i < close && !is_word(w, i) && w.mark(i) != b',' {
                if is_annotation(w, i) {
                    i = behind_annotation(w, i);
                    continue;
                }
                match w.text(i) {
                    "val" | "var" => is_member = true,
                    "private" => marks.is_private = true,
                    "override" => marks.is_override = true,
                    _ => {}
                }
                i += 1;
            }
            if is_member && is_word(w, i) && w.mark(i + 1) == b':' {
                let written = type_at(w, i + 2, self.tongue).map(|t| self.spell(w, &t)).unwrap_or_default();
                self.add_to(w, own, i, MemberKind::Field, &marks, written, None);
            }
            i = next_part(w, i, close);
        }
        close + 1
    }

    /// The parts of a record, each of which is a field and a method.
    fn components(&mut self, w: &Words, open: usize, own: usize) {
        let close = behind(w, open) - 1;
        let mut i = open + 1;
        while i < close {
            if let Some(t) = type_at(w, i, self.tongue)
                && is_word(w, t.next)
                && t.next < close
            {
                let written = self.spell(w, &t);
                let marks = Marks { is_public: true, ..Marks::default() };
                self.add_to(w, own, t.next, MemberKind::Field, &marks, written, None);
            }
            i = next_part(w, i, close);
        }
    }

    fn kotlin_member(&mut self, w: &Words, at: usize, marks: &Marks, is_keyword: bool) {
        match w.text(at) {
            "fun" if is_keyword && w.is(at + 1, "interface") => self.type_word(w, at + 1, at, marks, false),
            "fun" if is_keyword => self.kotlin_function(w, at, marks, true),
            "val" | "var" if is_keyword => self.property(w, at, marks),
            "typealias" if is_keyword && is_word(w, at + 1) => {
                let (start, name) = (w.start(at + 1), bare(w.text(at + 1)).to_owned());
                let line = self.line_of(w, start);
                self.at = at + 2;
                self.add_type(&name, TypeKind::Alias, false, start, line, w.text(at + 1).starts_with('`'));
                let known = self.known.len();
                let i = self.generics(w, at + 2, at, at + 2);
                if w.mark(i) == b'='
                    && let Some(t) = type_at(w, i + 1, self.tongue)
                {
                    let written = self.spell(w, &t);
                    self.draft.supers.push((written.name, false));
                    self.at = t.next;
                }
                self.known.truncate(known);
            }
            _ => self.kotlin_code(w, at),
        }
    }

    /// Passes over a word of Kotlin that declares nothing by itself.
    fn kotlin_code(&mut self, w: &Words, at: usize) {
        match w.text(at) {
            "constructor" | "set" if w.mark(at + 1) == b'(' => {
                let close = behind(w, at + 1) - 1;
                let mut i = close + 1;
                if w.is(at, "constructor") && w.mark(i) == b':' {
                    // `: this(a)`, which is in the constructor.
                    self.functions.push(Function { keyword: at, params: at + 1, body: i + 1, receiver: None });
                    i = if w.mark(i + 2) == b'(' { behind(w, i + 2) } else { i + 2 };
                }
                let body = if w.mark(i) == b'=' { i + 1 } else { i };
                if matches!(w.mark(i), b'=' | b'{') {
                    self.functions.push(Function { keyword: at, params: at + 1, body, receiver: None });
                }
                self.at = close + 1;
            }
            _ if matches!(w.mark(at), b'{' | b'(' | b'[') => self.enter(w, at),
            _ => self.at = at + 1,
        }
    }

    /// `fun <T> Foo.name(a: A): B = c`
    fn kotlin_function(&mut self, w: &Words, keyword: usize, marks: &Marks, is_member: bool) {
        self.at = keyword + 1;
        let known = self.known.len();
        let generics = self.generics.len();
        let from = behind_marks(w, self.generics(w, keyword + 1, keyword, NONE));
        let named = name_of_function(w, from);
        // A function without a name is a value: `fun (a: A) = b`, `fun Foo.() = b`.
        let unnamed = || {
            let params = if w.mark(from) == b'(' { from } else { type_at(w, from, self.tongue)?.next + 1 };
            (w.mark(params) == b'(' && (params == from || w.mark(params - 1) == b'.')).then_some((params, params))
        };
        let Some((name, params)) = named.or_else(unnamed) else {
            self.known.truncate(known);
            self.generics.truncate(generics);
            return;
        };
        let receiver = if name > from { self.receiver(w, from) } else { None };
        let close = behind(w, params) - 1;
        let mut next = close + 1;
        let mut written = Written::default();
        if w.mark(next) == b':' {
            if let Some(t) = type_at(w, next + 1, self.tongue) {
                written = self.given(w, &t, params);
                next = t.next;
            }
        } else if w.mark(next) == b'=' {
            written = self.value(w, next + 1);
        } else {
            written.name = self.draft.spell("Unit");
        }
        while w.is(next, "where") || (next < w.len() && w.mark(next) == b',') {
            next += 1;
            while next < w.len() && !matches!(w.mark(next), b'{' | b'=' | b',' | b'}') && !w.is(next, "fun") {
                next += 1;
            }
        }
        let body = match w.mark(next) {
            b'{' => Some(next),
            b'=' => Some(next + 1),
            _ => None,
        };
        // One without a body still has names for its parameters.
        let place = receiver.map(|_| from);
        self.functions.push(Function { keyword, params, body: body.unwrap_or(NONE), receiver: place });
        if is_member && named.is_some() {
            let owner = self.top().0;
            let has_receiver = self.has_scoped(w, params, close);
            let marks = Marks { has_receiver, ..*marks };
            self.add_to(w, owner, name, MemberKind::Method, &marks, written, receiver);
        }
        // In an expression they are known up to the next member, which is not found here.
        let end = match body {
            Some(body) if w.mark(body) == b'{' => behind(w, body),
            Some(_) if self.generics.len() > generics => self.expression_end(w, next + 1),
            Some(_) => next,
            None => next,
        };
        self.known.truncate(known);
        self.generics[generics..].iter_mut().for_each(|generic| generic.to = end);
        // What a parameter is by itself may be code as well.
        self.at = params;
    }

    /// Whether `Foo.() -> Bar` stands between two words: the type of a lambda that knows the members of `Foo`. Functions
    /// may be in the parameters of others, so no word is looked at again for those.
    fn has_scoped(&mut self, w: &Words, from: usize, to: usize) -> bool {
        let is_scoped = |at: usize| w.mark(at) == b'.' && w.mark(at + 1) == b'(' && w.is_pair(behind(w, at + 1), "->");
        if from < self.plain.start || from > self.plain.end {
            self.plain = from..from;
        }
        while self.plain.end < to && !is_scoped(self.plain.end) {
            self.plain.end += 1;
        }
        self.plain.end < to
    }

    /// About where an expression at the end of a member ends; that of what is around it when it is a long one, as a name
    /// that may be a parameter then is not known to be a type.
    fn expression_end(&self, w: &Words, mut at: usize) -> usize {
        let end = self.top().1.min(w.len());
        for _ in 0..MAX_EXPRESSION {
            if at >= end || self.starts_member(w, at) || w.mark(at) == b'}' {
                return at.min(end);
            }
            at = if opens(w.mark(at)) { behind(w, at) } else { at + 1 };
        }
        end
    }

    /// The type that an extension is for, written at `from`. That of a parameter is empty.
    fn receiver(&mut self, w: &Words, from: usize) -> Option<Spelled> {
        if w.mark(from) == b'(' {
            return Some(type_at(w, from + 1, self.tongue).map_or(0, |t| self.spell(w, &t).name));
        }
        let t = type_at(w, from, self.tongue)?;
        // The path goes on with the name of the function.
        let is_whole = matches!(w.mark(t.next), b'.' | b'?');
        let path = if is_whole { &t.path[..] } else { t.path.rsplit_once('.')?.0 };
        Some(if self.is_generic(w, path) { 0 } else { self.draft.spell(path) })
    }

    /// `val name: Foo = foo`
    fn property(&mut self, w: &Words, keyword: usize, marks: &Marks) {
        self.at = keyword + 1;
        let known = self.known.len();
        let from = self.generics(w, keyword + 1, keyword, keyword + 1);
        // `val (a, b) = c` only stands in functions.
        let mut name = from;
        if !is_word(w, from) || w.follows_literal(from) {
            self.known.truncate(known);
            return;
        }
        name = (0..MAX_PATH).try_fold(name, |name, _| next_in_path(w, name).ok_or(name)).unwrap_or_else(|last| last);
        let receiver = if name > from { self.receiver(w, from) } else { None };
        if receiver.is_some() || has_context(w, keyword) {
            let receiver = receiver.map(|_| from);
            self.functions.push(Function { keyword, params: name + 1, body: name + 1, receiver });
        }
        let mut written = Written::default();
        self.at = name + 1;
        match w.mark(name + 1) {
            b':' => {
                if let Some(t) = type_at(w, name + 2, self.tongue) {
                    written = self.spell(w, &t);
                    self.at = t.next;
                }
            }
            b'=' => written = self.value(w, name + 2),
            _ => {}
        }
        self.known.truncate(known);
        let owner = self.top().0;
        self.add_to(w, owner, name, MemberKind::Field, marks, written, receiver);
    }

    /// The type of the value at `at`, when that is all there is of it: `Foo(1)` or `"text"`.
    fn value(&mut self, w: &Words, at: usize) -> Written {
        let ends = |at: usize| {
            at >= w.len()
                || matches!(w.mark(at), b'}' | b')' | b',' | b';')
                || (w.is_first(at) && matches!(w.kind(at), Some(Kind::Keyword | Kind::Annotation)) && !joins(w, at))
        };
        if w.follows_literal(at) {
            let name =
                if w.after(w.end(at - 1), 9).trim_ascii_start().starts_with(b"\"") { "String" } else { "Number" };
            let name = if ends(at) { self.draft.spell(name) } else { 0 };
            return Written { name, ..Written::default() };
        }
        let Some(t) = type_at(w, at, self.tongue).filter(|t| w.mark(t.next) == b'(' && !w.is_first(t.next)) else {
            return Written::default();
        };
        let close = behind(w, t.next) - 1;
        let is_capital = t.path.rsplit('.').next().is_some_and(|name| name.starts_with(char::is_uppercase));
        if !is_capital || !ends(close + 1) || w.follows_literal(close + 1) {
            return Written::default();
        }
        Written { is_call: true, ..self.spell(w, &t) }
    }

    /// A field, a method or a constructor of Java or Groovy, whose type stands before its name.
    fn typed_member(&mut self, w: &Words, at: usize, first: usize, marks: &Marks) {
        let (owner, end) = self.top();
        let groovy = self.tongue == Tongue::Groovy;
        match w.mark(at) {
            b'{' | b'(' | b'[' => return self.enter(w, at),
            b'<' | 0 => {}
            mark if mark.is_ascii_alphabetic() || matches!(mark, b'_' | b'$') => {}
            _ => {
                self.at = at + 1;
                return;
            }
        }
        // In a script, what does not declare is code.
        if owner == NONE && !(marks.any || w.is_first(at)) {
            self.at = at + 1;
            return;
        }
        let (generics, known) = (self.generics.len(), self.known.len());
        let mut i = self.generics(w, at, first, NONE);
        let own = if owner == NONE { "" } else { self.draft.spelled(self.draft.types[owner].name) };
        let is_constructor = !own.is_empty() && is_word(w, i) && bare(w.text(i)) == own;
        if is_constructor && matches!(w.mark(i + 1), b'(' | b'{') {
            let is_short = w.mark(i + 1) == b'{';
            if !is_short {
                self.add(w, i, MemberKind::Constructor, marks, Written::default());
            }
            let next = if is_short { i + 1 } else { behind(w, i + 1) };
            return self.method_body(w, next, generics, known);
        }
        let (mut written, mut by_class) = (None, None);
        if groovy && matches!(w.text(i), "def" | "var") {
            i += 1;
            written = Some(Written::default());
        } else if let Some(t) = type_at(w, i, self.tongue)
            && !t.path.is_empty()
            && (is_word(w, t.next) || (groovy && w.mark(t.next) == b'(' && w.follows_literal(t.next)))
            && !is_behind_literal(w, i)
            && !(groovy && w.is_first(t.next))
        {
            i = t.next;
            written = Some(self.spell(w, &t));
            by_class = Some(t);
        } else if groovy && marks.any && is_word(w, i) {
            written = Some(Written::default());
        }
        let Some(written) = written else {
            self.forget(generics, known);
            self.at = i.max(at + 1);
            return;
        };
        if groovy && w.mark(i) == b'(' {
            // `def "a name in quotes"() {`
            let next = behind(w, i);
            return if w.follows_literal(i) && w.mark(next) == b'{' {
                self.method_body(w, next, generics, known)
            } else {
                self.forget(generics, known);
                self.at = next;
            };
        }
        if !is_word(w, i) {
            self.forget(generics, known);
            self.at = i.max(at + 1);
            return;
        }
        if w.mark(i + 1) == b'(' {
            let next = behind(w, i + 1);
            if owner == NONE && w.mark(self.behind_throws(w, next)) != b'{' {
                self.forget(generics, known);
                self.enter(w, i + 1);
                return;
            }
            let mut written = by_class.map_or(written, |t| self.given(w, &t, i + 1));
            if w.mark(next) == b'[' {
                // `Foo size()[]`
                written = Written { name: 0, is_array: true, ..written };
            }
            self.add(w, i, MemberKind::Method, marks, written);
            return self.method_body(w, next, generics, known);
        }
        self.forget(generics, known);
        if owner == NONE {
            self.at = i + 1;
            return;
        }
        // `int a = 1, b[];`
        let end = end.min(w.len());
        let from = i + 1;
        // Whether something that is not surely a sign to compare came before.
        let mut is_unclear = false;
        loop {
            let mut next = i + 1;
            let mut written = written;
            while w.mark(next) == b'[' && w.mark(next + 1) == b']' {
                // `Foo[] a[]`
                written.name = if written.is_array { 0 } else { written.name };
                (next, written.is_array) = (next + 2, true);
            }
            let ends = matches!(w.mark(next), b'=' | b',' | b';' | b'}') || (groovy && w.is_first(next));
            if !ends {
                break;
            }
            self.add(w, i, MemberKind::Field, marks, written);
            i = next;
            if w.mark(next) == b'=' {
                i = value_end(w, next + 1, end, groovy, &mut is_unclear);
            }
            if w.mark(i) != b',' || !is_word(w, i + 1) || (is_unclear && !may_declare(w, i + 1)) {
                break;
            }
            i += 1;
        }
        self.enter_value(from, i.max(from).min(end));
    }

    fn forget(&mut self, generics: usize, known: usize) {
        self.generics.truncate(generics);
        self.known.truncate(known);
    }

    /// The word behind `throws A, B`.
    fn behind_throws(&self, w: &Words, from: usize) -> usize {
        let mut at = from;
        while w.mark(at) == b'[' {
            at = behind(w, at);
        }
        if w.is(at, "throws") {
            at += 1;
            while is_word(w, at) || is_annotation(w, at) || matches!(w.mark(at), b',' | b'.') {
                at += 1;
            }
        }
        at
    }

    /// Goes on in the body of a method, whose parameters end before `from`, or behind it when it has none.
    fn method_body(&mut self, w: &Words, from: usize, generics: usize, known: usize) {
        let mut at = self.behind_throws(w, from);
        if w.is(at, "default") {
            at = value_end(w, at + 1, self.top().1.min(w.len()), false, &mut false);
        }
        self.known.truncate(known);
        let end = if w.mark(at) == b'{' { behind(w, at) } else { at };
        self.generics[generics..].iter_mut().for_each(|generic| generic.to = end);
        if w.mark(at) == b'{' { self.enter(w, at) } else { self.at = at + usize::from(w.mark(at) == b';') }
    }

    /// A constant of an enum, up to the semicolon behind the last one.
    fn constant(&mut self, w: &Words) {
        let at = self.at;
        let owner = self.top().0;
        if is_annotation(w, at) {
            self.at = behind_annotation(w, at);
            return;
        }
        // Without a comma or a semicolon, what comes next is a member.
        let follows =
            at == 0 || matches!(w.mark(at - 1), b'{' | b',' | b')') || w.kind(at - 1) == Some(Kind::Annotation);
        if w.mark(at) == b',' {
            self.at = at + 1;
            return;
        }
        if !is_word(w, at) || !follows {
            if let Some(open) = self.open.last_mut() {
                open.what = What::Members;
            }
            if w.mark(at) != b';' {
                return self.member(w);
            }
            self.at = at + 1;
            return;
        }
        let written = Written { name: self.draft.types[owner].name, ..Written::default() };
        let marks = Marks { is_static: true, ..Marks::default() };
        self.add(w, at, MemberKind::Constant, &marks, written);
        let next = if w.mark(at + 1) == b'(' { behind(w, at + 1) } else { at + 1 };
        self.at = next;
        if w.mark(next) != b'{' {
            return;
        }
        self.at = behind(w, next);
        if let Some(close) = w.partner(next).filter(|&close| close > next) {
            self.unnamed(w, at, next, close, None);
        }
    }

    /// Starts the body of a class without a name, for which `t` is what it extends; else that is the enum around it.
    fn unnamed(&mut self, w: &Words, head: usize, open: usize, close: usize, t: Option<&str>) {
        let start = w.start(head);
        let line = self.line_of(w, start);
        let around = self.draft.types.get(self.top().0).map_or(0, |t| t.name);
        let own = self.add_type("", TypeKind::Class, true, start, line, false);
        let name = t.map_or(around, |t| self.draft.spell(t));
        self.draft.supers.push((name, false));
        self.start_body(open, close, own, head, What::Members);
    }

    /// Looks for types in the code of a function.
    fn code(&mut self, w: &Words) {
        let at = self.at;
        // Most words of a file are those that nothing starts at.
        let end = self.top().1.min(w.len());
        let is_plain = |&at: &usize| w.kind(at) != Some(Kind::Keyword) && w.mark(at) != b'{';
        let plain = (at..end).take_while(is_plain).count();
        if plain > 0 {
            self.at = at + plain;
            return;
        }
        let is_keyword = is_keyword(w, at);
        if w.mark(at) == b'{' && self.tongue != Tongue::Kotlin {
            if let Some(close) = w.partner(at).filter(|&close| close > at)
                && let Some((head, t)) = built_before(w, at, self.tongue)
            {
                return self.unnamed(w, head, at, close, Some(&t));
            }
            self.at = at + 1;
            return;
        }
        match w.text(at) {
            "class" | "interface" | "enum" | "record" | "trait" if is_keyword && is_word(w, at + 1) => {
                let marks = Marks { is_enum: at > 0 && w.is(at - 1, "enum"), ..Marks::default() };
                self.type_word(w, at, at, &marks, true);
                self.at = self.at.max(at + 1);
            }
            "object" if is_keyword && matches!(w.mark(at + 1), b':' | b'{') => {
                self.type_word(w, at, at, &Marks::default(), true);
            }
            "fun" if is_keyword => self.kotlin_function(w, at, &Marks::default(), false),
            _ => self.at = at + 1,
        }
    }
}

/// The word behind annotations and `final`.
pub(super) fn behind_marks(w: &Words, mut at: usize) -> usize {
    while is_annotation(w, at) || w.is(at, "final") {
        at = if w.is(at, "final") { at + 1 } else { behind_annotation(w, at) };
    }
    at
}

/// Whether a word at the start of a line goes on with the line above it.
fn joins(w: &Words, at: usize) -> bool {
    matches!(w.text(at), "as" | "in" | "is" | "else" | "by")
}

/// The next name of the path that goes on behind the name at `at`: `Foo<A>?.name`.
fn next_in_path(w: &Words, at: usize) -> Option<usize> {
    let mut next = at + 1;
    if w.mark(next) == b'<' {
        next = behind_angles(w, next)?;
    }
    while w.mark(next) == b'?' {
        next += 1;
    }
    (w.mark(next) == b'.' && is_word(w, next + 1)).then_some(next + 1)
}

/// The name of a function of Kotlin and the bracket of its parameters, from behind `fun` on.
fn name_of_function(w: &Words, from: usize) -> Option<(usize, usize)> {
    let mut name = from;
    if w.mark(from) == b'(' {
        // `fun (A.() -> B).name()`
        let mut next = behind(w, from);
        next += usize::from(w.mark(next) == b'?');
        name = if w.mark(next) == b'.' { next + 1 } else { return None };
    }
    name = (0..MAX_PATH).try_fold(name, |name, _| next_in_path(w, name).ok_or(name)).unwrap_or_else(|last| last);
    (is_word(w, name) && w.mark(name + 1) == b'(').then_some((name, name + 1))
}

/// The word behind the next comma, or `close`.
pub(super) fn next_part(w: &Words, mut at: usize, close: usize) -> usize {
    while at < close {
        match w.mark(at) {
            b',' => return at + 1,
            mark if opens(mark) => at = behind(w, at),
            b'<' => at = behind_angles(w, at).unwrap_or(at + 1),
            _ => at += 1,
        }
    }
    close
}

/// Where the value that starts at `at` ends: at a comma, a semicolon, or a line that does not go on with it. A brace
/// that nothing closes ends it too, as there may be values up to the end of the file in it, and in those others. Notes
/// when it passes a `<` that may have been the start of a list of types.
fn value_end(w: &Words, from: usize, end: usize, by_lines: bool, is_unclear: &mut bool) -> usize {
    let mut at = from;
    while at < end {
        match w.mark(at) {
            b',' | b';' | b'}' | b')' | b']' => return at,
            b'{' if w.partner(at).is_none() => return at,
            _ if by_lines && (at > from || w.follows_literal(at)) && w.is_first(at) && !goes_on(w, at) => return at,
            mark if opens(mark) => {
                at = behind(w, at);
                continue;
            }
            // In `a < b, c > d` the `c` declares nothing either.
            b'<' => {
                if let Some(next) = behind_angles(w, at) {
                    at = next;
                    continue;
                }
                *is_unclear = true;
            }
            _ => {}
        }
        at += 1;
    }
    end
}

/// Whether the name behind a comma is one more that is declared, and surely no type in angle brackets.
pub(super) fn may_declare(w: &Words, at: usize) -> bool {
    let mut next = at + 1;
    while w.mark(next) == b'[' && w.mark(next + 1) == b']' {
        next += 2;
    }
    match w.mark(next) {
        b'=' => !w.is_pair(next, "=="),
        b';' => true,
        // Of `a < b, c, d > (e)` nothing says at `c` what it is.
        b',' => {
            let ends = |&at: &usize| matches!(w.mark(at), b';' | b'=' | b'>');
            (next..w.len()).take(MAX_ANGLES).find(ends).is_some_and(|at| w.mark(at) != b'>')
        }
        _ => false,
    }
}

/// Whether the line that starts at `at` goes on with the one above it.
pub(super) fn goes_on(w: &Words, at: usize) -> bool {
    let is_sign =
        |at: usize| matches!(w.kind(at), Some(Kind::Operator)) || matches!(w.mark(at), b'.' | b',' | b'?' | b':');
    let before = at.wrapping_sub(1);
    // `a!!`, `a++`, `a as Foo?`
    let ends = at > 1
        && (["!!", "++", "--"].iter().any(|sign| w.is_pair(at - 2, sign))
            || (w.mark(before) == b'?' && w.touch(at - 2)));
    is_sign(at)
        || (is_sign(before) && !w.follows_literal(at) && w.mark(before) != b'>' && !ends)
        || matches!(w.text(at), "as" | "in" | "instanceof" | "else")
}

/// The word `new` and the type of the class without a name whose body opens at `brace`.
fn built_before(w: &Words, brace: usize, tongue: Tongue) -> Option<(usize, String)> {
    let close = brace.checked_sub(1).filter(|&at| w.mark(at) == b')')?;
    let mut at = w.partner(close)?.checked_sub(1)?;
    if w.mark(at) == b'>' {
        at = before_angles(w, at)?.checked_sub(1)?;
    }
    at = path_start(w, at);
    let new = at.checked_sub(1).filter(|&at| w.is(at, "new"))?;
    type_at(w, at, tongue).map(|t| (new, t.path.into_owned()))
}
