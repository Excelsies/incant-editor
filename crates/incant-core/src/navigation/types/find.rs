//! Finds types by their names and members by the types they are in, as the languages do it.

use super::names::Name;
use super::record::{ANY_COUNT, Import, Member, MemberKind, Record, Tongue, Type, TypeKind};
use super::{TypeIndex, Work, outside};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// How many names may lead to each other, as those of aliases do.
const MAX_LINKS: usize = 20;

/// A type of the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Ty {
    pub(super) file: u32,
    pub(super) at: usize,
    /// Whether other files declare a type of this name and package as well.
    pub(super) is_shared: bool,
}

/// What the name of a type leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Named {
    Type(Ty),
    /// It is not in the project.
    Outside,
    Unknown,
}

/// A type and all it inherits from.
pub(super) struct Line {
    /// Its superclasses, the nearest first, and then its interfaces.
    pub(super) types: Vec<Ty>,
    /// Some of it is not in the project.
    pub(super) is_open: bool,
    /// The names of those that may be classes, as they are written.
    outside: Vec<Name>,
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
    /// Whether they take as many arguments as there are.
    pub(super) fits: bool,
}

pub(super) struct Finder<'a> {
    pub(super) index: &'a TypeIndex,
    /// The file that asks.
    pub(super) own: u32,
    pub(super) work: &'a Work,
    lines: RefCell<HashMap<(u32, usize), Rc<Line>>>,
    heads: RefCell<HashMap<(u32, usize, Name), Named>>,
    links: Cell<usize>,
}

pub(super) fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// The names of the properties that a method such as `getSize` may read or write: `size`, `Size`, `isSize`.
fn properties_of(method: &str) -> Vec<String> {
    let Some(rest) = method.strip_prefix("get").or_else(|| method.strip_prefix("set")).filter(|r| !r.is_empty()) else {
        return Vec::new();
    };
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

/// What files of other languages may call what one of this language calls `name`.
pub(super) fn called(tongue: Tongue, name: &str) -> Vec<String> {
    let mut names = if tongue == Tongue::Kotlin { Vec::new() } else { properties_of(name) };
    if tongue != Tongue::Java && !name.starts_with(char::is_uppercase) {
        names.extend(parts_of(name).iter().flat_map(|part| [format!("get{part}"), format!("set{part}")]));
        names.extend(name.strip_prefix("is").map(|rest| format!("set{rest}")));
    }
    names
}

/// The other names that a member goes by in another language.
pub(super) fn other_names(tongue: Tongue, name: &str, member: &Member) -> Vec<String> {
    let mut names = Vec::new();
    if member.kind == MemberKind::Method && tongue != Tongue::Kotlin {
        names.extend(read_by(name));
        names.extend(properties_of(name));
        names.extend(name.strip_prefix("is").and_then(|rest| read_by(&format!("get{rest}"))));
    } else if member.kind == MemberKind::Field && tongue != Tongue::Java && !member.is_private {
        let part = capitalized(name);
        match name.strip_prefix("is").filter(|rest| rest.starts_with(char::is_uppercase)) {
            Some(rest) => names.push(format!("set{rest}")),
            None => names.extend([format!("get{part}"), format!("set{part}")]),
        }
    }
    names.sort();
    names.dedup();
    names
}

impl<'a> Finder<'a> {
    pub(super) fn new(index: &'a TypeIndex, own: u32, work: &'a Work) -> Self {
        Self { index, own, work, lines: RefCell::default(), heads: RefCell::default(), links: Cell::new(0) }
    }

    pub(super) fn record(&self, file: u32) -> &'a Record {
        &self.index.files[&file]
    }

    pub(super) fn type_of(&self, ty: Ty) -> Type {
        self.record(ty.file).type_at(ty.at)
    }

    pub(super) fn text(&self, name: Name) -> &'a str {
        self.index.names.text(name)
    }

    pub(super) fn id(&self, name: &str) -> Name {
        self.index.names.find(name)
    }

    /// The files that declare `name` outside of types in `package`.
    pub(super) fn files_with(&self, package: Name, name: Name) -> impl Iterator<Item = u32> {
        self.index.tops.range((package, name, 0)..=(package, name, u32::MAX)).map(|top| top.2)
    }

    fn top_in(&self, file: u32, name: Name) -> Option<Ty> {
        let mut types = self.record(file).types();
        self.work.spend(1);
        let is_it = |t: Type| {
            self.work.spend(1);
            t.name == name && t.outer == 0 && !t.is_local
        };
        types.position(is_it).map(|at| Ty { file, at, is_shared: false })
    }

    /// The type `name` of a package, in the file `near` when that declares it.
    fn top(&self, package: Name, name: Name, near: u32) -> Option<Ty> {
        if name == 0 {
            return None;
        }
        if self.index.tops.contains(&(package, name, near))
            && let Some(own) = self.top_in(near, name)
        {
            return Some(own);
        }
        let mut found = self.files_with(package, name).filter_map(|file| self.top_in(file, name));
        let first = found.next()?;
        Some(Ty { is_shared: found.next().is_some(), ..first })
    }

    /// The same type in all files that declare it.
    pub(super) fn twins(&self, ty: Ty) -> Vec<Ty> {
        if !ty.is_shared {
            return vec![ty];
        }
        let record = self.record(ty.file);
        let mut path = Vec::new();
        let mut at = ty.at + 1;
        while at != 0 {
            let t = record.type_at(at - 1);
            path.push(t.name);
            at = t.outer;
        }
        let Some(top) = path.pop() else { return vec![ty] };
        let files = self.files_with(record.package(), top).filter(|_| self.work.spend(1));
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

    /// The types right in another one.
    pub(super) fn children(&self, ty: Ty) -> impl Iterator<Item = (Ty, Type)> {
        let record = self.record(ty.file);
        let inside = (ty.at + 1..record.type_count()).map(move |at| (at, record.type_at(at)));
        let inside = inside.take_while(move |(_, t)| t.outer > ty.at && self.work.spend(1));
        inside.filter(move |(_, t)| t.outer == ty.at + 1 && !t.is_local).map(move |(at, t)| (Ty { at, ..ty }, t))
    }

    fn child(&self, ty: Ty, name: Name) -> Option<Ty> {
        self.children(ty).find(|(_, t)| t.name == name).map(|(ty, _)| ty)
    }

    /// The type `name` in another one or in what that inherits from.
    pub(super) fn nested(&self, ty: Ty, name: Name) -> Option<Ty> {
        if name == 0 {
            return None;
        }
        let line = self.line(ty);
        let found = line.types.iter().find_map(|&ty| self.twins(ty).into_iter().find_map(|ty| self.child(ty, name)));
        found.and_then(|ty| self.behind_alias(ty))
    }

    /// The companions of Kotlin of a type and of what it inherits from.
    pub(super) fn companions(&self, ty: Ty) -> Vec<Ty> {
        let line = self.line(ty);
        let kotlin = line.types.iter().filter(|ty| self.record(ty.file).tongue() == Tongue::Kotlin);
        let all = kotlin.flat_map(|&ty| self.children(ty)).filter(|(_, t)| t.kind == TypeKind::Companion);
        all.map(|(ty, _)| ty).collect()
    }

    fn in_companion(&self, ty: Ty, name: Name) -> Option<Ty> {
        self.companions(ty).into_iter().find_map(|ty| self.nested(ty, name))
    }

    /// The type that an alias stands for.
    fn behind_alias(&self, ty: Ty) -> Option<Ty> {
        if self.type_of(ty).kind != TypeKind::Alias {
            return Some(ty);
        }
        let (name, _) = self.record(ty.file).supers(ty.at).next()?;
        match self.linked(|| self.path(ty.file, self.type_of(ty).outer, self.text(name)))? {
            Named::Type(ty) => Some(ty),
            _ => None,
        }
    }

    fn linked<T>(&self, find: impl FnOnce() -> T) -> Option<T> {
        if self.links.get() > MAX_LINKS {
            return None;
        }
        self.links.set(self.links.get() + 1);
        let found = find();
        self.links.set(self.links.get() - 1);
        Some(found)
    }

    /// What a path such as `Outer.Inner` or `com.example.Outer` leads to in a file, in the type numbered `outer` from 1.
    pub(super) fn path(&self, file: u32, outer: usize, path: &str) -> Named {
        let (head, rest) = path.split_once('.').map_or((path, None), |(head, rest)| (head, Some(rest)));
        let first = self.head(file, outer, self.id(head));
        let Some(rest) = rest else { return first };
        match first {
            Named::Type(ty) => rest
                .split('.')
                .try_fold(ty, |ty, name| self.nested(ty, self.id(name)))
                .map_or(Named::Unknown, Named::Type),
            Named::Unknown => Named::Unknown,
            Named::Outside => self.full(path, file).unwrap_or(Named::Outside),
        }
    }

    /// The type of a path that starts with its package.
    pub(super) fn full(&self, path: &str, near: u32) -> Option<Named> {
        for (at, _) in path.match_indices('.') {
            let mut names = path[at + 1..].split('.');
            let top = self.top(self.id(&path[..at]), self.id(names.next()?), near);
            // Nothing is in a package that no file names.
            if let Some(ty) = top.filter(|_| self.id(&path[..at]) != 0) {
                let ty = self.behind_alias(ty)?;
                let found = names.try_fold(ty, |ty, name| self.nested(ty, self.id(name)));
                return Some(found.map_or(Named::Unknown, Named::Type));
            }
        }
        None
    }

    /// What an import leads to, when it is a type.
    pub(super) fn imported(&self, import: &Import, near: u32) -> Option<Ty> {
        let top = self.top(import.path, import.name, near).and_then(|ty| self.behind_alias(ty));
        top.or_else(|| self.nested(self.holder(import, near)?, import.name))
    }

    /// The type that an import takes something from.
    pub(super) fn holder(&self, import: &Import, near: u32) -> Option<Ty> {
        match self.full(self.text(import.path), near) {
            Some(Named::Type(ty)) => Some(ty),
            _ => None,
        }
    }

    /// What a name without a dot means where a type is due.
    fn head(&self, file: u32, outer: usize, name: Name) -> Named {
        if name == 0 {
            // No file has it.
            return Named::Outside;
        }
        let key = (file, outer, name);
        if let Some(&known) = self.heads.borrow().get(&key) {
            return known;
        }
        // Types that inherit from each other in a circle end here.
        self.heads.borrow_mut().insert(key, Named::Unknown);
        let found = if self.work.spend(1) { self.linked(|| self.find_head(file, outer, name)) } else { None };
        let found = found.unwrap_or(Named::Unknown);
        self.heads.borrow_mut().insert(key, found);
        found
    }

    fn find_head(&self, file: u32, outer: usize, name: Name) -> Named {
        let record = self.record(file);
        let mut around = outer;
        while around != 0 && self.work.spend(1) {
            let t = record.type_at(around - 1);
            let ty = Ty { file, at: around - 1, is_shared: false };
            if t.kind != TypeKind::File {
                if t.name == name {
                    return Named::Type(ty);
                }
                if let Some(found) = self.nested(ty, name).or_else(|| self.in_companion(ty, name)) {
                    return Named::Type(found);
                }
            }
            around = t.outer;
        }
        let named = |ty: Option<Ty>| ty.map_or(Named::Unknown, Named::Type);
        for import in record.imports().filter(|import| import.alias == name) {
            if let Some(ty) = self.imported(&import, file) {
                return Named::Type(ty);
            }
            if self.files_with(import.path, import.name).next().is_none() {
                return Named::Outside;
            }
        }
        if let Some(ty) = self.top(record.package(), name, file) {
            return named(self.behind_alias(ty));
        }
        let mut found: Option<Ty> = None;
        for import in record.imports().filter(|import| import.name == 0) {
            let import = Import { name, ..import };
            let Some(ty) = self.imported(&import, file) else { continue };
            if found.is_some_and(|other| (other.file, other.at) != (ty.file, ty.at)) {
                return Named::Unknown;
            }
            found = Some(ty);
        }
        found.map_or(Named::Outside, Named::Type)
    }

    /// What a type inherits from by itself, whether the code says that it is an interface, and its name there.
    pub(super) fn supers(&self, ty: Ty) -> Vec<(Named, bool, Name)> {
        let mut all = Vec::new();
        for ty in self.twins(ty) {
            let (record, outer) = (self.record(ty.file), self.type_of(ty).outer);
            for (name, is_interface) in record.supers(ty.at) {
                self.work.spend(1);
                let named = if name == 0 { Named::Unknown } else { self.path(ty.file, outer, self.text(name)) };
                if !all.contains(&(named, is_interface, name)) {
                    all.push((named, is_interface, name));
                }
            }
        }
        all
    }

    pub(super) fn line(&self, ty: Ty) -> Rc<Line> {
        if let Some(line) = self.lines.borrow().get(&(ty.file, ty.at)) {
            return Rc::clone(line);
        }
        let mut line = Line { types: Vec::new(), is_open: false, outside: Vec::new(), is_known: true };
        let mut seen = HashSet::from([(ty.file, ty.at)]);
        let (mut class, mut interfaces) = (Some(ty), VecDeque::new());
        while let Some(own) = class.take().or_else(|| interfaces.pop_front()) {
            line.types.push(own);
            if !self.work.spend(1) {
                line.is_known = false;
                break;
            }
            let is_interface = self.type_of(own).kind == TypeKind::Interface;
            for (named, is_implemented, name) in self.supers(own) {
                match named {
                    Named::Type(ty) if !seen.insert((ty.file, ty.at)) => {}
                    Named::Type(ty)
                        if class.is_none() && !is_interface && self.type_of(ty).kind != TypeKind::Interface =>
                    {
                        class = Some(ty);
                    }
                    Named::Type(ty) => interfaces.push_back(ty),
                    Named::Outside => {
                        line.is_open = true;
                        line.outside.extend((!is_implemented).then_some(name));
                    }
                    Named::Unknown => line.is_known = false,
                }
            }
        }
        let line = Rc::new(line);
        self.lines.borrow_mut().insert((ty.file, ty.at), Rc::clone(&line));
        line
    }

    /// Whether a class that is not in the project may give a member of this name to a type.
    pub(super) fn may_inherit(&self, line: &Line, name: &str) -> bool {
        !line.is_known || line.outside.iter().any(|&class| outside::may_have(self.text(class), name))
    }

    fn sees(&self, ty: Ty, member: &Member) -> bool {
        (!member.is_private || ty.file == self.own)
            && member.receiver.is_none()
            && member.kind != MemberKind::Constructor
    }

    /// The members of one type that `name` may mean there. Kotlin and Groovy read `getSize()` as `size`, and Java reads
    /// their `size` as `getSize()`. `is_mixed` says that some of what the type inherits from may be of Java.
    fn members_in(&self, ty: Ty, name: &str, want: Want, is_mixed: bool) -> Vec<(Ty, usize)> {
        let record = self.record(ty.file);
        let (asks, answers) = (self.record(self.own).tongue(), record.tongue());
        let kind = record.type_at(ty.at).kind;
        let find = |name: &str, fits: &dyn Fn(&Member) -> bool| -> Vec<(Ty, usize)> {
            let id = self.id(name);
            if id == 0 || !self.work.spend(1) {
                return Vec::new();
            }
            let named = record.named(ty.at, id).filter(|_| self.work.spend(1));
            named
                .filter(|&at| Some(record.member(at)).is_some_and(|m| self.sees(ty, &m) && fits(&m)))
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
            if has_none || name.starts_with(char::is_uppercase) {
                return Vec::new();
            }
            let (reads, writes) =
                (|m: &Member| is_method(m) && m.params == 0, |m: &Member| is_method(m) && m.params == 1);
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

    /// The members that `name` means in a type: those of the nearest type that declares them. `above` leaves out the
    /// type itself.
    pub(super) fn members(&self, ty: Ty, name: &str, want: Want, above: bool) -> Option<Hit> {
        let mut near: Option<Hit> = None;
        let line = self.line(ty);
        let is_mixed = line.is_open || line.types.iter().any(|ty| self.record(ty.file).tongue() == Tongue::Java);
        for &ty in line.types.iter().skip(usize::from(above)) {
            let mut found: Vec<_> =
                self.twins(ty).into_iter().flat_map(|ty| self.members_in(ty, name, want, is_mixed)).collect();
            if found.is_empty() {
                continue;
            }
            if let Want::Call(Some(count)) = want {
                let takes = |&(ty, at): &(Ty, usize)| {
                    let member = self.record(ty.file).member(at);
                    member.kind != MemberKind::Method || member.params == count || member.params == ANY_COUNT
                };
                if !found.iter().any(takes) {
                    near = near.or(Some(Hit { members: found, fits: false }));
                    continue;
                }
                found.retain(takes);
            }
            return Some(Hit { members: found, fits: true });
        }
        near
    }

    /// The field that a method such as `getSize` reads, when the method is only there once the code is compiled.
    pub(super) fn behind_accessor(&self, ty: Ty, name: &str) -> Option<Hit> {
        let line = self.line(ty);
        if !line.outside.is_empty() || !line.is_known {
            return None;
        }
        let is_kotlin = self.record(self.own).tongue() == Tongue::Kotlin;
        let mut names = properties_of(name);
        names.extend(name.strip_prefix("is").and_then(|rest| properties_of(&format!("get{rest}")).into_iter().next()));
        if is_kotlin {
            names.push(name.to_owned());
        }
        let named = names.iter().map(|name| self.id(name)).filter(|&id| id != 0);
        named.flat_map(|id| line.types.iter().map(move |&ty| (ty, id))).find_map(|(ty, id)| {
            let record = self.record(ty.file);
            let is_it = |&at: &usize| {
                let member = record.member(at);
                self.work.spend(1) && member.kind == MemberKind::Field && !member.is_static
            };
            let found = record.named(ty.at, id).find(is_it).filter(|_| record.tongue() == Tongue::Java)?;
            Some(Hit { members: vec![(ty, found)], fits: true })
        })
    }

    /// The constructors of a type that take so many arguments; all when none does.
    pub(super) fn constructors(&self, ty: Ty, count: Option<u8>) -> Vec<(Ty, usize)> {
        let mut found = Vec::new();
        for ty in self.twins(ty) {
            let record = self.record(ty.file);
            let own = record.named(ty.at, record.type_at(ty.at).name).filter(|_| self.work.spend(1));
            found.extend(own.filter(|&at| record.member(at).kind == MemberKind::Constructor).map(|at| (ty, at)));
        }
        let takes = |&(ty, at): &(Ty, usize)| {
            let params = self.record(ty.file).member(at).params;
            count.is_none_or(|count| params == count || params == ANY_COUNT)
        };
        if found.iter().any(takes) {
            found.retain(takes);
        }
        found
    }

    pub(super) fn is_in_line(&self, below: Ty, above: Ty) -> bool {
        self.line(below).types.iter().any(|ty| (ty.file, ty.at) == (above.file, above.at))
    }
}
