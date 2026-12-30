//! What a name in the code of a file means, by the types of what stands before it.

use super::find::{Finder, Hit, Named, Ty, Want};
use super::names::Name;
use super::outside::{has_every_object, has_every_value, is_plain};
use super::read::{
    BY_CLASS, Generic, Reader, bare, before_angles, behind, behind_angles, count, goes_on, is_word, type_at,
};
use super::record::{Import, MemberKind, Tongue, TypeKind, Written};
use super::scope::{Brackets, Implicit, Local, NONE, Scopes, Source};
use super::{TypeIndex, Work};
use crate::navigation::SymbolKind;
use crate::navigation::words::Words;
use crate::syntax::Kind;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;

/// How many names a chain may have, and how many values may lead to each other.
const MAX_CHAIN: usize = 100_000;
const MAX_VALUES: usize = 30;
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

fn last_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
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
    /// It is one of these. With `false`, none of them takes as many arguments as there are.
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
    // Types declared in functions, by name, each with the body it is.
    locals: HashMap<&'a str, Vec<usize>>,
    // What the file declares outside of functions, by where the names start.
    declared: HashMap<usize, Place>,
    // What the lambdas are for that were asked about, by where they open.
    receivers: RefCell<HashMap<usize, Option<Value>>>,
    depth: Cell<usize>,
}

impl<'a> Code<'a> {
    pub(super) fn new(
        index: &'a TypeIndex,
        own: u32,
        w: &'a Words,
        read: &'a Reader,
        brackets: &'a Brackets,
        work: &'a Work,
    ) -> Self {
        let finder = Finder::new(index, own, work);
        let record = finder.record(own);
        let scopes = Scopes {
            w,
            tongue: record.tongue(),
            bodies: &read.bodies,
            parents: &read.parents,
            functions: &read.functions,
            brackets,
            work,
        };
        let mut locals: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, body) in read.bodies.iter().enumerate() {
            let t = record.type_at(body.owner);
            if t.is_local && t.name != 0 {
                locals.entry(finder.text(t.name)).or_default().push(at);
            }
        }
        let mut declared = HashMap::with_capacity(record.member_count() + record.type_count());
        for at in 0..record.type_count() {
            let (ty, t) = (Ty { file: own, at, is_shared: false }, record.type_at(at));
            declared.extend(record.members_of(at).map(|m| (record.member(m).start, Place::Member(ty, m))));
            if t.name != 0 && t.kind != TypeKind::File {
                declared.insert(t.start, Place::Type(ty));
            }
        }
        let tongue = record.tongue();
        Self {
            w,
            finder,
            scopes,
            generics: &read.generics,
            tongue,
            locals,
            declared,
            receivers: RefCell::default(),
            depth: Cell::new(0),
        }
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
        let head = path.split('.').next().unwrap_or(path);
        if self.is_generic(at, head) {
            return Named::Unknown;
        }
        if let Some(bodies) = self.locals.get(head) {
            let around = self.scopes.body_around(at);
            let sees = |&&body: &&usize| {
                let own = &self.scopes.bodies[body];
                (own.head < at && self.scopes.parents[body] == around) || (own.open < at && at < own.close)
            };
            let mut seen = bodies.iter().filter(sees);
            return match (seen.next(), seen.next()) {
                (Some(&body), None) if head == path => Named::Type(self.own(self.scopes.bodies[body].owner)),
                _ => Named::Unknown,
            };
        }
        let around = if self.tongue == Tongue::Kotlin { self.scopes.head_around(at) } else { None };
        let around = around.map_or_else(|| self.type_around(at), |body| self.scopes.bodies[body].owner + 1);
        self.finder.path(self.finder.own, around, path)
    }

    /// Whether a type is a parameter, of which nothing is known.
    fn is_generic(&self, at: usize, name: &str) -> bool {
        let is_it = |g: &Generic| {
            self.finder.work.spend(1);
            g.from <= at && at <= g.to && bare(self.w.text(g.name)) == name
        };
        self.generics.iter().any(is_it)
    }

    /// The value of a type that a file calls `path`.
    fn of(&self, named: Named, file: u32, path: &str, is_array: bool) -> Value {
        let one = match named {
            Named::Type(ty) => Value::Of(ty),
            Named::Outside => Value::Outside(last_name(path).to_owned(), self.is_java(file, path)),
            Named::Unknown => Value::Unknown,
        };
        if is_array { Value::List(Box::new(one)) } else { one }
    }

    /// Whether a type that is not in the project comes with Java.
    fn is_java(&self, file: u32, path: &str) -> bool {
        let (record, head) = (self.finder.record(file), self.finder.id(path.split('.').next().unwrap_or(path)));
        let starts = |path: &str| ["java.", "javax.", "jakarta."].iter().any(|start| path.starts_with(start));
        let mut imports = record.imports().filter(|import| head != 0 && import.alias == head);
        starts(path) || imports.any(|import| starts(self.finder.text(import.path)))
    }

    /// The value of the type that is written at a word.
    fn typed(&self, at: usize) -> Value {
        let Some(t) = type_at(self.w, at, self.tongue).filter(|t| !t.path.is_empty()) else { return Value::Unknown };
        self.of(self.named(at, &t.path), self.finder.own, &t.path, t.is_array)
    }

    /// What a member gives, by the type that is written for it.
    fn given(&self, ty: Ty, member: usize) -> Value {
        let (record, finder) = (self.finder.record(ty.file), &self.finder);
        let m = record.member(member);
        let Written { name, is_array, is_call } = m.written;
        if name == 0 {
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
        if m.kind == MemberKind::Constant { Value::Of(ty) } else { self.of(named, ty.file, path, is_array) }
    }

    /// What a call of a name with a capital gives in Kotlin.
    fn built(&self, named: Named, file: u32, path: &str) -> Value {
        let record = self.finder.record(file);
        let name = self.finder.id(path);
        let is_function = name != 0
            && (self.finder.files_with(record.package(), name).chain(
                record.imports().filter(|i| i.alias == name).flat_map(|i| self.finder.files_with(i.path, i.name)),
            ))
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
        let is_file = |t: super::record::Type| {
            self.finder.work.spend(1);
            t.kind == TypeKind::File
        };
        let own = record.types().position(is_file);
        let found = own.into_iter().flat_map(move |at| {
            let members = record.named(at, name).filter(|_| self.finder.work.spend(1));
            members.map(move |member| (Ty { file, at, is_shared: false }, member))
        });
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
        (Meaning::Known(self.finder.twins(ty).into_iter().map(Place::Type).collect(), true), Value::Type(ty))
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
                let line = finder.line(*ty);
                if let Some(hit) = hit {
                    // Another one with this name may come from outside.
                    return if line.is_open || !line.is_known { UNKNOWN } else { self.hit(&hit) };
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
                let path = format!("{path}.{name}");
                match finder.full(&path, finder.own) {
                    Some(Named::Type(ty)) => self.typed_found(ty),
                    Some(_) => UNKNOWN,
                    None if name.starts_with(char::is_uppercase) => {
                        (Meaning::Outside, Value::Outside(name.to_owned(), self.is_java(finder.own, &path)))
                    }
                    None => (Meaning::Outside, Value::Path(path)),
                }
            }
        }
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
        let is_common = has_every_object(name)
            || matches!(name, "class" | "javaClass")
            || (self.tongue == Tongue::Kotlin && has_every_value(name))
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
            return (Meaning::Unknown, Value::Above(ty));
        }
        if name == "INSTANCE" && self.tongue != Tongue::Kotlin && matches!(kind, TypeKind::Object | TypeKind::Companion)
        {
            return (self.typed_found(ty).0, Value::Of(ty));
        }
        let is_object = matches!(kind, TypeKind::Object | TypeKind::Companion | TypeKind::File);
        let companions: Vec<Ty> = if tongue == Tongue::Kotlin && !is_object {
            finder.children(ty).filter(|(_, t)| t.kind == TypeKind::Companion).map(|(ty, _)| ty).collect()
        } else {
            Vec::new()
        };
        // Those of an object of the type are only named by `::`.
        if tongue != Tongue::Kotlin || is_object || want == Want::Any {
            if let Some(hit) = finder.members(ty, name, want, false).filter(|hit| hit.fits) {
                return self.hit(&hit);
            }
        } else if let Some(hit) = finder.members(ty, name, want, false) {
            let is_constant =
                |&(ty, member): &(Ty, usize)| finder.record(ty.file).member(member).kind == MemberKind::Constant;
            if hit.members.iter().all(is_constant) {
                return self.hit(&hit);
            }
        }
        for &companion in &companions {
            if let Some(hit) = finder.members(companion, name, want, false).filter(|hit| hit.fits) {
                return self.hit(&hit);
            }
        }
        if let Some(inner) = finder.nested(ty, finder.id(name)) {
            let found = self.typed_found(inner);
            return if matches!(want, Want::Call(_)) { (found.0, Value::Of(inner)) } else { found };
        }
        // Functions that extend the companion, or an object.
        let value = if is_object { Some(ty) } else { companions.first().copied() };
        if let Some(found) = value.and_then(|ty| self.extension(&Value::Of(ty), name, want, at)) {
            return found;
        }
        self.missing(ty, name)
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
    fn takes(&self, (ty, member): (Ty, usize), want: Want) -> bool {
        let member = self.finder.record(ty.file).member(member);
        match want {
            Want::Call(Some(count)) if member.kind == MemberKind::Method => {
                member.params == count || member.params == super::record::ANY_COUNT
            }
            Want::Call(_) | Want::Any => true,
            Want::Value | Want::Assign => member.kind != MemberKind::Method,
        }
    }

    /// Whether a function extends the type of a value; `None` when that is not certain.
    fn extends(&self, (ty, member): (Ty, usize), value: &Value) -> Option<bool> {
        let finder = &self.finder;
        let record = finder.record(ty.file);
        let Some(receiver) = record.member(member).receiver else { return Some(false) };
        if receiver == 0 {
            // A type that is a parameter, which may have limits.
            return None;
        }
        let path = finder.text(receiver);
        let outer = if record.type_at(ty.at).kind == TypeKind::File { 0 } else { ty.at + 1 };
        let last = path.rsplit('.').next().unwrap_or(path);
        match (finder.path(ty.file, outer, path), value) {
            (Named::Unknown, _) => None,
            (Named::Outside, _) if last == "Any" => Some(true),
            (Named::Type(above), Value::Of(own)) => {
                let is_in = finder.is_in_line(*own, above);
                if is_in || finder.line(*own).is_known { Some(is_in) } else { None }
            }
            (Named::Outside, Value::Of(own)) if !finder.line(*own).is_open => Some(false),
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
        let mut around = self.type_around(at);
        while around != 0 && finder.work.spend(1) {
            let ty = self.own(around - 1);
            let mut inside = Vec::new();
            for &ty in &finder.line(ty).types {
                let record = finder.record(ty.file);
                let named = record.named(ty.at, name).filter(|_| finder.work.spend(1));
                inside.extend(named.filter(|&at| record.member(at).receiver.is_some()).map(|at| (ty, at)));
            }
            tiers.push(inside);
            around = record.type_at(around - 1).outer;
        }
        let in_package = |package: Name, name: Name| -> Vec<(Ty, usize)> {
            finder.files_with(package, name).flat_map(|file| self.functions_in(file, name)).collect()
        };
        let imported = |import: Import| -> Vec<(Ty, usize)> {
            let mut found = in_package(import.path, import.name);
            if found.is_empty()
                && let Some(holder) = finder.holder(&import, finder.own)
            {
                let text = finder.text(import.name);
                found.extend(finder.members(holder, text, Want::Any, false).into_iter().flat_map(|hit| hit.members));
                let record = finder.record(holder.file);
                let extends = |&member: &usize| record.member(member).receiver.is_some();
                found.extend(record.named(holder.at, import.name).filter(extends).map(|member| (holder, member)));
            }
            found
        };
        tiers.push(record.imports().filter(|i| i.alias == name).flat_map(imported).collect());
        tiers.push(in_package(record.package(), name));
        tiers.push(record.imports().filter(|i| i.name == 0).flat_map(|i| imported(Import { name, ..i })).collect());
        tiers
    }

    /// The name at a word, asked for as a part of the code.
    fn want(&self, link: &Link) -> Want {
        let w = self.w;
        if link.is_reference {
            return Want::Any;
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
        let own = open.map_or(0, |open| count(self.w, open, false));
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
            let is_named = is_word(w, i) || matches!(w.text(i), "this" | "super" | "class" | "it" | "field");
            if !is_named {
                return (unknown, links);
            }
            let is_called = brackets.is_some() || lambdas > 0;
            let count = if is_called { self.count(brackets, lambdas) } else { None };
            links.push(Link { word: i, is_called, open: brackets, count, indexes, is_reference: false });
            if let Some(new) = self.new_before(i) {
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
                    if before < 2
                        || !(is_word(w, before - 2) || matches!(w.mark(before - 2), b')' | b'>' | b'?' | b']'))
                    {
                        return (Head::Name, links);
                    }
                    i = before - 2;
                    if matches!(w.mark(i), b'>' | b'?' | b']') {
                        return (unknown, links);
                    }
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
                            Some(at) => i = at,
                            None => return (unknown, links),
                        },
                        _ => i = end,
                    }
                }
                _ => return (Head::Name, links),
            }
        }
    }

    /// The first word of the type behind `new`, when the path up to the name at `at` starts there.
    fn new_before(&self, at: usize) -> Option<usize> {
        let w = self.w;
        if self.tongue == Tongue::Kotlin {
            return None;
        }
        let mut first = at;
        for _ in 0..20 {
            if first < 2 || w.mark(first - 1) != b'.' || !is_word(w, first - 2) {
                break;
            }
            first -= 2;
        }
        (first > 0 && w.is(first - 1, "new") && w.kind(first - 1) == Some(Kind::Keyword)).then_some(first)
    }

    fn nested<T>(&self, find: impl FnOnce() -> T) -> Option<T> {
        if self.depth.get() > MAX_VALUES {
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
                self.indexed(self.new_type(first, link.word, open), link.indexes)
            }
            Head::Name => {
                let Some(link) = links.next() else { return UNKNOWN };
                let found = self.plain(&link);
                self.behind(found, &link)
            }
        };
        for link in links {
            let name = bare(self.w.text(link.word));
            if matches!(found.1, Value::Path(_)) && link.is_called {
                found.1 = Value::Unknown;
            }
            found = self.behind(self.select(&found.1, name, self.want(&link), link.word), &link);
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
        let Some(mut first) = end.filter(|&end| end > open && is_word(w, end)) else { return Value::Unknown };
        while first > open + 2 && w.mark(first - 1) == b'.' && is_word(w, first - 2) {
            first -= 2;
        }
        // Not in the arguments of another call.
        if self.scopes.bracket_around(at) == Some(open) { self.typed(first) } else { Value::Unknown }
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
        while i > floor + 1 && self.finder.work.spend(1) {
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
    fn new_type(&self, first: usize, word: usize, open: usize) -> Found {
        let w = self.w;
        let Some(t) = type_at(w, first, self.tongue) else { return UNKNOWN };
        let path = if t.next > word + 1 && w.mark(t.next) == b'.' {
            w.slice(w.start(first)..w.end(word)).replace(|c: char| c.is_whitespace(), "")
        } else {
            t.path.into_owned()
        };
        let named = self.named(first, &path);
        let is_array = w.mark(open) != b'(';
        let value = self.of(named, self.finder.own, &path, is_array);
        let Named::Type(ty) = named else {
            return (if named == Named::Outside { Meaning::Outside } else { Meaning::Unknown }, value);
        };
        let made = if is_array { Vec::new() } else { self.finder.constructors(ty, self.count(Some(open), 0)) };
        if made.is_empty() {
            return (self.typed_found(ty).0, value);
        }
        (Meaning::Known(made.into_iter().map(|(ty, member)| Place::Member(ty, member)).collect(), true), value)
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
            Source::Value(at) => self.value(at, usize::MAX),
            Source::Unknown => Value::Unknown,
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
                return Some(self.of(self.named(at, path), self.finder.own, path, false));
            }
            Implicit::Lambda(open) => open,
        };
        if let Some(known) = self.receivers.borrow().get(&open) {
            return known.clone();
        }
        let found = self.nested(|| self.receiver_of(open)).unwrap_or(Some(Value::Unknown));
        self.receivers.borrow_mut().insert(open, found.clone());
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
        match w.text(name) {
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
            word if is_plain(word) => None,
            // In Groovy what is around a closure comes first, unless it is made to be otherwise.
            _ if self.tongue == Tongue::Groovy => None,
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
                        None => self.is_java(finder.own, w.text(name)),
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
            for implicit in implicit {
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
            "this" if w.kind(at + 1) == Some(Kind::Annotation) && w.touch(at) => {
                // `this@Foo`
                let label = w.text(at + 1).trim_start_matches('@');
                let mut around = self.type_around(at);
                let record = self.finder.record(self.finder.own);
                while around != 0 && self.finder.work.spend(1) {
                    let t = record.type_at(around - 1);
                    if self.finder.text(t.name) == label {
                        return (Meaning::Unknown, Value::Of(self.own(around - 1)));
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
        let value = self.source(local.source);
        (Meaning::Known(vec![self.place(local)], true), value)
    }

    /// What a class of Kotlin declares in its head is a member as well.
    fn place(&self, local: Local) -> Place {
        self.declared.get(&self.w.start(local.word)).copied().unwrap_or(Place::Local(local))
    }

    fn unqualified(&self, name: &str, at: usize, want: Want) -> Found {
        let finder = &self.finder;
        let is_call = matches!(want, Want::Call(_));
        let mut from = at;
        // Whether something that is not known may have the name before what is found.
        let (mut is_unsure, mut is_open) = (false, false);
        // What the head of a class of Kotlin says goes by its companion as well.
        if self.tongue == Tongue::Kotlin
            && let Some(body) = self.scopes.head_around(at)
            && self.scopes.find(name, at, &mut Vec::new()).is_none()
            && let Some(found) = self.in_companion(self.own(self.scopes.bodies[body].owner), name, want)
        {
            return found;
        }
        loop {
            let mut implicit = Vec::new();
            if let Some(local) = self.scopes.find(name, from, &mut implicit)
                && (!is_call || self.tongue != Tongue::Java)
            {
                if is_call && local.kind != SymbolKind::Function {
                    // A value that is a function.
                    return (self.local(local).0, Value::Unknown);
                }
                return self.local(local);
            }
            if self.tongue != Tongue::Java {
                for receiver in implicit.into_iter().filter_map(|implicit| self.receiver(implicit)) {
                    match receiver {
                        Value::Of(ty) => {
                            let found = self.select(&receiver, name, want, at);
                            if matches!(found.0, Meaning::Known(..)) {
                                return if is_unsure { UNKNOWN } else { found };
                            }
                            let line = finder.line(ty);
                            is_unsure |= finder.may_inherit(&line, name);
                        }
                        _ => is_unsure = true,
                    }
                }
            }
            let body = self.scopes.body_around(from);
            if body == NONE {
                break;
            }
            let ty = self.own(self.scopes.bodies[body].owner);
            if let Some(hit) = finder.members(ty, name, want, false) {
                let line = finder.line(ty);
                if is_unsure || (!hit.fits && (line.is_open || !line.is_known)) || self.is_local(name, body) {
                    return UNKNOWN;
                }
                return self.hit(&hit);
            }
            if self.tongue == Tongue::Kotlin
                && let Some(found) = self.in_companion(ty, name, want)
            {
                return if is_unsure || self.is_local(name, body) { UNKNOWN } else { found };
            }
            let line = finder.line(ty);
            is_open |= line.is_open;
            // A class may inherit the name from one that is not here.
            is_unsure |= finder.may_inherit(&line, name);
            if is_call && has_every_object(name) {
                return (Meaning::Outside, Value::Unknown);
            }
            from = self.scopes.bodies[body].head;
        }
        let found = self.outside(name, at, want);
        let is_type =
            matches!(found.0, Meaning::Known(ref places, _) if places.iter().all(|p| matches!(p, Place::Type(_))));
        match found.0 {
            Meaning::Known(..) if is_unsure && !is_type && !self.is_imported(name) => UNKNOWN,
            Meaning::Unknown if is_open && !is_unsure => (Meaning::Outside, Value::Unknown),
            _ => found,
        }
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
    fn in_companion(&self, ty: Ty, name: &str, want: Want) -> Option<Found> {
        for companion in self.finder.companions(ty) {
            if let Some(hit) = self.finder.members(companion, name, want, false).filter(|hit| hit.fits) {
                return Some(self.hit(&hit));
            }
        }
        None
    }

    fn is_imported(&self, name: &str) -> bool {
        let id = self.finder.id(name);
        id != 0 && self.finder.record(self.finder.own).imports().any(|import| import.alias == id)
    }

    /// What a name means that nothing around it declares.
    fn outside(&self, name: &str, at: usize, want: Want) -> Found {
        let finder = &self.finder;
        let (id, is_call) = (finder.id(name), matches!(want, Want::Call(_)));
        let record = finder.record(finder.own);
        if self.tongue == Tongue::Kotlin {
            for tier in self.outside_of_types(id, at) {
                let fits: Vec<_> = tier.into_iter().filter(|&place| self.takes(place, want)).collect();
                if !fits.is_empty() {
                    return self.hit(&Hit { members: fits, fits: true });
                }
            }
        } else if is_call || !matches!(self.named(at, name), Named::Type(_)) {
            // `import static a.Foo.size;`
            let mut is_open = false;
            for by_name in [true, false] {
                for import in record
                    .imports()
                    .filter(|i| i.is_static && if by_name { i.alias == id && id != 0 } else { i.name == 0 })
                {
                    let Some(holder) = finder.holder(&import, finder.own) else {
                        if by_name {
                            return (Meaning::Outside, Value::Unknown);
                        }
                        is_open = true;
                        continue;
                    };
                    let name = if by_name { finder.text(import.name) } else { name };
                    if let Some(hit) = finder.members(holder, name, want, false).filter(|hit| hit.fits) {
                        return self.hit(&hit);
                    }
                }
            }
            if is_open && (is_call || name.chars().all(|c| !c.is_lowercase())) {
                return (Meaning::Outside, Value::Unknown);
            }
        }
        if is_call && self.tongue != Tongue::Kotlin {
            return UNKNOWN;
        }
        match self.named(at, name) {
            Named::Type(ty) => {
                let found = self.typed_found(ty);
                let kind = finder.type_of(ty).kind;
                if is_call {
                    let made = finder.constructors(ty, if let Want::Call(count) = want { count } else { None });
                    let places: Vec<_> = made.into_iter().map(|(ty, member)| Place::Member(ty, member)).collect();
                    let meaning = if places.is_empty() { found.0 } else { Meaning::Known(places, true) };
                    return (meaning, self.built(Named::Type(ty), finder.own, name));
                }
                if kind == TypeKind::Object && self.tongue == Tongue::Kotlin {
                    (found.0, Value::Type(ty))
                } else {
                    found
                }
            }
            Named::Outside if name.starts_with(char::is_uppercase) => {
                let value = if is_call {
                    Value::Unknown
                } else {
                    Value::Outside(name.to_owned(), self.is_java(finder.own, name))
                };
                (Meaning::Outside, value)
            }
            Named::Outside => {
                let is_there = id != 0 && record.imports().any(|import| import.alias == id);
                let value = if self.is_package(name) { Value::Path(name.to_owned()) } else { Value::Unknown };
                (if is_there { Meaning::Outside } else { Meaning::Unknown }, value)
            }
            Named::Unknown => UNKNOWN,
        }
    }

    /// What the name at a place means, when looking for that does not take too long.
    pub(super) fn meaning_of(&self, name: Range<usize>) -> Meaning {
        let found = match self.w.position(name.start) {
            Some(word) => self.meaning(word),
            // In a string it is not among the words: `"$name"`.
            None => self.unqualified(bare(self.w.slice(name.clone())), self.w.from(name.start), Want::Value).0,
        };
        if self.finder.work.is_done() { Meaning::Unknown } else { found }
    }

    /// What the name at a word means.
    pub(super) fn meaning(&self, at: usize) -> Meaning {
        let w = self.w;
        if let Some(own) = self.declared_at(at) {
            return Meaning::Known(vec![own], true);
        }
        if let Some(found) = self.in_import(at) {
            return found;
        }
        let (before, next) = (at.wrapping_sub(1), at + 1);
        if w.kind(at) == Some(Kind::Annotation) {
            return self.type_meaning(at, w.text(at).trim_start_matches('@'));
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
            && let Some(open) = self.scopes.annotated(at)
        {
            // `@Size(least = 1)`
            let Named::Type(ty) = self.named(at, w.text(open).trim_start_matches('@')) else { return Meaning::Unknown };
            let hit = self.finder.members(ty, w.text(at), Want::Call(None), false);
            return hit.map_or(Meaning::Unknown, |hit| self.hit(&hit).0);
        }
        // The chain goes up to here, with the brackets behind it.
        let mut last = at;
        let mut open = next;
        if w.mark(open) == b'<' && !w.follows_literal(open) {
            let is_called = |&end: &usize| w.mark(end) == b'(' || (w.mark(end) == b'{' && self.tongue != Tongue::Java);
            open = behind_angles(w, open).filter(is_called).unwrap_or(open);
        }
        let is_near = !w.is_first(open) || self.tongue == Tongue::Java;
        if w.mark(open) == b'(' && is_near && w.partner(open).is_some() {
            last = behind(w, open) - 1;
        }
        if self.tongue != Tongue::Java
            && w.mark(last + 1) == b'{'
            && !w.is_first(last + 1)
            && w.partner(last + 1).is_some()
            && !self.is_head(at)
        {
            last = behind(w, last + 1) - 1;
        }
        self.chained(last).0
    }

    /// Whether a brace behind the name at `at` is no lambda for it.
    fn is_head(&self, at: usize) -> bool {
        let w = self.w;
        let mut first = at;
        for _ in 0..20 {
            if first < 2 || w.mark(first - 1) != b'.' || !is_word(w, first - 2) {
                break;
            }
            first -= 2;
        }
        let before = first.wrapping_sub(1);
        first > 0
            && (matches!(w.text(before), "class" | "object" | "interface" | "extends" | "implements" | "new" | "by")
                || matches!(w.mark(before), b':')
                || (w.mark(before) == b',' && self.scopes.functions.is_empty()))
    }

    fn type_meaning(&self, at: usize, path: &str) -> Meaning {
        match self.named(at, path) {
            Named::Type(ty) => self.typed_found(ty).0,
            Named::Outside => Meaning::Outside,
            Named::Unknown => Meaning::Unknown,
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
    pub(super) fn declared_at(&self, at: usize) -> Option<Place> {
        let w = self.w;
        if let Some(&own) = self.declared.get(&w.start(at)) {
            return Some(own);
        }
        if !is_word(w, at) || (at > 0 && w.mark(at - 1) == b'.') {
            return None;
        }
        self.scopes.declared_at(at).map(Place::Local)
    }

    /// What a name in an `import` or in the line of the package leads to.
    fn in_import(&self, at: usize) -> Option<Meaning> {
        let w = self.w;
        let mut first = at;
        for _ in 0..100 {
            if first < 2 || w.mark(first - 1) != b'.' {
                break;
            }
            first -= 2;
        }
        let before = first.checked_sub(1)?;
        let keyword = if w.is(before, "static") { before.checked_sub(1)? } else { before };
        if !matches!(w.text(keyword), "import" | "package") || w.kind(keyword) != Some(Kind::Keyword) {
            return None;
        }
        let path: String = (first..=at).map(|i| bare(w.text(i))).collect();
        let finder = &self.finder;
        if let Some(Named::Type(ty)) = finder.full(&path, finder.own) {
            return Some(self.typed_found(ty).0);
        }
        let (holder, name) = path.rsplit_once('.').unwrap_or(("", &path));
        let import = Import { path: finder.id(holder), name: finder.id(name), alias: 0, is_static: false };
        let mut places: Vec<_> = if import.path == 0 {
            Vec::new()
        } else {
            finder.files_with(import.path, import.name).flat_map(|file| self.functions_in(file, import.name)).collect()
        };
        if places.is_empty()
            && let Some(holder) = finder.holder(&import, finder.own)
        {
            places = finder.members(holder, name, Want::Any, false).map_or(Vec::new(), |hit| hit.members);
        }
        if places.is_empty() {
            return Some(Meaning::Outside);
        }
        Some(Meaning::Known(places.into_iter().map(|(ty, member)| Place::Member(ty, member)).collect(), true))
    }
}
