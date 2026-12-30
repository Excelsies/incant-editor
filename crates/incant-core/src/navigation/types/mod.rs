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

pub use family::{Family, FamilyReader, Verdict};
pub use store::{IndexReader, IndexWriter, StoreError};

use super::SymbolKind;
use super::words::{Words, follow};
use crate::syntax::{Highlighter, Language, Lexer, State, Token};
use crate::text::Text;
use code::{Code, Meaning, Place};
use names::{Name, Names};
use read::Reader;
use record::{Record, Tongue, TypeKind, symbol_of};
use scope::Brackets;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// A file is smaller than this.
pub const MAX_TYPED_FILE: usize = record::MAX_TEXT;
/// The number of a file that the index does not hold.
pub const NO_FILE: u32 = u32::MAX;
/// How much is looked at for one name before it is not known.
const WORK: usize = 200_000;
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

    fn renew(&self, amount: usize) {
        self.0.set(amount);
    }
}

/// The types of a project.
pub struct TypeIndex {
    files: BTreeMap<u32, Record>,
    // Package, name and file of what is declared outside of types, and of the types themselves.
    tops: BTreeSet<(Name, Name, u32)>,
    names: Names,
    version: u64,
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
    /// What else files may call the same: `size` for `getSize`, and for `B` of `import a.A as B` the name `A`.
    pub others: Vec<String>,
}

impl TypeIndex {
    pub fn new() -> Self {
        Self { files: BTreeMap::new(), tops: BTreeSet::new(), names: Names::new(), version: 0 }
    }

    /// How many files it knows.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// How many files, types, members and names it holds, and the bytes they take.
    pub fn sizes(&self) -> TypeSizes {
        let records = || self.files.values();
        TypeSizes {
            files: self.files.len(),
            types: records().map(Record::type_count).sum(),
            members: records().map(Record::member_count).sum(),
            names: self.names.len(),
            bytes: records().map(Record::bytes).sum::<usize>() + self.names.bytes_used() + self.tops.len() * 16,
        }
    }

    pub fn holds(&self, file: u32) -> bool {
        self.files.contains_key(&file)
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
        let mut record = reader.reader.draft.into_record(&mut self.names);
        record.set_stamp(stamp);
        self.version += 1;
        if let Some(old) = self.swap(file, Some(record)) {
            old.let_go(&mut self.names);
        }
    }

    pub fn forget(&mut self, file: u32) {
        if let Some(old) = self.swap(file, None) {
            self.version += 1;
            old.let_go(&mut self.names);
        }
        if self.files.is_empty() {
            self.names = Names::new();
        }
    }

    /// Forgets all files.
    pub fn clear(&mut self) {
        *self = Self { version: self.version + 1, ..Self::new() };
    }

    /// Takes all that another index holds in place of its own.
    pub fn replace(&mut self, other: Self) {
        *self = Self { version: self.version + 1, ..other };
    }

    /// The numbers of its files, from the lowest on, and their stamps.
    pub fn stamps(&self) -> impl ExactSizeIterator<Item = (u32, [u8; 8])> {
        self.files.iter().map(|(&file, record)| (file, record.stamp()))
    }

    /// Puts a record in the place of the one that a file has.
    fn swap(&mut self, file: u32, record: Option<Record>) -> Option<Record> {
        let old = match record {
            Some(record) => {
                let old = self.files.insert(file, record);
                old.iter().for_each(|old| Self::tops_of(old, file, |top| _ = self.tops.remove(&top)));
                Self::tops_of(&self.files[&file], file, |top| _ = self.tops.insert(top));
                old
            }
            None => self.files.remove(&file),
        };
        if let (Some(old), false) = (&old, self.files.contains_key(&file)) {
            Self::tops_of(old, file, |top| _ = self.tops.remove(&top));
        }
        old
    }

    fn tops_of(record: &Record, file: u32, mut take: impl FnMut((Name, Name, u32))) {
        let package = record.package();
        for (at, t) in record.types().enumerate().filter(|(_, t)| t.outer == 0 && !t.is_local) {
            if t.kind != TypeKind::File || record.tongue() == Tongue::Kotlin {
                take((package, t.name, file));
            }
            if t.kind == TypeKind::File && record.tongue() == Tongue::Kotlin {
                record.members_of(at).for_each(|at| take((package, record.member(at).name, file)));
            }
        }
    }

    /// What a name in the code of a file means. `file` is the number of the file in the index, or [`NO_FILE`].
    pub fn ask(&mut self, code: &CodeReader, file: u32, name: Range<usize>) -> TypedAnswer {
        self.with(code, file, |code| {
            let meaning = code.meaning_of(name.clone());
            let mut answer = code.answer(meaning);
            let name = read::bare(code.w.slice(name));
            answer.others.retain(|other| other != name);
            if answer.knowledge == Knowledge::Unknown {
                let (record, id) = (code.finder.record(file), code.finder.id(name));
                if id != 0 {
                    code.finder.index.named_in(record, id, NO_FILE, &mut answer.places);
                }
            }
            answer
        })
    }

    /// Asks with what `read` knows of a file in the place of what the index does, which comes back afterwards.
    fn with<T>(&mut self, read: &CodeReader, file: u32, ask: impl FnOnce(&Code) -> T) -> T {
        let record = read.reader.draft.record(&mut self.names);
        let old = self.swap(file, Some(record));
        let work = Work::new(WORK);
        let answer = ask(&Code::new(self, file, &read.words, &read.reader, &read.brackets, &work));
        if let Some(own) = self.swap(file, old) {
            own.let_go(&mut self.names);
        }
        answer
    }

    /// Adds the declarations of `name` in the files from the number `from` on that are not `own`, whatever type they are
    /// in, and in files of other languages those that `language` calls so. Looks at about `amount` declarations and gives
    /// the file to go on with.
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
        for (&file, record) in self.files.range(from..) {
            if left == 0 {
                return Some(file);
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
        let first = places.len();
        let types = record.types().enumerate().filter(|(_, t)| t.name == name && t.kind != TypeKind::File);
        places.extend(types.map(|(at, _)| self.place_of_type(record, at, file)));
        let members = record.all_named(name);
        places.extend(members.map(|at| self.place_of_member(record, at, file)));
        places[first..].sort_unstable();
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
            Meaning::Outside => (Vec::new(), Knowledge::Outside),
            _ => (Vec::new(), Knowledge::Unknown),
        };
        let mut others = Vec::new();
        let mut places = Vec::with_capacity(found.len());
        for place in found {
            let place = match place {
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
            };
            places.push(place);
        }
        places.sort_unstable_by_key(|place| (place.file != NO_FILE, *place));
        places.dedup();
        others.sort_unstable();
        others.dedup();
        TypedAnswer { knowledge, places, others }
    }

    fn shown(&self, file: u32) -> u32 {
        if file == self.finder.own { NO_FILE } else { file }
    }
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
        CodeReader { brackets: Brackets::of(&self.words), words: self.words, has_words: true, reader: self.reader }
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
}

impl CodeReader {
    /// `None` when the index does not read such files, or not one of this size.
    pub fn new(name: &str, highlighter: &Highlighter, text: &Text) -> Option<Self> {
        let tongue = tongue_of(highlighter.language()).filter(|_| text.len() < MAX_TYPED_FILE)?;
        let (words, reader) = (Words::new(text), Reader::new(tongue, name, true));
        Some(Self { words, has_words: false, reader, brackets: Brackets::default() })
    }

    /// Reads about `amount` lines more; true when all is read.
    pub fn advance(&mut self, text: &Text, highlighter: &Highlighter, amount: usize) -> bool {
        if !self.has_words {
            self.has_words = self.words.read(text, highlighter, amount);
            if self.has_words {
                self.brackets = Brackets::of(&self.words);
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
