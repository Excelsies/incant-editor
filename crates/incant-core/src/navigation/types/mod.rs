//! Finds declarations by the types of a whole project, for Java, Kotlin and Groovy.
//!
//! [`TypeIndex`] knows the types of the files it is given: what they are called, what they inherit from and what they
//! declare. It keeps no text. [`CodeReader`] reads a file whose code is asked about, and [`TypeIndex::ask`] tells what a
//! name in it means. What is not certain is said to be so, and never guessed.

mod code;
mod family;
mod find;
mod memory;
mod names;
mod outside;
mod read;
mod record;
mod scope;
mod store;
#[cfg(test)]
mod tests;
mod tops;

pub use family::{ALSO_ELSEWHERE, Family, FamilyReader, HAS_GAPS, Kept, NO_NAME, Verdict};
pub use store::{IndexReader, IndexWriter, StoreError};

use super::SymbolKind;
use super::words::{Words, follow};
use crate::sort::{by_key, sort};
use crate::syntax::{Highlighter, Language, Lexer, State, Token};
use crate::text::Text;
use code::{Code, Meaning, Place};
use names::{Name, Names};
use read::Reader;
use record::{Record, Tongue, TypeKind, symbol_of};
use scope::Brackets;
use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use tops::Tops;

/// A file is smaller than this: much code in one line holds others up while it is read.
pub const MAX_TYPED_FILE: usize = 2 * 1024 * 1024;
/// The number of a file that the index does not hold.
pub const NO_FILE: u32 = u32::MAX;
/// How many steps are done for one name before it is not known.
const WORK: usize = 2_000_000;
/// Bytes that cost as much to read as one line does at least.
const LINE: usize = 40;

fn tongue_of(language: &Language) -> Option<Tongue> {
    match language.name {
        "Java" => Some(Tongue::Java),
        "Kotlin" => Some(Tongue::Kotlin),
        "Groovy" => Some(Tongue::Groovy),
        _ => None,
    }
}

/// Whether the index can read files of a language.
pub fn has_types(language: &Language) -> bool {
    tongue_of(language).is_some()
}

/// What is left to be done for a question, in looks at something. Words count those at them by themselves, and what a
/// [`Finder`](find::Finder) hands out of the index does. So nothing goes over either without taking of this.
struct Work<'a> {
    left: Cell<usize>,
    // What was left when a question was given up.
    rest: Cell<usize>,
    words: Option<&'a Words>,
    // The looks at words that are taken off.
    seen: Cell<usize>,
}

/// Looks at words that take as long as one step, which is up to 20 ns. What else is done counts as many as it takes.
const LOOKS: usize = 8;

impl<'a> Work<'a> {
    fn new(steps: usize, words: Option<&'a Words>) -> Self {
        let seen = Cell::new(words.map_or(0, Words::looks));
        Self { left: Cell::new(steps * LOOKS), rest: Cell::new(0), words, seen }
    }

    /// False when nothing is left.
    fn look(&self, amount: usize) -> bool {
        let looks = self.words.map_or(0, Words::looks);
        let more = looks.wrapping_sub(self.seen.replace(looks));
        self.left.set(self.left.get().saturating_sub(amount.saturating_add(more)));
        self.left.get() > 0
    }

    /// The same for steps.
    fn spend(&self, steps: usize) -> bool {
        self.look(steps.saturating_mul(LOOKS))
    }

    /// How many steps are left; none only when nothing is.
    fn left(&self) -> usize {
        self.look(0);
        self.left.get().div_ceil(LOOKS)
    }

    fn is_done(&self) -> bool {
        !self.look(0)
    }

    /// Ends the question at hand, to which there is no answer however much is left.
    fn give_up(&self) {
        self.rest.set(self.rest.get().max(self.left.replace(0)));
    }

    /// Goes on behind a question that was given up, with what was left then.
    fn go_on(&self) {
        self.left.set(self.left.get().max(self.rest.replace(0)));
    }

    fn renew(&self, steps: usize) {
        self.look(0);
        self.left.set(steps * LOOKS);
    }
}

/// Numbers by two others. All maps of the index are of this kind, as Rust builds the code for each kind anew.
type Map = HashMap<(u64, u32), u32>;

/// A number for a text.
#[derive(Clone)]
struct Sum(u64);

impl Sum {
    fn new() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }

    fn mix(&mut self, word: u64) {
        self.0 = (self.0 ^ word).wrapping_mul(0xFF51_AFD7_ED55_8CCD).rotate_left(29);
    }

    /// Adds one piece; how the bytes are cut into pieces counts.
    fn add(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        words.iter().for_each(|&word| self.mix(u64::from_le_bytes(word)));
        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        self.mix(u64::from_le_bytes(last));
        self.mix(bytes.len() as u64);
    }

    fn of(bytes: &[u8]) -> u64 {
        let mut sum = Self::new();
        sum.add(bytes);
        sum.0
    }
}

/// A file whose code is asked about, in the place of what the index knows of it.
struct Lent {
    /// The number of its reader.
    reader: u64,
    slot: u32,
    /// What the index knew; nothing when that is not in it.
    old: Option<Record>,
    /// Where the names of what it declares start, each with the number of the type, or that of the member behind all types.
    declared: Vec<(u64, u32)>,
    /// The names of types in functions, each with the number of its body.
    locals: Vec<(u64, u32)>,
}

/// The types of a project.
pub struct TypeIndex {
    // Each with its number, in any order. What is said of files below goes by their places here, their slots.
    files: Vec<(u32, Record)>,
    slots: Map,
    tops: Tops,
    names: Names,
    version: u64,
    lent: Option<Lent>,
    // How often something was lent. Each time, names and files may get other numbers.
    lends: u64,
}

impl Default for TypeIndex {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeSizes {
    pub files: usize,
    pub types: usize,
    pub members: usize,
    pub names: usize,
    pub bytes: usize,
}

/// Where something is declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TypedPlace {
    /// [`NO_FILE`] for the file asked about.
    pub file: u32,
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub kind: SymbolKind,
}

/// What is known of a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knowledge {
    /// Nothing: it may be any declaration of that name. The places are those of the file asked about.
    Unknown,
    /// It is one of the places.
    Known,
    /// It is declared outside of the project.
    Outside,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedAnswer {
    pub knowledge: Knowledge,
    pub places: Vec<TypedPlace>,
    /// How many of the first places are those that the types lead to, when the name is not known.
    pub likely: usize,
    /// What else files may call the same: `size` for `getSize`, and for `B` of `import a.A as B` the name `A`.
    pub others: Vec<String>,
}

impl TypedAnswer {
    /// Takes away the places by name that the types led to as well.
    pub fn drop_twice(&mut self) {
        let (mut likely, mut at) = (self.places[..self.likely].to_vec(), 0);
        likely.sort_unstable();
        self.places.retain(|place| {
            at += 1;
            at <= likely.len() || likely.binary_search(place).is_err()
        });
    }
}

impl TypeIndex {
    pub fn new() -> Self {
        Self {
            files: Vec::new(),
            slots: Map::new(),
            tops: Tops::default(),
            names: Names::new(),
            version: 0,
            lent: None,
            lends: 0,
        }
    }

    /// The files that it was given, from a slot on.
    fn given(&self, from: usize) -> impl Iterator<Item = (u32, &Record)> {
        let lent = self.lent.as_ref();
        self.files.iter().enumerate().skip(from).filter_map(move |(slot, (file, record))| match lent {
            Some(lent) if lent.slot as usize == slot => Some((*file, lent.old.as_ref()?)),
            _ => Some((*file, record)),
        })
    }

    /// How many files it knows.
    pub fn len(&self) -> usize {
        self.files.len() - usize::from(self.lent.as_ref().is_some_and(|lent| lent.old.is_none()))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many files, types, members and names it holds, and the bytes they take.
    pub fn sizes(&mut self) -> TypeSizes {
        self.take_back();
        self.settle();
        let records = || self.files.iter().map(|file| &file.1);
        TypeSizes {
            files: self.files.len(),
            types: records().map(Record::type_count).sum(),
            members: records().map(Record::member_count).sum(),
            names: self.names.len(),
            bytes: records().map(Record::bytes).sum::<usize>()
                + self.names.bytes_used()
                + self.tops.bytes_used()
                + self.slots.capacity() * size_of::<((u64, u32), u32)>(),
        }
    }

    fn slot_of(&self, file: u32) -> Option<u32> {
        self.slots.get(&(u64::from(file), 0)).copied()
    }

    pub fn holds(&self, file: u32) -> bool {
        self.slot_of(file).is_some()
    }

    /// Whether it knows of a file, and by another text than this one.
    pub fn has_other_text(&self, file: u32, text: &str) -> bool {
        self.has_other_hash(file, Sum::of(text.as_bytes()))
    }

    fn has_other_hash(&self, file: u32, hash: u64) -> bool {
        let old = self.lent.as_ref().filter(|lent| Some(lent.slot) == self.slot_of(file));
        let known = old.map_or_else(
            || self.slot_of(file).map(|slot| self.files[slot as usize].1.hash()),
            |lent| lent.old.as_ref().map(Record::hash),
        );
        known != Some(hash)
    }

    /// Changes with every file that is given or taken away.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Reads a whole file at once; [`TypeReader`] does so in steps. False when it is none that can be read.
    pub fn give(&mut self, file: u32, name: &str, language: &'static Language, text: &str) -> bool {
        self.forget(file);
        let Some(mut reader) = TypeReader::new(name, language, text) else { return false };
        while !reader.advance(text, usize::MAX) {}
        self.put(file, reader, [0; 8]);
        true
    }

    /// Takes in a file that is read, in place of what was known of it. The stamp is kept with it.
    pub fn put(&mut self, file: u32, reader: TypeReader, stamp: [u8; 8]) {
        self.take_back();
        let hash = Sum::of(reader.words.text_so_far().as_bytes());
        let mut record = reader.reader.draft.record(&mut self.names, hash, false);
        record.set_stamp(stamp);
        self.version += 1;
        self.add(file, record);
    }

    /// Puts a record in the place of the one that a file has.
    fn add(&mut self, file: u32, record: Record) {
        let slot = self.slot_of(file).unwrap_or(self.files.len() as u32);
        self.tops.change(slot);
        if let Some(own) = self.files.get_mut(slot as usize) {
            std::mem::replace(&mut own.1, record).let_go(&mut self.names);
        } else {
            self.files.push((file, record));
            self.slots.insert((u64::from(file), 0), slot);
        }
    }

    pub fn forget(&mut self, file: u32) {
        self.take_back();
        if let Some(slot) = self.slot_of(file) {
            self.version += 1;
            self.remove(slot);
        }
        if self.files.is_empty() {
            (self.names, self.tops) = (Names::new(), Tops::default());
        }
    }

    /// Takes a file away; the last one gets its slot.
    fn remove(&mut self, slot: u32) {
        let last = self.files.len() as u32 - 1;
        let (file, old) = self.files.swap_remove(slot as usize);
        old.let_go(&mut self.names);
        self.slots.remove(&(u64::from(file), 0));
        if slot < last {
            self.slots.insert((u64::from(self.files[slot as usize].0), 0), slot);
        }
        self.tops.change(slot);
        self.tops.change(last);
    }

    /// Takes in a file that it knows by another text than the one that was read. True when it did so.
    pub fn renew(&mut self, code: &CodeReader, file: u32) -> bool {
        if !self.holds(file) || !self.has_other_hash(file, code.hash) {
            return false;
        }
        self.take_back();
        let record = code.reader.draft.record(&mut self.names, code.hash, false);
        self.version += 1;
        self.add(file, record);
        true
    }

    /// Marks for all that a file declares, each with where its name starts, in that order. A mark is a number for the names
    /// around a declaration and its own, what it is and its parameters, so it stays when the text around it changes. Of
    /// several that are the same in that, each has a mark for this text only.
    pub fn marks(&mut self, file: u32) -> Vec<(u64, u32)> {
        self.take_back();
        let Some(slot) = self.slot_of(file) else { return Vec::new() };
        let record = &self.files[slot as usize].1;
        let short = |sum: &Sum| ((sum.0 ^ sum.0 >> 32) as u32).max(1);
        let mut all = Vec::with_capacity(record.type_count() + record.member_count());
        let mut paths: Vec<Sum> = Vec::with_capacity(record.type_count());
        for at in 0..record.type_count() {
            let t = record.type_at(at);
            let mut sum = if t.outer == 0 { Sum::new() } else { paths[t.outer - 1].clone() };
            sum.add(self.names.text(t.name).as_bytes());
            if t.name != 0 && t.kind != TypeKind::File {
                all.push((u64::from(short(&sum)), t.start as u32));
            }
            for member in record.members_of(at).map(|at| record.member(at)) {
                let mut own = sum.clone();
                own.add(self.names.text(member.name).as_bytes());
                own.mix(member.kind as u64 | u64::from(member.params) << 8 | u64::from(member.signature) << 16);
                if let Some(receiver) = member.receiver {
                    own.add(self.names.text(receiver).as_bytes());
                }
                all.push((u64::from(short(&own)), member.start as u32));
            }
            paths.push(sum);
        }
        sort(&mut all);
        let mut places = Vec::with_capacity(all.len());
        for same in all.chunk_by(|a, b| a.0 == b.0) {
            for &(mark, start) in same {
                let mut own = Sum(record.hash());
                own.mix(mark);
                own.mix(u64::from(start));
                places.push((u64::from(start), if same.len() == 1 { mark as u32 } else { short(&own) }));
            }
        }
        sort(&mut places);
        places
    }

    /// Where the declaration with a mark starts in what the index knows of a file, when it is the only one.
    pub fn marked(&mut self, file: u32, mark: u32) -> Option<usize> {
        let mut places = self.marks(file).into_iter().filter(|place| place.1 == mark);
        places.next().filter(|_| places.next().is_none()).map(|place| place.0 as usize)
    }

    /// Forgets all files.
    pub fn clear(&mut self) {
        *self = Self { version: self.version + 1, ..Self::new() };
    }

    /// Takes all that another index holds in place of its own.
    pub fn replace(&mut self, other: Self) {
        *self = Self { version: self.version + 1, ..other };
    }

    /// The numbers of its files and their stamps.
    pub fn stamps(&self) -> impl Iterator<Item = (u32, [u8; 8])> {
        self.given(0).map(|(file, record)| (file, record.stamp()))
    }

    fn settle(&mut self) {
        let files = &self.files;
        self.tops.settle(|slot| files.get(slot as usize).map(|file| &file.1));
    }

    /// Puts what `read` knows of a file in the place of what the index does, until something else is asked for.
    fn lend(&mut self, read: &CodeReader, file: u32) {
        if self.lent.as_ref().is_none_or(|lent| lent.reader != read.number || self.files[lent.slot as usize].0 != file)
        {
            self.take_back();
            let record = read.reader.draft.record(&mut self.names, read.hash, true);
            let (types, mut declared, mut locals) = (record.type_count(), Vec::new(), Vec::new());
            for at in 0..types {
                let t = record.type_at(at);
                declared.extend(record.members_of(at).map(|m| (record.start_of(m) as u64, (types + m) as u32)));
                if t.name != 0 && t.kind != TypeKind::File {
                    declared.push((t.start as u64, at as u32));
                }
            }
            for (at, body) in (0..).zip(&read.reader.bodies) {
                let t = record.type_at(body.owner);
                if t.is_local && t.name != 0 {
                    locals.push((u64::from(t.name), at));
                }
            }
            sort(&mut declared);
            sort(&mut locals);
            let known = self.slot_of(file);
            let slot = known.unwrap_or(self.files.len() as u32);
            let old = if known.is_some() {
                Some(std::mem::replace(&mut self.files[slot as usize].1, record))
            } else {
                self.files.push((file, record));
                None
            };
            self.tops.change(slot);
            self.lent = Some(Lent { reader: read.number, slot, old, declared, locals });
            self.lends += 1;
        }
        self.settle();
    }

    /// Ends [`Self::lend`].
    fn take_back(&mut self) {
        let Some(lent) = self.lent.take() else { return };
        self.tops.change(lent.slot);
        let own = match lent.old {
            Some(old) => Some(std::mem::replace(&mut self.files[lent.slot as usize].1, old)),
            None => self.files.pop().map(|file| file.1),
        };
        own.into_iter().for_each(|own| own.let_go(&mut self.names));
    }

    /// What a name in the code of a file means. `file` is the number of the file in the index, or [`NO_FILE`].
    pub fn ask(&mut self, code: &CodeReader, file: u32, name: Range<usize>) -> TypedAnswer {
        self.with(code, file, |code| {
            let meaning = code.meaning_of(name.clone());
            let mut answer = code.answer(meaning);
            let name = read::bare(code.w.slice(name));
            answer.others.retain(|other| other != name);
            if answer.knowledge == Knowledge::Unknown {
                let (index, record) = (code.finder.index(), code.finder.record(code.finder.own));
                let asked = Called::new(index, record.tongue(), name);
                index.named_in(&record, &asked, NO_FILE, &mut answer.places);
                answer.drop_twice();
            }
            answer
        })
    }

    /// Asks with what `read` knows of a file in the place of what the index does.
    fn with<T>(&mut self, read: &CodeReader, file: u32, ask: impl FnOnce(&mut Code) -> T) -> T {
        self.lend(read, file);
        let work = Work::new(WORK, Some(&read.words));
        ask(&mut Code::new(self, read, &work))
    }

    /// Adds the declarations in files that are not `own` that `language` calls `name`, whatever type they are in. Looks
    /// at about `amount` declarations from a place on, 0 at first, and gives the one to go on with.
    pub fn named(
        &self,
        name: &str,
        language: &Language,
        own: u32,
        from: u32,
        amount: usize,
        places: &mut Vec<TypedPlace>,
    ) -> Option<u32> {
        let asked = Called::new(self, tongue_of(language)?, read::bare(name));
        if asked.own == 0 && asked.others.is_empty() {
            return None;
        }
        let mut left = amount;
        for (at, (file, record)) in (from..).zip(self.given(from as usize)) {
            if left == 0 {
                return Some(at);
            }
            left = left.saturating_sub(1 + record.member_count() / 8 + record.type_count());
            if file != own {
                self.named_in(record, &asked, file, places);
            }
        }
        None
    }

    /// Adds the declarations of a file that go by a name.
    fn named_in(&self, record: &Record, asked: &Called, file: u32, places: &mut Vec<TypedPlace>) {
        let types = record.types().enumerate();
        let types = types.filter(|(_, t)| asked.own != 0 && t.name == asked.own && t.kind != TypeKind::File);
        let mut own: Vec<_> = types.map(|(at, _)| self.place_of_type(record, at, file)).collect();
        if asked.own != 0 {
            own.extend(record.all_named(asked.own).map(|at| self.place_of_member(record, at, file)));
        }
        by_key(&mut own, |place| place.start as u64);
        places.append(&mut own);
        for &other in &asked.others {
            let is_called_so = |&at: &usize| {
                let member = record.member(at);
                let names = find::all_names(record, self.names.text(other), Some(&member));
                find::names_in(Some(asked.tongue), record.tongue(), Some(&member), names).contains(&asked.text)
            };
            places
                .extend(record.all_named(other).filter(is_called_so).map(|at| self.place_of_member(record, at, file)));
        }
    }

    fn place_of_type(&self, record: &Record, at: usize, file: u32) -> TypedPlace {
        let t = record.type_at(at);
        let name = self.names.text(t.name);
        let (length, kind) = match t.kind {
            TypeKind::File => (0, SymbolKind::Module),
            _ if t.is_local && name.is_empty() => (0, SymbolKind::Type),
            // One without a name of its own.
            TypeKind::Companion if t.is_quoted && name == "Companion" => ("object".len(), SymbolKind::Type),
            _ => (name.len() + 2 * usize::from(t.is_quoted), SymbolKind::Type),
        };
        TypedPlace { file, start: t.start, end: t.start + length, line: t.line, kind }
    }

    fn place_of_member(&self, record: &Record, at: usize, file: u32) -> TypedPlace {
        let m = record.member(at);
        let kind = symbol_of(&m, record.type_at(record.owner_of(at)).kind);
        let end = m.start + self.names.text(m.name).len() + 2 * usize::from(m.is_quoted);
        TypedPlace { file, start: m.start, end, line: m.line, kind }
    }
}

/// A name as files of a language use it.
struct Called {
    tongue: Tongue,
    text: String,
    /// Its number, or 0 when nothing has it.
    own: Name,
    /// Those of other names that what is meant may have.
    others: Vec<Name>,
}

impl Called {
    fn new(index: &TypeIndex, tongue: Tongue, text: &str) -> Self {
        let others = find::called(text).into_iter().filter(|other| other != text);
        let mut others: Vec<_> = others.map(|other| index.names.find(&other)).filter(|&other| other != 0).collect();
        others.sort_unstable();
        others.dedup();
        Self { tongue, text: text.to_owned(), own: index.names.find(text), others }
    }
}

impl Code<'_> {
    fn answer(&self, meaning: Meaning) -> TypedAnswer {
        let (found, knowledge) = match meaning {
            Meaning::Known(found, true) => (found, Knowledge::Known),
            // Those that nothing else rules out.
            Meaning::Known(found, false) => (found, Knowledge::Unknown),
            Meaning::Outside => (Vec::new(), Knowledge::Outside),
            _ => (Vec::new(), Knowledge::Unknown),
        };
        let mut others = Vec::new();
        let mut places = Vec::with_capacity(found.len());
        for place in found {
            places.push(match place {
                Place::Local(local) => {
                    let (start, end) = (self.w.start(local.word), self.w.end(local.word));
                    let line = self.w.slice(0..start).bytes().filter(|&b| b == b'\n').count();
                    TypedPlace { file: NO_FILE, start, end, line, kind: local.kind }
                }
                Place::Type(ty) => {
                    let record = self.finder.record(ty.file);
                    others.push(self.finder.text(record.type_at(ty.at).name).to_owned());
                    self.finder.index().place_of_type(&record, ty.at, self.shown(ty.file))
                }
                Place::Member(ty, member) => {
                    let record = self.finder.record(ty.file);
                    let own = record.member(member);
                    let name = self.finder.text(own.name);
                    others.extend(find::all_names(&record, name, Some(&own)));
                    self.finder.index().place_of_member(&record, member, self.shown(ty.file))
                }
            });
        }
        // Those of the document come first.
        by_key(&mut places, |place| u64::from(place.file.wrapping_add(1)) << 32 | place.start as u64);
        places.dedup();
        only_once(&mut others);
        let likely = if knowledge == Knowledge::Unknown { places.len() } else { 0 };
        TypedAnswer { knowledge, places, likely, others }
    }

    fn shown(&self, file: u32) -> u32 {
        if file == self.finder.own { NO_FILE } else { self.finder.index().files[file as usize].0 }
    }
}

fn last_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Takes away names that stand in a list before.
fn only_once(names: &mut Vec<String>) {
    let mut kept: Vec<String> = Vec::new();
    for name in names.drain(..) {
        if !kept.contains(&name) {
            kept.push(name);
        }
    }
    *names = kept;
}

/// Reads the types of a file that is not open, in steps.
pub struct TypeReader {
    lexer: &'static Lexer,
    state: State,
    tokens: Vec<Token>,
    at: usize,
    words: Words,
    reader: Reader,
}

impl TypeReader {
    /// `None` when the index does not read such files, or not one of this size.
    pub fn new(name: &str, language: &'static Language, text: &str) -> Option<Self> {
        let tongue = tongue_of(language).filter(|_| text.len() < MAX_TYPED_FILE)?;
        // One for each language, as making it takes as long as reading a small file.
        static LEXERS: [OnceLock<Lexer>; 3] = [const { OnceLock::new() }; 3];
        let lexer = LEXERS[tongue as usize].get_or_init(|| Lexer::new(language));
        let (words, reader) = (Words::over(text), Reader::new(tongue, name));
        Some(Self { lexer, state: State::default(), tokens: Vec::new(), at: 0, words, reader })
    }

    /// For questions about its code, when it has read all.
    pub fn into_code(self) -> CodeReader {
        let mut code =
            CodeReader { words: self.words, has_words: true, reader: self.reader, ..CodeReader::empty(Tongue::Java) };
        code.has_read();
        code
    }

    /// Reads about `amount` lines more of the text it was made for; true when all is read.
    pub fn advance(&mut self, text: &str, amount: usize) -> bool {
        let mut left = amount;
        while self.at < text.len() && left > 0 {
            let whole = text[self.at..].split_inclusive('\n').next().unwrap_or("");
            self.state = follow(self.lexer, super::scan::without_break(whole), self.state, &mut self.tokens);
            self.words.take_line(whole, &self.tokens);
            self.at += whole.len();
            left = left.saturating_sub(1 + whole.len() / LINE);
        }
        left > 0 && self.reader.advance(&self.words, left.saturating_mul(10))
    }
}

/// Reads a file whose code is asked about, in steps.
pub struct CodeReader {
    words: Words,
    has_words: bool,
    reader: Reader,
    brackets: Brackets,
    // One that no other reader has.
    number: u64,
    // Stands for the text.
    hash: u64,
}

impl CodeReader {
    fn empty(tongue: Tongue) -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self {
            words: Words::default(),
            has_words: false,
            reader: Reader::new(tongue, ""),
            brackets: Brackets::default(),
            number: LAST.fetch_add(1, Ordering::Relaxed),
            hash: 0,
        }
    }

    fn has_read(&mut self) {
        self.brackets = Brackets::of(&self.words);
        self.hash = Sum::of(self.words.text_so_far().as_bytes());
    }

    /// `None` when the index does not read such files, or not one of this size.
    pub fn new(name: &str, highlighter: &Highlighter, text: &Text) -> Option<Self> {
        let tongue = tongue_of(highlighter.language()).filter(|_| text.len() < MAX_TYPED_FILE)?;
        let (words, reader) = (Words::new(text), Reader::new(tongue, name));
        Some(Self { words, reader, ..Self::empty(tongue) })
    }

    /// Reads about `amount` lines more; true when all is read.
    pub fn advance(&mut self, text: &Text, highlighter: &Highlighter, amount: usize) -> bool {
        if !self.has_words {
            self.has_words = self.words.read(text, highlighter, amount);
            if self.has_words {
                self.has_read();
            }
            return false;
        }
        self.reader.advance(&self.words, amount.saturating_mul(10))
    }

    /// The whole of a file that is not open, read at once. [`TypeReader`] does so in steps.
    pub fn of(name: &str, language: &'static Language, text: &str) -> Option<Self> {
        let mut reader = TypeReader::new(name, language, text)?;
        while !reader.advance(text, usize::MAX) {}
        Some(reader.into_code())
    }
}
