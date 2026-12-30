//! What the index keeps of a file: its types, their members and its imports, as numbers in one piece of memory.

use super::names::{Name, Names};
use crate::navigation::SymbolKind;
use std::ops::Range;

/// Files are under this size, so that an offset or a line leaves room for a few marks beside it.
pub(super) const MAX_TEXT: usize = 1 << PLACE_BITS;
const PLACE_BITS: u32 = 25;
const PLACE: u32 = (1 << PLACE_BITS) - 1;
/// Names of imports and supertypes have two marks beside them.
const NAME: u32 = (1 << 30) - 1;
const FIRST_MARK: u32 = 1 << 30;
const SECOND_MARK: u32 = 1 << 31;

// Where things are in the head, and the sizes of what follows it.
const LANGUAGE: usize = 0;
const PACKAGE: usize = 1;
const TYPES: usize = 2;
const IMPORTS: usize = 3;
const SUPERS: usize = 4;
const EXTRAS: usize = 5;
const STAMP: usize = 6;
const HEAD: usize = 8;
const TYPE: usize = 6;
const IMPORT: usize = 2;
const EXTRA: usize = 2;
const MEMBER: usize = 4;

/// Parameters that are not counted: a list with an open end, or with values for those left out.
pub(super) const ANY_COUNT: u8 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tongue {
    Java,
    Kotlin,
    Groovy,
}

const TONGUES: [Tongue; 3] = [Tongue::Java, Tongue::Kotlin, Tongue::Groovy];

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
    pub(super) is_static: bool,
    pub(super) is_private: bool,
    pub(super) is_public: bool,
    pub(super) params: u8,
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
        let fits = (words[LANGUAGE] as usize) < TONGUES.len()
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

    /// Eight bytes of the host's own, to know the file again by.
    pub(super) fn stamp(&self) -> [u8; 8] {
        let (first, second) = (self.0[STAMP].to_le_bytes(), self.0[STAMP + 1].to_le_bytes());
        std::array::from_fn(|at| if at < 4 { first[at] } else { second[at - 4] })
    }

    pub(super) fn set_stamp(&mut self, stamp: [u8; 8]) {
        for (word, bytes) in self.0[STAMP..HEAD].iter_mut().zip(stamp.as_chunks().0) {
            *word = u32::from_le_bytes(*bytes);
        }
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
        TONGUES[self.0[LANGUAGE] as usize]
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
            is_private: mark(2, 3),
            written: Written { name, is_array: mark(2, 4), is_call: mark(2, 5) },
            receiver,
            start: (w[2] & PLACE) as usize,
            line: (w[3] & PLACE) as usize,
            params: (w[3] >> PLACE_BITS) as u8 & 15,
            is_public: mark(3, 4),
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
    pub(super) fn map_names(&mut self, mut change: impl FnMut(Name) -> Name) {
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
        self.map_names(|name| {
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
    text: String,
    spans: Vec<Range<u32>>,
    pub(super) package: Spelled,
    pub(super) types: Vec<DraftType>,
    pub(super) imports: Vec<Import>,
    pub(super) supers: Vec<(Spelled, bool)>,
    /// Each with the number of its type.
    pub(super) members: Vec<(usize, Member)>,
}

impl Draft {
    pub(super) fn new(tongue: Tongue) -> Self {
        Self {
            tongue,
            text: String::new(),
            spans: vec![Range { start: 0, end: 0 }],
            package: 0,
            types: Vec::new(),
            imports: Vec::new(),
            supers: Vec::new(),
            members: Vec::new(),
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

    pub(super) fn into_record(mut self, names: &mut Names) -> Record {
        self.sort();
        self.record(names)
    }

    /// Puts the members in the order of their types.
    pub(super) fn sort(&mut self) {
        self.members.sort_by_key(|m| m.0);
    }

    /// Needs members in the order of their types.
    pub(super) fn record(&self, names: &mut Names) -> Record {
        let mut extras: Vec<u32> = Vec::new();
        let mut extra = |one: u32, other: u32| {
            extras.extend([one, other]);
            (extras.len() / EXTRA - 1) as u32
        };
        let place = |place: usize, marks: u32| place as u32 & PLACE | marks << PLACE_BITS;
        let bits = |bits: &[bool]| bits.iter().rev().fold(0, |all, &bit| all << 1 | u32::from(bit));
        let mut imports = Vec::with_capacity(self.imports.len() * IMPORT);
        for i in &self.imports {
            let renamed = i.name != i.alias;
            let marks = (u32::from(i.is_static) * FIRST_MARK) | (u32::from(renamed) * SECOND_MARK);
            imports.extend([i.path | marks, if renamed { extra(i.name, i.alias) } else { i.name }]);
        }
        let mut members = Vec::with_capacity(self.members.len() * MEMBER);
        for (_, m) in &self.members {
            let written = m.receiver.map_or(m.written.name, |receiver| extra(receiver, m.written.name));
            let marks = [m.is_static, m.is_private, m.written.is_array, m.written.is_call, m.receiver.is_some()];
            let kind = MEMBER_KINDS.iter().position(|&k| k == m.kind).unwrap_or(0) as u32;
            members.extend([
                m.name,
                written,
                place(m.start, kind | bits(&marks) << 2),
                place(m.line, u32::from(m.params) | bits(&[m.is_public, m.is_quoted, m.has_receiver]) << 4),
            ]);
        }
        let sizes = [self.types.len(), self.imports.len(), self.supers.len(), extras.len() / EXTRA];
        let rest = imports.len() + sizes[2] + extras.len() + members.len();
        let mut words = Vec::with_capacity(HEAD + sizes[0] * TYPE + rest);
        words.extend([self.tongue as u32, self.package]);
        words.extend(sizes.map(|size| size as u32));
        words.extend([0; HEAD - STAMP]);
        for (at, t) in self.types.iter().enumerate() {
            let kind = TYPE_KINDS.iter().position(|&k| k == t.kind).unwrap_or(0) as u32;
            let first = self.members.partition_point(|m| m.0 < at);
            let start = place(t.start, kind | bits(&[t.is_local, t.is_quoted]) << 3);
            words.extend([t.name, start, place(t.line, 0), t.outer as u32, first as u32, t.supers as u32]);
        }
        words.extend(imports);
        words.extend(self.supers.iter().map(|&(name, is_interface)| name | (u32::from(is_interface) * FIRST_MARK)));
        words.extend(extras);
        words.extend(members);
        let mut record = Record(words.into_boxed_slice());
        record.map_names(|name| names.hold(self.spelled(name)));
        for at in 0..record.type_count() {
            let (range, from) = (record.members_of(at), record.members_at());
            let members = &mut record.0[from + range.start * MEMBER..from + range.end * MEMBER];
            members.as_chunks_mut::<MEMBER>().0.sort_unstable_by_key(|w| (w[0], w[2] & PLACE));
        }
        record
    }
}
