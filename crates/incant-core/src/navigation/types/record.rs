//! What the index keeps of a file: its types, their members and its imports, as numbers in one piece of memory.

use super::names::{Name, Names};
use crate::navigation::SymbolKind;
use crate::sort::sort;
use std::ops::Range;

/// Offsets and lines are under this, which leaves room for a few marks beside them.
const PLACE_BITS: u32 = 25;
const PLACE: u32 = (1 << PLACE_BITS) - 1;
/// Names of imports and supertypes have two marks beside them.
const NAME: u32 = (1 << 30) - 1;
const FIRST_MARK: u32 = 1 << 30;
/// Set in what stands for parameters, which has a bit less.
const FIELD_MARK: u32 = 1 << 29;
const SECOND_MARK: u32 = 1 << 31;

// Where things are in the head, and the sizes of what follows it.
/// The language, and a mark beside it.
const LANGUAGE: usize = 0;
const PACKAGE: usize = 1;
const TYPES: usize = 2;
const IMPORTS: usize = 3;
const SUPERS: usize = 4;
const EXTRAS: usize = 5;
const STAMP: usize = 6;
const HASH: usize = 8;
const HEAD: usize = 10;
const TYPE: usize = 6;
const IMPORT: usize = 2;
const EXTRA: usize = 2;
const MEMBER: usize = 5;

/// Parameters that are not counted: a list with an open end, or with values for those left out.
pub(super) const ANY_COUNT: u8 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tongue {
    Java,
    Kotlin,
    Groovy,
}

const TONGUES: [Tongue; 3] = [Tongue::Java, Tongue::Kotlin, Tongue::Groovy];
/// Lombok makes methods from fields of the file.
const HAS_MADE: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TypeKind {
    Class,
    Interface,
    Enum,
    Record,
    Object,
    Companion,
    /// Another name for a type, which is its only supertype.
    Alias,
    /// What a file declares outside of types.
    File,
}

const TYPE_KINDS: [TypeKind; 8] = [
    TypeKind::Class,
    TypeKind::Interface,
    TypeKind::Enum,
    TypeKind::Record,
    TypeKind::Object,
    TypeKind::Companion,
    TypeKind::Alias,
    TypeKind::File,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MemberKind {
    Field,
    Constant,
    Method,
    Constructor,
}

const MEMBER_KINDS: [MemberKind; 4] =
    [MemberKind::Field, MemberKind::Constant, MemberKind::Method, MemberKind::Constructor];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Type {
    pub(super) name: Name,
    pub(super) kind: TypeKind,
    /// Declared in a function, or without a name.
    pub(super) is_local: bool,
    pub(super) start: usize,
    pub(super) line: usize,
    pub(super) is_quoted: bool,
    /// The number of the type around it, from 1; 0 for none.
    pub(super) outer: usize,
    members: usize,
    supers: usize,
}

/// A type as the code writes it, without what is in angle brackets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Written {
    /// 0 when it is not known.
    pub(super) name: Name,
    pub(super) is_array: bool,
    /// It is what a call of this name gives, which may be a function.
    pub(super) is_call: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Member {
    pub(super) name: Name,
    pub(super) kind: MemberKind,
    pub(super) start: usize,
    pub(super) line: usize,
    pub(super) is_quoted: bool,
    /// For Kotlin, whether `@JvmStatic` says so.
    pub(super) is_static: bool,
    /// Whether it is a property of Kotlin that others see as a field, by `const`, `lateinit` or `@JvmField`.
    pub(super) is_field: bool,
    pub(super) is_private: bool,
    pub(super) is_public: bool,
    pub(super) is_protected: bool,
    /// Whether it says that it overrides another one, which it has to in Kotlin.
    pub(super) is_override: bool,
    pub(super) params: u8,
    /// Stands for the types of the parameters; 0 when they are not known.
    pub(super) signature: u32,
    /// Whether a lambda given to it may know members of something else.
    pub(super) has_receiver: bool,
    pub(super) written: Written,
    /// The type that an extension of Kotlin is for.
    pub(super) receiver: Option<Name>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Import {
    /// The package, or the type for something in it.
    pub(super) path: Name,
    /// 0 for all there is in it.
    pub(super) name: Name,
    /// What the file calls it.
    pub(super) alias: Name,
    pub(super) is_static: bool,
}

/// How much of a word stands for the parameters; it has two marks beside it.
pub(super) const SIGNATURE: u32 = u32::MAX >> 3;

/// Whether two functions have parameters of the same types; `None` when that is not known. In Kotlin a type may have two
/// names.
pub(super) fn is_same(one: (Tongue, &Member), other: (Tongue, &Member)) -> Option<bool> {
    let known = one.1.signature != 0 && other.1.signature != 0;
    let is_equal = one.1.signature == other.1.signature;
    (known && (is_equal || (one.0 != Tongue::Kotlin && other.0 != Tongue::Kotlin))).then_some(is_equal)
}

#[derive(Clone)]
pub(super) struct Record(Box<[u32]>);

impl Record {
    pub(super) fn bytes(&self) -> usize {
        size_of_val(&*self.0) + size_of::<(u32, Self)>()
    }

    pub(super) fn words(&self) -> &[u32] {
        &self.0
    }

    /// Takes words that may be anything: every number that leads somewhere is held to what is there. `names` is how many
    /// names there are.
    pub(super) fn from_words(words: Box<[u32]>, names: usize) -> Option<Self> {
        let count = |what: usize, size: usize| (*words.get(what)? as usize).checked_mul(size);
        let types = count(TYPES, TYPE)?;
        let rest = [count(IMPORTS, IMPORT)?, count(SUPERS, 1)?, count(EXTRAS, EXTRA)?];
        let before = rest.iter().try_fold(HEAD.checked_add(types)?, |all, &one| all.checked_add(one))?;
        let members = words.len().checked_sub(before)?;
        let record = Self(words);
        let is_name = |name: Name| name as usize <= names;
        let (words, extras) = (&record.0, record.size(EXTRAS));
        // Those of a type are up to those of the next one.
        let (mut last, mut last_supers) = (0, 0);
        let has_order = record.types().enumerate().all(|(at, t)| {
            let is_next = t.members >= last && t.supers >= last_supers && (at > 0 || t.members + t.supers == 0);
            (last, last_supers) = (t.members, t.supers);
            is_next && is_name(t.name) && t.outer <= at
        });
        let has_types = record.type_count() > 0 || members + record.size(SUPERS) == 0;
        let fits = ((words[LANGUAGE] & !HAS_MADE) as usize) < TONGUES.len()
            && members % MEMBER == 0
            && has_order
            && has_types
            && last <= members / MEMBER
            && last_supers <= record.size(SUPERS)
            && is_name(words[PACKAGE]);
        let is_known = |name: Name, is_extra: bool| if is_extra { (name as usize) < extras } else { is_name(name) };
        let imports = words[record.imports_at()..record.supers_at()].as_chunks::<IMPORT>().0;
        let has_names = imports.iter().all(|w| is_name(w[0] & NAME) && is_known(w[1], w[0] & SECOND_MARK != 0))
            && words[record.supers_at()..record.extras_at()].iter().all(|w| is_name(w & NAME))
            && words[record.extras_at()..record.members_at()].iter().all(|&name| is_name(name));
        let members = words[record.members_at()..].as_chunks::<MEMBER>().0;
        let has_members = members.iter().all(|w| is_name(w[0]) && is_known(w[1], w[2] >> (PLACE_BITS + 6) & 1 != 0));
        (fits && has_names && has_members).then_some(record)
    }

    fn eight(&self, at: usize) -> u64 {
        u64::from(self.0[at]) | u64::from(self.0[at + 1]) << 32
    }

    /// Eight bytes of the host's own, to know the file again by.
    pub(super) fn stamp(&self) -> [u8; 8] {
        self.eight(STAMP).to_le_bytes()
    }

    pub(super) fn set_stamp(&mut self, stamp: [u8; 8]) {
        let stamp = u64::from_le_bytes(stamp);
        (self.0[STAMP], self.0[STAMP + 1]) = (stamp as u32, (stamp >> 32) as u32);
    }

    /// Stands for the text that was read.
    pub(super) fn hash(&self) -> u64 {
        self.eight(HASH)
    }

    fn size(&self, what: usize) -> usize {
        self.0[what] as usize
    }

    fn imports_at(&self) -> usize {
        HEAD + self.size(TYPES) * TYPE
    }

    fn supers_at(&self) -> usize {
        self.imports_at() + self.size(IMPORTS) * IMPORT
    }

    fn extras_at(&self) -> usize {
        self.supers_at() + self.size(SUPERS)
    }

    fn members_at(&self) -> usize {
        self.extras_at() + self.size(EXTRAS) * EXTRA
    }

    pub(super) fn tongue(&self) -> Tongue {
        TONGUES[(self.0[LANGUAGE] & !HAS_MADE) as usize]
    }

    /// Whether Lombok may make methods from the fields of the file.
    pub(super) fn has_made(&self) -> bool {
        self.0[LANGUAGE] & HAS_MADE != 0
    }

    pub(super) fn package(&self) -> Name {
        self.0[PACKAGE]
    }

    pub(super) fn type_count(&self) -> usize {
        self.size(TYPES)
    }

    pub(super) fn member_count(&self) -> usize {
        (self.0.len() - self.members_at()) / MEMBER
    }

    pub(super) fn type_at(&self, at: usize) -> Type {
        let w = &self.0[HEAD + at * TYPE..][..TYPE];
        Type {
            name: w[0],
            kind: TYPE_KINDS[(w[1] >> PLACE_BITS) as usize & 7],
            is_local: w[1] >> (PLACE_BITS + 3) & 1 != 0,
            is_quoted: w[1] >> (PLACE_BITS + 4) & 1 != 0,
            start: (w[1] & PLACE) as usize,
            line: (w[2] & PLACE) as usize,
            outer: w[3] as usize,
            members: w[4] as usize,
            supers: w[5] as usize,
        }
    }

    pub(super) fn types(&self) -> impl Iterator<Item = Type> {
        (0..self.type_count()).map(|at| self.type_at(at))
    }

    /// Whether a type is right in the file.
    pub(super) fn is_top(&self, t: &Type) -> bool {
        t.outer == 0 && !t.is_local && (self.tongue() == Tongue::Kotlin || t.kind != TypeKind::File)
    }

    /// The numbers of the members of a type, sorted by the numbers of their names.
    pub(super) fn members_of(&self, at: usize) -> Range<usize> {
        let end = if at + 1 < self.type_count() { self.type_at(at + 1).members } else { self.member_count() };
        self.type_at(at).members..end
    }

    fn member_name(&self, at: usize) -> Name {
        self.0[self.members_at() + at * MEMBER]
    }

    /// The members of a type with one name.
    pub(super) fn named(&self, at: usize, name: Name) -> Range<usize> {
        let all = self.members_of(at);
        let first = |is_found: &dyn Fn(Name) -> bool| {
            let (mut low, mut high) = (all.start, all.end);
            while low < high {
                let middle = (low + high) / 2;
                if is_found(self.member_name(middle)) { high = middle } else { low = middle + 1 }
            }
            low
        };
        let start = first(&|other| other >= name);
        if start == all.end || self.member_name(start) != name {
            return start..start;
        }
        start..first(&|other| other > name)
    }

    /// The numbers of all members with one name.
    pub(super) fn all_named(&self, name: Name) -> impl Iterator<Item = usize> {
        let members = self.0[self.members_at()..].as_chunks::<MEMBER>().0.iter().enumerate();
        members.filter(move |(_, w)| w[0] == name).map(|(at, _)| at)
    }

    /// The number of the type a member is in.
    pub(super) fn owner_of(&self, member: usize) -> usize {
        let (mut low, mut high) = (0, self.type_count());
        while low + 1 < high {
            let middle = (low + high) / 2;
            if self.type_at(middle).members <= member { low = middle } else { high = middle }
        }
        low
    }

    pub(super) fn start_of(&self, member: usize) -> usize {
        (self.0[self.members_at() + member * MEMBER + 2] & PLACE) as usize
    }

    pub(super) fn member(&self, at: usize) -> Member {
        let w = &self.0[self.members_at() + at * MEMBER..][..MEMBER];
        let mark = |word: usize, bit: u32| w[word] >> (PLACE_BITS + bit) & 1 != 0;
        let (name, receiver) = if mark(2, 6) {
            let extra = &self.0[self.extras_at() + w[1] as usize * EXTRA..][..EXTRA];
            (extra[1], Some(extra[0]))
        } else {
            (w[1], None)
        };
        Member {
            name: w[0],
            kind: MEMBER_KINDS[(w[2] >> PLACE_BITS) as usize & 3],
            is_static: mark(2, 2),
            is_field: w[4] & FIELD_MARK != 0,
            is_private: mark(2, 3),
            written: Written { name, is_array: mark(2, 4), is_call: mark(2, 5) },
            receiver,
            start: (w[2] & PLACE) as usize,
            line: (w[3] & PLACE) as usize,
            params: (w[3] >> PLACE_BITS) as u8 & 15,
            is_public: mark(3, 4),
            is_protected: w[4] & SECOND_MARK != 0,
            is_override: w[4] & FIRST_MARK != 0,
            signature: w[4] & SIGNATURE,
            is_quoted: mark(3, 5),
            has_receiver: mark(3, 6),
        }
    }

    pub(super) fn imports(&self) -> impl Iterator<Item = Import> {
        let all = &self.0[self.imports_at()..self.supers_at()];
        all.as_chunks::<IMPORT>().0.iter().map(|w| {
            let (mut name, mut alias) = (w[1], w[1]);
            if w[0] & SECOND_MARK != 0 {
                let extra = &self.0[self.extras_at() + w[1] as usize * EXTRA..][..EXTRA];
                (name, alias) = (extra[0], extra[1]);
            }
            Import { path: w[0] & NAME, name, alias, is_static: w[0] & FIRST_MARK != 0 }
        })
    }

    /// The supertypes of a type as they are written, and whether each is said to be an interface.
    pub(super) fn supers(&self, at: usize) -> impl Iterator<Item = (Name, bool)> {
        let from = self.type_at(at).supers;
        let to = if at + 1 < self.type_count() { self.type_at(at + 1).supers } else { self.size(SUPERS) };
        self.0[self.supers_at()..][from..to].iter().map(|w| (w & NAME, w & FIRST_MARK != 0))
    }

    /// Gives every name the number that `change` says.
    pub(super) fn map_names(&mut self, change: &mut dyn FnMut(Name) -> Name) {
        let (imports, supers) = (self.imports_at(), self.supers_at());
        let (extras, members) = (self.extras_at(), self.members_at());
        self.0[PACKAGE] = change(self.0[PACKAGE]);
        self.0[HEAD..imports].as_chunks_mut::<TYPE>().0.iter_mut().for_each(|w| w[0] = change(w[0]));
        for w in self.0[imports..supers].as_chunks_mut::<IMPORT>().0 {
            w[0] = (w[0] & !NAME) | change(w[0] & NAME);
            if w[0] & SECOND_MARK == 0 {
                w[1] = change(w[1]);
            }
        }
        self.0[supers..extras].iter_mut().for_each(|w| *w = (*w & !NAME) | change(*w & NAME));
        self.0[extras..members].iter_mut().for_each(|w| *w = change(*w));
        for w in self.0[members..].as_chunks_mut::<MEMBER>().0 {
            w[0] = change(w[0]);
            if w[2] >> (PLACE_BITS + 6) & 1 == 0 {
                w[1] = change(w[1]);
            }
        }
    }

    pub(super) fn let_go(mut self, names: &mut Names) {
        self.map_names(&mut |name| {
            names.drop(name);
            name
        });
    }
}

/// How an outline would call it.
pub(super) fn symbol_of(member: &Member, owner: TypeKind) -> SymbolKind {
    match member.kind {
        MemberKind::Method | MemberKind::Constructor => SymbolKind::Function,
        MemberKind::Field if owner == TypeKind::File => SymbolKind::Variable,
        MemberKind::Field | MemberKind::Constant => SymbolKind::Member,
    }
}

/// A name of a file that is being read. 0 is the empty one.
pub(super) type Spelled = u32;

pub(super) struct DraftType {
    pub(super) name: Spelled,
    pub(super) kind: TypeKind,
    pub(super) is_local: bool,
    pub(super) is_quoted: bool,
    pub(super) start: usize,
    pub(super) line: usize,
    pub(super) outer: usize,
    pub(super) supers: usize,
}

/// What is read of a file, before its names have numbers.
pub(super) struct Draft {
    pub(super) tongue: Tongue,
    pub(super) has_made: bool,
    text: String,
    spans: Vec<Range<u32>>,
    pub(super) package: Spelled,
    pub(super) types: Vec<DraftType>,
    pub(super) imports: Vec<Import>,
    pub(super) supers: Vec<(Spelled, bool)>,
    // Each with the number of its type.
    members: Vec<(u32, [u32; MEMBER])>,
    extras: Vec<u32>,
}

fn place(place: usize, marks: u32) -> u32 {
    place as u32 & PLACE | marks << PLACE_BITS
}

fn bits(bits: &[bool]) -> u32 {
    bits.iter().rev().fold(0, |all, &bit| all << 1 | u32::from(bit))
}

impl Draft {
    pub(super) fn new(tongue: Tongue) -> Self {
        Self {
            tongue,
            has_made: false,
            text: String::new(),
            spans: vec![Range { start: 0, end: 0 }],
            package: 0,
            types: Vec::new(),
            imports: Vec::new(),
            supers: Vec::new(),
            members: Vec::new(),
            extras: Vec::new(),
        }
    }

    pub(super) fn spell(&mut self, name: &str) -> Spelled {
        if name.is_empty() {
            return 0;
        }
        let start = self.text.len() as u32;
        self.text.push_str(name);
        self.spans.push(start..self.text.len() as u32);
        self.spans.len() as u32 - 1
    }

    pub(super) fn spelled(&self, name: Spelled) -> &str {
        let span = &self.spans[name as usize];
        &self.text[span.start as usize..span.end as usize]
    }

    pub(super) fn member_count(&self) -> usize {
        self.members.len()
    }

    /// Adds a member to the type with the number `owner`.
    pub(super) fn add(&mut self, owner: usize, m: &Member) {
        let written = m.receiver.map_or(m.written.name, |receiver| {
            self.extras.extend([receiver, m.written.name]);
            (self.extras.len() / EXTRA - 1) as u32
        });
        let marks = [m.is_static, m.is_private, m.written.is_array, m.written.is_call, m.receiver.is_some()];
        let kind = MEMBER_KINDS.iter().position(|&k| k == m.kind).unwrap_or(0) as u32;
        let words = [
            m.name,
            written,
            place(m.start, kind | bits(&marks) << 2),
            place(m.line, u32::from(m.params) | bits(&[m.is_public, m.is_quoted, m.has_receiver]) << 4),
            m.signature & SIGNATURE
                | (u32::from(m.is_field) * FIELD_MARK)
                | (u32::from(m.is_override) * FIRST_MARK)
                | (u32::from(m.is_protected) * SECOND_MARK),
        ];
        self.members.push((owner as u32, words));
    }

    /// Gives what is declared outside of functions, and with `deep` the types in them as well. `hash` stands for the
    /// text.
    pub(super) fn record(&self, names: &mut Names, hash: u64, deep: bool) -> Record {
        // The new number of each type from 1, or 0 for one that is left out.
        let (mut numbers, mut count) = (Vec::with_capacity(self.types.len()), 0);
        for t in &self.types {
            let is_kept = deep || !t.is_local && (t.outer == 0 || numbers[t.outer - 1] != 0);
            count += u32::from(is_kept);
            numbers.push(if is_kept { count } else { 0 });
        }
        // Sorted by their types and names.
        let mut order = Vec::with_capacity(self.members.len());
        for (at, (owner, words)) in (0..).zip(&self.members) {
            let number = numbers[*owner as usize];
            if number != 0 {
                order.push((u64::from(number) << 32 | u64::from(names.hold(self.spelled(words[0]))), at));
            }
        }
        sort(&mut order);
        let mut extras = self.extras.clone();
        let mut imports = Vec::with_capacity(self.imports.len() * IMPORT);
        for i in &self.imports {
            let renamed = i.name != i.alias;
            let marks = (u32::from(i.is_static) * FIRST_MARK) | (u32::from(renamed) * SECOND_MARK);
            if renamed {
                extras.extend([i.name, i.alias]);
            }
            imports.extend([i.path | marks, if renamed { (extras.len() / EXTRA - 1) as u32 } else { i.name }]);
        }
        let mut words = Vec::with_capacity(
            HEAD + count as usize * TYPE + imports.len() + self.supers.len() + extras.len() + order.len() * MEMBER,
        );
        let language = self.tongue as u32 | (u32::from(self.has_made) * HAS_MADE);
        words.extend([language, self.package, count, self.imports.len() as u32, 0]);
        words.extend([(extras.len() / EXTRA) as u32, 0, 0, hash as u32, (hash >> 32) as u32]);
        let mut supers = Vec::with_capacity(self.supers.len());
        for (at, t) in self.types.iter().enumerate().filter(|&(at, _)| numbers[at] != 0) {
            let kind = TYPE_KINDS.iter().position(|&k| k == t.kind).unwrap_or(0) as u32;
            let first = order.partition_point(|m| m.0 >> 32 < u64::from(numbers[at]));
            let start = place(t.start, kind | bits(&[t.is_local, t.is_quoted]) << 3);
            let outer = if t.outer == 0 { 0 } else { numbers[t.outer - 1] };
            words.extend([t.name, start, place(t.line, 0), outer, first as u32, supers.len() as u32]);
            let end = self.types.get(at + 1).map_or(self.supers.len(), |next| next.supers);
            let own = self.supers[t.supers..end].iter();
            supers.extend(own.map(|&(name, is_interface)| name | (u32::from(is_interface) * FIRST_MARK)));
        }
        words[SUPERS] = supers.len() as u32;
        words.extend(imports);
        words.extend(supers);
        words.extend(extras);
        order.iter().for_each(|&(_, at)| words.extend(self.members[at as usize].1));
        let mut record = Record(words.into_boxed_slice());
        let from = record.members_at();
        // Those of members have a number already, which is counted.
        for (w, (key, _)) in record.0[from..].as_chunks_mut::<MEMBER>().0.iter_mut().zip(&order) {
            w[0] = *key as Name | FIRST_MARK;
        }
        record.map_names(&mut |name| {
            if name & FIRST_MARK != 0 { name & NAME } else { names.hold(self.spelled(name)) }
        });
        record
    }
}
