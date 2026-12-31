//! Finds the files that declare a name outside of types, in a package.

use super::Map;
use super::names::Name;
use super::record::{Record, Tongue, TypeKind};
use crate::sort::sort;
use std::cell::RefCell;

/// Stands in the place of a package for functions whose lambda may know the members of something else, wherever they are.
pub(super) const SCOPED: Name = Name::MAX;
/// So many files are looked up beside the others. With more, all are sorted anew.
const MAX_FRESH: usize = 64;

/// Package and name of what is declared outside of types and of the types themselves, each with the slot of its file.
#[derive(Default)]
pub(super) struct Tops {
    sorted: Vec<(u64, u32)>,
    /// The slots of files that changed since `sorted` was made, and what they declare.
    changed: Vec<u32>,
    fresh: Vec<(u64, u32)>,
    is_unsettled: bool,
    /// The types of files with very many of them, by the number of the type around them, by name and by slot, and with
    /// [`READ`] the slots of these files.
    large: RefCell<Map>,
}

const READ: u64 = u64::MAX;
/// Stands for the name of a companion of Kotlin.
pub(super) const COMPANION: Name = Name::MAX;

fn key(package: Name, name: Name) -> u64 {
    u64::from(package) << 32 | u64::from(name)
}

fn range(list: &[(u64, u32)], key: u64) -> &[(u64, u32)] {
    let rest = &list[list.partition_point(|top| top.0 < key)..];
    &rest[..rest.partition_point(|top| top.0 == key)]
}

fn add(all: &mut Vec<(u64, u32)>, record: &Record, slot: u32) {
    let package = record.package();
    for (at, t) in record.types().enumerate() {
        let is_file = t.kind == TypeKind::File;
        let kotlin = record.tongue() == Tongue::Kotlin;
        if record.is_top(&t) {
            all.push((key(package, t.name), slot));
        }
        if kotlin {
            for member in record.members_of(at).map(|at| record.member(at)) {
                if is_file {
                    all.push((key(package, member.name), slot));
                }
                if member.has_receiver {
                    all.push((key(SCOPED, member.name), slot));
                }
            }
        }
    }
}

impl Tops {
    pub(super) fn bytes_used(&self) -> usize {
        (self.sorted.capacity() + self.fresh.capacity()) * size_of::<(u64, u32)>()
            + self.large.borrow().capacity() * size_of::<((u64, u32), u32)>()
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.sorted.iter().filter(|top| self.changed.binary_search(&top.1).is_err()).count() + self.fresh.len()
    }

    /// Notes that a slot holds another file.
    pub(super) fn change(&mut self, slot: u32) {
        self.changed.push(slot);
        self.is_unsettled = true;
        self.large.take();
    }

    /// Reads what files declare that changed.
    pub(super) fn settle<'r>(&mut self, record: impl Fn(u32) -> Option<&'r Record>) {
        if !std::mem::take(&mut self.is_unsettled) {
            return;
        }
        let mut changed: Vec<_> = self.changed.iter().map(|&slot| (u64::from(slot), 0)).collect();
        sort(&mut changed);
        changed.dedup();
        self.changed = changed.iter().map(|slot| slot.0 as u32).collect();
        let is_large = self.changed.len() > MAX_FRESH;
        self.fresh.clear();
        if is_large {
            self.sorted.retain(|top| self.changed.binary_search(&top.1).is_err());
        }
        let all = if is_large { &mut self.sorted } else { &mut self.fresh };
        for &slot in &self.changed {
            record(slot).into_iter().for_each(|record| add(all, record, slot));
        }
        sort(all);
        all.dedup();
        if is_large {
            self.changed = Vec::new();
            self.sorted.shrink_to(self.sorted.len() + self.sorted.len() / 8);
        }
    }

    pub(super) fn declares(&self, package: Name, name: Name, slot: u32) -> bool {
        let top = (key(package, name), slot);
        self.fresh.binary_search(&top).is_ok()
            || (self.sorted.binary_search(&top).is_ok() && self.changed.binary_search(&slot).is_err())
    }

    /// Whether [`Self::type_in`] has gone over the types of a file.
    pub(super) fn has_noted(&self, slot: u32) -> bool {
        self.large.borrow().contains_key(&(READ, slot))
    }

    /// The first type of a name right in a file, or in its type numbered `outer` from 1. All of them are noted for the
    /// next question.
    pub(super) fn type_in(&self, record: &Record, slot: u32, outer: usize, name: Name) -> Option<usize> {
        let mut large = self.large.borrow_mut();
        if large.insert((READ, slot), 0).is_none() {
            for (at, t) in record.types().enumerate().filter(|(_, t)| record.is_top(t) || (t.outer > 0 && !t.is_local))
            {
                let outer = t.outer as u32;
                large.entry((key(outer, t.name), slot)).or_insert(at as u32);
                if t.kind == TypeKind::Companion {
                    large.entry((key(outer, COMPANION), slot)).or_insert(at as u32);
                }
            }
        }
        large.get(&(key(outer as u32, name), slot)).map(|&at| at as usize)
    }

    /// Whether files declare something in a package.
    pub(super) fn has_package(&self, package: Name) -> bool {
        let first = key(package, 0);
        let is_in = |list: &[(u64, u32)]| list.get(list.partition_point(|top| top.0 < first)).copied();
        package != 0
            && [&self.sorted, &self.fresh].iter().any(|list| is_in(list).is_some_and(|top| top.0 >> 32 == first >> 32))
    }

    /// The slots of the files that declare `name` outside of types in `package`.
    pub(super) fn files_with(&self, package: Name, name: Name) -> impl Iterator<Item = u32> {
        let old = range(&self.sorted, key(package, name)).iter().map(|top| top.1);
        old.filter(|slot| self.changed.binary_search(slot).is_err())
            .chain(range(&self.fresh, key(package, name)).iter().map(|top| top.1))
    }
}
