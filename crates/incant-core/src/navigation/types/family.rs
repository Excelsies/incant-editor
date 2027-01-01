//! Tells which uses of a name mean one declaration. A call goes to the method of the type that is there when it runs, so
//! one through a type above or below may do so as well, and all that declare the method anew belong together.

use super::code::{Code, Meaning, Place, Receivers};
use super::find::{Finder, Found, Named, Ty, all_names, names_in};
use super::names::Name;
use super::outside::{is_called_by, may_have};
use super::record::{ANY_COUNT, Member, MemberKind, Tongue, TypeKind, is_same};
use super::{CodeReader, Map, TypeIndex, WORK, Work, last_name, tongue_of};
use crate::sort::sort;
use crate::syntax::Language;
use std::mem::take;
use std::ops::Range;

/// What a reply says of a declaration besides its uses. Each is a bit.
///
/// Something that is not in the project may declare it as well, or a language uses it without its name.
pub const ALSO_ELSEWHERE: u8 = 1;
/// Something that has to do with it could not be found among the files.
pub const HAS_GAPS: u8 = 2;
/// It has no name of its own: a constructor, or a companion of Kotlin without a name.
pub const NO_NAME: u8 = 4;

/// Steps to look for the types that have to do with a declaration, some two seconds. More of them are not known.
const MAX_STEPS: usize = 120_000_000;

/// Whether a use of a name means a declaration, as far as the code tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// It is not known.
    Possible = 0,
    /// It does.
    Meant = 1,
    /// It means another one.
    Other = 2,
}

/// What a declaration is, as far as it tells which uses mean it.
#[derive(Clone, Copy)]
enum What {
    Type,
    /// A member that other types may declare anew.
    Virtual(Member),
    Constructor,
    Extension,
    /// One that a use means by itself, or not at all.
    Plain,
}

/// A declaration, and the types whose member of the same name may be the same one.
pub struct Family {
    start: usize,
    names: Vec<String>,
    tongue: Tongue,
    what: What,
    /// The slot of its file, and the type it is in or that it is.
    owner: u64,
    slot: u32,
    /// The same type, or that of all that a file declares outside of types; the member in it, or none.
    own: (Ty, Option<Member>),
    near: Map,
    // Types that inherit from something that no file declares, and those above them. That may lead to it as well.
    doubtful: Map,
    // What is said of it, of the bits above.
    notes: u8,
    // Whether types that are not in the project may lead to it.
    is_open: bool,
    // Whether all that its type inherits from is known.
    is_known: bool,
    version: u64,
}

impl Family {
    /// All that a file of a language may call the declaration, its own name first.
    pub fn names(&self, language: &Language) -> Vec<String> {
        let tongue = tongue_of(language);
        let mut names = names_in(tongue, self.tongue, self.own.1.as_ref(), self.names.clone());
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

    /// Of [`ALSO_ELSEWHERE`], [`HAS_GAPS`] and [`NO_NAME`] those that are so.
    pub fn notes(&self) -> u8 {
        self.notes | if self.is_known { 0 } else { HAS_GAPS }
    }

    /// The [`TypeIndex::version`] it goes with.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Whether a member may be the same one in another type.
    fn is_like(&self, tongue: Tongue, member: &Member, owner: TypeKind) -> bool {
        let What::Virtual(own) = &self.what else { return false };
        let is_counted = |m: &Member| m.kind == MemberKind::Method && m.params != ANY_COUNT;
        is_virtual(member, tongue, owner)
            && !(is_counted(own) && is_counted(member) && own.params != member.params)
            && (member.kind != own.kind || is_same((self.tongue, own), (tongue, member)) != Some(false))
    }
}

enum Step {
    /// Reading what the types of files are said to inherit from, from this slot on.
    Files(usize),
    /// Looking for what these inherit from that no file declares, from this one on.
    Gaps(usize),
    /// Looking at types above and below, until there are no more.
    Types,
    Done,
}

/// Looks for the types that have to do with that of a declaration, in steps.
pub struct FamilyReader {
    family: Family,
    step: Step,
    /// The numbers that the names of the declaration have.
    names: Vec<Name>,
    // Types that inherit from something, and by the last name of that their places here.
    types: Vec<Ty>,
    written: Vec<(u64, u32)>,
    // Those of `written` that are looked at now, and the names for which all are.
    looked: Range<usize>,
    known: Map,
    // For a type the last one found right below it, by its place in `links` from 1; each has the one before it.
    below: Map,
    links: Vec<(Ty, u32)>,
    // Those whose types above are to be found, and those whose types below are.
    up: Vec<Ty>,
    down: Vec<Ty>,
    has_gone_down: Map,
    waits: Option<Ty>,
    // Those above types that inherit from something missing.
    lost: Vec<Ty>,
    // The type that declares it.
    own: Option<Ty>,
    // What it took to look for that type above others, and the steps that are left for all.
    spent: usize,
    left: usize,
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

fn ty(file: u32, at: usize) -> Ty {
    Ty { file, at, is_shared: false }
}

/// A type by where its name starts, which stays the same when types in functions are known as well.
fn key(finder: &Finder, own: Ty) -> u64 {
    ty(own.file, finder.type_of(own).start).key()
}

impl FamilyReader {
    /// For what is declared at the offset `start` of a file; `None` when the index knows of nothing there.
    pub fn new(index: &mut TypeIndex, file: u32, start: usize) -> Option<Self> {
        index.take_back();
        let slot = index.slot_of(file)?;
        let record = &index.files[slot as usize].1;
        let text = |name| index.names.text(name).to_owned();
        let named = |t: super::record::Type| t.start == start && t.kind != TypeKind::File && t.name != 0;
        let mut family = Family {
            start,
            names: Vec::new(),
            tongue: record.tongue(),
            what: What::Type,
            owner: ty(slot, start).key(),
            slot,
            own: (ty(slot, 0), None),
            near: Map::new(),
            doubtful: Map::new(),
            notes: 0,
            is_open: false,
            is_known: true,
            version: index.version,
        };
        let mut left = Vec::new();
        if let Some(at) = record.types().position(named) {
            let t = record.type_at(at);
            family.own.0 = ty(slot, at);
            family.names.push(text(t.name));
            if t.kind == TypeKind::Companion && t.is_quoted && family.names[0] == "Companion" {
                family.notes = NO_NAME;
            }
        } else {
            let at = (0..record.member_count()).find(|&at| record.start_of(at) == start)?;
            let (member, owner) = (record.member(at), record.owner_of(at));
            let (t, name) = (record.type_at(owner), text(member.name));
            family.owner = ty(slot, t.start).key();
            family.own = (ty(slot, owner), Some(member));
            family.what = match member.receiver {
                Some(_) => What::Extension,
                None if is_virtual(&member, record.tongue(), t.kind) => What::Virtual(member),
                None if member.kind == MemberKind::Constructor => What::Constructor,
                None => What::Plain,
            };
            let is_common = matches!(&name[..], "equals" | "hashCode" | "toString" | "clone" | "finalize");
            family.is_open = is_common || matches!(family.what, What::Extension);
            let has = |tongue: Tongue| index.files.iter().any(|(_, record)| record.tongue() == tongue);
            let calls = |&tongue: &Tongue| is_called_by(tongue, &name) && (record.tongue() == tongue || has(tongue));
            let is_method = member.kind == MemberKind::Method;
            // `@Size(1)` gives `value`.
            let is_value = name == "value" && member.params == 0 && t.kind == TypeKind::Interface;
            let is_called = is_method && (is_common || is_value || [Tongue::Kotlin, Tongue::Groovy].iter().any(calls));
            if member.kind == MemberKind::Constructor {
                family.notes = NO_NAME;
            } else if is_called || (member.kind == MemberKind::Field && record.has_made()) {
                family.notes = ALSO_ELSEWHERE;
            }
            family.names = all_names(record, &name, Some(&member));
            left.push(ty(slot, owner));
        }
        let is_done = !matches!(family.what, What::Virtual(_));
        if !is_done {
            family.near.insert((family.owner, 0), 0);
        }
        let names = family.names.iter().map(|name| index.names.find(name)).filter(|&name| name != 0).collect();
        Some(Self {
            family,
            step: if is_done { Step::Done } else { Step::Files(0) },
            names,
            types: Vec::new(),
            written: Vec::new(),
            looked: 0..0,
            known: Map::new(),
            below: Map::new(),
            links: Vec::new(),
            own: left.first().copied(),
            spent: 0,
            left: MAX_STEPS,
            lost: Vec::new(),
            up: left.clone(),
            down: left,
            has_gone_down: Map::new(),
            waits: None,
        })
    }

    /// Looks at about `amount` types more; true when all is known. The index must be the same one, without a change.
    pub fn advance(&mut self, index: &mut TypeIndex, amount: usize) -> bool {
        index.take_back();
        index.settle();
        let work = Work::new(WORK, None);
        let finder = Finder::loose(index, self.family.slot, &work);
        let mut left = amount;
        while left > 0 {
            work.renew(WORK);
            match self.step {
                Step::Files(from) => {
                    work.spend(self.read(index, from));
                }
                Step::Gaps(from) => self.find_gaps(&finder, from),
                Step::Types => self.look(&finder),
                Step::Done => return true,
            }
            let steps = 1 + WORK - work.left();
            (left, self.left) = (left.saturating_sub(steps), self.left.saturating_sub(steps));
            // What was looked at last is not known then.
            if work.is_done() || self.left == 0 {
                (self.family.is_open, self.family.is_known) = (true, false);
            }
            if self.left == 0 {
                self.step = Step::Done;
            }
        }
        false
    }

    pub fn finish(self) -> Family {
        self.family
    }

    /// Notes the names that the types of the file in a slot inherit from; gives how many there are.
    fn read(&mut self, index: &TypeIndex, slot: usize) -> usize {
        let Some((_, record)) = index.files.get(slot) else {
            sort(&mut self.written);
            self.step = Step::Gaps(0);
            return 0;
        };
        self.step = Step::Files(slot + 1);
        let count = self.types.len() + self.written.len();
        let renamed = record.imports().filter(|i| i.name != i.alias && i.name != 0);
        let mut renamed: Vec<_> = renamed.map(|i| (u64::from(i.alias), i.name)).collect();
        sort(&mut renamed);
        for at in 0..record.type_count() {
            for (name, _) in record.supers(at) {
                let path = index.names.text(name);
                let last = renamed
                    .binary_search_by_key(&u64::from(name), |import| import.0)
                    .map_or_else(|_| index.names.find(last_name(path)), |at| renamed[at].1);
                if last != 0 {
                    self.written.push((u64::from(last), self.types.len() as u32));
                }
            }
            if record.supers(at).next().is_some() {
                self.types.push(ty(slot as u32, at));
            }
        }
        self.types.len() + self.written.len() - count + record.type_count()
    }

    /// One more of the types that belong together, whose own types above are to be found.
    fn add(&mut self, finder: &Finder, own: Ty) -> bool {
        let is_new = self.family.near.insert((key(finder, own), 0), 0).is_none();
        if is_new {
            self.up.push(own);
        }
        is_new
    }

    /// Whether a type declares the member itself.
    fn declares(&self, finder: &Finder, own: Ty) -> bool {
        let (record, kind) = (finder.record(own.file), finder.type_of(own).kind);
        let named = |&name: &Name| record.named(own.at, name);
        let mut all = self.names.iter().flat_map(named);
        all.any(|at| self.family.is_like(record.tongue(), &record.member(at), kind))
    }

    /// Notes one of the types above one that inherits from something missing, or looks at the next type for that.
    fn find_gaps(&mut self, finder: &Finder, from: usize) {
        if let Some(own) = self.lost.pop() {
            if self.family.doubtful.insert((key(finder, own), 0), 0).is_none() {
                for (named, _) in finder.supers(own) {
                    if let Named::Type(above) = named {
                        self.lost.extend(finder.parts(above));
                    }
                }
            }
        } else if let Some(&own) = self.types.get(from) {
            self.step = Step::Gaps(from + 1);
            if finder.supers(own).iter().any(|own| matches!(own.0, Named::Missing | Named::Unknown)) {
                self.lost.push(own);
            }
        } else {
            self.step = Step::Types;
        }
    }

    /// Whether a type that is not in the project may declare the member too, when `below` inherits from it.
    fn is_elsewhere(&mut self, finder: &Finder, below: Ty, above: &str) -> bool {
        let What::Virtual(member) = &self.family.what else { return false };
        if !may_have(above, self.family.name()) {
            return false;
        }
        // Kotlin says so where a member is declared.
        let (is_new, left) = (self.family.tongue == Tongue::Kotlin && !member.is_override, finder.work.left());
        let is_new = is_new && self.own.is_some_and(|own| finder.is_in_line(own, below));
        // All lines of very many types together would take too long.
        self.spent += left - finder.work.left();
        !is_new || self.spent > WORK
    }

    fn look(&mut self, finder: &Finder) {
        if let Some(at) = self.looked.next() {
            let own = self.types[self.written[at].1 as usize];
            for (named, _) in finder.supers(own) {
                if let Named::Type(above) = named {
                    for above in finder.parts(above) {
                        let last = self.below.entry((above.key(), 0)).or_insert(0);
                        self.links.push((own, *last));
                        *last = self.links.len() as u32;
                    }
                }
            }
        } else if let Some(own) = self.waits.take() {
            let mut next = self.below.remove(&(own.key(), 0)).unwrap_or(0);
            while next != 0 && finder.work.spend(1) {
                let (below, before) = self.links[next as usize - 1];
                self.add(finder, below);
                self.down.push(below);
                next = before;
            }
        } else if let Some(own) = self.down.pop() {
            if self.has_gone_down.insert((own.key(), 0), 0).is_some() {
                return;
            }
            // What inherits from an alias does so from the type behind it.
            self.waits = match finder.real(Named::Type(own)) {
                Named::Type(own) => Some(own),
                _ => None,
            };
            let last = u64::from(finder.type_of(own).name);
            if last != 0 && self.known.insert((last, 0), 0).is_none() {
                let start = self.written.partition_point(|w| w.0 < last);
                self.looked = start..self.written.partition_point(|w| w.0 <= last);
            }
        } else if let Some(own) = self.up.pop() {
            for (named, name) in finder.supers(own) {
                let is_told = self.family.notes & ALSO_ELSEWHERE != 0;
                let Named::Type(above) = named else {
                    self.family.is_open = true;
                    self.family.is_known &= named == Named::Outside;
                    if named == Named::Outside && !is_told && self.is_elsewhere(finder, own, finder.text(name)) {
                        self.family.notes |= ALSO_ELSEWHERE;
                    }
                    continue;
                };
                for above in finder.parts(above) {
                    // Those next to it declare the same member anew when one above both has it.
                    if self.add(finder, above) && self.declares(finder, above) {
                        self.down.push(above);
                    }
                }
            }
        } else {
            self.step = Step::Done;
        }
    }
}

/// What was found out for some places of a file. It makes no difference to what is found for others but in time.
#[derive(Default)]
pub struct Kept {
    found: Found,
    receivers: Receivers,
    steps: usize,
    // What the index had lent by then.
    lends: u64,
}

impl TypeIndex {
    /// Tells of places at which one of the names of a declaration stands in the code of a file whether they mean it, in
    /// their order, and whether some would be known if no file were missing. Stops when that took about `amount` steps,
    /// which one place alone may by far; `amount` then is what it took. The next places may go on with what is `kept`,
    /// which is let go when the index had to do with other files in between. With nothing kept, it tells of one place
    /// at least.
    /// `file` is the number of the file in the index, or [`NO_FILE`](super::NO_FILE).
    pub fn judge(
        &mut self,
        code: &CodeReader,
        file: u32,
        family: &Family,
        places: impl Iterator<Item = Range<usize>>,
        amount: &mut usize,
        kept: &mut Kept,
    ) -> (Vec<Verdict>, bool) {
        let most = take(amount);
        let lends = self.lends;
        self.lend(code, file);
        if self.lends != lends {
            // It starts with putting in what the file declares, for which some uses have to be told apart as well.
            *amount = code.reader.draft.member_count().min(most / 2);
        }
        if self.lends != kept.lends {
            *kept = Kept { lends: self.lends, ..Kept::default() };
        }
        self.with(code, file, |code| {
            code.finder.found = take(&mut kept.found);
            code.receivers = take(&mut kept.receivers);
            let (mut verdicts, mut has_gaps) = (Vec::new(), false);
            let (work, has_gap) = (code.finder.work, &code.finder.has_gap);
            for place in places {
                work.renew(WORK);
                has_gap.set(false);
                let verdict = family.judge(code, place);
                let verdict = if work.is_done() { Verdict::Possible } else { verdict };
                work.go_on();
                let steps = 1 + WORK - work.left();
                *amount += steps;
                // What was found for the places before this one saved some of its time. When that might not have been
                // enough without them, it is asked about again by itself, so that it does not go by them.
                if kept.steps > 0 && kept.steps + steps > WORK && steps <= WORK {
                    *kept = Kept { lends: kept.lends, ..Kept::default() };
                    return (verdicts, has_gaps);
                }
                kept.steps += steps;
                has_gaps |= verdict == Verdict::Possible && has_gap.get();
                verdicts.push(verdict);
                if *amount >= most {
                    break;
                }
            }
            kept.found = take(&mut code.finder.found);
            kept.receivers = take(&mut code.receivers);
            (verdicts, has_gaps)
        })
    }
}

impl Family {
    fn judge(&self, code: &Code, place: Range<usize>) -> Verdict {
        // The declaration itself.
        if (code.finder.own, place.start) == (self.slot, self.start) {
            return Verdict::Meant;
        }
        match code.meaning_of(place.clone()) {
            Meaning::Known(places, true) => {
                let own = places.iter().filter(|&place| self.is_it(code, place)).count();
                // Groovy looks at the arguments themselves for the one to call.
                let is_dynamic = matches!(self.what, What::Constructor) && code.is_groovy();
                if own > 0 && is_dynamic && !code.is_declared(place.start) {
                    return Verdict::Possible;
                }
                if own > 0 {
                    return if own == places.len() { Verdict::Meant } else { Verdict::Possible };
                }
                let may_be = |own| self.may_be(code, own, &place) || self.is_part(code, own);
                let may_be = places.iter().any(|own| !code.finder.work.spend(1) || may_be(own));
                if may_be { Verdict::Possible } else { Verdict::Other }
            }
            Meaning::Outside if !self.is_open && !(code.is_groovy() && !matches!(self.what, What::Type)) => {
                Verdict::Other
            }
            _ => Verdict::Possible,
        }
    }

    fn is_it(&self, code: &Code, place: &Place) -> bool {
        match *place {
            Place::Type(own) => matches!(self.what, What::Type) && key(&code.finder, own) == self.owner,
            Place::Member(own, member) => {
                let record = code.finder.record(own.file);
                match self.what {
                    // What makes one of a type goes by its name.
                    What::Type => {
                        record.member(member).kind == MemberKind::Constructor && key(&code.finder, own) == self.owner
                    }
                    _ => (own.file, record.start_of(member)) == (self.slot, self.start),
                }
            }
            Place::Local(_) => false,
        }
    }

    /// Whether what is found may be another part of this one, as `expect fun size()` and `actual fun size()` are.
    fn is_part(&self, code: &Code, place: &Place) -> bool {
        let finder = &code.finder;
        let is_file = |own: Ty| finder.type_of(own).kind == TypeKind::File;
        let is_near = |own: Ty| {
            let is_outside = is_file(own) && is_file(self.own.0) && finder.record(own.file).tongue() == Tongue::Kotlin;
            let package = |own: Ty| finder.record(own.file).package();
            (is_outside && own.file != self.slot && package(own) == package(self.own.0))
                || finder.is_twin(own, self.own.0)
        };
        // One that a class declares may be declared anew below it.
        let is_extension = |own: Ty, member: &Member| member.receiver.is_some() && !is_file(own);
        match (*place, &self.own.1) {
            (Place::Type(own), None) => is_near(own),
            (Place::Member(own, at), Some(member)) => {
                let (record, other) = (finder.record(own.file), finder.record(own.file).member(at));
                !other.is_private
                    && other.name == member.name
                    && other.kind == member.kind
                    && (is_near(own) || (is_extension(own, &other) && is_extension(self.own.0, member)))
                    && is_same((self.tongue, member), (record.tongue(), &other)) != Some(false)
            }
            _ => false,
        }
    }

    /// Whether what is found may be this one when the code runs, though it is another declaration.
    fn may_be(&self, code: &Code, own: &Place, place: &Range<usize>) -> bool {
        let finder = &code.finder;
        let (own, member) = match *own {
            Place::Member(own, member) => (own, member),
            // No constructor that is known takes the arguments.
            Place::Type(own) => {
                let is_made = || code.w.position(place.start).is_some_and(|word| code.is_made(word));
                return matches!(self.what, What::Constructor) && key(finder, own) == self.owner && is_made();
            }
            Place::Local(_) => return false,
        };
        let (record, owner) = (finder.record(own.file), finder.type_of(own));
        if !self.is_like(record.tongue(), &record.member(member), owner.kind) {
            return false;
        }
        let is_near = |own: Ty| {
            let own = (key(finder, own), 0);
            let is_doubtful = self.doubtful.contains_key(&own);
            finder.has_gap.set(finder.has_gap.get() || is_doubtful);
            is_doubtful || self.near.contains_key(&own)
        };
        if !self.is_known || !owner.is_local {
            return !self.is_known || is_near(own);
        }
        // Types in functions are only known here.
        let line = finder.line(own);
        !line.is_known || line.types.iter().any(|&own| is_near(own))
    }
}
