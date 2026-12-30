//! Tells which uses of a name mean one declaration. A call goes to the method of the type that is there when it runs, so
//! one through a type above or below may do so as well.

use super::code::{Code, Meaning, Place};
use super::find::{Finder, Named, Ty, other_names};
use super::record::{ANY_COUNT, Member, MemberKind, Tongue, TypeKind};
use super::{CodeReader, NO_FILE, TypeIndex, WORK, Work, tongue_of};
use crate::syntax::Language;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::ops::Range;

/// Whether a use of a name means a declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// It surely does.
    Meant,
    Possible,
    /// It surely means another one.
    Other,
}

type Key = (u32, usize);

/// What a declaration is, as far as it tells which uses mean it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Type,
    /// A member that a type below may declare anew.
    Virtual,
    Extension,
    /// One that a use means by itself, or not at all.
    Plain,
}

/// A declaration, and the types whose member of the same name may be the same one.
pub struct Family {
    file: u32,
    start: usize,
    names: Vec<String>,
    tongue: Tongue,
    what: What,
    params: u8,
    owner: Key,
    near: HashSet<Key>,
    // Whether types that are not in the project may lead to it.
    is_open: bool,
    version: u64,
}

impl Family {
    /// All that a file of a language may call the declaration, its own name first.
    pub fn names(&self, language: &Language) -> Vec<String> {
        let tongue = tongue_of(language);
        // Java calls the methods of Java by their names, and Kotlin its properties.
        let has_others = tongue.is_some_and(|t| t != self.tongue || t == Tongue::Groovy);
        let mut names = if has_others { self.names.clone() } else { vec![self.names[0].clone()] };
        if tongue == Some(Tongue::Kotlin) {
            names.extend_from_within(..);
            let count = names.len() / 2;
            names[count..].iter_mut().for_each(|name| *name = format!("`{name}`"));
        }
        names
    }

    pub fn name(&self) -> &str {
        &self.names[0]
    }

    /// The [`TypeIndex::version`] it goes with.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_of(&self, file: u32, start: usize) -> bool {
        (self.file, self.start) == (file, start)
    }
}

enum Step {
    /// Reading what the types of files are said to inherit from, from this one on.
    Files(u32),
    Down,
    Up,
    Done,
}

/// Looks for the types that have to do with that of a declaration, in steps.
pub struct FamilyReader {
    family: Family,
    step: Step,
    hasher: RandomState,
    // Types by the last name of what they inherit from, as it is written.
    written: Vec<(u64, u32, u32)>,
    // Those of `written` that are looked at now, and the names for which all are.
    looked: std::ops::Range<usize>,
    known: HashSet<u64>,
    below: HashMap<(u32, usize), Vec<Ty>>,
    left: Vec<Ty>,
    found: Vec<Ty>,
    waits: Option<Ty>,
}

/// Whether a type below may have a member of its own in the place of this one.
fn is_virtual(member: &Member, tongue: Tongue, owner: TypeKind) -> bool {
    !member.is_static
        && !member.is_private
        && member.receiver.is_none()
        && owner != TypeKind::File
        && match member.kind {
            MemberKind::Method => true,
            // Behind a property are its methods.
            MemberKind::Field => tongue != Tongue::Java || owner == TypeKind::Record,
            MemberKind::Constant | MemberKind::Constructor => false,
        }
}

fn last_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

fn ty(file: u32, at: usize) -> Ty {
    Ty { file, at, is_shared: false }
}

impl FamilyReader {
    /// For what is declared at the offset `start` of a file; `None` when the index knows of nothing there.
    pub fn new(index: &TypeIndex, file: u32, start: usize) -> Option<Self> {
        let record = index.files.get(&file)?;
        let text = |name| index.names.text(name).to_owned();
        let named = |t: super::record::Type| t.start == start && t.kind != TypeKind::File && t.name != 0;
        let mut family = Family {
            file,
            start,
            names: Vec::new(),
            tongue: record.tongue(),
            what: What::Type,
            params: ANY_COUNT,
            owner: (file, start),
            near: HashSet::new(),
            is_open: false,
            version: index.version,
        };
        let mut left = Vec::new();
        if let Some(at) = record.types().position(named) {
            family.names.push(text(record.type_at(at).name));
        } else {
            let at = (0..record.member_count()).find(|&at| record.member(at).start == start)?;
            let (member, owner) = (record.member(at), record.owner_of(at));
            let (t, name) = (record.type_at(owner), text(member.name));
            family.owner = (file, t.start);
            family.what = match member.receiver {
                Some(_) => What::Extension,
                None if is_virtual(&member, record.tongue(), t.kind) => What::Virtual,
                None => What::Plain,
            };
            if member.kind == MemberKind::Method {
                family.params = member.params;
            }
            let is_common = matches!(&name[..], "equals" | "hashCode" | "toString" | "clone" | "finalize");
            family.is_open = is_common || family.what == What::Extension;
            family.names.extend(other_names(record.tongue(), &name, &member));
            family.names.insert(0, name);
            left.push(ty(file, owner));
        }
        let is_done = family.what != What::Virtual;
        if !is_done {
            family.near.insert(family.owner);
        }
        Some(Self {
            family,
            step: if is_done { Step::Done } else { Step::Files(0) },
            hasher: RandomState::new(),
            written: Vec::new(),
            looked: 0..0,
            known: HashSet::new(),
            below: HashMap::new(),
            left,
            found: Vec::new(),
            waits: None,
        })
    }

    pub fn version(&self) -> u64 {
        self.family.version
    }

    /// Looks at about `amount` types more; true when all is known. The index must be the same one, without a change.
    pub fn advance(&mut self, index: &TypeIndex, amount: usize) -> bool {
        let work = Work::new(WORK);
        let finder = Finder::new(index, self.family.file, &work);
        let mut left = amount;
        while left > 0 {
            left -= 1;
            match self.step {
                Step::Files(from) => left = left.saturating_sub(self.read(index, from)),
                Step::Down => self.go_down(&finder),
                Step::Up => self.go_up(&finder),
                Step::Done => return true,
            }
            if work.is_done() {
                // What was looked at last is not known.
                self.family.is_open = true;
                return false;
            }
        }
        false
    }

    pub fn finish(self) -> Family {
        self.family
    }

    fn hash(&self, name: &str) -> u64 {
        self.hasher.hash_one(name)
    }

    /// Notes the names that the types of the next file inherit from; gives how many there are.
    fn read(&mut self, index: &TypeIndex, from: u32) -> usize {
        let Some((&file, record)) = index.files.range(from..).next() else {
            self.written.sort_unstable();
            self.step = Step::Down;
            return 0;
        };
        let count = self.written.len();
        for at in 0..record.type_count() {
            for (name, _) in record.supers(at) {
                let path = index.names.text(name);
                let mut last = self.hash(last_name(path));
                if !path.contains('.')
                    && let Some(import) = record.imports().find(|i| i.alias == name && i.name != name && i.name != 0)
                {
                    last = self.hash(index.names.text(import.name));
                }
                self.written.push((last, file, at as u32));
            }
        }
        self.step = file.checked_add(1).map_or(Step::Files(u32::MAX), Step::Files);
        if file == u32::MAX {
            self.written.sort_unstable();
            self.step = Step::Down;
        }
        self.written.len() - count + record.type_count()
    }

    fn go_down(&mut self, finder: &Finder) {
        if let Some(at) = self.looked.next() {
            let (_, file, own) = self.written[at];
            let own = ty(file, own as usize);
            for (named, ..) in finder.supers(own) {
                if let Named::Type(above) = named {
                    let all = finder.twins(above).into_iter();
                    all.for_each(|above| self.below.entry((above.file, above.at)).or_default().push(own));
                }
            }
            return;
        }
        if let Some(own) = self.waits.take() {
            for below in self.below.remove(&(own.file, own.at)).unwrap_or_default() {
                if self.family.near.insert(key(finder, below)) {
                    self.left.push(below);
                }
            }
            return;
        }
        let Some(own) = self.left.pop() else {
            // From all of them up again.
            self.left = std::mem::take(&mut self.found);
            self.step = Step::Up;
            return;
        };
        self.waits = Some(own);
        self.found.push(own);
        let last = self.hash(finder.text(finder.type_of(own).name));
        if self.known.insert(last) {
            let start = self.written.partition_point(|w| w.0 < last);
            self.looked = start..self.written.partition_point(|w| w.0 <= last);
        }
    }

    fn go_up(&mut self, finder: &Finder) {
        let Some(own) = self.left.pop() else {
            self.step = Step::Done;
            return;
        };
        for (named, ..) in finder.supers(own) {
            match named {
                Named::Type(above) => {
                    for above in finder.twins(above) {
                        if self.family.near.insert(key(finder, above)) {
                            self.left.push(above);
                        }
                    }
                }
                Named::Outside | Named::Unknown => self.family.is_open = true,
            }
        }
    }
}

fn key(finder: &Finder, ty: Ty) -> Key {
    (ty.file, finder.type_of(ty).start)
}

impl TypeIndex {
    /// Tells of places at which one of the names of a declaration stands in the code of a file whether they mean it, in
    /// their order. Stops when that took about `amount` steps, which it takes from it, but tells of one at least.
    /// `file` is the number of the file in the index, or [`NO_FILE`].
    pub fn judge(
        &mut self,
        code: &CodeReader,
        file: u32,
        family: &Family,
        places: impl Iterator<Item = Range<usize>>,
        amount: &mut usize,
    ) -> Vec<Verdict> {
        // It starts with putting in what the file declares, for which some uses have to be told apart as well.
        *amount = amount.saturating_sub(code.reader.draft.members.len()).max(*amount / 2);
        self.with(code, file, |code| {
            let mut verdicts = Vec::new();
            for place in places {
                code.finder.work.renew(WORK);
                verdicts.push(family.judge(code, place));
                *amount = amount.saturating_sub(1 + WORK - code.finder.work.left());
                if *amount == 0 {
                    break;
                }
            }
            verdicts
        })
    }
}

impl Family {
    fn judge(&self, code: &Code, place: Range<usize>) -> Verdict {
        let own = code.finder.own;
        if own != NO_FILE && self.is_of(own, place.start) {
            return Verdict::Meant;
        }
        match code.meaning_of(place) {
            Meaning::Known(places, true) => {
                let own = places.iter().filter(|&place| self.is_it(code, place)).count();
                if own > 0 {
                    return if own == places.len() { Verdict::Meant } else { Verdict::Possible };
                }
                if places.iter().any(|place| self.may_be(code, place)) { Verdict::Possible } else { Verdict::Other }
            }
            Meaning::Outside if !self.is_open => Verdict::Other,
            _ => Verdict::Possible,
        }
    }

    fn is_it(&self, code: &Code, place: &Place) -> bool {
        match *place {
            Place::Type(ty) => self.what == What::Type && key(&code.finder, ty) == (self.file, self.start),
            Place::Member(ty, member) => {
                let start = code.finder.record(ty.file).member(member).start;
                self.what != What::Type && self.is_of(ty.file, start)
            }
            Place::Local(_) => false,
        }
    }

    /// Whether a member of another type may be this one when the code runs.
    fn may_be(&self, code: &Code, place: &Place) -> bool {
        let Place::Member(ty, member) = *place else { return false };
        let finder = &code.finder;
        let (record, owner) = (finder.record(ty.file), finder.type_of(ty));
        let member = record.member(member);
        if self.what != What::Virtual || !is_virtual(&member, record.tongue(), owner.kind) {
            return false;
        }
        let is_counted = member.kind == MemberKind::Method && member.params != ANY_COUNT && self.params != ANY_COUNT;
        if is_counted && member.params != self.params {
            return false;
        }
        if !owner.is_local {
            return self.near.contains(&key(finder, ty));
        }
        // Types in functions are only known here.
        let line = finder.line(ty);
        !line.is_known || line.types.iter().any(|&ty| key(finder, ty) == self.owner)
    }
}
