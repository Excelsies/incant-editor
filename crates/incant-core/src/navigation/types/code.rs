//! What a name in the code of a file means, by the types of what stands before it.

use super::find::{Finder, Hit, Named, Ty, Want, all_names, names_in};
use super::names::Name;
use super::outside::{has_every_object, has_every_value, is_plain};
use super::read::{
    BY_CLASS, Generic, bare, before_angles, behind, behind_angles, count, goes_on, is_annotation, is_keyword, is_word,
    path_start, type_at,
};
use super::record::{Import, MemberKind, Tongue, TypeKind, Written, is_same};
use super::scope::{Implicit, Local, NONE, Scopes, Source, has_context};
use super::tops::SCOPED;
use super::{CodeReader, Map, TypeIndex, Work, last_name};
use crate::navigation::SymbolKind;
use crate::navigation::words::Words;
use crate::syntax::Kind;
use std::cell::{Cell, RefCell};
use std::ops::Range;

/// How many names a chain may have, and how many values may lead to each other.
const MAX_CHAIN: usize = 100_000;
const MAX_VALUES: usize = 30;
/// How far the start of a list of types is looked for.
const MAX_LIST: usize = 200;

/// What stands before a dot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Value {
    Unknown,
    /// One whose type is not in the project, with the last name of that type, and whether that surely is one of Java.
    Outside(String, bool),
    /// One of a type of the project.
    Of(Ty),
    /// One of a type as what is above it knows it: `super`.
    Above(Ty),
    /// A type by its name.
    Type(Ty),
    List(Box<Value>),
    /// The start of a path that is no type so far.
    Path(String),
    /// One of the type that an argument names.
    ByClass,
}

/// A declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Type(Ty),
    Member(Ty, usize),
    Local(Local),
}

/// What a name means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Meaning {
    /// It is one of these. With `false`, none of them takes as many arguments as there are, or something that is not
    /// known may come before them.
    Known(Vec<Place>, bool),
    /// It is declared outside of the project.
    Outside,
    Unknown,
}

impl PartialEq for Local {
    fn eq(&self, other: &Self) -> bool {
        self.word == other.word
    }
}

impl Eq for Local {}

type Found = (Meaning, Value);

/// What a name means that nothing around it declares.
struct Far {
    found: Found,
    /// Whether nothing around it may come before that.
    is_surely: bool,
    /// Whether the project declares no such name outside of types.
    is_absent: bool,
}

const UNKNOWN: Found = (Meaning::Unknown, Value::Unknown);

/// Part of `a.b(c)[0].d`.
#[derive(Clone, Copy, Debug)]
struct Link {
    word: usize,
    is_called: bool,
    /// The bracket of its arguments.
    open: Option<usize>,
    /// The number of arguments, when that is certain.
    count: Option<u8>,
    /// How many `[0]` follow it.
    indexes: usize,
    is_reference: bool,
}

/// What a chain starts with.
#[derive(Clone, Copy, Debug)]
enum Head {
    /// Its first link.
    Name,
    /// `new Foo(1)`, with the word of the type and the bracket.
    New(usize, usize),
    /// `(a)`
    Brackets(usize, usize),
    Literal,
    Unknown,
}

/// A file whose code is asked about. The index knows it by the number of `finder.own`.
pub(super) struct Code<'a> {
    pub(super) w: &'a Words,
    pub(super) finder: Finder<'a>,
    scopes: Scopes<'a>,
    generics: &'a [Generic],
    tongue: Tongue,
    // Types declared in functions, by the numbers of their names, each with the body it is.
    locals: &'a [(u64, u32)],
    // What the file declares outside of functions, by where the names start: types, and behind them members.
    declared: &'a [(u64, u32)],
    // What the lambdas are for that were asked about, by where they open.
    receivers: RefCell<(Map, Vec<Option<Value>>)>,
    depth: Cell<usize>,
}

impl<'a> Code<'a> {
    /// The index has to hold what `read` knows of its file.
    pub(super) fn new(index: &'a TypeIndex, read: &'a CodeReader, work: &'a Work<'a>) -> Self {
        let (own, declared, locals) =
            index.lent.as_ref().map_or((0, &[][..], &[][..]), |lent| (lent.slot, &lent.declared[..], &lent.locals[..]));
        let finder = Finder::new(index, own, work);
        let (w, tongue) = (&read.words, finder.record(own).tongue());
        let scopes = Scopes {
            w,
            tongue,
            bodies: &read.reader.bodies,
            parents: &read.reader.parents,
            functions: &read.reader.functions,
            behind_text: Cell::new(usize::MAX),
            brackets: &read.brackets,
            heads: Cell::new(0),
            work,
        };
        Self {
            w,
            finder,
            scopes,
            generics: &read.reader.generics,
            tongue,
            locals,
            declared,
            receivers: RefCell::default(),
            depth: Cell::new(0),
        }
    }

    /// What the file declares outside of functions with a name that starts at an offset.
    fn declared(&self, start: usize) -> Option<Place> {
        let at = self.declared.binary_search_by_key(&(start as u64), |own| own.0).ok()?;
        let (record, at) = (self.finder.record(self.finder.own), self.declared[at].1 as usize);
        let types = record.type_count();
        Some(if at < types {
            Place::Type(self.own(at))
        } else {
            Place::Member(self.own(record.owner_of(at - types)), at - types)
        })
    }

    fn own(&self, owner: usize) -> Ty {
        Ty { file: self.finder.own, at: owner, is_shared: false }
    }

    /// The type around a word, by its number from 1; 0 outside of all.
    fn type_around(&self, at: usize) -> usize {
        let body = self.scopes.body_around(at);
        if body == NONE { 0 } else { self.scopes.bodies[body].owner + 1 }
    }

    /// What a type means that is written at a word.
    fn named(&self, at: usize, path: &str) -> Named {
        self.finder.real(self.spelled(at, path))
    }

    /// The same, but an alias by itself.
    fn spelled(&self, at: usize, path: &str) -> Named {
        let head = path.split('.').next().unwrap_or(path);
        if self.generic(at, head).is_some() {
            return Named::Unknown;
        }
        let id = self.finder.id(head);
        let first = self.locals.partition_point(|local| local.0 < u64::from(id));
        let bodies = self.locals[first..].iter().take_while(|local| id != 0 && local.0 == u64::from(id));
        let bodies = bodies.map(|local| local.1 as usize).filter(|_| self.finder.work.spend(1));
        let sees = |&body: &usize| {
            let own = &self.scopes.bodies[body];
            let block = self.scopes.bracket_around(own.head).map_or(usize::MAX, |open| behind(self.w, open));
            (own.head < at && at < block) || (own.open < at && at < own.close)
        };
        let mut seen = bodies.filter(sees);
        if let Some(body) = seen.next() {
            let around = self.scopes.body_around(at);
            // A type between them may have one of this name as well.
            let is_near = around == body || self.scopes.parents[body] == around;
            let is_one = seen.next().is_none() && is_near && head == path;
            return if is_one { Named::Type(self.own(self.scopes.bodies[body].owner)) } else { Named::Unknown };
        }
        self.finder.spelled(self.finder.own, self.headed(at).unwrap_or_else(|| self.type_around(at)), path)
    }

    /// The type of Kotlin whose head a word stands in, by its number from 1.
    fn headed(&self, at: usize) -> Option<usize> {
        let body = self.scopes.head_around(at).filter(|_| self.tongue == Tongue::Kotlin)?;
        Some(self.scopes.bodies[body].owner + 1)
    }

    /// The parameter that a type is, of which nothing is known.
    fn generic(&self, at: usize, name: &str) -> Option<Place> {
        let is_it = |g: &&Generic| g.from <= at && at <= g.to && bare(self.w.text(g.name)) == name;
        let own = self.generics.iter().rev().take_while(|_| self.finder.work.spend(1)).find(is_it)?;
        Some(Place::Local(Local { word: own.name, kind: SymbolKind::Type, source: Source::Unknown }))
    }

    /// The value of a type that no file declares, though one of the project may be missing.
    fn gap(&self) -> Value {
        self.finder.has_gap.set(true);
        Value::Unknown
    }

    /// The value of a type that a file calls `path`.
    fn of(&self, named: Named, file: u32, path: &str, arrays: u8) -> Value {
        let one = match named {
            Named::Type(ty) => Value::Of(ty),
            Named::Outside => Value::Outside(last_name(path).to_owned(), self.finder.is_java(file, path)),
            Named::Missing => self.gap(),
            Named::Unknown => Value::Unknown,
        };
        (0..arrays).fold(one, |one, _| Value::List(Box::new(one)))
    }

    /// The value of the type that is written at a word.
    fn typed(&self, at: usize) -> Value {
        let Some(t) = type_at(self.w, at, self.tongue).filter(|t| !t.path.is_empty()) else { return Value::Unknown };
        self.of(self.named(at, &t.path), self.finder.own, &t.path, t.arrays)
    }

    /// What a member gives, by the type that is written for it.
    fn given(&self, ty: Ty, member: usize) -> Value {
        let (record, finder) = (self.finder.record(ty.file), &self.finder);
        let m = record.member(member);
        let Written { name, is_array, is_call } = m.written;
        if name == 0 || !finder.work.spend(6) {
            return Value::Unknown;
        }
        let t = record.type_at(ty.at);
        let outer = if t.kind == TypeKind::File { 0 } else { ty.at + 1 };
        let path = finder.text(name);
        if path == BY_CLASS {
            return Value::ByClass;
        }
        let named = finder.path(ty.file, outer, path);
        if is_call {
            return self.built(named, ty.file, path);
        }
        // What a constant of an enum is, whatever its name means elsewhere.
        if m.kind == MemberKind::Constant { Value::Of(ty) } else { self.of(named, ty.file, path, u8::from(is_array)) }
    }

    /// What a call of a name with a capital gives in Kotlin.
    fn built(&self, named: Named, file: u32, path: &str) -> Value {
        let record = self.finder.record(file);
        let name = self.finder.id(path);
        let is_function = name != 0
            && (self
                .finder
                .files_with(record.package(), name)
                .chain(self.finder.imports_as(file, name).flat_map(|i| self.finder.files_with(i.path, i.name))))
            .take(MAX_LIST)
            .any(|file| self.has_function(file, name));
        match named {
            Named::Type(ty)
                if !is_function
                    && !matches!(
                        self.finder.type_of(ty).kind,
                        TypeKind::Interface | TypeKind::Object | TypeKind::Companion
                    ) =>
            {
                Value::Of(ty)
            }
            _ => Value::Unknown,
        }
    }

    fn has_function(&self, file: u32, name: Name) -> bool {
        self.functions_in(file, name).next().is_some()
    }

    /// The functions and values that a file of Kotlin declares outside of types.
    fn functions_in(&self, file: u32, name: Name) -> impl Iterator<Item = (Ty, usize)> {
        let record = self.finder.record(file);
        let own = record.types().position(|t| t.kind == TypeKind::File);
        let found = own
            .into_iter()
            .flat_map(move |at| record.named(at, name).map(move |member| (Ty { file, at, is_shared: false }, member)));
        found.filter(move |&(ty, member)| ty.file == self.finder.own || !record.member(member).is_private)
    }

    /// What a hit gives when all of its members give the same.
    fn hit(&self, hit: &Hit) -> Found {
        let mut values = hit.members.iter().map(|&(ty, member)| self.given(ty, member));
        let first = values.next().unwrap_or(Value::Unknown);
        let is_one = hit.fits && values.all(|value| value == first);
        let places = hit.members.iter().map(|&(ty, member)| Place::Member(ty, member)).collect();
        (Meaning::Known(places, hit.fits), if is_one { first } else { Value::Unknown })
    }

    fn typed_found(&self, ty: Ty) -> Found {
        let value = match self.finder.real(Named::Type(ty)) {
            Named::Type(ty) => Value::Type(ty),
            _ => Value::Unknown,
        };
        if self.finder.type_of(ty).kind == TypeKind::File {
            // Nothing declares the name of the functions of a file.
            return (Meaning::Unknown, value);
        }
        (Meaning::Known(self.finder.twins(ty).into_iter().map(Place::Type).collect(), true), value)
    }

    /// What makes one of a type: the constructors that take the arguments, or the type itself.
    fn made(&self, ty: Ty, count: Option<u8>) -> Meaning {
        let own = self.finder.constructors(ty, count);
        if own.is_empty() {
            return self.typed_found(ty).0;
        }
        Meaning::Known(own.into_iter().map(|(ty, member)| Place::Member(ty, member)).collect(), true)
    }

    /// What `name` means behind something and a dot.
    fn select(&self, value: &Value, name: &str, want: Want, at: usize) -> Found {
        let finder = &self.finder;
        if !finder.work.spend(1) {
            return UNKNOWN;
        }
        match value {
            Value::Unknown | Value::ByClass => UNKNOWN,
            Value::Of(ty) | Value::Above(ty) => {
                let is_above = matches!(value, Value::Above(_));
                let hit = finder.members(*ty, name, want, is_above);
                if let Some(hit) = hit.as_ref().filter(|hit| hit.fits) {
                    let extension =
                        if matches!(want, Want::Call(_)) { self.extension(value, name, want, at) } else { None };
                    return self.either(self.hit(hit), extension);
                }
                if let Some(found) = self.extension(value, name, want, at) {
                    return found;
                }
                if let Some(hit) = hit {
                    return self.hit(&hit);
                }
                if self.tongue == Tongue::Java && name == "INSTANCE" && finder.type_of(*ty).kind == TypeKind::Object {
                    return UNKNOWN;
                }
                match finder.behind_accessor(*ty, name) {
                    Some(hit) => self.hit(&hit),
                    None => self.missing(*ty, name),
                }
            }
            Value::Type(ty) => self.in_type(*ty, name, want, at),
            // Kotlin knows `Any`, which has no `wait()`.
            Value::Outside(own, _) if self.tongue == Tongue::Kotlin && own == "Object" && has_every_object(name) => {
                (Meaning::Outside, Value::Unknown)
            }
            Value::Outside(..) | Value::List(_) => match self.extension(value, name, want, at) {
                Some(found) => found,
                None if matches!(value, Value::List(_)) && name == "clone" => (Meaning::Outside, value.clone()),
                // It may be known to be of another type by now.
                None if self.tongue != Tongue::Java
                    && matches!(value, Value::Outside(name, _) if matches!(&name[..], "Any" | "Object")) =>
                {
                    UNKNOWN
                }
                None => (Meaning::Outside, Value::Unknown),
            },
            Value::Path(path) => {
                let package = finder.id(path);
                let path = format!("{path}.{name}");
                match (finder.full(&path, finder.own), want) {
                    (Some(Named::Type(ty)), Want::Call(count)) => (self.made(ty, count), Value::Of(ty)),
                    (Some(Named::Type(ty)), _) => self.typed_found(ty),
                    (Some(_), _) => UNKNOWN,
                    (None, _) => self.in_path(path, package, name, want),
                }
            }
        }
    }

    /// What a name means behind a package, when it is no type that is known.
    fn in_path(&self, path: String, package: Name, name: &str, want: Want) -> Found {
        let finder = &self.finder;
        let is_value = |&(ty, at): &(Ty, usize)| finder.record(ty.file).member(at).receiver.is_none();
        let mut own =
            if self.tongue == Tongue::Kotlin { self.in_package(package, finder.id(name)) } else { Vec::new() };
        own.retain(is_value);
        if !own.is_empty() {
            let count = own.len();
            own.retain(|&place| self.takes(place, want));
            return if own.len() == count { self.hit(&Hit { members: own, fits: true }) } else { UNKNOWN };
        }
        let (is_missing, is_call) = (finder.may_be_missing(package), matches!(want, Want::Call(_)));
        let is_type = name.starts_with(char::is_uppercase);
        let meaning = if is_missing && !is_type { Meaning::Unknown } else { Meaning::Outside };
        let named = if is_missing { Named::Missing } else { Named::Outside };
        let value = match is_type {
            _ if is_call => Value::Unknown,
            true => self.of(named, finder.own, &path, 0),
            false => Value::Path(path),
        };
        (meaning, value)
    }

    /// A member, or a function that extends its type: a call may be of that one for the types of its arguments.
    fn either(&self, member: Found, extension: Option<Found>) -> Found {
        match (member, extension) {
            (member, None) => member,
            ((Meaning::Known(mut places, _), value), Some((Meaning::Known(others, _), other))) => {
                places.extend(others);
                (Meaning::Known(places, true), if value == other { value } else { Value::Unknown })
            }
            _ => UNKNOWN,
        }
    }

    /// What a member means that no type of the project declares.
    fn missing(&self, ty: Ty, name: &str) -> Found {
        let line = self.finder.line(ty);
        if !line.is_known {
            return UNKNOWN;
        }
        let kind = self.finder.type_of(ty).kind;
        // Of what every object has, Kotlin only knows some.
        let has_every = if self.tongue == Tongue::Kotlin { has_every_value } else { has_every_object };
        let is_common = has_every(name)
            || matches!(name, "class" | "javaClass")
            || (kind == TypeKind::Enum
                && matches!(name, "compareTo" | "name" | "ordinal" | "valueOf" | "values" | "entries"));
        if line.is_open || is_common { (Meaning::Outside, Value::Unknown) } else { UNKNOWN }
    }

    /// What `name` means behind the name of a type.
    fn in_type(&self, ty: Ty, name: &str, want: Want, at: usize) -> Found {
        let finder = &self.finder;
        let (kind, tongue) = (finder.type_of(ty).kind, finder.record(ty.file).tongue());
        if name == "this" {
            return (Meaning::Unknown, Value::Of(ty));
        }
        if name == "super" {
            // `Foo.super.size()` asks an interface itself, and what is above a type around.
            let is_interface = kind == TypeKind::Interface && self.tongue != Tongue::Kotlin;
            return (Meaning::Unknown, if is_interface { Value::Of(ty) } else { Value::Above(ty) });
        }
        if name == "INSTANCE" && self.tongue != Tongue::Kotlin && matches!(kind, TypeKind::Object | TypeKind::Companion)
        {
            return (self.typed_found(ty).0, Value::Of(ty));
        }
        let is_object = matches!(kind, TypeKind::Object | TypeKind::Companion | TypeKind::File);
        // Those of an object of the type are only named by `::`, or by `.&` in Groovy.
        // A companion is one itself.
        let is_static = kind != TypeKind::Companion
            && match self.tongue {
                Tongue::Java => want != Want::Call(None),
                Tongue::Kotlin => false,
                Tongue::Groovy => !matches!(want, Want::Any | Want::Call(None)),
            };
        let companions: Vec<Ty> = if tongue == Tongue::Kotlin && !is_object && !is_static {
            finder.companion(ty).into_iter().collect()
        } else {
            Vec::new()
        };
        // Whether there is one, but another may fit better.
        let mut is_unsure = false;
        if is_static || tongue != Tongue::Kotlin || is_object || want == Want::Any {
            let found =
                if is_static { finder.static_members(ty, name, want) } else { finder.members(ty, name, want, false) };
            match found {
                Some(hit) if hit.fits => return self.hit(&hit),
                hit => is_unsure = hit.is_some(),
            }
        } else if let Some(hit) = finder.members(ty, name, want, false) {
            let is_constant =
                |&(ty, member): &(Ty, usize)| finder.record(ty.file).member(member).kind == MemberKind::Constant;
            if hit.members.iter().all(is_constant) {
                return self.hit(&hit);
            }
        }
        for &companion in &companions {
            match finder.members(companion, name, want, false) {
                Some(hit) if hit.fits => return self.hit(&hit),
                hit => is_unsure |= hit.is_some(),
            }
        }
        match finder.nested(ty, finder.id(name)) {
            Named::Type(inner) => {
                if let Want::Call(count) = want {
                    return (self.made(inner, count), Value::Of(inner));
                }
                return self.typed_found(inner);
            }
            Named::Unknown | Named::Missing => return UNKNOWN,
            Named::Outside => {}
        }
        // Functions that extend the companion, or an object.
        let value = if is_object { Some(ty) } else { companions.first().copied() };
        if let Some(found) = value.and_then(|ty| self.extension(&Value::Of(ty), name, want, at)) {
            return found;
        }
        if is_unsure { UNKNOWN } else { self.missing(ty, name) }
    }

    /// A function of Kotlin that extends a type.
    fn extension(&self, value: &Value, name: &str, want: Want, at: usize) -> Option<Found> {
        if self.tongue != Tongue::Kotlin {
            return None;
        }
        let id = self.finder.id(name);
        for tier in self.outside_of_types(id, at) {
            let mut fits = Vec::new();
            for place in tier.into_iter().filter(|&place| self.takes(place, want)) {
                match self.extends(place, value) {
                    Some(true) => fits.push(place),
                    Some(false) => {}
                    None => return Some(UNKNOWN),
                }
            }
            if !fits.is_empty() {
                return Some(self.hit(&Hit { members: fits, fits: true }));
            }
        }
        None
    }

    /// Whether a function may be called so.
    fn takes(&self, own: (Ty, usize), want: Want) -> bool {
        match want {
            Want::Call(Some(count)) => self.finder.takes(own, count),
            Want::Call(_) | Want::Any => true,
            Want::Value | Want::Assign => self.finder.record(own.0.file).member(own.1).kind != MemberKind::Method,
        }
    }

    /// Whether a function extends the type of a value; `None` when that is not certain.
    fn extends(&self, (ty, member): (Ty, usize), value: &Value) -> Option<bool> {
        let finder = &self.finder;
        let record = finder.record(ty.file);
        let Some(receiver) = record.member(member).receiver else { return Some(false) };
        if !finder.work.spend(6) {
            return None;
        }
        // A type that is a parameter has no name here, and is not known.
        let path = finder.text(receiver);
        let outer = if record.type_at(ty.at).kind == TypeKind::File { 0 } else { ty.at + 1 };
        let last = path.rsplit('.').next().unwrap_or(path);
        match (finder.path(ty.file, outer, path), value) {
            (Named::Missing, _) => {
                self.gap();
                None
            }
            (Named::Unknown, _) | (_, Value::Unknown | Value::ByClass) => None,
            (Named::Outside, _) if last == "Any" => Some(true),
            (Named::Type(above), Value::Of(own)) => {
                let is_in = finder.is_in_line(*own, above);
                let is_part = || finder.line(*own).types.iter().any(|&own| finder.is_twin(own, above));
                if is_in || (finder.line(*own).is_known && !is_part()) { Some(is_in) } else { None }
            }
            (Named::Outside, Value::Of(own)) => {
                let line = finder.line(*own);
                (line.is_known && !line.is_open).then_some(false)
            }
            (Named::Outside, Value::Outside(name, _)) if last == name => Some(true),
            // One that is not in the project may inherit from the other.
            (Named::Outside, _) => None,
            _ => Some(false),
        }
    }

    /// What Kotlin finds outside of types, the nearest first: what is imported by name, what the file and its package
    /// declare, and what is imported with all else there. Before that come extensions in the types around.
    fn outside_of_types(&self, name: Name, at: usize) -> Vec<Vec<(Ty, usize)>> {
        if name == 0 {
            return Vec::new();
        }
        let finder = &self.finder;
        let record = finder.record(finder.own);
        let mut tiers = Vec::new();
        // The head of a class sees its companion only.
        let head = self.scopes.head_around(at);
        let (mut body, mut is_apart) = (head.unwrap_or_else(|| self.scopes.body_around(at)), head.is_some());
        while body != NONE && finder.work.spend(1) {
            let ty = self.own(self.scopes.bodies[body].owner);
            let mut inside = Vec::new();
            let above = if is_apart && !self.is_object(ty) { Vec::new() } else { finder.line(ty).types.clone() };
            for ty in above.into_iter().chain(finder.companions(ty)) {
                let record = finder.record(ty.file);
                let named = record.named(ty.at, name);
                inside.extend(named.filter(|&at| record.member(at).receiver.is_some()).map(|at| (ty, at)));
            }
            tiers.push(inside);
            is_apart = (is_apart && head != Some(body)) || self.is_apart(body);
            body = self.scopes.parents[body];
        }
        tiers.push(finder.imports_as(finder.own, name).flat_map(|i| self.imported(&i)).collect());
        tiers.push(self.in_package(record.package(), name));
        tiers.push(finder.imports_as(finder.own, 0).flat_map(|i| self.imported(&Import { name, ..i })).collect());
        tiers
    }

    /// What a package declares outside of types by a name.
    fn in_package(&self, package: Name, name: Name) -> Vec<(Ty, usize)> {
        self.finder.files_with(package, name).flat_map(|file| self.functions_in(file, name)).collect()
    }

    /// What an import takes from a package or a type, but for types.
    fn imported(&self, import: &Import) -> Vec<(Ty, usize)> {
        let finder = &self.finder;
        let mut found = self.in_package(import.path, import.name);
        if found.is_empty()
            && let Named::Type(holder) = finder.holder(import, finder.own)
        {
            let text = finder.text(import.name);
            let hit = match self.tongue {
                Tongue::Kotlin => finder.members(holder, text, Want::Any, false),
                _ => finder.static_members(holder, text, Want::Any),
            };
            found.extend(hit.into_iter().flat_map(|hit| hit.members));
            let record = finder.record(holder.file);
            let extends = |&member: &usize| record.member(member).receiver.is_some();
            found.extend(record.named(holder.at, import.name).filter(extends).map(|member| (holder, member)));
        }
        found
    }

    /// The name at a word, asked for as a part of the code.
    fn want(&self, link: &Link) -> Want {
        let w = self.w;
        if link.is_reference {
            return if self.tongue == Tongue::Java { Want::Call(None) } else { Want::Any };
        }
        if link.is_called {
            return Want::Call(link.count);
        }
        let next = w.mark(link.word + 1);
        let writes = next == b'=' && !w.is_pair(link.word + 1, "==");
        if self.tongue == Tongue::Groovy && !writes && self.is_command(link.word) {
            return Want::Call(None);
        }
        let changes = matches!(next, b'+' | b'-' | b'*' | b'/')
            && w.touch(link.word + 1)
            && matches!(w.mark(link.word + 2), b'=' | b'+' | b'-');
        match (writes, changes) {
            (true, _) => Want::Assign,
            (_, true) => Want::Any,
            _ => Want::Value,
        }
    }

    /// Whether a name of Groovy is called without brackets: `size foo, 1`.
    fn is_command(&self, at: usize) -> bool {
        let (w, next) = (self.w, at + 1);
        // `Foo size` declares.
        let starts = (w.is_first(at) || matches!(w.mark(at.wrapping_sub(1)), b';' | b'{' | b'.'))
            && !bare(w.text(at)).starts_with(char::is_uppercase);
        if !starts || w.follows_literal(next) {
            // `size 1`, whose number is no word.
            let start = w.after(w.end(at), 2);
            return starts && matches!(start, [b' ', b'"' | b'\'' | b'0'..=b'9', ..]);
        }
        !w.is_first(next) && is_word(w, next)
    }

    /// How many arguments stand in the brackets at `open`; one more with a lambda behind them.
    fn count(&self, open: Option<usize>, lambdas: usize) -> Option<u8> {
        let own = open.map_or(0, |open| count(self.w, open, false, self.tongue));
        let all = usize::from(own) + lambdas;
        (own < super::record::ANY_COUNT && all < usize::from(super::record::ANY_COUNT)).then_some(all as u8)
    }

    /// The chain of names that ends at a word, its last link first, and what it starts with.
    fn chain(&self, last: usize) -> (Head, Vec<Link>) {
        let w = self.w;
        let mut links = Vec::new();
        let mut i = last;
        let unknown = Head::Unknown;
        loop {
            if links.len() > MAX_CHAIN || !self.finder.work.spend(1) {
                return (unknown, links);
            }
            // What stands behind the name: `!!`, `[0]`, `{ }`, `(1)`.
            let (mut indexes, mut lambdas, mut brackets) = (0, 0, None);
            while let Some(before) = i.checked_sub(1) {
                match w.mark(i) {
                    b'!' if self.tongue == Tongue::Kotlin => i = before,
                    b']' | b'}' | b')' => {
                        let Some(open) = w.partner(i).filter(|&open| open < i) else { return (unknown, links) };
                        let Some(name) = open.checked_sub(1) else {
                            return (if w.mark(i) == b')' { Head::Brackets(open, i) } else { unknown }, links);
                        };
                        let is_value = |at: usize| is_word(w, at) || matches!(w.mark(at), b')' | b']' | b'}' | b'!');
                        match w.mark(i) {
                            b']' if brackets.is_none() && lambdas == 0 && is_value(name) && !w.is_first(open) => {
                                indexes += 1;
                                i = name;
                            }
                            b']' => return (unknown, links),
                            b'}' => {
                                // `forEach here@{ }`
                                let is_behind_label = name > 1 && self.is_label(name - 1) && !w.is_first(open);
                                let name = if is_behind_label { name - 2 } else { name };
                                let is_lambda = self.tongue != Tongue::Java
                                    && brackets.is_none()
                                    && (is_word(w, name) || matches!(w.mark(name), b')' | b'}' | b'>'));
                                if !is_lambda {
                                    return (unknown, links);
                                }
                                lambdas += 1;
                                i = name;
                                if w.mark(i) == b'>' {
                                    let Some(at) = before_angles(w, i).and_then(|at| at.checked_sub(1)) else {
                                        return (unknown, links);
                                    };
                                    i = at;
                                    break;
                                }
                            }
                            _ if brackets.is_some() => return (unknown, links),
                            _ => {
                                let mut name = name;
                                if w.mark(name) == b'>' {
                                    match before_angles(w, name).and_then(|at| at.checked_sub(1)) {
                                        Some(at) => name = at,
                                        None => return (unknown, links),
                                    }
                                }
                                if !is_word(w, name) || (w.is_first(open) && self.tongue != Tongue::Java) {
                                    let is_lone = lambdas == 0
                                        && !matches!(w.text(name), "this" | "super" | "if" | "while" | "for" | "when");
                                    return (if is_lone { Head::Brackets(open, i) } else { unknown }, links);
                                }
                                brackets = Some(open);
                                i = name;
                                break;
                            }
                        }
                    }
                    _ => break,
                }
            }
            if w.kind(i) == Some(Kind::Annotation) && i > 0 && matches!(w.text(i - 1), "this" | "super") {
                // `this@Foo`
                i -= 1;
            }
            let is_named = is_word(w, i) || matches!(w.text(i), "this" | "super" | "class" | "it" | "field");
            if !is_named {
                return (unknown, links);
            }
            let is_called = brackets.is_some() || lambdas > 0;
            let count = if is_called { self.count(brackets, lambdas) } else { None };
            links.push(Link { word: i, is_called, open: brackets, count, indexes, is_reference: false });
            if let Some(new) = self.new_before(i) {
                if new > 1 && w.mark(new - 2) == b'.' {
                    // `outer.new Inner(1)`
                    return (unknown, links);
                }
                return (Head::New(new, brackets.unwrap_or(i)), links);
            }
            // What stands before the name.
            let mut before = i.wrapping_sub(1);
            if self.tongue == Tongue::Java && i > 0 && w.mark(before) == b'>' && is_called {
                // `Foo.<Bar>size()`
                before = before_angles(w, before).map_or(NONE, |at| at.wrapping_sub(1));
            }
            if before == NONE || w.is_first(i) && !matches!(w.mark(before), b'.' | b':') {
                return (Head::Name, links);
            }
            match w.mark(before) {
                b':' if before > 0 && w.is_pair(before - 1, "::") => {
                    links.last_mut().into_iter().for_each(|link| link.is_reference = true);
                    let has_value = |at: usize| {
                        is_word(w, at)
                            || matches!(w.mark(at), b')' | b'>' | b'?' | b']')
                            || matches!(w.text(at), "this" | "super")
                    };
                    if before < 2 || !has_value(before - 2) {
                        return (Head::Name, links);
                    }
                    i = before - 2;
                    if matches!(w.mark(i), b'>' | b'?' | b']') {
                        return (unknown, links);
                    }
                }
                // `a.&size` and `a.@size` of Groovy.
                b'&' | b'@' if self.tongue == Tongue::Groovy && w.mark(before.wrapping_sub(1)) == b'.' => {
                    return (unknown, links);
                }
                b'.' => {
                    if w.follows_literal(before) {
                        return (Head::Literal, links);
                    }
                    let Some(end) = before.checked_sub(1) else { return (unknown, links) };
                    match w.mark(end) {
                        // `1..size`
                        b'.' if w.touch(end) => return (Head::Name, links),
                        b'?' if w.follows_literal(end) => return (Head::Literal, links),
                        b'?' => i = end.saturating_sub(1),
                        // `list*.size()` of Groovy.
                        b'*' => return (unknown, links),
                        b'>' => match before_angles(w, end).and_then(|at| at.checked_sub(1)) {
                            // `super<Foo>.size()`
                            Some(at) if !w.is(at, "super") => i = at,
                            _ => return (unknown, links),
                        },
                        _ => i = end,
                    }
                }
                _ => return (Head::Name, links),
            }
        }
    }

    /// The first word of the type behind `new`, when the path up to the name at `at` starts there. In `a.new Foo()` that
    /// is no keyword.
    fn new_before(&self, at: usize) -> Option<usize> {
        let w = self.w;
        if self.tongue == Tongue::Kotlin {
            return None;
        }
        let first = path_start(w, at);
        (first > 0 && w.is(first - 1, "new") && w.kind(first - 1) == Some(Kind::Keyword)).then_some(first)
    }

    fn nested<T>(&self, find: impl FnOnce() -> T) -> Option<T> {
        if self.depth.get() > MAX_VALUES || !self.finder.work.spend(1) {
            return None;
        }
        self.depth.set(self.depth.get() + 1);
        let found = find();
        self.depth.set(self.depth.get() - 1);
        Some(found)
    }

    /// The meaning and the value of the chain of names that ends at a word.
    fn chained(&self, last: usize) -> Found {
        self.nested(|| self.read_chain(last)).unwrap_or(UNKNOWN)
    }

    fn read_chain(&self, last: usize) -> Found {
        let (head, mut links) = self.chain(last);
        links.reverse();
        let mut links = links.into_iter();
        let mut found = match head {
            Head::Unknown => return UNKNOWN,
            Head::Literal => (Meaning::Outside, Value::Outside("String".to_owned(), false)),
            Head::Brackets(open, close) => (Meaning::Unknown, self.value(open + 1, close)),
            Head::New(first, open) => {
                let Some(link) = links.next() else { return UNKNOWN };
                self.new_type(first, open, &link)
            }
            Head::Name => {
                let Some(link) = links.next() else { return UNKNOWN };
                self.behind(self.plain(&link), &link)
            }
        };
        for link in links {
            let name = bare(self.w.text(link.word));
            if matches!(found.1, Value::Path(_)) && link.is_called && self.tongue != Tongue::Kotlin {
                found.1 = Value::Unknown;
            }
            let own = self.select(&found.1, name, self.want(&link), link.word);
            found = self.behind(own, &link);
        }
        found
    }

    /// What a call gives, and what an index into it does.
    fn behind(&self, (meaning, mut value): Found, link: &Link) -> Found {
        if value == Value::ByClass {
            value = link.open.map_or(Value::Unknown, |open| self.class_argument(open));
        }
        let is_there = matches!(value, Value::Of(_) | Value::Outside(..));
        if !link.is_called && is_there && self.is_narrowed(link.word) {
            value = Value::Unknown;
        }
        self.indexed((meaning, value), link.indexes)
    }

    /// The type that an argument names: `size(Foo.class)`, `size(Foo::class.java)`.
    fn class_argument(&self, open: usize) -> Value {
        let (w, close) = (self.w, behind(self.w, open) - 1);
        let is_class = |&at: &usize| w.is(at, "class") && matches!(w.mark(at - 1), b'.' | b':');
        let mut found = (open + 2..close).filter(is_class);
        let (Some(at), None) = (found.next(), found.next()) else { return Value::Unknown };
        let end = if w.mark(at - 1) == b':' { at.checked_sub(3) } else { at.checked_sub(2) };
        let Some(end) = end.filter(|&end| end > open && is_word(w, end)) else { return Value::Unknown };
        if self.scopes.bracket_around(at) != Some(open) {
            // In the arguments of another call.
            return Value::Unknown;
        }
        let first = path_start(w, end);
        let path = self.path(first, end);
        self.of(self.named(first, &path), self.finder.own, &path, 0)
    }

    /// Whether Kotlin or Groovy may know more of the type of a value than what is written where it is declared: after
    /// `a is Foo`, `a as Foo`, in `when (a)`.
    fn is_narrowed(&self, at: usize) -> bool {
        let w = self.w;
        if self.tongue == Tongue::Java {
            return false;
        }
        let body = self.scopes.body_around(at);
        let floor = if body == NONE { 0 } else { self.scopes.bodies[body].open };
        let name = w.text(at);
        let mut i = at;
        while i > floor + 1 && self.finder.work.look(1) {
            i -= 1;
            if w.is(i, "fun") && w.is_first(i) && self.scopes.body_around(i) == body {
                break;
            }
            if w.is(i, name) {
                let next = i + 1 + usize::from(w.mark(i + 1) == b'!');
                let is_asked = w.mark(next) == b')' && i > 1 && w.mark(i - 1) == b'(' && w.is(i - 2, "when");
                if is_asked || matches!(w.text(next), "is" | "as" | "instanceof") {
                    return true;
                }
            }
        }
        false
    }

    fn indexed(&self, (meaning, mut value): Found, indexes: usize) -> Found {
        for _ in 0..indexes {
            value = match value {
                Value::List(one) => *one,
                _ => Value::Unknown,
            };
        }
        (meaning, value)
    }

    /// `new a.Foo(1)`, whose name stands at `word`.
    fn new_type(&self, first: usize, open: usize, link: &Link) -> Found {
        let (w, word) = (self.w, link.word);
        let Some(t) = type_at(w, first, self.tongue) else { return UNKNOWN };
        let path = if t.next > word + 1 && w.mark(t.next) == b'.' {
            w.slice(w.start(first)..w.end(word)).replace(|c: char| c.is_whitespace(), "")
        } else {
            t.path.into_owned()
        };
        let spelled = self.spelled(first, &path);
        // `new Foo[2]`, `new Foo[] { }`
        let is_array = w.mark(open) != b'(';
        let arrays = if is_array { t.arrays.max(link.indexes.min(9) as u8) } else { 0 };
        let value = self.of(self.finder.real(spelled), self.finder.own, &path, arrays);
        let meaning = match spelled {
            Named::Type(ty) if is_array => self.typed_found(ty).0,
            Named::Type(ty) => self.made(ty, self.count(Some(open), 0)),
            Named::Outside | Named::Missing => Meaning::Outside,
            Named::Unknown => {
                self.generic(first, &path).map_or(Meaning::Unknown, |own| Meaning::Known(vec![own], true))
            }
        };
        (meaning, value)
    }

    /// The type of the value from a word on. It ends before `end`, or where its statement does.
    fn value(&self, from: usize, end: usize) -> Value {
        self.nested(|| self.read_value(from, end)).unwrap_or(Value::Unknown)
    }

    fn read_value(&self, from: usize, end: usize) -> Value {
        let (w, kotlin) = (self.w, self.tongue == Tongue::Kotlin);
        let ends = |at: usize| {
            at >= end.min(w.len())
                || matches!(w.mark(at), b';' | b',' | b')' | b'}' | b']')
                || (self.tongue != Tongue::Java && w.is_first(at) && !goes_on(w, at) && at > from)
        };
        if w.follows_literal(from) {
            let text = w.after(w.end(from.saturating_sub(1)), 20).trim_ascii_start();
            let is_text = matches!(text.first(), Some(b'"' | b'\'')) && from > 0;
            return if ends(from) && is_text { Value::Outside("String".to_owned(), false) } else { Value::Unknown };
        }
        if ends(from) {
            return Value::Unknown;
        }
        if !kotlin && w.mark(from) == b'(' {
            // `(Foo) a.b()`
            let close = behind(w, from) - 1;
            if let Some(t) = type_at(w, from + 1, self.tongue)
                && t.next == close
                && !ends(close + 1)
                && (is_word(w, close + 1)
                    || w.mark(close + 1) == b'('
                    || matches!(w.text(close + 1), "this" | "new" | "super"))
                && !w.follows_literal(close + 1)
            {
                let Some(last) = self.end_of_chain(close + 1, end) else { return Value::Unknown };
                return if ends(last + 1) { self.typed(from + 1) } else { Value::Unknown };
            }
        }
        let Some(last) = self.end_of_chain(from, end) else { return Value::Unknown };
        let next = last + 1;
        let leaves = |at: usize| matches!(w.text(at), "return" | "throw" | "continue" | "break");
        if ends(next) && !w.follows_literal(next) {
            return self.chained(last).1;
        }
        if w.is(next, "as") && w.kind(next) == Some(Kind::Keyword) {
            // `a as Foo`, `a as? Foo`
            let at = next + 1 + usize::from(w.mark(next + 1) == b'?');
            let is_last = type_at(w, at, self.tongue)
                .is_some_and(|t| ends(t.next) || (kotlin && w.is_pair(t.next, "?:") && leaves(t.next + 2)));
            return if is_last { self.typed(at) } else { Value::Unknown };
        }
        if kotlin && w.is_pair(next, "?:") && leaves(next + 2) {
            return self.chained(last).1;
        }
        Value::Unknown
    }

    /// The last word of the chain of names that starts at a word.
    fn end_of_chain(&self, from: usize, end: usize) -> Option<usize> {
        let w = self.w;
        let mut i = from;
        let is_new = w.is(i, "new");
        if is_new {
            i = type_at(w, i + 1, self.tongue).filter(|t| !t.path.is_empty())?.next;
            if w.mark(i) == b'{' {
                // `new Foo[] { }`
                return Some(behind(w, i) - 1);
            }
            if !matches!(w.mark(i), b'(' | b'[') {
                return if w.mark(i - 1) == b']' { Some(i - 1) } else { None };
            }
            let next = behind(w, i);
            // A class of its own, which has no name.
            if w.mark(next) == b'{' && w.mark(i) == b'(' {
                return None;
            }
            i = next;
        } else if w.mark(i) == b'(' {
            i = behind(w, i);
        } else if is_word(w, i) || matches!(w.text(i), "this" | "super" | "it" | "field") {
            i += 1;
        } else {
            return None;
        }
        while i < end.min(w.len()) && self.finder.work.spend(1) {
            let is_near = !w.is_first(i);
            match w.mark(i) {
                b'(' if is_near => i = behind(w, i),
                b'[' if is_near => i = behind(w, i),
                b'{' if is_near && self.tongue != Tongue::Java => i = behind(w, i),
                b'!' if self.tongue == Tongue::Kotlin && w.is_pair(i, "!!") => i += 2,
                b'?' if w.is_pair(i, "?.") && w.kind(i + 2).is_some() => i += 3,
                b'.' if w.is_pair(i, "..") || w.follows_literal(i) => return None,
                b'.' if w.mark(i + 1) == b'<' => i = behind_angles(w, i + 1)? + 1,
                b'.' => i += 2,
                b':' if w.is_pair(i, "::") => return None,
                b'<' if self.tongue == Tongue::Kotlin || is_new => match behind_angles(w, i) {
                    Some(next) if matches!(w.mark(next), b'(' | b'{') => i = next,
                    _ => break,
                },
                _ => break,
            }
        }
        Some(i.min(w.len()) - 1)
    }

    fn source(&self, source: Source) -> Value {
        match source {
            Source::Written(at) => self.typed(at),
            Source::Array(at) => Value::List(Box::new(self.typed(at))),
            Source::Value(at) => self.value(at, usize::MAX),
            Source::Unknown | Source::Unsure => Value::Unknown,
        }
    }

    /// What a lambda or a function that extends a type may be asked for without a dot. Nothing when it is no more than
    /// what is around it.
    fn receiver(&self, implicit: Implicit) -> Option<Value> {
        let w = self.w;
        let open = match implicit {
            Implicit::Extension(at) => {
                // The path goes on with the name of the function.
                let t = type_at(w, at, self.tongue)?;
                let path = if matches!(w.mark(t.next), b'.' | b'?') { &t.path[..] } else { t.path.rsplit_once('.')?.0 };
                return Some(self.of(self.named(at, path), self.finder.own, path, 0));
            }
            Implicit::Lambda(open) => open,
            Implicit::Context => return Some(Value::Unknown),
        };
        let known = self.receivers.borrow().0.get(&(open as u64, 0)).copied();
        if let Some(known) = known {
            return self.receivers.borrow().1[known as usize].clone();
        }
        let mut found = self.nested(|| self.receiver_of(open)).unwrap_or(Some(Value::Unknown));
        if let (Some(Value::Type(ty)), Tongue::Kotlin) = (&found, self.tongue) {
            // `with(Foo) { }` gives the object, or the companion of the class.
            let is_object = self.finder.type_of(*ty).kind == TypeKind::Object;
            let own = if is_object { Some(*ty) } else { self.finder.companion(*ty) };
            found = Some(own.map_or(Value::Unknown, Value::Of));
        }
        let mut receivers = self.receivers.borrow_mut();
        let own = receivers.1.len() as u32;
        receivers.0.insert((open as u64, 0), own);
        receivers.1.push(found.clone());
        found
    }

    fn receiver_of(&self, open: usize) -> Option<Value> {
        let (w, unknown) = (self.w, Some(Value::Unknown));
        let mut name = open.checked_sub(1)?;
        let mut last = behind(w, open) - 1;
        let mut brackets = None;
        if matches!(w.mark(name), b'(' | b',' | b'=') {
            // `size({ })`, `size(a, { })`, `size(a = { })`
            let around = self.scopes.bracket_around(open).filter(|&at| w.mark(at) == b'(');
            (name, brackets) = (around.and_then(|at| at.checked_sub(1)).unwrap_or(name), around);
            last = around.map_or(last, |at| behind(w, at) - 1);
        } else if w.mark(name) == b')' {
            brackets = w.partner(name).filter(|&start| start < name);
            name = brackets?.checked_sub(1)?;
        }
        if w.mark(name) == b'>' && !w.is_pair(name.saturating_sub(1), "->") {
            name = before_angles(w, name)?.checked_sub(1)?;
        }
        if !is_word(w, name) {
            return unknown;
        }
        let before = name.checked_sub(1).filter(|&before| w.mark(before) == b'.');
        // The project may have a function of this name whose lambda knows members of something else.
        let is_own = self.finder.files_with(SCOPED, self.finder.id(bare(w.text(name)))).next().is_some();
        match w.text(name) {
            "apply" | "run" | "with" | "tap" if is_own => unknown,
            "apply" | "run" | "with" | "tap" => match (before, brackets) {
                (Some(before), _) => {
                    if w.follows_literal(before) {
                        return Some(Value::Outside("String".to_owned(), false));
                    }
                    let end = before.checked_sub(1)?;
                    let end = if w.mark(end) == b'?' { end.checked_sub(1)? } else { end };
                    Some(self.chained(end).1)
                }
                (None, Some(open)) if w.is(name, "with") => Some(self.value(open + 1, w.partner(open)?)),
                (None, None) if w.is(name, "run") => None,
                _ => unknown,
            },
            word if is_plain(word) && !is_own => None,
            // In Groovy what is around a closure comes first, unless it is made to be otherwise.
            _ if self.tongue == Tongue::Groovy && !is_own => None,
            _ => {
                let finder = &self.finder;
                let is_plain = match self.chained(last).0 {
                    Meaning::Known(places, _) => places.iter().all(|place| match *place {
                        Place::Member(ty, member) => {
                            let record = finder.record(ty.file);
                            let member = record.member(member);
                            record.tongue() == Tongue::Java
                                || (member.kind == MemberKind::Method && !member.has_receiver)
                        }
                        Place::Type(ty) => {
                            finder.record(ty.file).tongue() == Tongue::Java
                                || finder.type_of(ty).kind == TypeKind::Interface
                        }
                        Place::Local(_) => false,
                    }),
                    Meaning::Outside => match before.and_then(|dot| dot.checked_sub(1)) {
                        Some(end) => {
                            let end = if w.mark(end) == b'?' { end.saturating_sub(1) } else { end };
                            matches!(self.chained(end).1, Value::Outside(_, true))
                        }
                        None => finder.is_java(finder.own, w.text(name)),
                    },
                    Meaning::Unknown => false,
                };
                if is_plain { None } else { unknown }
            }
        }
    }

    /// `this`, or `super` when `is_above`.
    fn this(&self, at: usize, is_above: bool) -> Value {
        let mut implicit = Vec::new();
        self.scopes.find("", at, &mut implicit);
        if self.tongue == Tongue::Kotlin && !is_above {
            for implicit in implicit.into_iter().filter(|implicit| *implicit != Implicit::Context) {
                if let Some(value) = self.receiver(implicit) {
                    return if let Value::Type(ty) = value { Value::Of(ty) } else { value };
                }
            }
        }
        match self.type_around(at) {
            0 => Value::Unknown,
            around if is_above => Value::Above(self.own(around - 1)),
            around => Value::Of(self.own(around - 1)),
        }
    }

    /// What a name without anything before it means.
    fn plain(&self, link: &Link) -> Found {
        let (w, at) = (self.w, link.word);
        let name = bare(w.text(at));
        match name {
            "this" if link.is_called => return UNKNOWN,
            "this" | "super" if w.kind(at + 1) == Some(Kind::Annotation) && w.touch(at) => {
                // `this@Foo`
                let label = w.text(at + 1).trim_start_matches('@');
                let mut around = self.type_around(at);
                let record = self.finder.record(self.finder.own);
                while around != 0 && self.finder.work.spend(1) {
                    let t = record.type_at(around - 1);
                    if self.finder.text(t.name) == label {
                        let own = self.own(around - 1);
                        return (Meaning::Unknown, if name == "this" { Value::Of(own) } else { Value::Above(own) });
                    }
                    around = t.outer;
                }
                return UNKNOWN;
            }
            "this" => return (Meaning::Unknown, self.this(at, false)),
            "super" => return (Meaning::Unknown, self.this(at, true)),
            "class" | "field" if w.kind(at) == Some(Kind::Keyword) => return UNKNOWN,
            _ => {}
        }
        self.unqualified(name, at, self.want(link))
    }

    fn local(&self, local: Local) -> Found {
        // `a { b { it } }`: only the types of `a` and `b` tell whose it is.
        let is_another = || {
            let is_it = self.tongue == Tongue::Kotlin && self.w.mark(local.word) == b'{';
            is_it && self.scopes.find("it", local.word, &mut Vec::new()).is_some()
        };
        if local.source == Source::Unsure || is_another() {
            return UNKNOWN;
        }
        let value = if self.is_set_again(local) { Value::Unknown } else { self.source(local.source) };
        (Meaning::Known(vec![self.place(local)], true), value)
    }

    /// Whether a variable of Groovy without a type may hold something else than at first.
    fn is_set_again(&self, local: Local) -> bool {
        let w = self.w;
        if self.tongue != Tongue::Groovy || !matches!(local.source, Source::Value(_)) {
            return false;
        }
        let name = w.text(local.word);
        let end = self.scopes.bracket_around(local.word).map_or(w.len(), |open| behind(w, open));
        let is_it = |at: usize| w.mark(at + 1) == b'=' && w.is(at, name) && !w.is_pair(at + 1, "==");
        (local.word + 1..end).take_while(|_| self.finder.work.look(1)).any(is_it) || self.finder.work.is_done()
    }

    /// What a class of Kotlin declares in its head is a member as well.
    fn place(&self, local: Local) -> Place {
        self.declared(self.w.start(local.word)).unwrap_or(Place::Local(local))
    }

    fn unqualified(&self, name: &str, at: usize, want: Want) -> Found {
        let finder = &self.finder;
        let kotlin = self.tongue == Tongue::Kotlin;
        let is_call = matches!(want, Want::Call(_));
        let mut from = at;
        // Whether something that is not known may have the name before what is found, whether something is not in the
        // project, and whether the project may have the name there all the same.
        let (mut is_unsure, mut is_open, mut is_hidden) = (false, false, false);
        // In Kotlin a call goes to the nearest function that takes the arguments, and their types are not known here.
        let mut found: Vec<(Ty, usize)> = Vec::new();
        // What a function that extends a type may be called for without a dot.
        let mut receivers = Vec::new();
        let mut value = None;
        // Whether what is around has no object that is known here.
        let mut is_apart = self.scopes.head_around(at).is_some_and(|body| kotlin && self.is_apart(body));
        // What the head of a class of Kotlin says goes by its companion as well.
        if kotlin
            && let Some(own) = self.headed(at)
            && self.scopes.find(name, at, &mut Vec::new()).is_none()
            && let Some(hit) = self.in_companion(self.own(own - 1), name, want)
        {
            return self.hit(&hit);
        }
        loop {
            if !finder.work.spend(1) {
                return UNKNOWN;
            }
            let mut implicit = Vec::new();
            if let Some(local) = self.scopes.find(name, from, &mut implicit)
                && (!is_call || self.tongue != Tongue::Java)
            {
                if !is_call || local.kind == SymbolKind::Function {
                    let is_first = found.is_empty() && value.is_none() && !is_unsure;
                    return if is_first { self.local(local) } else { UNKNOWN };
                }
                // A value that may be a function. One further away is meant when it does not take the arguments.
                value = value.or(Some(local));
                implicit.clear();
                self.scopes.find("", from, &mut implicit);
            }
            for receiver in implicit.into_iter().filter_map(|implicit| self.receiver(implicit)) {
                match receiver {
                    Value::Of(ty) => {
                        let line = finder.line(ty);
                        match finder.members(ty, name, want, false) {
                            Some(hit) if hit.fits && is_call && kotlin => self.collect(&mut found, hit.members),
                            Some(hit) if hit.fits => return if is_unsure { UNKNOWN } else { self.hit(&hit) },
                            Some(_) => (is_unsure, is_hidden) = (true, true),
                            None => is_unsure |= finder.may_inherit(&line, name, want),
                        }
                        is_hidden |= !line.is_known;
                    }
                    Value::Outside(..) => is_unsure = true,
                    _ => (is_unsure, is_hidden) = (true, true),
                }
                receivers.push(receiver);
            }
            let body = self.scopes.body_around(from);
            if body == NONE {
                break;
            }
            let ty = self.own(self.scopes.bodies[body].owner);
            let line = finder.line(ty);
            let mut hit = finder.members(ty, name, want, false);
            if !kotlin {
                hit = finder.with_companions(ty, name, want, hit);
            }
            let is_seen = !is_apart || self.is_object(ty);
            if !is_seen {
                hit = hit.filter(|hit| hit.members.iter().all(|&own| self.is_static(own)));
            }
            if kotlin && hit.as_ref().is_none_or(|hit| !hit.fits) {
                hit = self.in_companion(ty, name, want).or(hit);
            }
            if let Some(hit) = hit {
                if is_unsure || self.is_local(name, body) || (!hit.fits && (line.is_open || !line.is_known)) {
                    return UNKNOWN;
                }
                if !(is_call && kotlin) {
                    return if value.is_some() { UNKNOWN } else { self.hit(&hit) };
                }
                if hit.fits {
                    self.collect(&mut found, hit.members);
                } else {
                    is_hidden = true;
                }
            }
            if is_seen {
                receivers.push(Value::Of(ty));
            }
            is_apart |= kotlin && self.is_apart(body);
            is_open |= line.is_open;
            let has_context = kotlin && has_context(self.w, self.scopes.bodies[body].head);
            is_unsure |= has_context;
            is_hidden |= !line.is_known || has_context;
            // A class may inherit the name from one that is not here.
            is_unsure |= finder.may_inherit(&line, name, want);
            let is_common =
                if kotlin { matches!(name, "equals" | "hashCode" | "toString") } else { has_every_object(name) };
            if is_call && found.is_empty() && value.is_none() && is_common && !is_hidden {
                return (Meaning::Outside, Value::Unknown);
            }
            from = self.scopes.bodies[body].head;
        }
        let Far { found: outside, is_surely, is_absent } = self.outside(name, at, want, &receivers, found);
        if let Some(local) = value {
            return if matches!(outside.0, Meaning::Known(..)) {
                UNKNOWN
            } else {
                (self.local(local).0, Value::Unknown)
            };
        }
        let is_type = name.contains(char::is_lowercase)
            && matches!(outside.0, Meaning::Known(ref places, _) if places.iter().all(|p| matches!(p, Place::Type(_))));
        match outside.0 {
            Meaning::Known(..) if is_unsure && !is_type && !(is_surely && self.is_imported(name)) => UNKNOWN,
            Meaning::Unknown if is_absent && is_open && !is_hidden => (Meaning::Outside, Value::Unknown),
            // What is not known around it may have the name.
            Meaning::Outside if is_hidden => (Meaning::Unknown, outside.1),
            _ => outside,
        }
    }

    /// Adds functions that are further away than those that are there, but for those with the same parameters.
    fn collect(&self, found: &mut Vec<(Ty, usize)>, more: Vec<(Ty, usize)>) {
        let member =
            |(ty, at): (Ty, usize)| (self.finder.record(ty.file).tongue(), self.finder.record(ty.file).member(at));
        let known = found.len();
        for own in more {
            let other = member(own);
            let is_hidden = |&near: &(Ty, usize)| {
                let near = member(near);
                !self.finder.work.spend(1)
                    || (near.1.receiver.is_none()
                        && other.1.receiver.is_none()
                        && is_same((near.0, &near.1), (other.0, &other.1)) == Some(true))
            };
            if !found[..known].iter().any(is_hidden) {
                found.push(own);
            }
        }
    }

    /// Whether a type of Kotlin does not know the object of the type around it.
    fn is_apart(&self, body: usize) -> bool {
        let own = self.finder.record(self.finder.own).type_at(self.scopes.bodies[body].owner);
        !own.is_local && !self.scopes.is_inner(body)
    }

    /// Whether there is only one object of a type.
    fn is_object(&self, ty: Ty) -> bool {
        matches!(self.finder.type_of(ty).kind, TypeKind::Object | TypeKind::Companion)
    }

    /// Whether a member belongs to no object.
    fn is_static(&self, (ty, at): (Ty, usize)) -> bool {
        let member = self.finder.record(ty.file).member(at);
        member.is_static || member.kind == MemberKind::Constant
    }

    /// Whether the functions around a type of Kotlin declare the name. That may come before a member of the type.
    fn is_local(&self, name: &str, mut body: usize) -> bool {
        while self.tongue == Tongue::Kotlin && body != NONE && self.finder.work.spend(1) {
            let own = &self.scopes.bodies[body];
            if !self.finder.record(self.finder.own).type_at(own.owner).is_local {
                return false;
            }
            if self.scopes.find(name, own.head, &mut Vec::new()).is_some() {
                return true;
            }
            body = self.scopes.parents[body];
        }
        false
    }

    /// A member of the companion of a type or of one it inherits from.
    fn in_companion(&self, ty: Ty, name: &str, want: Want) -> Option<Hit> {
        let mut companions = self.finder.companions(ty).into_iter();
        companions.find_map(|ty| self.finder.members(ty, name, want, false).filter(|hit| hit.fits))
    }

    fn is_imported(&self, name: &str) -> bool {
        let id = self.finder.id(name);
        id != 0 && self.finder.imports_as(self.finder.own, id).next().is_some()
    }

    /// What a name means that nothing around it declares, or that is one of the functions `found` there.
    fn outside(&self, name: &str, at: usize, want: Want, receivers: &[Value], mut found: Vec<(Ty, usize)>) -> Far {
        let finder = &self.finder;
        let (id, is_call) = (finder.id(name), matches!(want, Want::Call(_)));
        let (kotlin, count) = (self.tongue == Tongue::Kotlin, if let Want::Call(count) = want { count } else { None });
        let unknown = Far { found: UNKNOWN, is_surely: false, is_absent: false };
        let far = |found: Found, is_surely: bool| Far { found, is_surely, is_absent: false };
        if kotlin {
            let by_name = finder
                .imports_as(finder.own, id)
                .any(|import| id != 0 && finder.files_with(import.path, import.name).next().is_none());
            for (number, tier) in self.outside_of_types(id, at).into_iter().enumerate() {
                let mut fits = Vec::new();
                for place in tier.into_iter().filter(|&place| self.takes(place, want)) {
                    if finder.record(place.0.file).member(place.1).receiver.is_none() {
                        fits.push(place);
                        continue;
                    }
                    // One that extends a type is called for what is around it.
                    let mut known = receivers.iter().map(|receiver| self.extends(place, receiver));
                    match known.try_fold(false, |is_it, one| one.map(|one| is_it || one)) {
                        Some(true) => fits.push(place),
                        Some(false) => {}
                        None => return unknown,
                    }
                }
                // What is imported by its name comes first, and may be of a library.
                if !fits.is_empty() && by_name && number > 0 && !matches!(self.named(at, name), Named::Type(_)) {
                    return unknown;
                }
                if is_call {
                    self.collect(&mut found, fits);
                } else if !fits.is_empty() {
                    return far(self.hit(&Hit { members: fits, fits: true }), true);
                }
            }
            if !found.is_empty() {
                let mut hit = self.hit(&Hit { members: found, fits: true });
                if let (Named::Type(ty), Meaning::Known(places, _)) = (self.spelled(at, name), &mut hit.0)
                    && let Meaning::Known(more, _) = self.made(ty, count)
                {
                    // A type of this name may be made as well.
                    places.extend(more);
                    hit.1 = Value::Unknown;
                }
                return far(hit, true);
            }
        } else {
            // `import static a.Foo.size;`
            let mut is_open = false;
            let is_type = !is_call && matches!(self.named(at, name), Named::Type(_));
            for by_name in [true, false] {
                let (mut hits, mut is_foreign, mut is_missing) = (Vec::new(), false, false);
                let mut holders = Vec::new();
                let asked = if by_name { id } else { 0 };
                let is_it = |i: &Import| i.is_static && (id != 0 || !by_name);
                for import in finder.imports_as(finder.own, asked).filter(is_it) {
                    let holder = match finder.holder(&import, finder.own) {
                        Named::Type(holder) => holder,
                        Named::Outside if !finder.may_be_missing(import.path) => {
                            is_foreign = true;
                            continue;
                        }
                        _ => {
                            is_missing = true;
                            continue;
                        }
                    };
                    let name = if by_name { finder.text(import.name) } else { name };
                    let line = finder.line(holder);
                    match finder.static_members(holder, name, want) {
                        Some(hit) if hit.fits => self.collect(&mut hits, hit.members),
                        Some(_) if line.is_open || !line.is_known => return unknown,
                        _ => holders.push(holder),
                    }
                }
                if is_missing {
                    self.gap();
                    return unknown;
                }
                if !hits.is_empty() {
                    // Of two functions, the one is meant that fits better, and a companion may have one for Kotlin alone.
                    let is_apart = |own: &(Ty, usize)| finder.type_of(own.0).kind == TypeKind::Companion;
                    let is_first = !hits.iter().any(is_apart) && (!is_call || (!by_name && count == Some(0)));
                    let is_known = (!is_foreign || is_first) && !(is_type && self.may_be_type(at));
                    return if is_known { far(self.hit(&Hit { members: hits, fits: true }), by_name) } else { unknown };
                }
                if !is_type && holders.iter().any(|&ty| by_name || !finder.line(ty).is_known) {
                    return unknown;
                }
                if by_name && is_foreign {
                    return if is_type { unknown } else { far((Meaning::Outside, Value::Unknown), true) };
                }
                is_open |= is_foreign;
            }
            if is_type && self.tongue == Tongue::Java && !self.may_be_type(at) {
                return unknown;
            }
            if is_open && !is_type && (is_call || name.chars().all(|c| !c.is_lowercase())) {
                return far((Meaning::Outside, Value::Unknown), false);
            }
        }
        if is_call && !kotlin {
            return Far { is_absent: true, ..unknown };
        }
        let mut is_absent = false;
        let spelled = self.spelled(at, name);
        let found = match spelled {
            Named::Type(ty) if is_call => (self.made(ty, count), self.built(finder.real(spelled), finder.own, name)),
            Named::Type(ty) => self.typed_found(ty),
            Named::Outside | Named::Missing if name.starts_with(char::is_uppercase) => {
                let value = if is_call { Value::Unknown } else { self.of(spelled, finder.own, name, 0) };
                (Meaning::Outside, value)
            }
            Named::Outside | Named::Missing => {
                let is_there = id != 0 && self.is_imported(name);
                is_absent = !is_there;
                let value = if self.is_package(name) { Value::Path(name.to_owned()) } else { Value::Unknown };
                (if is_there { Meaning::Outside } else { Meaning::Unknown }, value)
            }
            Named::Unknown => match self.generic(at, name) {
                Some(own) if !is_call => (Meaning::Known(vec![own], true), Value::Unknown),
                _ => UNKNOWN,
            },
        };
        Far { found, is_surely: true, is_absent }
    }

    /// Whether the name at a word may be that of a type, by what stands behind it.
    fn may_be_type(&self, at: usize) -> bool {
        let next = self.w.mark(at + 1);
        matches!(next, b'.' | b'[' | b'<') || self.w.is_pair(at + 1, "::")
    }

    /// What the name at a place means, when looking for that does not take too long.
    pub(super) fn meaning_of(&self, name: Range<usize>) -> Meaning {
        let found = match self.w.position(name.start) {
            Some(word) => self.meaning(word),
            None => {
                let behind = self.w.at(name.start);
                let annotation = behind
                    .checked_sub(1)
                    .filter(|&word| self.w.kind(word) == Some(Kind::Annotation) && self.w.end(word) >= name.end);
                // In a string it is not among the words: `"$name"`. Groovy goes on with members: `"$foo.name"`.
                let in_text = || {
                    if self.w.slice(0..name.start).ends_with('.') {
                        return Meaning::Unknown;
                    }
                    self.scopes.behind_text.set(behind);
                    let found = self.unqualified(bare(self.w.slice(name.clone())), behind, Want::Value).0;
                    self.scopes.behind_text.set(usize::MAX);
                    found
                };
                annotation.map_or_else(in_text, |word| self.meaning(word))
            }
        };
        match found {
            _ if self.finder.work.is_done() => Meaning::Unknown,
            Meaning::Known(places, true)
                if self.is_dynamic(&places, name.start) || !places.iter().all(|place| self.goes_by(place, &name)) =>
            {
                Meaning::Known(places, false)
            }
            Meaning::Outside if self.is_groovy() && self.w.slice(name).starts_with(char::is_lowercase) => {
                Meaning::Unknown
            }
            found => found,
        }
    }

    /// Whether the uses of a declaration have a place among them when it means the declaration.
    fn goes_by(&self, place: &Place, name: &Range<usize>) -> bool {
        let (ty, member) = match *place {
            Place::Type(ty) => (ty, None),
            Place::Member(ty, member) => (ty, Some(member)),
            Place::Local(_) => return true,
        };
        if !self.finder.work.spend(6) {
            return false;
        }
        let (record, t) = (self.finder.record(ty.file), self.finder.type_of(ty));
        let start = member.map_or(t.start, |member| record.start_of(member));
        let member = member.map(|member| record.member(member));
        let own = self.finder.text(member.map_or(t.name, |member| member.name));
        let text = bare(self.w.slice(name.clone()));
        text == own
            || (ty.file, start) == (self.finder.own, name.start)
            || names_in(Some(self.tongue), record.tongue(), member.as_ref(), all_names(&record, own, member.as_ref()))
                .iter()
                .any(|own| own == text)
    }

    /// Whether only the running code decides if a name means these: any member in a file of Groovy.
    fn is_dynamic(&self, places: &[Place], start: usize) -> bool {
        let is_member = |place: &Place| match *place {
            Place::Member(ty, at) => self.finder.record(ty.file).member(at).kind != MemberKind::Constructor,
            _ => false,
        };
        self.is_groovy() && places.iter().any(is_member) && !self.is_declared(start)
    }

    pub(super) fn is_groovy(&self) -> bool {
        self.tongue == Tongue::Groovy
    }

    /// Whether the file declares what starts at an offset.
    pub(super) fn is_declared(&self, start: usize) -> bool {
        self.declared(start).is_some()
    }

    /// What the name at a word means.
    pub(super) fn meaning(&self, at: usize) -> Meaning {
        let (w, finder) = (self.w, &self.finder);
        if let Some(own) = self.declared_at(at) {
            return own;
        }
        if let Some(found) = self.in_import(at) {
            return found;
        }
        let (before, next) = (at.wrapping_sub(1), at + 1);
        if w.kind(at) == Some(Kind::Annotation) {
            if self.tongue == Tongue::Groovy && w.mark(before) == b'.' {
                // `a.@size`
                return Meaning::Unknown;
            }
            // `this@Foo` names the type, `return@size` a function.
            let is_type = !self.is_behind_word(at) || matches!(w.text(before), "this" | "super");
            return match self.annotation(at) {
                found @ Meaning::Known(..) if is_type => found,
                Meaning::Outside if !self.is_behind_word(at) => Meaning::Outside,
                _ => Meaning::Unknown,
            };
        }
        if self.is_label(at) {
            return Meaning::Unknown;
        }
        let is_in_list = at > 0 && matches!(w.mark(before), b'(' | b',' | b'[');
        let is_named = match self.tongue {
            // `size(first = 1)`, `size(first: 1)`
            Tongue::Kotlin => w.mark(next) == b'=' && !w.is_pair(next, "=="),
            Tongue::Groovy => w.mark(next) == b':' && !w.is_pair(next, "::"),
            Tongue::Java => false,
        };
        if is_in_list && is_named {
            return Meaning::Unknown;
        }
        if w.mark(next) == b'='
            && !w.is_pair(next, "==")
            && is_in_list
            && let Some(path) = self.scopes.before_brackets(at).and_then(|name| self.annotation_path(name))
        {
            // `@Size(least = 1)`
            let Named::Type(ty) = self.named(at, &path) else { return Meaning::Unknown };
            let hit = self.finder.members(ty, w.text(at), Want::Call(None), false);
            return hit.map_or(Meaning::Unknown, |hit| self.hit(&hit).0);
        }
        if self.tongue == Tongue::Java
            && let Some(found) = self.in_case(at)
        {
            return found;
        }
        if self.tongue == Tongue::Kotlin && self.is_infix(at) {
            return Meaning::Unknown;
        }
        let mut first = path_start(w, at);
        if self.annotation_path(at).is_some() {
            return self.annotation(at);
        }
        let mut path = self.path(first, at);
        while self.tongue != Tongue::Kotlin && first > 1 && w.mark(first - 1) == b'.' && w.mark(first - 2) == b'>' {
            // `Outer<A>.Inner a`
            let Some(name) = before_angles(w, first - 2).and_then(|open| open.checked_sub(1)) else { break };
            let start = path_start(w, name);
            (first, path) = (start, format!("{}.{path}", self.path(start, name)));
        }
        let makes_record = || {
            // `Foo { }` in the record `Foo`
            let around = self.type_around(at).checked_sub(1).map(|own| finder.record(finder.own).type_at(own));
            around.is_some_and(|t| t.kind == TypeKind::Record && t.name == finder.id(&path))
        };
        if self.is_type(first, at) || (self.tongue == Tongue::Java && w.mark(next) == b'{' && makes_record()) {
            return self.type_meaning(first, &path);
        }
        if self.tongue == Tongue::Kotlin && w.mark(next) == b':' && !w.is_pair(next, "::") && !w.follows_literal(next) {
            // It declares something: `(size: Int) -> Unit`.
            return Meaning::Unknown;
        }
        // The chain goes up to here, with the brackets behind it.
        let mut last = at;
        let mut open = next;
        // `forEach here@{ }`
        let lambda = |at: usize| if !w.is_first(at) && self.is_label(at) { at + 2 } else { at };
        if w.mark(open) == b'<' && !w.follows_literal(open) {
            let is_called =
                |&end: &usize| w.mark(end) == b'(' || (w.mark(lambda(end)) == b'{' && self.tongue != Tongue::Java);
            open = behind_angles(w, open).filter(is_called).unwrap_or(open);
        }
        let is_near = !w.is_first(open) || self.tongue == Tongue::Java;
        if w.mark(open) == b'(' && is_near && w.partner(open).is_some() {
            open = behind(w, open);
            last = open - 1;
        }
        let open = lambda(open);
        if self.tongue != Tongue::Java
            && w.mark(open) == b'{'
            && !w.is_first(open)
            && w.partner(open).is_some()
            && !self.is_head(first)
        {
            last = behind(w, open) - 1;
        }
        self.chained(last).0
    }

    /// What the name of an annotation means that ends at a word. No type parameter is one.
    fn annotation(&self, at: usize) -> Meaning {
        let path = self.annotation_path(at).unwrap_or_default();
        match self.type_meaning(at, &path) {
            Meaning::Known(places, _) if !places.iter().all(|place| matches!(place, Place::Type(_))) => {
                Meaning::Unknown
            }
            found => found,
        }
    }

    /// The name of an annotation up to a word that is a part of it: `@Foo`, `@Foo.Bar`, `@field:Foo`.
    fn annotation_path(&self, at: usize) -> Option<String> {
        let w = self.w;
        let is_mark = |at: usize| w.kind(at) == Some(Kind::Annotation);
        if is_mark(at) {
            return Some(w.text(at).trim_start_matches('@').to_owned());
        }
        let first = path_start(w, at);
        let mark = first.checked_sub(2).filter(|&mark| is_mark(mark))?;
        let path = self.path(first, at);
        match w.mark(first - 1) {
            b'.' if !self.is_behind_word(mark) => Some(format!("{}.{path}", w.text(mark).trim_start_matches('@'))),
            b':' if self.tongue == Tongue::Kotlin && w.touch(mark) => Some(path),
            _ => None,
        }
    }

    /// Whether what looks like an annotation is none, as in `this@Foo.size` and in `a.@size.b` of Groovy.
    fn is_behind_word(&self, mark: usize) -> bool {
        let is_sign = |at| matches!(self.w.mark(at), b'(' | b',' | b'[' | b'{' | b'}' | b';' | b')' | b'<');
        mark > 0 && self.w.touch(mark - 1) && !is_sign(mark - 1)
    }

    /// Whether one of the type whose name is at a word is made there.
    pub(super) fn is_made(&self, at: usize) -> bool {
        let w = self.w;
        let next = if w.mark(at + 1) == b'<' { behind_angles(w, at + 1).unwrap_or(at + 1) } else { at + 1 };
        self.new_before(at).is_some() || (self.tongue == Tongue::Kotlin && w.mark(next) == b'(')
    }

    /// The names from one word to another, with the dots between them.
    fn path(&self, first: usize, last: usize) -> String {
        (first..=last).map(|at| bare(self.w.text(at))).collect()
    }

    /// Whether a word is a label: `outer: while (a) { break outer; }`, `outer@ for`.
    fn is_label(&self, at: usize) -> bool {
        let (w, next) = (self.w, at + 1);
        if self.tongue == Tongue::Kotlin {
            return w.touch(at) && w.is(next, "@");
        }
        let before = if at == 0 { "" } else { w.text(at - 1) };
        matches!(before, "break" | "continue")
            || (w.mark(next) == b':'
                && !w.is_pair(next, "::")
                && (matches!(before, "" | ";" | "{" | "}" | ")" | "else" | "do") || (before == ":" && w.is_first(at))))
    }

    /// What a name means that is all there is of the label of a `switch`: `case RED ->`.
    fn in_case(&self, at: usize) -> Option<Meaning> {
        let (w, next) = (self.w, at + 1);
        let ends = matches!(w.mark(next), b':' | b',') || w.is_pair(next, "->");
        let mut first = at;
        while first > 1 && w.mark(first - 1) == b',' && is_word(w, first - 2) && self.finder.work.spend(1) {
            first -= 2;
        }
        if !ends || first == 0 || !w.is(first - 1, "case") {
            return None;
        }
        let head = self.scopes.bracket_around(at)?.checked_sub(1).filter(|&close| w.mark(close) == b')')?;
        let open = w.partner(head).filter(|&open| open > 0 && w.is(open - 1, "switch"))?;
        match self.value(open + 1, head) {
            Value::Of(ty) if self.finder.type_of(ty).kind == TypeKind::Enum => {
                let name = self.finder.id(w.text(at));
                let mut own = Vec::new();
                for ty in self.finder.twins(ty) {
                    let record = self.finder.record(ty.file);
                    let named = record.named(ty.at, name).filter(|_| name != 0);
                    let constants = named.filter(|&at| record.member(at).kind == MemberKind::Constant);
                    own.extend(constants.map(|at| Place::Member(ty, at)));
                }
                Some(if own.is_empty() { Meaning::Unknown } else { Meaning::Known(own, true) })
            }
            // Those of numbers and texts are values as everywhere, and an enum that is not here has its own.
            Value::Outside(name, _) => match &name[..] {
                "int" | "char" | "byte" | "short" | "Integer" | "Character" | "Byte" | "Short" | "String" => None,
                _ => Some(Meaning::Outside),
            },
            Value::Of(_) => None,
            _ => Some(Meaning::Unknown),
        }
    }

    /// Whether a name of Kotlin stands between two values: `a to b`.
    fn is_infix(&self, at: usize) -> bool {
        let w = self.w;
        let starts = |at: usize| {
            is_word(w, at)
                || w.follows_literal(at)
                || w.mark(at) == b'('
                || matches!(w.text(at), "this" | "object" | "if")
        };
        let is_last = w.is_first(at + 1) && !w.follows_literal(at + 1);
        if at == 0 || w.is_first(at) || is_last || !starts(at + 1) || w.touch(at) && w.mark(at + 1) == b'(' {
            return false;
        }
        // Each second word that stands right behind a value.
        let (mut is_infix, mut i) = (false, at);
        for _ in 0..MAX_LIST {
            if w.is_first(i) || i == 0 {
                break;
            }
            if w.follows_literal(i) {
                return !is_infix;
            }
            let mut end = i - 1;
            loop {
                match w.mark(end) {
                    b')' | b']' | b'}' => {
                        let Some(open) = w.partner(end).filter(|&open| open < end && open > 0) else { return is_infix };
                        if matches!(w.text(open - 1), "if" | "while" | "for" | "when" | "catch") {
                            return is_infix;
                        }
                        if w.is_first(open) || !(is_word(w, open - 1) || matches!(w.mark(open - 1), b')' | b']' | b'}'))
                        {
                            return !is_infix;
                        }
                        end = open - 1;
                    }
                    b'!' if end > 1 && w.is_pair(end - 1, "!!") => end -= 2,
                    _ => break,
                }
            }
            if !is_word(w, end) && !matches!(w.text(end), "this" | "it") {
                break;
            }
            is_infix = !is_infix;
            i = path_start(w, end);
        }
        is_infix
    }

    /// Whether the path from `first` on, of which the name at `at` is a part, can be nothing but a type there, or the
    /// package of one.
    fn is_type(&self, first: usize, at: usize) -> bool {
        let (w, before) = (self.w, first.wrapping_sub(1));
        let leads = if first == 0 { "" } else { w.text(before) };
        let is_part = w.mark(at + 1) == b'.' && !w.follows_literal(at + 1);
        if self.tongue == Tongue::Kotlin {
            let is_cast = leads == "?" && first > 1 && w.is(first - 2, "as");
            return matches!(leads, "is" | "as") && w.kind(before) == Some(Kind::Keyword)
                || is_cast
                || self.is_type_mark(before)
                || (matches!(leads, "fun" | "val" | "var") && is_keyword(w, before) && is_part)
                || (leads == "=" && first > 2 && w.is(first - 3, "typealias"))
                || (leads == "," && self.is_listed(first))
                || self.is_in_angles(first);
        }
        let Some(t) = type_at(w, first, self.tongue) else { return false };
        let next = t.next;
        match leads {
            "new" => return is_part,
            "extends" | "implements" | "throws" | "permits" | "instanceof" => return true,
            _ => {}
        }
        let declares = is_word(w, next)
            && !w.follows_literal(next)
            && (self.tongue == Tongue::Java
                || (!w.is_first(next) && matches!(self.declared_at(next), Some(Meaning::Known(..)))));
        let is_value = |at: usize| {
            is_word(w, at)
                || w.follows_literal(at)
                || matches!(w.mark(at), b'(' | b'!' | b'~')
                || matches!(w.text(at), "new" | "this" | "super" | "switch")
        };
        let is_cast = leads == "("
            && w.mark(next) == b')'
            && is_value(next + 1)
            && first > 1
            && !(is_word(w, first - 2)
                || is_annotation(w, first - 2)
                || matches!(w.mark(first - 2), b')' | b']' | b'>'))
            && !matches!(
                w.text(first - 2),
                "if" | "while" | "for" | "switch" | "synchronized" | "catch" | "super" | "this"
            );
        // `Foo.class`, `Outer.this`
        let is_named = w.mark(next) == b'.' && matches!(w.text(next + 1), "class" | "this" | "super");
        let in_catch = || {
            let open = self.scopes.bracket_around(first);
            matches!(leads, "(" | "|" | "final") && open.is_some_and(|open| open > 0 && w.is(open - 1, "catch"))
        };
        declares
            || is_cast
            || is_named
            || (t.arrays > 0 && !w.is(next, "=") && next > at + 1)
            || in_catch()
            || (leads == "," && self.is_listed(first))
            || self.is_in_angles(first)
    }

    /// Whether the type at a word is one of those that something extends, with others before it.
    fn is_listed(&self, first: usize) -> bool {
        let w = self.w;
        let mut i = first;
        for _ in 0..MAX_LIST {
            let Some(before) = i.checked_sub(1) else { return false };
            i = match w.mark(before) {
                b'>' => match before_angles(w, before) {
                    Some(open) => open,
                    None => return false,
                },
                b')' if self.tongue == Tongue::Kotlin => match w.partner(before).filter(|&open| open < before) {
                    Some(open) => open,
                    None => return false,
                },
                b':' => {
                    return self.tongue == Tongue::Kotlin && self.ends_head(before).unwrap_or(false);
                }
                b',' | b'.' => before,
                _ if is_word(w, before) || w.kind(before) == Some(Kind::Annotation) => before,
                _ => return matches!(w.text(before), "extends" | "implements" | "throws" | "permits"),
            };
        }
        false
    }

    /// Whether a colon of Kotlin has a type behind it: `a: Foo`, but `a ?: b` and `Foo::a` have none.
    fn is_type_mark(&self, colon: usize) -> bool {
        let (w, before) = (self.w, colon.wrapping_sub(1));
        w.mark(colon) == b':' && !w.is_pair(before, "::") && !w.is_pair(before, "?:")
    }

    /// Whether the head of a class of Kotlin ends at a colon: `class Foo<T>(a: A) : B, C`.
    fn ends_head(&self, colon: usize) -> Option<bool> {
        let w = self.w;
        let mut at = colon.checked_sub(1)?;
        if w.mark(at) == b')' {
            at = w.partner(at).filter(|&open| open < at)?.checked_sub(1)?;
            while matches!(
                w.text(at),
                "constructor" | "private" | "internal" | "protected" | "public" | "actual" | "expect"
            ) || w.kind(at) == Some(Kind::Annotation)
            {
                at = at.checked_sub(1)?;
            }
        }
        if w.mark(at) == b'>' {
            at = before_angles(w, at)?.checked_sub(1)?;
        }
        let is_named = || {
            let word = at.wrapping_sub(1);
            w.kind(word) == Some(Kind::Keyword) && matches!(w.text(word), "class" | "object" | "interface")
        };
        Some(w.is(at, "object") || is_named())
    }

    /// Whether a word is in angle brackets that hold types.
    fn is_in_angles(&self, at: usize) -> bool {
        let w = self.w;
        let mut i = at;
        for _ in 0..MAX_LIST {
            let Some(before) = i.checked_sub(1) else { return false };
            i = match w.mark(before) {
                b'>' if !w.is_pair(before.wrapping_sub(1), "->") => match before_angles(w, before) {
                    Some(open) => open,
                    None => return false,
                },
                b')' | b']' => match w.partner(before).filter(|&open| open < before) {
                    Some(open) => open,
                    None => return false,
                },
                b'<' => {
                    let Some(end) = behind_angles(w, before).filter(|&end| end > at) else { return false };
                    return self.is_in_angles(before) || self.holds_types(before, end);
                }
                b'(' | b'{' | b'[' | b'}' | b';' | b'=' | b'+' | b'/' | b'!' => return false,
                _ => before,
            };
        }
        false
    }

    /// Whether angle brackets hold types, though `a < b, c > d` looks the same.
    fn holds_types(&self, open: usize, end: usize) -> bool {
        let w = self.w;
        let Some(name) = open.checked_sub(1) else { return false };
        // `<T extends Foo> void`, `this.<Foo>size()`
        if !is_word(w, name) || w.follows_literal(open) {
            return true;
        }
        if matches!(self.declared(w.start(name)), Some(Place::Type(_))) || w.is_pair(end, "::") {
            return true;
        }
        let is_value = is_word(w, end) || w.follows_literal(end) || matches!(w.mark(end), b'(' | b'-' | b'!');
        if self.tongue == Tongue::Kotlin {
            return !is_value || w.mark(end) == b'(';
        }
        let first = path_start(w, name);
        let leads = if first == 0 { "" } else { w.text(first - 1) };
        matches!(
            leads,
            "new" | "extends" | "implements" | "instanceof" | "case" | "final" | "static" | "public" | "private"
        ) || !is_value
            || (is_word(w, end) && matches!(self.declared_at(end), Some(Meaning::Known(..))))
            || (leads == "," && self.is_listed(first))
    }

    /// Whether a brace behind the path that starts at `first` is no lambda for it.
    fn is_head(&self, first: usize) -> bool {
        let w = self.w;
        let before = first.wrapping_sub(1);
        first > 0
            && (matches!(w.text(before), "class" | "object" | "interface" | "extends" | "implements" | "new" | "by")
                || self.is_type_mark(before)
                || (w.mark(before) == b',' && self.scopes.functions.is_empty()))
    }

    /// What the path of a type means that stands at a word.
    fn type_meaning(&self, at: usize, path: &str) -> Meaning {
        match self.spelled(at, path) {
            Named::Type(ty) => {
                // `class A : B(1)` of Kotlin makes one.
                let mut open = path_end(self.w, at, path) + 1;
                if self.tongue != Tongue::Kotlin || self.w.kind(at) == Some(Kind::Annotation) {
                    return self.typed_found(ty).0;
                }
                if self.w.mark(open) == b'<' {
                    open = behind_angles(self.w, open).unwrap_or(open);
                }
                let is_made = self.w.mark(open) == b'(' && !self.w.is_first(open);
                if is_made { self.made(ty, self.count(Some(open), 0)) } else { self.typed_found(ty).0 }
            }
            // The files that are there declare another one.
            Named::Outside | Named::Missing => Meaning::Outside,
            Named::Unknown => self.generic(at, path).map_or(Meaning::Unknown, |own| Meaning::Known(vec![own], true)),
        }
    }

    /// Whether a name is the first one of a package that the file knows of.
    fn is_package(&self, name: &str) -> bool {
        let record = self.finder.record(self.finder.own);
        let paths = record.imports().map(|import| import.path).chain([record.package()]);
        matches!(name, "java" | "javax" | "kotlin" | "groovy" | "com" | "org" | "net")
            || paths.into_iter().any(|path| self.finder.text(path).split('.').next() == Some(name))
    }

    /// The declaration whose own name stands at a word.
    fn declared_at(&self, at: usize) -> Option<Meaning> {
        let w = self.w;
        if let Some(own) = self.declared(w.start(at)) {
            return Some(Meaning::Known(vec![own], true));
        }
        // `Foo... size` declares it.
        if !is_word(w, at) || (at > 1 && w.mark(at - 1) == b'.' && !w.is_pair(at - 2, "..")) {
            return None;
        }
        self.scopes.declared_at(at).map(|local| self.local(local).0)
    }

    /// What a name in an `import` or in the line of the package leads to.
    fn in_import(&self, at: usize) -> Option<Meaning> {
        let w = self.w;
        let first = path_start(w, at);
        let before = first.checked_sub(1)?;
        let keyword = if w.is(before, "static") { before.checked_sub(1)? } else { before };
        if !matches!(w.text(keyword), "import" | "package") || w.kind(keyword) != Some(Kind::Keyword) {
            return None;
        }
        let path = self.path(first, at);
        let finder = &self.finder;
        let is_import = w.is(keyword, "import");
        let ty = if is_import { finder.written(&path, finder.own) } else { finder.full(&path, finder.own) };
        if w.mark(at + 1) == b'.' {
            return Some(match ty {
                Some(Named::Type(ty)) => self.typed_found(ty).0,
                Some(Named::Unknown) => Meaning::Unknown,
                _ => Meaning::Outside,
            });
        }
        let (holder, name) = path.rsplit_once('.').unwrap_or(("", &path));
        let import = Import { path: finder.id(holder), name: finder.id(name), alias: 0, is_static: false };
        let is_known = import.path != 0 && import.name != 0;
        // A function may have the name of a type.
        let functions = if is_known { self.imported(&import) } else { Vec::new() };
        let functions = functions.into_iter().map(|(ty, member)| Place::Member(ty, member));
        Some(match ty {
            Some(Named::Type(ty)) => match self.typed_found(ty).0 {
                Meaning::Known(types, is_sure) => Meaning::Known(types.into_iter().chain(functions).collect(), is_sure),
                other => other,
            },
            _ if functions.len() > 0 => Meaning::Known(functions.collect(), true),
            Some(Named::Unknown) => Meaning::Unknown,
            // The type has it from one that is not in the project, or not at all.
            _ if is_known && finder.holder(&import, finder.own) != Named::Outside => Meaning::Unknown,
            _ if finder.may_be_missing(import.path) => {
                self.gap();
                Meaning::Unknown
            }
            _ => Meaning::Outside,
        })
    }
}

/// The last word of a path that starts at a word.
fn path_end(w: &Words, at: usize, path: &str) -> usize {
    (at + 2 * path.matches('.').count()).min(w.len())
}
