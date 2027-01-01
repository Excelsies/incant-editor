//! Remembers answers so that none of them goes by what was asked before.

use super::{Map, Work};
use std::cell::{Cell, RefCell};

/// Deeper than any limit.
const CUT: usize = usize::MAX / 2;

/// How many questions have led to the one at hand, each asked to answer the one before it.
pub(super) struct Depth {
    most: usize,
    now: Cell<usize>,
    /// The deepest that the answer at hand has led to; [`CUT`] when something was not looked at.
    end: Cell<usize>,
    /// Whether nothing is known of what leads to something too deep, so that the rest of it need not be looked at.
    is_strict: bool,
}

impl Depth {
    pub(super) fn new(most: usize) -> Self {
        Self { most, now: Cell::new(0), end: Cell::new(0), is_strict: false }
    }

    pub(super) fn strict(most: usize) -> Self {
        Self { is_strict: true, ..Self::new(most) }
    }

    /// The next question has nothing to do with those before it.
    pub(super) fn start(&self) {
        self.end.set(0);
    }

    fn is_over(&self) -> bool {
        self.is_strict && self.end.get() >= CUT
    }

    /// Answers one more question, unless it is too deep or nothing of the work is left.
    pub(super) fn enter<T>(&self, work: &Work, find: impl FnOnce() -> T) -> Option<T> {
        let now = self.now.get();
        if now > self.most || !work.spend(1) {
            self.end.set(CUT);
            return None;
        }
        self.reach(now + 1);
        self.now.set(now + 1);
        let found = find();
        self.now.set(now);
        Some(found)
    }

    fn reach(&self, end: usize) {
        self.end.set(self.end.get().max(end));
    }
}

/// An answer with how much deeper it led, and whether it would be another one if a file were not missing.
#[derive(Clone)]
struct Known<T> {
    answer: T,
    depth: usize,
    has_gap: bool,
}

/// What was found out. An answer is taken again only where it would be found again: one that is whole wherever that is
/// not too deep, and one that was cut short at the same depth only. So types that lead to each other in a circle are
/// looked at once for each depth.
pub(super) struct Memory<T>(RefCell<(Map, Vec<Known<T>>)>);

impl<T> Default for Memory<T> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<T: Clone> Memory<T> {
    /// The answer to the question `key`; `cut` when it is too deep. Bits 24 to 31 of the first number are free for the
    /// depth.
    pub(super) fn find(
        &self,
        (depth, work, has_gap): (&Depth, &Work, &Cell<bool>),
        key: (u64, u32),
        cut: impl FnOnce() -> T,
        find: impl FnOnce() -> T,
    ) -> T {
        debug_assert!(key.0 & 0xFF00_0000 == 0 && depth.most < 0xFF);
        if depth.is_over() {
            return cut();
        }
        let now = depth.now.get();
        let here = (key.0 | (now as u64 + 1) << 24, key.1);
        let known = {
            let known = self.0.borrow();
            let get = |key| known.0.get(key).map(|&at| &known.1[at as usize]);
            get(&key).filter(|known| now + known.depth <= depth.most + 1).or_else(|| get(&here)).cloned()
        };
        if let Some(known) = known {
            depth.reach(now + known.depth);
            has_gap.set(has_gap.get() || known.has_gap);
            return known.answer;
        }
        let (end, had_gap) = (depth.end.replace(0), has_gap.replace(false));
        // What was not looked at to the end for want of time may be another one.
        let answer = depth.enter(work, find).filter(|_| !work.is_done() && !depth.is_over());
        let own = Known { answer: answer.unwrap_or_else(cut), depth: depth.end.get() - now, has_gap: has_gap.get() };
        if !work.is_done() {
            let mut known = self.0.borrow_mut();
            let at = known.1.len() as u32;
            known.0.insert(if own.depth < CUT - now { key } else { here }, at);
            known.1.push(own.clone());
        }
        depth.reach(end);
        has_gap.set(had_gap || own.has_gap);
        own.answer
    }
}
