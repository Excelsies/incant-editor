//! Finds declarations by the types of a whole project, for Java, Kotlin and Groovy.
//!
//! [`TypeIndex`] knows the types of the files it is given: what they are called, what they inherit from and what they
//! declare. It keeps no text. [`CodeReader`] reads a file whose code is asked about, and [`TypeIndex::ask`] tells what a
//! name in it means. What is not certain is said to be so, and never guessed.

mod code;
mod family;
mod find;
mod names;
mod outside;
mod read;
mod record;
mod scope;
mod store;
#[cfg(test)]
mod tests;
mod tops;

pub use family::{ALSO_ELSEWHERE, Family, FamilyReader, HAS_GAPS, NO_NAME, Verdict};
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
use std::sync::atomic::{AtomicU64, Ordering};
use tops::Tops;

/// A file is smaller than this: much code in one line holds others up while it is read.
pub const MAX_TYPED_FILE: usize = 2 * 1024 * 1024;
/// The number of a file that the index does not hold.
pub const NO_FILE: u32 = u32::MAX;
/// How much is looked at for one name before it is not known.
const WORK: usize = 200_000;
/// How many places of declarations in earlier texts are known of one file, and of how many files.
const MAX_KNOWN: usize = 500_000;
const MAX_CHANGED: usize = 64;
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

/// What is left to be done for a question.
struct Work(Cell<usize>);

impl Work {
    fn new(amount: usize) -> Self {
        Self(Cell::new(amount))
    }

    /// False when nothing is left.
    fn spend(&self, amount: usize) -> bool {
        self.0.set(self.0.get().saturating_sub(amount));
        self.0.get() > 0
    }

    fn left(&self) -> usize {
        self.0.get()
    }

    fn is_done(&self) -> bool {
        self.0.get() == 0
    }

    fn give_up(&self) {
        self.0.set(0);
    }

    fn renew(&self, amount: usize) {
        self.0.set(amount);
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
    texts: Vec<Texts>,
}

/// The texts of a file that was read again by itself.
struct Texts {
    file: u32,
    /// What it declared in every text it had since it was given: a number for what that is, and where its name starts.
    known: Vec<(u64, u32)>,
    /// Whether a declaration was asked for that is not certain. Then no place in it is, until it is told anew.
    is_lost: bool,
}

/// Where a declaration is by now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Now {
    At(usize),
    /// The text changed since, and it cannot be told which declaration was meant.
    Lost,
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
        let (likely, mut at) = (self.places[..self.likely].to_vec(), 0);
        self.places.retain(|place| {
            at += 1;
            at <= likely.len() || !likely.contains(place)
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
            texts: Vec::new(),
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
        self.texts.retain(|text| text.file != file);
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
        self.texts.retain(|text| text.file != file);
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
        let at = self.texts.iter().position(|text| text.file == file).unwrap_or_else(|| {
            self.texts.push(Texts { file, known: self.declarations(file), is_lost: false });
            self.texts.len() - 1
        });
        let record = code.reader.draft.record(&mut self.names, code.hash, false);
        self.version += 1;
        self.add(file, record);
        let now = self.declarations(file);
        let known = &mut self.texts[at].known;
        known.extend(now);
        sort(known);
        known.dedup();
        // With too many, those of this file are told apart no more.
        if known.len() > MAX_KNOWN {
            *known = Vec::new();
        }
        if self.texts.len() > MAX_CHANGED {
            self.texts[..=MAX_CHANGED / 2].iter_mut().for_each(|text| text.known = Vec::new());
        }
        true
    }

    /// What a file declares: a number for the names around each and its own, what it is and its parameters, and where
    /// its name starts.
    fn declarations(&self, file: u32) -> Vec<(u64, u32)> {
        let Some(slot) = self.slot_of(file) else { return Vec::new() };
        let (record, mut all) = (&self.files[slot as usize].1, Vec::new());
        let mut paths: Vec<u64> = Vec::with_capacity(record.type_count());
        for at in 0..record.type_count() {
            let t = record.type_at(at);
            let mut sum = Sum(if t.outer == 0 { 0 } else { paths[t.outer - 1] });
            sum.add(self.names.text(t.name).as_bytes());
            paths.push(sum.0);
            if t.name != 0 && t.kind != TypeKind::File {
                all.push((sum.0, t.start as u32));
            }
            for member in record.members_of(at).map(|at| record.member(at)) {
                let mut own = sum.clone();
                own.add(self.names.text(member.name).as_bytes());
                own.mix(member.kind as u64 | u64::from(member.params) << 8 | u64::from(member.signature) << 16);
                all.push((own.0, member.start as u32));
            }
        }
        all
    }

    /// Where a declaration is now that started at an offset of a file, in this text or an earlier one since the file was
    /// given. After [`Now::Lost`], no offset of the file is taken until [`Self::told`].
    pub fn now_at(&mut self, file: u32, start: usize) -> Now {
        let Some(at) = self.texts.iter().position(|text| text.file == file) else { return Now::At(start) };
        self.take_back();
        let own = &self.texts[at];
        let mut meant = own.known.iter().filter(|known| known.1 as usize == start).map(|known| known.0);
        if let (false, Some(own), None) = (own.is_lost, meant.next(), meant.next()) {
            let now = self.declarations(file);
            let mut places = now.iter().filter(|place| place.0 == own);
            if let (Some(place), None) = (places.next(), places.next()) {
                return Now::At(place.1 as usize);
            }
        }
        self.texts[at].is_lost = true;
        Now::Lost
    }

    /// Notes that places in the texts it knows by now were told of some files. For those of which offsets were not
    /// certain any more, others than these are not taken from here on.
    pub fn told(&mut self, files: impl Fn(u32) -> bool) {
        self.texts.retain(|text| !((text.is_lost || text.known.is_empty()) && files(text.file)));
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
                let (record, id) = (code.finder.record(code.finder.own), code.finder.id(name));
                if id != 0 {
                    code.finder.index.named_in(record, id, NO_FILE, &mut answer.places);
                    answer.drop_twice();
                }
            }
            answer
        })
    }

    /// Asks with what `read` knows of a file in the place of what the index does.
    fn with<T>(&mut self, read: &CodeReader, file: u32, ask: impl FnOnce(&Code) -> T) -> T {
        self.lend(read, file);
        let work = Work::new(WORK);
        ask(&Code::new(self, read, &work))
    }

    /// Adds the declarations of `name` in files that are not `own`, whatever type they are in, and in files of other
    /// languages those that `language` calls so. Looks at about `amount` declarations from a place on, 0 at first, and
    /// gives the one to go on with.
    pub fn named(
        &self,
        name: &str,
        language: &Language,
        own: u32,
        from: u32,
        amount: usize,
        places: &mut Vec<TypedPlace>,
    ) -> Option<u32> {
        let name = read::bare(name);
        let tongue = tongue_of(language)?;
        let others: Vec<_> = find::called(tongue, name).iter().map(|name| self.names.find(name)).collect();
        let others: Vec<_> = others.into_iter().filter(|&other| other != 0).collect();
        let name = self.names.find(name);
        if name == 0 && others.is_empty() {
            return None;
        }
        let mut left = amount;
        for (at, (file, record)) in (from..).zip(self.given(from as usize)) {
            if left == 0 {
                return Some(at);
            }
            left = left.saturating_sub(1 + record.member_count() / 8 + record.type_count());
            if file == own {
                continue;
            }
            if name != 0 {
                self.named_in(record, name, file, places);
            }
            if record.tongue() != tongue {
                others.iter().for_each(|&other| self.named_in(record, other, file, places));
            }
        }
        None
    }

    fn named_in(&self, record: &Record, name: Name, file: u32, places: &mut Vec<TypedPlace>) {
        let types = record.types().enumerate().filter(|(_, t)| t.name == name && t.kind != TypeKind::File);
        let mut own: Vec<_> = types.map(|(at, _)| self.place_of_type(record, at, file)).collect();
        own.extend(record.all_named(name).map(|at| self.place_of_member(record, at, file)));
        by_key(&mut own, |place| place.start as u64);
        places.append(&mut own);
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
                    self.finder.index.place_of_type(record, ty.at, self.shown(ty.file))
                }
                Place::Member(ty, member) => {
                    let record = self.finder.record(ty.file);
                    let own = record.member(member);
                    let name = self.finder.text(own.name);
                    others.push(name.to_owned());
                    others.extend(find::other_names(record.tongue(), name, &own));
                    self.finder.index.place_of_member(record, member, self.shown(ty.file))
                }
            });
        }
        // Those of the document come first.
        by_key(&mut places, |place| u64::from(place.file.wrapping_add(1)) << 32 | place.start as u64);
        places.dedup();
        if knowledge != Knowledge::Known {
            others.clear();
        }
        only_once(&mut others);
        let likely = if knowledge == Knowledge::Unknown { places.len() } else { 0 };
        TypedAnswer { knowledge, places, likely, others }
    }

    fn shown(&self, file: u32) -> u32 {
        if file == self.finder.own { NO_FILE } else { self.finder.index.files[file as usize].0 }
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
    lexer: Lexer,
    state: State,
    tokens: Vec<Token>,
    at: usize,
    words: Words,
    reader: Reader,
}

impl TypeReader {
    /// `None` when the index does not read such files, or not one of this size.
    pub fn new(name: &str, language: &'static Language, text: &str) -> Option<Self> {
        Self::reading(name, language, text, false)
    }

    /// For a file whose code is asked about.
    pub fn for_code(name: &str, language: &'static Language, text: &str) -> Option<Self> {
        Self::reading(name, language, text, true)
    }

    fn reading(name: &str, language: &'static Language, text: &str, deep: bool) -> Option<Self> {
        let tongue = tongue_of(language).filter(|_| text.len() < MAX_TYPED_FILE)?;
        let (words, reader) = (Words::over(text), Reader::new(tongue, name, deep));
        Some(Self { lexer: Lexer::new(language), state: State::default(), tokens: Vec::new(), at: 0, words, reader })
    }

    /// Of one made with [`Self::for_code`] that has read all.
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
            self.state = follow(&self.lexer, super::scan::without_break(whole), self.state, &mut self.tokens);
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
            reader: Reader::new(tongue, "", true),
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
        let (words, reader) = (Words::new(text), Reader::new(tongue, name, true));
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

    /// The whole of a file that is not open, read at once. [`TypeReader::for_code`] does so in steps.
    pub fn of(name: &str, language: &'static Language, text: &str) -> Option<Self> {
        let mut reader = TypeReader::for_code(name, language, text)?;
        while !reader.advance(text, usize::MAX) {}
        Some(reader.into_code())
    }
}
