//! Where declarations of Kotlin end without a mark, and the parameters that its classes and properties have.

use super::{OutlineReader, REACH, ScopeKind};
use crate::syntax::Kind;

impl OutlineReader {
    /// Declares the parameters of `class A<T> @B private constructor(a: Int, val b: Int)` that are no properties. The
    /// others lead to themselves by their keyword.
    pub(super) fn class_parameters(&mut self, name: usize) {
        let mut open = self.after_angles(name + 1);
        for _ in 0..REACH {
            open = match self.words.kind(open) {
                Some(Kind::Annotation) => self.after_annotation(open),
                _ if matches!(self.keyword(open), "constructor" | "internal" | "private" | "protected" | "public") => {
                    open + 1
                }
                _ => break,
            };
        }
        let Some(end) = self.words.partner(open).filter(|_| self.mark(open) == b'(') else { return };
        let Some(&(scope, _)) = self.pending.last() else { return };
        let mut at = open + 1;
        while at < end {
            let next = self.part_end(at, end);
            let mut first = at;
            while first < next && matches!(self.words.kind(first), Some(Kind::Annotation | Kind::Keyword)) {
                if matches!(self.keyword(first), "val" | "var") {
                    break;
                }
                first = if self.is_keyword(first) { first + 1 } else { self.after_annotation(first) };
            }
            if first < next && !self.is_keyword(first) {
                self.parameter(first, next, scope);
            }
            at = next + 1;
        }
    }

    /// `get() = 1` and `set(value) { ... }` behind a property.
    pub(super) fn accessor(&mut self, at: usize) {
        if matches!(self.words.text(at), "get" | "set") && self.mark(at + 1) == b'(' && self.is_after_end(at) {
            self.start_pending(self.words.start(at), ScopeKind::Function);
            self.parameters(at + 1);
        }
    }

    /// Whether what stands before `at` may be the end of a declaration: a value, a type or a body.
    fn is_after_end(&self, at: usize) -> bool {
        let Some(before) = at.checked_sub(1) else { return false };
        match self.mark(before) {
            _ if self.words.follows_literal(at) => true,
            b')' | b']' | b'}' | b'?' | b'!' | b';' => true,
            b'>' => self.mark_before(before) != b'-',
            0 => !matches!(self.keyword(before), "as" | "else" | "fun" | "in" | "is" | "return" | "throw"),
            _ => self.is_name(before),
        }
    }

    /// Whether the line that starts at `at` declares something, so that what is above it has no body.
    pub(super) fn starts_declaration(&self, at: usize) -> bool {
        if !self.is_after_end(at) {
            return false;
        }
        let mut lead = at;
        for _ in 0..REACH {
            lead = match (self.words.kind(lead), self.words.text(lead)) {
                (Some(Kind::Annotation), _) => self.after_annotation(lead),
                (_, "val" | "var" | "fun" | "class" | "interface" | "object" | "typealias" | "init") => return true,
                (Some(Kind::Keyword), "constructor") => return false,
                (Some(Kind::Keyword), _) => lead + 1,
                _ => return false,
            };
        }
        false
    }
}
