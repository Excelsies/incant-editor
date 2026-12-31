//! Regular expressions. A pattern becomes a short program, and all ways to match are followed side by side, so the
//! time grows with the text times the program and never faster. There are no back references and no lookaround.

use crate::document::is_word;
use crate::sort::by_key;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Instructions of a program, after repetitions are written out.
pub const MAX_PROGRAM: usize = 4_000;
/// Bytes of a pattern.
pub const MAX_PATTERN: usize = 10_000;
/// The highest count of a bounded repetition.
pub const MAX_REPEAT: usize = 1_000;
/// Groups whose text one search keeps, the whole match among them.
pub const GROUPS: usize = 10;
/// Steps one search may take over all of its matches, and how many more for each byte of the text.
const MAX_STEPS: usize = 50_000_000;
const STEPS_PER_BYTE: usize = 16;
/// Bytes passed over at once while no match can start, and how many of them take as long as a step.
const SKIP: usize = 64 * 1024;
const SKIPPED_PER_STEP: usize = 16;

/// What is wrong with a pattern, and the byte where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatternError {
    pub at: usize,
    pub message: &'static str,
}

/// The search took more steps than it may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong;

// Jumps are relative, so a piece of a program can be moved and repeated.
#[derive(Clone, Copy)]
enum Op {
    Char(char),
    Set(u32),
    /// Goes both ways; the first is preferred.
    Split(i32, i32),
    Jump(i32),
    Save(u32),
    LineStart,
    LineEnd,
    /// A word starts or ends here, or does not.
    Edge(bool),
    NoWordBefore,
    NoWordAfter,
    Match,
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Range(char, char),
    Digit(bool),
    Word(bool),
    Blank(bool),
}

struct Set {
    // Ascending and apart.
    ranges: Vec<(char, char)>,
    // The others, each at most once.
    classes: Vec<Item>,
    negated: bool,
    // The answers for ASCII.
    ascii: u128,
}

impl Item {
    fn holds(self, c: char) -> bool {
        match self {
            Self::Range(from, to) => from <= c && c <= to,
            Self::Digit(yes) => c.is_ascii_digit() == yes,
            Self::Word(yes) => is_word(c) == yes,
            Self::Blank(yes) => c.is_whitespace() == yes,
        }
    }
}

impl Set {
    fn new(items: Vec<Item>, negated: bool, fold: bool) -> Self {
        let mut ranges = Vec::new();
        let mut classes = Vec::new();
        for item in items {
            match item {
                Item::Range(from, to) => ranges.push((from, to)),
                other if classes.contains(&other) => {}
                other => classes.push(other),
            }
        }
        by_key(&mut ranges, |range| u64::from(range.0) << 32 | u64::from(range.1));
        ranges.dedup_by(|next, last| {
            let joins = next.0 <= last.1;
            last.1 = if joins { last.1.max(next.1) } else { last.1 };
            joins
        });
        let mut set = Self { ranges, classes, negated, ascii: 0 };
        for byte in 0..128u8 {
            set.ascii |= u128::from(set.reads(char::from(byte), fold)) << byte;
        }
        set
    }

    /// No set holds a line break: a match goes on to the next line only where the pattern says `\n`.
    fn reads(&self, c: char, fold: bool) -> bool {
        let any = |c: char| {
            let next = self.ranges.partition_point(|range| range.1 < c);
            self.ranges.get(next).is_some_and(|range| range.0 <= c) || self.classes.iter().any(|item| item.holds(c))
        };
        let held = any(c) || (fold && (any(folded(c)) || single(c.to_uppercase()).is_some_and(any)));
        held != self.negated && !matches!(c, '\n' | '\r')
    }

    fn holds(&self, c: char, fold: bool) -> bool {
        if c.is_ascii() { self.ascii >> (c as u32) & 1 == 1 } else { self.reads(c, fold) }
    }
}

fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
    let first = chars.next();
    if chars.next().is_none() { first } else { None }
}

/// The lowercase of `c`, or `c` when that is more than one character.
fn folded(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { single(c.to_lowercase()).unwrap_or(c) }
}

pub struct Pattern {
    ops: Vec<Op>,
    sets: Vec<Set>,
    fold: bool,
    groups: usize,
    // The numbers of the groups with a name.
    names: BTreeMap<Box<str>, usize>,
    crosses_lines: bool,
    // First bytes a match can have; nothing when a match can be empty.
    first: Option<[bool; 256]>,
}

/// A group being read; the pattern itself is the outermost one.
struct Group {
    at: usize,
    // 0 for one whose text nobody can ask for.
    number: usize,
    // Where its code starts, and where that of the current alternative does.
    start: usize,
    branch: usize,
    // Jumps at the end of alternatives, to be led to the end of the group.
    jumps: Vec<usize>,
    // Whether the current alternative, and one before it, can match nothing.
    empty: bool,
    any_empty: bool,
}

impl Group {
    fn new(at: usize, number: usize, start: usize, branch: usize) -> Self {
        Self { at, number, start, branch, jumps: Vec::new(), empty: true, any_empty: false }
    }
}

/// What a repetition would repeat.
#[derive(Clone, Copy)]
struct Atom {
    start: usize,
    empty: bool,
    // Whether what stands before it in its alternative can match nothing.
    before: bool,
}

enum Escaped {
    Char(char),
    Item(Item),
    Edge(bool),
}

struct Parser<'p> {
    text: &'p str,
    at: usize,
    pattern: Pattern,
}

fn wrong<T>(at: usize, message: &'static str) -> Result<T, PatternError> {
    Err(PatternError { at, message })
}

/// The name of a group that `text` starts with, or nothing.
pub(crate) fn name(text: &str) -> &str {
    let name = &text[..text.find(|c| !is_word(c)).unwrap_or(text.len())];
    if name.starts_with(char::is_numeric) { "" } else { name }
}

fn split(first: usize, second: usize, greedy: bool) -> Op {
    if greedy { Op::Split(first as i32, second as i32) } else { Op::Split(second as i32, first as i32) }
}

impl Pattern {
    pub fn new(text: &str, match_case: bool, whole_words: bool) -> Result<Self, PatternError> {
        if text.len() > MAX_PATTERN {
            return wrong(MAX_PATTERN, "the pattern is too large");
        }
        let pattern = Self {
            ops: Vec::new(),
            sets: Vec::new(),
            fold: !match_case,
            groups: 0,
            names: BTreeMap::new(),
            crosses_lines: false,
            first: None,
        };
        let mut parser = Parser { text, at: 0, pattern };
        if whole_words {
            parser.push(0, Op::NoWordBefore)?;
        }
        parser.push(0, Op::Save(0))?;
        parser.read()?;
        parser.push(0, Op::Save(1))?;
        if whole_words {
            parser.push(0, Op::NoWordAfter)?;
        }
        parser.push(0, Op::Match)?;
        let mut pattern = parser.pattern;
        pattern.first = pattern.first_bytes();
        Ok(pattern)
    }

    /// How many groups the pattern has.
    pub fn groups(&self) -> usize {
        self.groups
    }

    /// The number of the group with a name.
    pub fn named(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied()
    }

    /// Keeps the text of these groups alone, which then count from 0 in this order. The first is the whole match, 0.
    /// Those from [`GROUPS`] on have text only when they have a name.
    pub fn keep(&mut self, groups: &[usize]) {
        for op in &mut self.ops {
            if let Op::Save(slot) = op {
                let place = groups.iter().position(|&group| group == *slot as usize / 2);
                *slot = place.map_or(NOWHERE, |place| place as u32 * 2 + *slot % 2);
            }
        }
    }

    /// Whether a match can go on to the next line, so that lines cannot be read one by one.
    pub fn crosses_lines(&self) -> bool {
        self.crosses_lines
    }

    fn first_bytes(&self) -> Option<[bool; 256]> {
        let mut first = [false; 256];
        let (mut seen, mut stack) = (vec![false; self.ops.len()], vec![0]);
        while let Some(at) = stack.pop() {
            if std::mem::replace(&mut seen[at], true) {
                continue;
            }
            match self.ops[at] {
                Op::Match => return None,
                Op::Char(c) => {
                    let mut bytes = [0; 4];
                    first[c.encode_utf8(&mut bytes).as_bytes()[0] as usize] = true;
                    // Another case of the character may start with any other byte.
                    if self.fold {
                        first[0x80..].fill(true);
                        (0..128u8).filter(|b| folded(char::from(*b)) == c).for_each(|b| first[b as usize] = true);
                    }
                }
                Op::Set(set) => {
                    (0..128).filter(|b| self.sets[set as usize].ascii >> b & 1 == 1).for_each(|b| first[b] = true);
                    first[0x80..].fill(true);
                }
                Op::Split(a, b) => {
                    stack.extend([at.wrapping_add_signed(a as isize), at.wrapping_add_signed(b as isize)])
                }
                Op::Jump(by) => stack.push(at.wrapping_add_signed(by as isize)),
                _ => stack.push(at + 1),
            }
        }
        Some(first)
    }
}

impl Parser<'_> {
    fn next(&mut self) -> Option<char> {
        let c = self.text[self.at..].chars().next()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, mark: &str) -> bool {
        let found = self.text[self.at..].starts_with(mark);
        self.at += if found { mark.len() } else { 0 };
        found
    }

    fn push(&mut self, at: usize, op: Op) -> Result<(), PatternError> {
        if self.pattern.ops.len() >= MAX_PROGRAM {
            return wrong(at, "the pattern is too large");
        }
        self.pattern.ops.push(op);
        Ok(())
    }

    fn push_char(&mut self, at: usize, c: char) -> Result<(), PatternError> {
        if c == '\n' {
            // Files with either kind of line break are searched with the same pattern.
            self.pattern.crosses_lines = true;
            self.push(at, Op::Split(1, 2))?;
            self.push(at, Op::Char('\r'))?;
        }
        self.push(at, Op::Char(if self.pattern.fold { folded(c) } else { c }))
    }

    fn push_set(&mut self, at: usize, items: Vec<Item>, negated: bool) -> Result<(), PatternError> {
        self.pattern.sets.push(Set::new(items, negated, self.pattern.fold));
        self.push(at, Op::Set(self.pattern.sets.len() as u32 - 1))
    }

    fn read(&mut self) -> Result<(), PatternError> {
        let start = self.pattern.ops.len();
        let mut group = Group::new(0, 0, start, start);
        let mut around: Vec<Group> = Vec::new();
        let mut atom: Option<Atom> = None;
        loop {
            let (at, start) = (self.at, self.pattern.ops.len());
            let Some(c) = self.next() else { break };
            let before = group.empty;
            let mut one = Some(Atom { start, empty: false, before });
            match c {
                '(' => {
                    let mut number = 0;
                    if !self.eat("?:") {
                        self.pattern.groups += 1;
                        let named = self.group_name(at)?;
                        if named || self.pattern.groups < GROUPS {
                            number = self.pattern.groups;
                            self.push(at, Op::Save(number as u32 * 2))?;
                        }
                    }
                    around.push(group);
                    group = Group::new(at, number, start, self.pattern.ops.len());
                    atom = None;
                    continue;
                }
                ')' => {
                    let Some(outer) = around.pop() else { return wrong(at, "nothing is open here to close") };
                    let empty = self.end_group(&group);
                    if group.number > 0 {
                        self.push(at, Op::Save(group.number as u32 * 2 + 1))?;
                    }
                    let start = group.start;
                    group = outer;
                    one = Some(Atom { start, empty, before: group.empty });
                }
                '|' => {
                    self.push(at, Op::Jump(0))?;
                    let length = self.pattern.ops.len() - group.branch;
                    self.pattern.ops.insert(group.branch, Op::Split(1, length as i32 + 1));
                    group.jumps.push(self.pattern.ops.len() - 1);
                    group.branch = self.pattern.ops.len();
                    group.any_empty |= group.empty;
                    group.empty = true;
                    atom = None;
                    continue;
                }
                '*' | '+' | '?' | '{' => {
                    let counts = match c {
                        '*' => Some((0, None)),
                        '+' => Some((1, None)),
                        '?' => Some((0, Some(1))),
                        _ => self.counts(at)?,
                    };
                    if let Some((min, max)) = counts {
                        let Some(atom) = atom.take() else { return wrong(at, "there is nothing here to repeat") };
                        let greedy = !self.eat("?");
                        self.repeat(at, atom, min, max, greedy)?;
                        group.empty = atom.before && (atom.empty || min == 0);
                        continue;
                    }
                    self.push_char(at, c)?;
                }
                '^' => {
                    self.push(at, Op::LineStart)?;
                    one = None;
                }
                '$' => {
                    self.push(at, Op::LineEnd)?;
                    one = None;
                }
                '.' => self.push_set(at, Vec::new(), true)?,
                '[' => self.set(at)?,
                '\\' => match self.escape(at)? {
                    Escaped::Char(c) => self.push_char(at, c)?,
                    Escaped::Item(item) => self.push_set(at, vec![item], false)?,
                    Escaped::Edge(yes) => {
                        self.push(at, Op::Edge(yes))?;
                        one = None;
                    }
                },
                c => self.push_char(at, c)?,
            }
            atom = one;
            if let Some(atom) = atom {
                group.empty = atom.before && atom.empty;
            }
        }
        if !around.is_empty() {
            return wrong(group.at, "this group is not closed");
        }
        self.end_group(&group);
        Ok(())
    }

    /// Reads `?<name>` behind the bracket at `at`, if it is there, as the name of the last group.
    fn group_name(&mut self, at: usize) -> Result<bool, PatternError> {
        if !self.eat("?") {
            return Ok(false);
        }
        if !self.eat("<") || self.text[self.at..].starts_with(['=', '!']) {
            return wrong(at, "only plain groups, (?<name> and (?: are known");
        }
        let start = self.at;
        let name = name(&self.text[start..]);
        self.at += name.len();
        if name.is_empty() || !self.eat(">") {
            return wrong(start, "a name is a letter or _, then letters, digits and _, then >");
        }
        if self.pattern.names.insert(name.into(), self.pattern.groups).is_some() {
            return wrong(start, "another group has this name");
        }
        Ok(true)
    }

    /// Leads the alternatives of a group to its end, and says whether it can match nothing.
    fn end_group(&mut self, group: &Group) -> bool {
        let end = self.pattern.ops.len();
        for &jump in &group.jumps {
            self.pattern.ops[jump] = Op::Jump((end - jump) as i32);
        }
        group.empty || group.any_empty
    }

    /// Reads `{2}`, `{2,}` or `{2,5}` after its bracket. Anything else is a plain bracket.
    fn counts(&mut self, at: usize) -> Result<Option<(usize, Option<usize>)>, PatternError> {
        let Some(length) = self.text[self.at..].find('}') else { return Ok(None) };
        let inside = &self.text[self.at..self.at + length];
        let (min, max) = inside.split_once(',').unwrap_or((inside, inside));
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if min.is_empty() || !digits(min) || !digits(max) {
            return Ok(None);
        }
        let number = |s: &str| s.parse().ok().filter(|&n: &usize| n <= MAX_REPEAT);
        let highest = if max.is_empty() { Some(None) } else { number(max).map(Some) };
        let (Some(min), Some(max)) = (number(min), highest) else {
            return wrong(at, "a repetition counts to 1000 at most");
        };
        if max.is_some_and(|max| max < min) {
            return wrong(at, "the counts of this repetition are the wrong way round");
        }
        self.at += length + 1;
        Ok(Some((min, max)))
    }

    fn repeat(
        &mut self,
        at: usize,
        atom: Atom,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    ) -> Result<(), PatternError> {
        let ops = &mut self.pattern.ops;
        let length = ops.len() - atom.start;
        if atom.start + max.unwrap_or(min + 1) * (length + 1) >= MAX_PROGRAM {
            return wrong(at, "the pattern is too large");
        }
        let code = ops.split_off(atom.start);
        (0..min).for_each(|_| ops.extend_from_slice(&code));
        match max {
            // A loop around what can match nothing needs a copy of its own, or its first pass would hide the others.
            None if min > 0 && !atom.empty => {
                let back = -(length as i32);
                ops.push(if greedy { Op::Split(back, 1) } else { Op::Split(1, back) });
            }
            None => {
                ops.push(split(1, length + 2, greedy));
                ops.extend_from_slice(&code);
                ops.push(Op::Jump(-(length as i32 + 1)));
            }
            Some(max) => {
                for left in (1..=max - min).rev() {
                    ops.push(split(1, left * (length + 1), greedy));
                    ops.extend_from_slice(&code);
                }
            }
        }
        Ok(())
    }

    /// Reads what follows a backslash.
    fn escape(&mut self, at: usize) -> Result<Escaped, PatternError> {
        let Some(c) = self.next() else { return wrong(at, "a backslash at the end escapes nothing") };
        Ok(match c {
            'd' | 'D' => Escaped::Item(Item::Digit(c == 'd')),
            'w' | 'W' => Escaped::Item(Item::Word(c == 'w')),
            's' | 'S' => Escaped::Item(Item::Blank(c == 's')),
            'b' | 'B' => Escaped::Edge(c == 'b'),
            'n' => Escaped::Char('\n'),
            'r' => Escaped::Char('\r'),
            't' => Escaped::Char('\t'),
            'f' => Escaped::Char('\u{C}'),
            'v' => Escaped::Char('\u{B}'),
            'x' | 'u' => {
                let rest = &self.text[self.at..];
                let (digits, length) = if let Some(inside) = rest.strip_prefix('{') {
                    inside.split_once('}').map_or(("", 0), |(digits, _)| (digits, digits.len() + 2))
                } else {
                    let length = if c == 'x' { 2 } else { 4 };
                    (rest.get(..length).unwrap_or(""), length)
                };
                let hex = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit());
                let code = if hex { u32::from_str_radix(digits, 16).ok() } else { None };
                let Some(c) = code.and_then(char::from_u32) else {
                    return wrong(at, "this is not the number of a character");
                };
                self.at += length;
                Escaped::Char(c)
            }
            '1'..='9' => return wrong(at, "a pattern cannot refer back to a group"),
            c if c.is_alphanumeric() => return wrong(at, "there is no such escape"),
            c => Escaped::Char(c),
        })
    }

    /// Reads `[...]` after its first bracket.
    fn set(&mut self, open: usize) -> Result<(), PatternError> {
        let (negated, mut items) = (self.eat("^"), Vec::new());
        let first = self.at;
        loop {
            let at = self.at;
            let Some(c) = self.next() else { return wrong(open, "this set is not closed") };
            if c == ']' && at > first {
                break;
            }
            let from = match self.member(at, c)? {
                Item::Range(from, _) => from,
                item => {
                    items.push(item);
                    continue;
                }
            };
            let rest = &self.text[self.at..];
            let mut to = from;
            if rest.starts_with('-') && !rest.starts_with("-]") && rest.len() > 1 {
                let dash = self.at;
                self.at += 1;
                let at = self.at;
                let Some(c) = self.next() else { return wrong(open, "this set is not closed") };
                match self.member(at, c)? {
                    Item::Range(end, _) => to = end,
                    // `[a-\d]` holds a dash.
                    _ => self.at = dash,
                }
                if self.at == dash {
                    self.at += 1;
                    items.push(Item::Range('-', '-'));
                }
            }
            if to < from {
                return wrong(at, "this range runs backward");
            }
            items.push(Item::Range(from, to));
        }
        self.push_set(open, items, negated)
    }

    /// One member of a set; a single character is a range of one.
    fn member(&mut self, at: usize, c: char) -> Result<Item, PatternError> {
        let c = if c == '\\' {
            match self.escape(at)? {
                Escaped::Char(c) => c,
                Escaped::Item(item) => return Ok(item),
                Escaped::Edge(_) => return wrong(at, "a set holds characters only"),
            }
        } else {
            c
        };
        if matches!(c, '\n' | '\r') {
            return wrong(at, "a set cannot hold a line break; write \\n outside of it");
        }
        Ok(Item::Range(c, c))
    }
}

/// The ways to match that are open at one place, the preferred first.
struct Threads {
    list: Vec<u32>,
    // The mark of the last place each instruction was reached at.
    seen: Vec<u32>,
    mark: u32,
    // What each instruction's thread has saved.
    saved: Vec<u32>,
}

impl Threads {
    fn new(ops: usize, slots: usize) -> Self {
        Self { list: Vec::with_capacity(ops), seen: vec![0; ops], mark: 0, saved: vec![0; ops * slots] }
    }

    fn clear(&mut self) {
        self.list.clear();
        self.mark += 1;
    }
}

enum Visit {
    Go(u32),
    Restore(u32, u32),
}

/// A place in a group that did not take part.
const NOWHERE: u32 = u32::MAX;

/// How far a search got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Found(std::ops::Range<usize>),
    Nothing,
    /// It goes on with the next call.
    Unfinished,
}

/// Runs a pattern. It holds a few numbers for each instruction and none for the text.
pub struct Matcher {
    pattern: Rc<Pattern>,
    slots: usize,
    now: Threads,
    next: Threads,
    stack: Vec<Visit>,
    current: Vec<u32>,
    found: Vec<u32>,
    // Steps that are left.
    steps: usize,
    // Where the search at hand began and where it is, and whether it has a match that may still get longer.
    from: usize,
    at: usize,
    matched: bool,
}

impl Matcher {
    /// Keeps the text of groups below `groups`, at most [`GROUPS`]; group 0 is the whole match. `length` is that of all
    /// text to search.
    pub fn new(pattern: Rc<Pattern>, groups: usize, length: usize) -> Self {
        let (ops, slots) = (pattern.ops.len(), groups.clamp(1, GROUPS) * 2);
        Self {
            pattern,
            slots,
            now: Threads::new(ops, slots),
            next: Threads::new(ops, slots),
            stack: Vec::new(),
            current: vec![NOWHERE; slots],
            found: vec![NOWHERE; slots],
            steps: MAX_STEPS + length.saturating_mul(STEPS_PER_BYTE),
            from: 0,
            at: 0,
            matched: false,
        }
    }

    /// The steps that are left.
    pub(crate) fn steps(&self) -> usize {
        self.steps
    }

    /// What a group of the last match holds.
    pub fn group(&self, number: usize) -> Option<std::ops::Range<usize>> {
        let (&start, &end) = (self.found.get(number * 2)?, self.found.get(number * 2 + 1)?);
        (start != NOWHERE && end != NOWHERE).then_some(start as usize..end as usize)
    }

    /// The first match in `text` that starts at `from` or after it and ends at `end` or before it. What stands around
    /// the two still counts for anchors and words.
    pub fn search(&mut self, text: &str, from: usize, end: usize) -> Result<Option<std::ops::Range<usize>>, TooLong> {
        self.begin(from);
        match self.go_on(text, end, usize::MAX)? {
            Outcome::Found(range) => Ok(Some(range)),
            _ => Ok(None),
        }
    }

    /// Starts a search at `from`, which [`Self::go_on`] then does.
    pub fn begin(&mut self, from: usize) {
        (self.from, self.at, self.matched) = (from, from, false);
        self.now.clear();
    }

    /// Goes on with the search that began last, for about `work` steps. `text` and `end` are the same each time.
    pub fn go_on(&mut self, text: &str, end: usize, work: usize) -> Result<Outcome, TooLong> {
        let (pattern, bytes) = (Rc::clone(&self.pattern), text.as_bytes());
        let (from, mut at, mut matched) = (self.from, self.at, self.matched);
        let mut left = work;
        loop {
            if left == 0 {
                (self.at, self.matched) = (at, matched);
                return Ok(Outcome::Unfinished);
            }
            if self.now.list.is_empty() {
                if matched {
                    break;
                }
                if let Some(first) = &pattern.first {
                    let near = &bytes[at..end.min(at.saturating_add(SKIP))];
                    let skipped = near.iter().position(|&b| first[b as usize]);
                    at += skipped.unwrap_or(near.len());
                    if skipped.is_none() {
                        if at == end {
                            break;
                        }
                        left = left.saturating_sub(near.len() / SKIPPED_PER_STEP + 1);
                        continue;
                    }
                    // What was found out about the place before does not hold here.
                    self.now.clear();
                }
            }
            let c = match bytes[..end].get(at) {
                Some(&b) if b < 0x80 => Some(char::from(b)),
                Some(_) => text[at..].chars().next(),
                None => None,
            };
            let before = self.steps;
            // A match never starts between the two characters of a line break.
            let splits = at > from && bytes.get(at) == Some(&b'\n') && bytes[at - 1] == b'\r';
            if !matched && !splits && pattern.first.as_ref().is_none_or(|first| at < end && first[bytes[at] as usize]) {
                self.current.fill(NOWHERE);
                self.follow(text, at, 0, false);
            }
            let after = at + c.map_or(0, char::len_utf8);
            let low = c.map(|c| if pattern.fold { folded(c) } else { c });
            self.next.clear();
            for i in 0..self.now.list.len() {
                let op = self.now.list[i] as usize;
                let saved = op * self.slots..(op + 1) * self.slots;
                let goes_on = match pattern.ops[op] {
                    Op::Char(wanted) => low == Some(wanted),
                    Op::Set(set) => c.is_some_and(|c| pattern.sets[set as usize].holds(c, pattern.fold)),
                    _ => {
                        // The ways after this one are worse than it.
                        self.found.copy_from_slice(&self.now.saved[saved]);
                        matched = true;
                        break;
                    }
                };
                if goes_on {
                    self.current.copy_from_slice(&self.now.saved[saved]);
                    self.follow(text, after, op + 1, true);
                }
            }
            self.steps = self.steps.saturating_sub(self.now.list.len());
            if self.steps == 0 {
                return Err(TooLong);
            }
            left = left.saturating_sub(before - self.steps);
            std::mem::swap(&mut self.now, &mut self.next);
            if c.is_none() {
                break;
            }
            at = after;
        }
        Ok(self.group(0).filter(|_| matched).map_or(Outcome::Nothing, Outcome::Found))
    }

    /// Adds every instruction that reads a character and can be reached from `op` without reading one.
    fn follow(&mut self, text: &str, at: usize, op: usize, next: bool) {
        let threads = if next { &mut self.next } else { &mut self.now };
        let bytes = text.as_bytes();
        let word_before = || text[..at].chars().next_back().is_some_and(is_word);
        let word_after = || text[at..].chars().next().is_some_and(is_word);
        self.stack.push(Visit::Go(op as u32));
        while let Some(visit) = self.stack.pop() {
            let op = match visit {
                Visit::Go(op) => op,
                Visit::Restore(slot, old) => {
                    self.current[slot as usize] = old;
                    continue;
                }
            };
            let index = op as usize;
            if std::mem::replace(&mut threads.seen[index], threads.mark) == threads.mark {
                continue;
            }
            self.steps = self.steps.saturating_sub(1);
            let passes = match self.pattern.ops[index] {
                Op::Split(first, second) => {
                    self.stack.push(Visit::Go(op.wrapping_add_signed(second)));
                    self.stack.push(Visit::Go(op.wrapping_add_signed(first)));
                    false
                }
                Op::Jump(by) => {
                    self.stack.push(Visit::Go(op.wrapping_add_signed(by)));
                    false
                }
                Op::Save(slot) => {
                    if let Some(place) = self.current.get_mut(slot as usize) {
                        self.stack.push(Visit::Restore(slot, *place));
                        *place = at as u32;
                    }
                    true
                }
                Op::LineStart => at == 0 || bytes[at - 1] == b'\n',
                Op::LineEnd => matches!(bytes[at..], [] | [b'\n', ..] | [b'\r', b'\n', ..]),
                Op::Edge(yes) => (word_before() != word_after()) == yes,
                Op::NoWordBefore => !word_before(),
                Op::NoWordAfter => !word_after(),
                Op::Char(_) | Op::Set(_) | Op::Match => {
                    threads.list.push(op);
                    threads.saved[index * self.slots..][..self.slots].copy_from_slice(&self.current);
                    false
                }
            };
            if passes {
                self.stack.push(Visit::Go(op + 1));
            }
        }
    }
}
