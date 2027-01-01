//! Finds types by their names and members by the types they are in, as the languages do it.

use super::memory::{Depth, Memory};
use super::names::Name;
use super::read::one_param;
use super::record::{ANY_COUNT, Import, Member, MemberKind, Record, Tongue, Type, TypeKind, is_same};
use super::tops::{COMPANION, Tops};
use super::{Map, TypeIndex, Work, outside};
use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;

/// Stands for a name where something is kept of an alias itself.
const ALIAS: Name = Name::MAX;
/// The same for a type that several files declare.
const SHARED: Name = Name::MAX - 1;
/// How many names may lead to each other, as those of aliases do, and types that are found through what others inherit.
const MAX_LINKS: usize = 40;
/// Looks that it is worth to find something in a table.
const LOOKUP: usize = 360;
/// With more types in a file, their names are looked up.
const MANY: usize = 64;
/// So many files may declare the same type. With more, nothing is said of it.
const MAX_TWINS: usize = 100;

/// A type of the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ty {
    /// The slot of its file.
    pub(super) file: u32,
    pub(super) at: usize,
    /// Whether other files declare a type of this name and package as well.
    pub(super) is_shared: bool,
}

impl Ty {
    /// A number of its own.
    pub(super) fn key(self) -> u64 {
        u64::from(self.file) << 32 | self.at as u64
    }
}

/// What the name of a type leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Named {
    Type(Ty),
    /// It is not in the project.
    Outside,
    /// No file declares it, and nothing says that it is of a library: a file of the project may be missing.
    Missing,
    Unknown,
}

/// A type and all it inherits from.
#[derive(Default)]
pub(super) struct Line {
    /// The type and its superclasses, the nearest first, and then its interfaces.
    pub(super) types: Vec<Ty>,
    /// How many of them are no interfaces that it inherits from.
    classes: usize,
    /// Some of it is not in the project.
    pub(super) is_open: bool,
    /// The names of those, as they are written, and whether they are of Java.
    outside: Vec<(Name, bool)>,
    /// Whether one that is not in the project may have types in it whose names nobody here knows.
    has_types: bool,
    /// Whether some of what it inherits from may be of Java.
    is_mixed: bool,
    pub(super) is_known: bool,
}

/// What a member is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Want {
    /// With a number of arguments when that is certain.
    Call(Option<u8>),
    Value,
    Assign,
    Any,
}

/// Members of one type.
#[derive(Clone, Debug)]
pub(super) struct Hit {
    pub(super) members: Vec<(Ty, usize)>,
    /// Whether they take as many arguments as there are, and nothing that is not known may come before them.
    pub(super) fits: bool,
}

/// What the index knows of a file. To go over it takes of the work that is left.
#[derive(Clone, Copy)]
pub(super) struct Seen<'a> {
    record: &'a Record,
    work: &'a Work<'a>,
}

impl Deref for Seen<'_> {
    type Target = Record;

    fn deref(&self) -> &Record {
        self.record
    }
}

impl<'a> Seen<'a> {
    pub(super) fn types(self) -> impl Iterator<Item = Type> + use<'a> {
        self.record.types().take_while(move |_| self.work.look(8))
    }

    /// The members of a type with one name.
    pub(super) fn named(self, at: usize, name: Name) -> impl Iterator<Item = usize> + use<'a> {
        self.record.named(at, name).take_while(move |_| self.work.spend(8))
    }

    pub(super) fn imports(self) -> impl Iterator<Item = Import> + use<'a> {
        self.record.imports().take_while(move |_| self.work.look(8))
    }

    pub(super) fn supers(self, at: usize) -> impl Iterator<Item = (Name, bool)> + use<'a> {
        self.record.supers(at).take_while(move |_| self.work.spend(8))
    }
}

/// What a [`Finder`] looked up.
#[derive(Default)]
pub(super) struct Found {
    lines: Memory<Rc<Line>>,
    heads: Memory<Named>,
    // The files with very many types that were asked about.
    large: RefCell<Map>,
}

/// Answers questions about types. Whatever it is asked takes of the work that is left, and what it says when nothing is
/// left counts as not known.
pub(super) struct Finder<'a> {
    index: &'a TypeIndex,
    /// The slot of the file that asks.
    pub(super) own: u32,
    pub(super) work: &'a Work<'a>,
    pub(super) found: Found,
    links: Depth,
    /// Whether something would be known if more files were there.
    pub(super) has_gap: Cell<bool>,
    /// Whether to take what is most likely when it is not certain what a name leads to.
    is_loose: bool,
}

pub(super) fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// The names of the properties that a method such as `getSize` or `isSize` may read or write: `size`, `Size`, `isSize`.
fn properties_of(method: &str) -> Vec<String> {
    let of_is = method.strip_prefix("is").filter(|rest| rest.starts_with(char::is_uppercase));
    let rest = method.strip_prefix("get").or_else(|| method.strip_prefix("set")).or(of_is);
    let Some(rest) = rest.filter(|rest| !rest.is_empty()) else { return Vec::new() };
    let mut chars = rest.chars();
    let small = chars.next().map_or(String::new(), |c| c.to_lowercase().chain(chars).collect());
    let mut names = vec![small, rest.to_owned()];
    if method.starts_with("set") {
        names.push(format!("is{rest}"));
    }
    names
}

/// What stands behind `get` in the name of a method that `name` reads: `Url` and `URL`.
fn parts_of(name: &str) -> Vec<String> {
    let part = capitalized(name);
    let run = name.chars().take_while(|c| c.is_lowercase()).count();
    let all: String = name.chars().enumerate().flat_map(|(i, c)| if i < run { upper(c) } else { vec![c] }).collect();
    if all == part { vec![part] } else { vec![part, all] }
}

fn upper(c: char) -> Vec<char> {
    c.to_uppercase().collect()
}

/// How Kotlin calls what `getUrl` or `getURL` reads: `url`.
fn read_by(method: &str) -> Option<String> {
    let rest = method.strip_prefix("get").or_else(|| method.strip_prefix("set"))?;
    let (count, capitals) = (rest.chars().count(), rest.chars().take_while(|c| c.is_uppercase()).count());
    let small = if capitals < 2 || capitals == count { capitals } else { capitals - 1 };
    let lower = |c: char| c.to_lowercase().collect::<Vec<_>>();
    let name = rest.chars().enumerate().flat_map(|(i, c)| if i < small { lower(c) } else { vec![c] });
    (capitals > 0).then(|| name.collect())
}

/// The names of the methods that may read or write what is called `name`: whatever has it among its
/// [`properties_of`] or [`read_by`] is there.
fn accessors_of(name: &str) -> Vec<String> {
    let parts = parts_of(name).into_iter().chain([name.to_owned()]);
    let mut names: Vec<_> = parts.flat_map(|part| ["get", "set", "is"].map(|start| format!("{start}{part}"))).collect();
    names.extend(name.strip_prefix("is").map(|rest| format!("set{rest}")));
    names
}

/// Other names that a declaration may have which files of some language call `name`: all that have it among
/// [`all_names`]. Which of them do so in the language that asks tells [`names_in`].
pub(super) fn called(name: &str) -> Vec<String> {
    let mut names = properties_of(name);
    names.extend(accessors_of(name));
    names
}

/// All names that a declaration goes by in one language or another, its own first.
pub(super) fn all_names(record: &Record, name: &str, member: Option<&Member>) -> Vec<String> {
    let mut names = vec![name.to_owned()];
    let Some(member) = member else { return names };
    let is_kotlin = record.tongue() == Tongue::Kotlin;
    let has_accessors = match record.tongue() {
        Tongue::Java => record.has_made() && !member.is_static,
        _ => !member.is_private,
    };
    if member.kind == MemberKind::Method && member.receiver.is_none() {
        names.extend(read_by(name));
        names.extend(properties_of(name));
    } else if member.kind == MemberKind::Field && has_accessors {
        let part = capitalized(name);
        let short = name.strip_prefix("is").filter(|rest| rest.starts_with(char::is_uppercase));
        if short.is_none() || !is_kotlin {
            names.extend([format!("get{part}"), format!("set{part}")]);
        }
        // Whether it is a `boolean` does not matter, as no other one is called so.
        names.extend((!is_kotlin).then(|| format!("is{part}")));
        names.extend(short.map(|rest| format!("set{rest}")));
    }
    super::only_once(&mut names);
    names
}

/// Those of all names of a declaration of the language `tongue` by which files of the language `asks` call it. Nothing
/// that goes by another one there is known to be it.
pub(super) fn names_in(
    asks: Option<Tongue>,
    tongue: Tongue,
    member: Option<&Member>,
    mut all: Vec<String>,
) -> Vec<String> {
    let method = member.filter(|own| own.kind == MemberKind::Method);
    let has_others = match (asks, method) {
        (None, _) | (Some(Tongue::Java), Some(_)) => false,
        (Some(Tongue::Groovy), _) => true,
        // It may be one that Java declares, which Kotlin reads as a property.
        (_, Some(own)) => tongue != Tongue::Kotlin || own.is_override,
        _ => asks != Some(Tongue::Kotlin) || tongue != Tongue::Kotlin,
    };
    if !has_others {
        all.truncate(1);
    }
    all
}

impl<'a> Finder<'a> {
    pub(super) fn new(index: &'a TypeIndex, own: u32, work: &'a Work<'a>) -> Self {
        Self {
            index,
            own,
            work,
            found: Found::default(),
            links: Depth::new(MAX_LINKS),
            has_gap: Cell::new(false),
            is_loose: false,
        }
    }

    /// One whose types are only those that may be meant.
    pub(super) fn loose(index: &'a TypeIndex, own: u32, work: &'a Work<'a>) -> Self {
        Self { is_loose: true, ..Self::new(index, own, work) }
    }

    /// The index itself, for an answer that is found.
    pub(super) fn index(&self) -> &'a TypeIndex {
        self.index
    }

    pub(super) fn record(&self, file: u32) -> Seen<'a> {
        self.work.look(8);
        Seen { record: &self.index.files[file as usize].1, work: self.work }
    }

    fn tops(&self) -> &'a Tops {
        self.work.look(LOOKUP);
        &self.index.tops
    }

    /// What a file imports as `name`, and all else there with 0.
    pub(super) fn imports_as(&self, file: u32, name: Name) -> impl Iterator<Item = Import> {
        self.record(file).imports().filter(move |import| import.alias == name && self.work.spend(1))
    }

    pub(super) fn type_of(&self, ty: Ty) -> Type {
        self.record(ty.file).type_at(ty.at)
    }

    pub(super) fn text(&self, name: Name) -> &'a str {
        let text = self.index.names.text(name);
        self.work.look(1 + text.len() / 32);
        text
    }

    pub(super) fn id(&self, name: &str) -> Name {
        self.work.look(LOOKUP + name.len() / 8);
        self.index.names.find(name)
    }

    /// The files that declare `name` outside of types in `package`.
    pub(super) fn files_with(&self, package: Name, name: Name) -> impl Iterator<Item = u32> {
        self.tops().files_with(package, name).take_while(|_| self.work.look(2))
    }

    fn top_in(&self, file: u32, name: Name) -> Option<Ty> {
        let record = self.record(file);
        let at = if record.type_count() > MANY {
            self.type_in(file, 0, name)
        } else {
            record.types().position(|t| t.name == name && record.is_top(&t))
        };
        at.map(|at| Ty { file, at, is_shared: false })
    }

    /// The same in a file with very many types, whose names are noted once for all questions.
    fn type_in(&self, file: u32, outer: usize, name: Name) -> Option<usize> {
        let record = self.record(file);
        // It counts for each finder, as what is left for others must not go by who was the first to ask.
        if self.found.large.borrow_mut().insert((u64::from(file), 0), 0).is_none() {
            self.work.spend(record.type_count());
        }
        self.tops().type_in(&record, file, outer, name)
    }

    /// The type `name` of a package, in the file `near` when that declares it.
    fn top(&self, package: Name, name: Name, near: u32) -> Option<Ty> {
        if name == 0 {
            return None;
        }
        if self.tops().declares(package, name, near)
            && let Some(own) = self.top_in(near, name)
        {
            return Some(own);
        }
        let mut found = self.files_with(package, name).filter_map(|file| self.top_in(file, name));
        let first = found.next()?;
        let is_shared = found.next().is_some();
        if is_shared && found.nth(MAX_TWINS).is_some() {
            self.work.give_up();
        }
        Some(Ty { is_shared, ..first })
    }

    /// The same type in all files that declare it.
    pub(super) fn twins(&self, ty: Ty) -> Vec<Ty> {
        if !ty.is_shared {
            return vec![ty];
        }
        let record = self.record(ty.file);
        let mut path = Vec::new();
        let mut at = ty.at + 1;
        while at != 0 && self.work.look(1) {
            let t = record.type_at(at - 1);
            path.push(t.name);
            at = t.outer;
        }
        let Some(top) = path.pop() else { return vec![ty] };
        let files = self.files_with(record.package(), top).take(MAX_TWINS + 2);
        let twins = files.filter_map(|file| {
            let mut own = self.top_in(file, top)?;
            for &name in path.iter().rev() {
                own = self.child(own, name)?;
            }
            Some(Ty { is_shared: true, ..own })
        });
        let twins: Vec<_> = twins.collect();
        if twins.is_empty() { vec![ty] } else { twins }
    }

    /// What a type leads to that several files declare, when it is a type of its own file: that is one for all of them.
    fn spread(&self, named: Named) -> Named {
        let Named::Type(ty) = named else { return named };
        let twins = self.twins(Ty { is_shared: true, ..ty });
        Named::Type(if twins.len() > 1 { twins[0] } else { Ty { is_shared: false, ..ty } })
    }

    /// The same type in all files that declare it, and in Kotlin all that may be parts of it.
    pub(super) fn parts(&self, ty: Ty) -> Vec<Ty> {
        self.twins(Ty { is_shared: ty.is_shared || self.record(ty.file).tongue() == Tongue::Kotlin, ..ty })
    }

    /// Whether two files of Kotlin declare a type of the same name, which may be parts of one: `expect` and `actual`.
    pub(super) fn is_twin(&self, one: Ty, other: Ty) -> bool {
        let (own, record) = (self.record(one.file), self.record(other.file));
        let are_apart = one.file != other.file && own.package() == record.package();
        if !are_apart || own.tongue() != Tongue::Kotlin || record.tongue() != Tongue::Kotlin {
            return false;
        }
        let (mut one, mut other) = (one.at + 1, other.at + 1);
        while one != 0 && other != 0 && self.work.spend(1) {
            let (a, b) = (own.type_at(one - 1), record.type_at(other - 1));
            if a.name != b.name || a.is_local || b.is_local {
                return false;
            }
            (one, other) = (a.outer, b.outer);
        }
        one == other
    }

    /// The types right in another one.
    fn children(&self, ty: Ty) -> impl Iterator<Item = (Ty, Type)> {
        let record = self.record(ty.file);
        let inside = (ty.at + 1..record.type_count()).map(move |at| (at, record.type_at(at)));
        let inside = inside.take_while(move |(_, t)| t.outer > ty.at && self.work.spend(1));
        inside.filter(move |(_, t)| t.outer == ty.at + 1 && !t.is_local).map(move |(at, t)| (Ty { at, ..ty }, t))
    }

    fn child(&self, ty: Ty, name: Name) -> Option<Ty> {
        if self.record(ty.file).type_count() > MANY {
            return self.type_in(ty.file, ty.at + 1, name).map(|at| Ty { at, ..ty });
        }
        let is_it = |t: &Type| if name == COMPANION { t.kind == TypeKind::Companion } else { t.name == name };
        self.children(ty).find(|(_, t)| is_it(t)).map(|(ty, _)| ty)
    }

    /// The same in the first of all files that declare it with such a type.
    fn child_of_any(&self, ty: Ty, name: Name) -> Option<Ty> {
        self.twins(ty).into_iter().find_map(|ty| self.child(ty, name))
    }

    /// The companion of Kotlin of a type itself.
    pub(super) fn companion(&self, ty: Ty) -> Option<Ty> {
        self.child_of_any(ty, COMPANION)
    }

    /// The type `name` in another one or in what that inherits from. `Outside` says that there is none.
    pub(super) fn nested(&self, ty: Ty, name: Name) -> Named {
        if name == 0 {
            return Named::Outside;
        }
        let line = self.line(ty);
        let mut all = line.types.iter().enumerate();
        let found = all.find_map(|(at, &ty)| self.child_of_any(ty, name).map(|found| (at, ty, found)));
        let found = match found {
            // Where one file declares it and another one does not, that may mean one further up.
            Some((at, ty, _))
                if ty.is_shared
                    && self.twins(ty).into_iter().any(|ty| self.child(ty, name).is_none())
                    && (!line.is_known
                        || line.types[at + 1..].iter().any(|&ty| self.child_of_any(ty, name).is_some())) =>
            {
                return Named::Unknown;
            }
            found => found.map(|found| found.2),
        };
        match found {
            Some(ty) => Named::Type(ty),
            None if self.is_loose && line.is_known => Named::Outside,
            None if !line.is_known || line.has_types => Named::Unknown,
            None if line.is_open && outside::is_inner(self.text(name)) => Named::Unknown,
            None => Named::Outside,
        }
    }

    /// The companions of Kotlin of a type and of the classes it inherits from.
    pub(super) fn companions(&self, ty: Ty) -> Vec<Ty> {
        self.companions_above(ty).into_iter().map(|(_, companion)| companion).collect()
    }

    /// The same, each with the place that its type has in the line.
    fn companions_above(&self, ty: Ty) -> Vec<(usize, Ty)> {
        let line = self.line(ty);
        let is_seen = |above: Ty| above.key() == ty.key() || self.type_of(above).kind != TypeKind::Interface;
        let is_kotlin = |ty: Ty| self.record(ty.file).tongue() == Tongue::Kotlin;
        let kotlin = line.types.iter().enumerate().filter(|&(_, &ty)| is_kotlin(ty) && is_seen(ty));
        kotlin.filter_map(|(at, &ty)| Some((at, self.companion(ty)?))).collect()
    }

    /// The members that Java and Groovy have by the name of a type, without an object.
    pub(super) fn static_members(&self, ty: Ty, name: &str, want: Want) -> Option<Hit> {
        let above = self.members(ty, name, want, false).and_then(|hit| self.without_object(hit, want));
        self.with_companions(ty, name, want, above)
    }

    /// Those of some members that belong to no object for Java and Groovy. In Kotlin these are the functions outside of
    /// types, and what an object or a companion says to be so.
    fn without_object(&self, mut hit: Hit, want: Want) -> Option<Hit> {
        let is_groovy = self.record(self.own).tongue() == Tongue::Groovy;
        hit.members.retain(|&(ty, at)| {
            let (record, kind) = (self.record(ty.file), self.type_of(ty).kind);
            let member = record.member(at);
            let is_static = member.is_static || kind == TypeKind::File;
            let is_object = matches!(kind, TypeKind::Object | TypeKind::Companion | TypeKind::File);
            let is_there = match want {
                Want::Call(_) => is_static,
                // Groovy reads what is called in Java.
                Want::Value | Want::Assign => member.is_field || (is_static && is_groovy),
                Want::Any => is_static || member.is_field,
            };
            record.tongue() != Tongue::Kotlin || member.kind == MemberKind::Constant || (is_object && is_there)
        });
        Some(hit).filter(|hit| !hit.members.is_empty())
    }

    /// The members of a type and those above it that Java and Groovy find, where the companions of classes of Kotlin
    /// count as well: what is in one is a member of its class, before those above that.
    pub(super) fn with_companions(&self, ty: Ty, name: &str, want: Want, above: Option<Hit>) -> Option<Hit> {
        let member = |(ty, at): (Ty, usize)| self.record(ty.file).member(at);
        let line = self.line(ty);
        let far = above.as_ref().map_or(line.types.len(), |hit| {
            let place = |own: Ty| line.types.iter().position(|ty| self.work.look(1) && ty.key() == own.key());
            let places = hit.members.iter().map(|own| place(own.0));
            places.flatten().min().unwrap_or(line.types.len())
        });
        let near = self.companions_above(ty).into_iter().filter(|&(at, _)| at <= far);
        let there = |own| self.members(own, name, want, false).and_then(|hit| self.without_object(hit, want));
        let own = near.map(|(_, own)| own).find_map(|own| there(own).filter(|hit| hit.fits));
        let (mut own, mut above) = match (own, above) {
            (Some(own), Some(above)) => (own, above),
            (own, above) => return own.or(above),
        };
        let is_value = |&own: &(Ty, usize)| member(own).kind != MemberKind::Method;
        let has_value = own.members.iter().any(is_value);
        let takes = |own| !matches!(want, Want::Call(Some(count)) if !self.takes(own, count));
        let of = |own: (Ty, usize)| (self.record(own.0.file).tongue(), member(own));
        let is_hidden = |far: (Tongue, Member)| {
            own.members
                .iter()
                .take_while(|_| self.work.spend(1))
                .map(|&near| of(near))
                .any(|near| is_same((near.0, &near.1), (far.0, &far.1)) == Some(true))
        };
        above.members.retain(|&own| takes(own) && !(has_value && is_value(&own)) && !is_hidden(of(own)));
        if !above.members.is_empty() {
            own.members.append(&mut above.members);
            own.fits &= above.fits;
        }
        Some(own)
    }

    /// What stands behind an alias, or the same. What several files declare is not known when it is not the same kind
    /// of type in all of them, as how to look for its members goes by that.
    pub(super) fn real(&self, named: Named) -> Named {
        let Named::Type(ty) = named else { return named };
        let is_alias = self.type_of(ty).kind == TypeKind::Alias;
        let behind = |ty: Ty| {
            let name = self.record(ty.file).supers(ty.at).next().map_or(0, |alias| alias.0);
            if name == 0 { Named::Unknown } else { self.path(ty.file, self.type_of(ty).outer, self.text(name)) }
        };
        if !ty.is_shared {
            return if is_alias { self.once((ty.key(), ALIAS), || behind(ty)) } else { named };
        }
        self.once((ty.key(), SHARED), || {
            let kind = |ty: Ty| (self.record(ty.file).tongue(), self.type_of(ty).kind);
            let twins = self.twins(ty);
            if twins.iter().any(|&other| kind(other) != kind(ty)) {
                return Named::Unknown;
            }
            let mut all = twins.iter().map(|&other| if is_alias { self.spread(behind(other)) } else { named });
            let first = all.next().unwrap_or(Named::Unknown);
            if all.all(|other| other == first) { first } else { Named::Unknown }
        })
    }

    /// What a name leads to. All that asks itself again does so through here or [`Self::line`].
    fn once(&self, key: (u64, Name), find: impl FnOnce() -> Named) -> Named {
        self.work.look(LOOKUP);
        self.found.heads.find((&self.links, self.work, &self.has_gap), key, || Named::Unknown, find)
    }

    /// The type that a path such as `Outer.Inner` or `com.example.Outer` leads to in a file, in the type numbered `outer`
    /// from 1.
    pub(super) fn path(&self, file: u32, outer: usize, path: &str) -> Named {
        self.real(self.spelled(file, outer, path))
    }

    /// The same, but an alias when the path ends with one.
    pub(super) fn spelled(&self, file: u32, outer: usize, path: &str) -> Named {
        let (head, rest) = path.split_once('.').map_or((path, None), |(head, rest)| (head, Some(rest)));
        let first = self.head(file, outer, head);
        let Some(rest) = rest else { return first };
        match self.real(first) {
            first @ (Named::Outside | Named::Missing) => {
                let is_package = head.starts_with(char::is_lowercase);
                self.full(path, file).unwrap_or(if is_package { self.behind_package(path) } else { first })
            }
            first => self.inside(first, rest),
        }
    }

    /// What a path means that starts with a package and leads to no type.
    fn behind_package(&self, path: &str) -> Named {
        let names = path.match_indices('.').find(|(at, _)| path[at + 1..].starts_with(char::is_uppercase));
        let package = &path[..names.map_or(path.len(), |(at, _)| at)];
        if self.may_be_missing(self.id(package)) { Named::Missing } else { Named::Outside }
    }

    /// What a name is that no file declares or imports.
    fn absent(&self, file: u32, name: &str) -> Named {
        self.work.spend(150);
        let mut all = self.imports_as(file, 0).map(|import| self.text(import.path));
        let is_known = outside::is_of_language(self.record(file).tongue(), name)
            || (outside::is_of_packages(name) && all.any(|path| path.starts_with("java")));
        if is_known { Named::Outside } else { Named::Missing }
    }

    fn inside(&self, first: Named, path: &str) -> Named {
        let found = path.split('.').try_fold(first, |found, name| match self.real(found) {
            Named::Type(ty) => Some(self.nested(ty, self.id(name))),
            _ => None,
        });
        found.filter(|&found| found != Named::Outside).unwrap_or(Named::Unknown)
    }

    /// The type of a path that starts with its package.
    pub(super) fn full(&self, path: &str, near: u32) -> Option<Named> {
        for (at, _) in path.match_indices('.') {
            self.work.spend(1 + at / 16);
            // Nothing is in a package that no file names.
            let package = self.id(&path[..at]);
            let (name, rest) = path[at + 1..].split_once('.').map_or((&path[at + 1..], None), |(a, b)| (a, Some(b)));
            if package != 0
                && let Some(ty) = self.top(package, self.id(name), near)
            {
                return Some(rest.map_or(Named::Type(ty), |rest| self.inside(Named::Type(ty), rest)));
            }
        }
        None
    }

    /// The type that an import names, which may be one of a file without a package.
    pub(super) fn written(&self, path: &str, near: u32) -> Option<Named> {
        self.full(path, near).or_else(|| {
            let (head, rest) = path.split_once('.').map_or((path, None), |(head, rest)| (head, Some(rest)));
            let first = Named::Type(self.top(0, self.id(head), near)?);
            Some(rest.map_or(first, |rest| self.inside(first, rest)))
        })
    }

    /// What an import leads to, when it is a type.
    fn imported(&self, import: &Import, near: u32) -> Named {
        if let Some(ty) = self.top(import.path, import.name, near) {
            return Named::Type(ty);
        }
        match self.holder(import, near) {
            Named::Type(ty) => self.nested(ty, import.name),
            other => other,
        }
    }

    /// The type that an import takes something from.
    pub(super) fn holder(&self, import: &Import, near: u32) -> Named {
        self.written(self.text(import.path), near).map_or(Named::Outside, |found| self.real(found))
    }

    /// What a name without a dot means where a type is due.
    fn head(&self, file: u32, outer: usize, text: &str) -> Named {
        let name = self.id(text);
        if name == 0 {
            // No file has it.
            return if text.is_empty() { Named::Unknown } else { self.absent(file, text) };
        }
        let key = (Ty { file, at: outer, is_shared: false }.key(), name);
        self.once(key, || self.find_head(file, outer, name))
    }

    fn find_head(&self, file: u32, outer: usize, name: Name) -> Named {
        let record = self.record(file);
        // Whether something may declare the name before what is found, and whether that is surely not in the project.
        let (mut is_unsure, mut is_known) = (false, true);
        let sure = |named: Named, is_unsure: bool| if is_unsure && !self.is_loose { Named::Unknown } else { named };
        let mut around = outer;
        while around != 0 && self.work.spend(1) {
            let t = record.type_at(around - 1);
            let ty = Ty { file, at: around - 1, is_shared: false };
            if t.kind != TypeKind::File {
                if t.name == name {
                    return sure(Named::Type(ty), is_unsure);
                }
                for ty in std::iter::once(ty).chain(self.companions(ty)) {
                    match self.nested(ty, name) {
                        Named::Outside => {}
                        Named::Unknown | Named::Missing => {
                            (is_unsure, is_known) = (true, is_known && self.line(ty).is_known)
                        }
                        found => return sure(found, is_unsure),
                    }
                }
                // All that is left to look at leads to this, but for an import of the name.
                if is_unsure && !is_known && !self.is_loose && self.imports_as(file, name).next().is_none() {
                    return Named::Unknown;
                }
            }
            // The function around it may declare others.
            let is_it = |other: Type| self.work.spend(1) && other.is_local && other.name == name;
            if t.is_local && record.types().any(is_it) {
                return Named::Unknown;
            }
            around = t.outer;
        }
        for import in self.imports_as(file, name) {
            match self.imported(&import, file) {
                Named::Outside if import.is_static => is_unsure = true,
                // It may be a function as well.
                Named::Outside if self.files_with(import.path, import.name).next().is_some() => {}
                Named::Outside if self.may_be_missing(import.path) => {
                    self.has_gap.set(true);
                    return Named::Unknown;
                }
                found => return found,
            }
        }
        if let Some(ty) = self.top(record.package(), name, file) {
            return sure(Named::Type(ty), is_unsure);
        }
        let mut found = Named::Outside;
        for import in self.imports_as(file, 0) {
            let own = self.imported(&Import { name, ..import }, file);
            let is_other = |ty: Ty| !matches!(found, Named::Type(one) if one.key() == ty.key());
            match own {
                Named::Type(ty) if found != Named::Outside && is_other(ty) => return Named::Unknown,
                Named::Type(_) => found = own,
                Named::Unknown => is_unsure = true,
                Named::Outside | Named::Missing => {}
            }
        }
        if found == Named::Outside {
            // The language imports these itself, and the project may be the one that has them.
            let mut packages = outside::packages(record.tongue()).iter().map(|package| self.id(package));
            let own = packages.find_map(|package| self.top(package, name, file).filter(|_| package != 0));
            found = own.map_or(found, Named::Type);
        }
        match found {
            Named::Outside if is_known || self.is_loose => self.absent(file, self.text(name)),
            _ => sure(found, is_unsure || !is_known),
        }
    }

    /// Whether a name that no file declares may be of the project all the same: in a file that the index does not have, or
    /// in one that something makes from others. Such a name is in a package of the project, or in a type there.
    pub(super) fn may_be_missing(&self, holder: Name) -> bool {
        let path = self.text(holder);
        let outer = path.rsplit_once('.').map_or(0, |(package, _)| self.id(package));
        holder != 0 && [holder, outer].iter().any(|&package| package != 0 && self.tops().has_package(package))
    }

    /// Whether a type that is not in the project comes with Java, by how a file names it.
    pub(super) fn is_java(&self, file: u32, path: &str) -> bool {
        let head = self.id(path.split('.').next().unwrap_or(path));
        let starts = |path: &str| ["java.", "javax.", "jakarta."].iter().any(|start| path.starts_with(start));
        let mut imports = self.record(file).imports().filter(|import| head != 0 && import.alias == head);
        starts(path) || imports.any(|import| starts(self.text(import.path)))
    }

    /// The same for one that may come from the language itself or an import of all there is somewhere.
    fn may_be_java(&self, file: u32, path: &str) -> bool {
        let head = path.split('.').next().unwrap_or(path);
        let (own, mut is_there) = (self.id(head), outside::is_of_language(Tongue::Java, head));
        let mut may_be = |import: Import| {
            if import.name != 0 {
                return import.alias != own;
            }
            let from = self.text(import.path);
            let is_java = from.starts_with("java.") || from.starts_with("javax.");
            is_there |= is_java;
            is_java || self.tops().has_package(import.path)
        };
        let mut imports = self.record(file).imports().filter(|import| !import.is_static);
        self.is_java(file, path) || (!path.contains('.') && imports.all(&mut may_be) && is_there)
    }

    /// What a type inherits from by itself, and its name there. Where the files that declare it do not say the same of
    /// it, something that is not known is there too. Some may be there twice.
    pub(super) fn supers(&self, ty: Ty) -> Vec<(Named, Name)> {
        let twins = self.twins(ty);
        let (mut all, mut are_alike) = (Vec::new(), true);
        for (at, &ty) in twins.iter().enumerate() {
            let (record, t) = (self.record(ty.file), self.type_of(ty));
            let named = |name| if name == 0 { Named::Unknown } else { self.path(ty.file, t.outer, self.text(name)) };
            let own = record.supers(ty.at).map(|(name, _)| (named(name), name));
            if twins.len() == 1 {
                all.extend(own);
                break;
            }
            let own: Vec<_> = own.map(|(named, name)| (self.spread(named), name)).collect();
            if at == 0 {
                all = own;
            } else if own != all {
                are_alike = false;
                all.extend(own);
            }
        }
        if self.work.is_done() || !are_alike {
            all.push((Named::Unknown, 0));
        }
        all
    }

    pub(super) fn line(&self, ty: Ty) -> Rc<Line> {
        // What asks for itself, as `class A extends B.C` does when `B` inherits from `A`, ends with this.
        let cut = || Rc::new(Line { types: vec![ty], classes: 1, is_known: false, ..Line::default() });
        let state = (&self.links, self.work, &self.has_gap);
        let line =
            self.found.lines.find(state, (ty.key(), u32::from(ty.is_shared)), cut, || Rc::new(self.find_line(ty)));
        // Most go over it.
        self.work.look(LOOKUP + line.types.len());
        line
    }

    fn find_line(&self, ty: Ty) -> Line {
        let mut line = Line { is_known: true, ..Line::default() };
        let key = |ty: Ty| (ty.key(), u32::from(ty.is_shared));
        let mut seen = Map::from_iter([(key(ty), 0)]);
        let (mut class, mut interfaces, mut next) = (Some(ty), Vec::new(), 0);
        loop {
            let own = if let Some(class) = class.take() {
                line.classes += 1;
                class
            } else if let Some(&own) = interfaces.get(next) {
                next += 1;
                own
            } else {
                break;
            };
            line.types.push(own);
            if !self.work.spend(1) {
                break;
            }
            line.is_mixed |= self.record(own.file).tongue() == Tongue::Java;
            let is_interface = self.type_of(own).kind == TypeKind::Interface;
            for (named, name) in self.supers(own) {
                match named {
                    Named::Type(ty) if seen.insert(key(ty), 0).is_some() => {}
                    Named::Type(ty)
                        if class.is_none() && !is_interface && self.type_of(ty).kind != TypeKind::Interface =>
                    {
                        class = Some(ty);
                    }
                    Named::Type(ty) => interfaces.push(ty),
                    Named::Outside => {
                        let is_java = self.may_be_java(own.file, self.text(name));
                        line.is_open = true;
                        line.outside.push((name, is_java));
                        line.has_types |= !is_java;
                    }
                    Named::Missing => {
                        line.is_known = false;
                        self.has_gap.set(true);
                    }
                    Named::Unknown => line.is_known = false,
                }
            }
        }
        line.is_mixed |= line.is_open;
        line
    }

    /// Whether something that is not in the project may give a member of this name to a type.
    pub(super) fn may_inherit(&self, line: &Line, name: &str, want: Want) -> bool {
        // Other languages read what methods give as if it were a field.
        let is_field = matches!(want, Want::Value | Want::Assign) && self.record(self.own).tongue() == Tongue::Java;
        let may_have = if is_field { outside::may_have_field } else { outside::may_have };
        !line.is_known
            || line
                .outside
                .iter()
                .any(|&(own, is_java)| !is_java || !self.work.spend(50) || may_have(self.text(own), name))
    }

    /// Whether the file that asks can name a member of a type; `is_near` says that it is no other type which inherits it.
    fn sees(&self, ty: Ty, member: &Member, is_near: bool) -> bool {
        if member.receiver.is_some() || member.kind == MemberKind::Constructor {
            return false;
        }
        let (own, record) = (self.record(self.own), self.record(ty.file));
        if own.tongue() == Tongue::Groovy {
            return !member.is_private || ty.file == self.own;
        }
        if member.is_private {
            return is_near && ty.file == self.own;
        }
        let is_apart = record.tongue() == Tongue::Java && !member.is_public && !member.is_protected;
        let stays =
            member.is_static && member.kind == MemberKind::Method && self.type_of(ty).kind == TypeKind::Interface;
        !(is_apart && record.package() != own.package()) && (is_near || !stays)
    }

    /// The members of one type that `name` may mean there. Kotlin and Groovy read `getSize()` as `size`, and Java reads
    /// their `size` as `getSize()`. `is_mixed` says that some of what the type inherits from may be of Java.
    fn members_in(&self, ty: Ty, name: &str, want: Want, is_mixed: bool, is_near: bool) -> Vec<(Ty, usize)> {
        let record = self.record(ty.file);
        let (asks, answers) = (self.record(self.own).tongue(), record.tongue());
        let kind = record.type_at(ty.at).kind;
        let find = |name: &str, fits: &dyn Fn(&Member) -> bool| -> Vec<(Ty, usize)> {
            let id = self.id(name);
            if id == 0 || !self.work.spend(1) {
                return Vec::new();
            }
            let named = record.named(ty.at, id);
            named
                .filter(|&at| Some(record.member(at)).is_some_and(|m| self.sees(ty, &m, is_near) && fits(&m)))
                .map(|at| (ty, at))
                .collect()
        };
        let is_method = |m: &Member| m.kind == MemberKind::Method;
        let is_value = |m: &Member| m.kind != MemberKind::Method;
        if let Want::Call(count) = want {
            let mut found = find(name, &is_method);
            if found.is_empty() && kind == TypeKind::Record && asks != Tongue::Kotlin && count.unwrap_or(0) == 0 {
                found = find(name, &is_value);
            }
            if found.is_empty() && asks != Tongue::Kotlin && answers != Tongue::Java {
                let is_property = |m: &Member| m.kind == MemberKind::Field;
                let mut names = properties_of(name).into_iter();
                found = names
                    .find_map(|name| Some(find(&name, &is_property)).filter(|f| !f.is_empty()))
                    .unwrap_or_default();
            }
            // `isOpen` is called so on both sides, and a value may be a function.
            if found.is_empty() && (asks != Tongue::Java || (answers != Tongue::Java && name.starts_with("is"))) {
                found = find(name, &is_value);
            }
            return found;
        }
        let by_accessor = || {
            let has_none = asks == Tongue::Java || (asks == Tongue::Kotlin && answers == Tongue::Kotlin && !is_mixed);
            // Groovy reads `getURL` as `URL`, and no other language a name that starts so.
            let is_short = asks == Tongue::Groovy && name.chars().take(2).filter(|c| c.is_uppercase()).count() == 2;
            if has_none || (name.starts_with(char::is_uppercase) && !is_short) {
                return Vec::new();
            }
            // Kotlin does not read its own methods so, but for those that Java declares.
            let is_read =
                |m: &Member| is_method(m) && (m.is_override || asks != Tongue::Kotlin || answers != Tongue::Kotlin);
            let (reads, writes) = (|m: &Member| is_read(m) && m.params == 0, |m: &Member| is_read(m) && m.params == 1);
            let (parts, mut found) = (parts_of(name), Vec::new());
            if want != Want::Value {
                let own = name.strip_prefix("is").map(str::to_owned);
                own.iter().chain(&parts).for_each(|part| found.extend(find(&format!("set{part}"), &writes)));
            }
            if want != Want::Assign || found.is_empty() {
                parts.iter().for_each(|part| found.extend(find(&format!("get{part}"), &reads)));
                if name.starts_with("is") {
                    found.extend(find(name, &reads));
                } else if asks == Tongue::Groovy {
                    found.extend(find(&format!("is{}", parts[0]), &reads));
                }
            }
            found
        };
        let is_seen = |m: &Member| is_value(m) && (m.is_public || ty.file == self.own || asks == Tongue::Java);
        let mut found = find(name, &is_seen);
        if found.is_empty() {
            found = by_accessor();
        }
        if found.is_empty() {
            found = find(name, &is_value);
        }
        if want == Want::Any {
            found.extend(find(name, &is_method));
        }
        found
    }

    /// The members that `name` means in a type: the field of the nearest type that has one, or the functions of all that
    /// take the arguments and are not declared anew. `above` leaves out the type itself.
    pub(super) fn members(&self, ty: Ty, name: &str, want: Want, above: bool) -> Option<Hit> {
        let line = self.line(ty);
        if above && self.record(ty.file).tongue() != Tongue::Kotlin {
            return if line.classes > 1 { self.members(line.types[1], name, want, false) } else { None };
        }
        let from = usize::from(above);
        let mut far: Option<Hit> = None;
        let mut all = Hit { members: Vec::new(), fits: true };
        // Nearer ones that take another number of arguments.
        let mut unfit: Vec<(Ty, usize)> = Vec::new();
        for (at, &ty) in line.types.iter().enumerate().skip(from) {
            let (mut found, mut is_everywhere) = (Vec::new(), true);
            for ty in self.twins(ty) {
                let own = self.members_in(ty, name, want, line.is_mixed, at == from);
                is_everywhere &=
                    own.iter().any(|&own| !matches!(want, Want::Call(Some(count)) if !self.takes(own, count)));
                found.extend(own);
            }
            if found.is_empty() {
                continue;
            }
            // Where one file declares it and another one does not, that may mean one further up.
            let is_one = is_everywhere || !ty.is_shared || !self.is_further_up(&line, at, name, want);
            if !matches!(want, Want::Call(_) | Want::Any) {
                // A class that is not known comes before interfaces.
                let is_first =
                    at == from || (line.is_known && (at < line.classes || !self.may_inherit(&line, name, want)));
                return Some(Hit { members: found, fits: is_first && is_one });
            }
            // Without arguments it can only be declared anew. With some, another one may fit better.
            let is_first = if want == Want::Call(Some(0)) && at < line.classes {
                at == from || line.is_known
            } else {
                !self.may_inherit(&line, name, want) && !self.is_overloaded(name, &found)
            };
            if let Want::Call(Some(count)) = want {
                unfit.extend(found.iter().filter(|&&own| !self.takes(own, count)));
                if !found.iter().any(|&own| self.takes(own, count)) {
                    far = far.or(Some(Hit { members: found, fits: false }));
                    continue;
                }
                found.retain(|&own| self.takes(own, count));
            }
            let known = all.members.len();
            for mut own in found {
                if all.members[..known].iter().any(|&near| self.hides(near, own, at < line.classes)) {
                    continue;
                }
                if self.record(own.0.file).member(own.1).params == ANY_COUNT {
                    // What declares it anew does not repeat which parameters have values of their own.
                    match unfit.iter().find(|&&near| near.0 != own.0 && self.may_hide(near, own) != Some(false)) {
                        Some(&near) if self.may_hide(near, own) == Some(true) => own = near,
                        Some(_) => all.fits = false,
                        None => {}
                    }
                }
                all.members.push(own);
                all.fits &= is_first && is_one;
            }
        }
        if all.members.is_empty() { far } else { Some(all) }
    }

    /// Whether something behind a place in a line has such a member, or may have one.
    fn is_further_up(&self, line: &Line, at: usize, name: &str, want: Want) -> bool {
        let mut all = line.types[at + 1..].iter().flat_map(|&ty| self.twins(ty));
        self.may_inherit(line, name, want)
            || all.any(|ty| !self.members_in(ty, name, want, line.is_mixed, false).is_empty())
    }

    /// Whether every object, or every enum, has another function of this name that takes arguments.
    fn is_overloaded(&self, name: &str, found: &[(Ty, usize)]) -> bool {
        let is_own = |&(ty, at): &(Ty, usize)| {
            let own = self.record(ty.file).member(at);
            own.params != 1 || [one_param("Object"), one_param("Any")].contains(&own.signature)
        };
        match name {
            "equals" => !found.iter().all(is_own),
            "valueOf" => found.iter().any(|own| self.type_of(own.0).kind == TypeKind::Enum),
            _ => name == "wait",
        }
    }

    /// Whether a member takes so many arguments, as far as that is known.
    pub(super) fn takes(&self, (ty, at): (Ty, usize), count: u8) -> bool {
        let member = self.record(ty.file).member(at);
        member.kind == MemberKind::Field
            || member.kind == MemberKind::Constant
            || member.params == count
            || member.params == ANY_COUNT
    }

    /// Whether a method has the parameters of another one, as far as that is known.
    fn may_hide(&self, near: (Ty, usize), far: (Ty, usize)) -> Option<bool> {
        if !self.work.spend(1) {
            return None;
        }
        let of = |(ty, at): (Ty, usize)| (self.record(ty.file).tongue(), self.record(ty.file).member(at));
        let (one, other) = (of(near), of(far));
        is_same((one.0, &one.1), (other.0, &other.1))
    }

    /// Whether a member of a type further up is not inherited, as a nearer one declares it anew.
    fn hides(&self, near: (Ty, usize), far: (Ty, usize), is_class: bool) -> bool {
        if !self.work.spend(1) {
            return true;
        }
        let member = |(ty, at): (Ty, usize)| (self.record(ty.file).tongue(), self.record(ty.file).member(at));
        let (one, other) = (member(near), member(far));
        let is_method = |m: &Member| m.kind == MemberKind::Method;
        if !is_method(&one.1) || !is_method(&other.1) {
            return is_method(&one.1) == is_method(&other.1);
        }
        let is_equal = is_same((one.0, &one.1), (other.0, &other.1)) == Some(true);
        let is_interface = |ty: Ty| self.type_of(ty).kind == TypeKind::Interface;
        is_equal && (is_class || !is_interface(near.0) || self.is_in_line(near.0, far.0))
    }

    /// The field that a method such as `getSize` reads, when the method is only there once the code is compiled. It is
    /// sure where Lombok makes such ones.
    pub(super) fn behind_accessor(&self, ty: Ty, name: &str) -> Option<Hit> {
        let line = self.line(ty);
        if !line.outside.is_empty() || !line.is_known {
            return None;
        }
        let is_kotlin = self.record(self.own).tongue() == Tongue::Kotlin;
        let mut names = properties_of(name);
        // Lombok makes `isOpen()` for `isOpen`.
        if is_kotlin || name.starts_with("is") {
            names.push(name.to_owned());
        }
        let named = names.iter().map(|name| self.id(name)).filter(|&id| id != 0);
        named.flat_map(|id| line.types.iter().map(move |&ty| (ty, id))).find_map(|(ty, id)| {
            let (twins, mut own) = (self.twins(ty), Hit { members: Vec::new(), fits: true });
            for &ty in &twins {
                let record = self.record(ty.file);
                let is_it = |&at: &usize| {
                    let member = record.member(at);
                    member.kind == MemberKind::Field && !member.is_static
                };
                let found = record.named(ty.at, id).find(is_it).filter(|_| record.tongue() == Tongue::Java);
                own.members.extend(found.map(|at| (ty, at)));
                own.fits &= record.has_made();
            }
            own.fits &= own.members.len() == twins.len();
            Some(own).filter(|own| !own.members.is_empty())
        })
    }

    /// The constructors of a type that take so many arguments.
    pub(super) fn constructors(&self, ty: Ty, count: Option<u8>) -> Vec<(Ty, usize)> {
        let mut found = Vec::new();
        for ty in self.twins(ty) {
            let record = self.record(ty.file);
            let own = record.named(ty.at, record.type_at(ty.at).name);
            found.extend(own.filter(|&at| record.member(at).kind == MemberKind::Constructor).map(|at| (ty, at)));
        }
        found.retain(|&own| count.is_none_or(|count| self.takes(own, count)));
        found
    }

    pub(super) fn is_in_line(&self, below: Ty, above: Ty) -> bool {
        let is_it = |ty: Ty| (ty.file, ty.at) == (above.file, above.at);
        self.line(below).types.iter().any(|&ty| is_it(ty) || ty.is_shared && self.twins(ty).into_iter().any(is_it))
    }
}
