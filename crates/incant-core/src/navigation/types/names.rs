//! Names, each kept once however many files hold it, for as long as one does.

use std::hash::{BuildHasher, RandomState};

/// A name by its number. Number 0 is the empty one.
pub(super) type Name = u32;

/// Longer names and paths are not taken.
pub(super) const MAX_NAME: usize = 1000;
/// Places in the text are numbers of 32 bits.
const MAX_TEXT: usize = u32::MAX as usize;
/// Bytes in front of a name in the text, which hold its length.
const LENGTH: usize = 2;
/// Bytes of names that nobody uses, besides a quarter of the text, before it is written anew.
const DEAD: usize = 4096;

struct Entry {
    /// Where it is in the text, or the number of the next entry that is free.
    at: u32,
    /// How often files hold it; 0 when the entry is free.
    uses: u32,
}

pub(super) struct Names {
    text: Vec<u8>,
    dead: usize,
    entries: Vec<Entry>,
    free: u32,
    count: usize,
    // Numbers by what names hash to, 0 where there is none; the length is a power of 2, or 0.
    slots: Vec<u32>,
    // A file cannot choose names that all go to one slot.
    hasher: RandomState,
}

impl Names {
    pub(super) fn new() -> Self {
        let empty = Entry { at: 0, uses: 1 };
        Self {
            text: Vec::new(),
            dead: 0,
            entries: vec![empty],
            free: 0,
            count: 0,
            slots: Vec::new(),
            hasher: RandomState::new(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.count
    }

    pub(super) fn bytes_used(&self) -> usize {
        self.text.capacity() + self.entries.capacity() * size_of::<Entry>() + self.slots.len() * size_of::<u32>()
    }

    pub(super) fn text(&self, name: Name) -> &str {
        if name == 0 { "" } else { std::str::from_utf8(self.bytes(name)).unwrap_or("") }
    }

    fn bytes(&self, name: Name) -> &[u8] {
        let at = self.entries[name as usize].at as usize;
        let length = u16::from_le_bytes([self.text[at], self.text[at + 1]]) as usize;
        &self.text[at + LENGTH..at + LENGTH + length]
    }

    /// The slot of a name, or the free one where it would be.
    fn slot(&self, name: &[u8]) -> usize {
        let mut at = self.home(name);
        while self.slots[at] != 0 && self.bytes(self.slots[at]) != name {
            at = (at + 1) & (self.slots.len() - 1);
        }
        at
    }

    fn home(&self, name: &[u8]) -> usize {
        self.hasher.hash_one(name) as usize & (self.slots.len() - 1)
    }

    /// The number of a name that some file holds; 0 when none does.
    pub(super) fn find(&self, name: &str) -> Name {
        if self.count == 0 || name.is_empty() { 0 } else { self.slots[self.slot(name.as_bytes())] }
    }

    /// Counts one more use of a name; 0 for one that is too long.
    pub(super) fn hold(&mut self, name: &str) -> Name {
        if name.is_empty() || name.len() > MAX_NAME || self.text.len() > MAX_TEXT {
            return 0;
        }
        if (self.count + 1) * 8 > self.slots.len() * 7 {
            self.resize((self.slots.len() * 2).max(16));
        }
        let slot = self.slot(name.as_bytes());
        if self.slots[slot] != 0 {
            let own = self.slots[slot];
            self.entries[own as usize].uses += 1;
            return own;
        }
        let entry = Entry { at: self.text.len() as u32, uses: 1 };
        self.text.extend_from_slice(&(name.len() as u16).to_le_bytes());
        self.text.extend_from_slice(name.as_bytes());
        let own = self.free;
        let own = if own == 0 {
            self.entries.push(entry);
            self.entries.len() as u32 - 1
        } else {
            self.free = self.entries[own as usize].at;
            self.entries[own as usize] = entry;
            own
        };
        self.slots[slot] = own;
        self.count += 1;
        own
    }

    /// The same for a name that has a number, or for none.
    pub(super) fn hold_again(&mut self, name: Name) -> Name {
        self.entries[name as usize].uses += u32::from(name != 0);
        name
    }

    /// Counts one use of every name less; false when one is not used by then. All numbers have to be taken.
    pub(super) fn let_go_once(&mut self) -> bool {
        self.entries.iter_mut().skip(1).all(|entry| {
            entry.uses -= 1;
            entry.uses > 0
        })
    }

    /// For every number the one it gets when those that are free are left out, for which it is 0.
    pub(super) fn numbers(&self) -> Vec<Name> {
        let mut last = 0;
        let number = |entry: &Entry| {
            last += u32::from(entry.uses > 0);
            if entry.uses > 0 { last } else { 0 }
        };
        std::iter::once(0).chain(self.entries.iter().skip(1).map(number)).collect()
    }

    /// Counts one use less, and forgets a name with the last one.
    pub(super) fn drop(&mut self, name: Name) {
        if name == 0 {
            return;
        }
        self.entries[name as usize].uses -= 1;
        if self.entries[name as usize].uses > 0 {
            return;
        }
        let mut hole = self.slot(self.bytes(name));
        self.dead += LENGTH + self.bytes(name).len();
        self.slots[hole] = 0;
        self.entries[name as usize].at = self.free;
        self.free = name;
        self.count -= 1;
        // Those behind it move up, so that each is found from its own slot on.
        let mask = self.slots.len() - 1;
        let mut at = (hole + 1) & mask;
        while self.slots[at] != 0 {
            let home = self.home(self.bytes(self.slots[at]));
            if (at.wrapping_sub(home) & mask) >= (at.wrapping_sub(hole) & mask) {
                self.slots[hole] = self.slots[at];
                self.slots[at] = 0;
                hole = at;
            }
            at = (at + 1) & mask;
        }
        if self.dead > self.text.len() / 4 + DEAD {
            self.write_anew();
        }
    }

    fn resize(&mut self, size: usize) {
        self.slots = vec![0; size];
        for name in 1..self.entries.len() as u32 {
            if self.entries[name as usize].uses > 0 {
                let slot = self.slot(self.bytes(name));
                self.slots[slot] = name;
            }
        }
    }

    fn write_anew(&mut self) {
        let mut text = Vec::with_capacity(self.text.len() - self.dead);
        for name in 1..self.entries.len() {
            if self.entries[name].uses > 0 {
                let from = self.entries[name].at as usize;
                let to = from + LENGTH + self.bytes(name as u32).len();
                self.entries[name].at = text.len() as u32;
                text.extend_from_slice(&self.text[from..to]);
            }
        }
        (self.text, self.dead) = (text, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn names_are_there_as_long_as_they_are_used() {
        let mut names = Names::new();
        let mut held: BTreeMap<String, (Name, u32)> = BTreeMap::new();
        let mut random = 1u64;
        for step in 0..60_000 {
            random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let name = format!("name{}", (random >> 40) % 900);
            // More are taken than dropped at first, and then the other way round.
            if (random >> 33) % 10 < if step < 30_000 { 7 } else { 3 } {
                let own = names.hold(&name);
                let known = held.entry(name).or_insert((own, 0));
                assert_eq!(known.0, own);
                known.1 += 1;
            } else if let Some((own, uses)) = held.get_mut(&name) {
                names.drop(*own);
                *uses -= 1;
                if *uses == 0 {
                    held.remove(&name);
                }
            }
            if step % 500 == 0 {
                held.iter()
                    .for_each(|(name, &(own, _))| assert_eq!((names.find(name), names.text(own)), (own, &name[..])));
                assert_eq!(names.count, held.len());
            }
        }
        assert_eq!(names.find("other"), 0);
        for (_, (own, uses)) in std::mem::take(&mut held) {
            (0..uses).for_each(|_| names.drop(own));
        }
        assert!(names.count == 0 && names.text.len() <= DEAD + DEAD / 3 && names.entries.len() <= 901);
        assert_eq!((names.hold(&"a".repeat(MAX_NAME + 1)), names.hold("")), (0, 0));
    }
}
