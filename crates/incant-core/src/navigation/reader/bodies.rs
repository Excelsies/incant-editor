//! What stands around declarations that no name leads to: classes without one, and the annotations of a name.

use super::{OutlineReader, REACH, ScopeKind};
use crate::syntax::Kind;

impl OutlineReader {
    /// Whether a brace right behind the word at `last` holds the members of a class without a name, as in
    /// `new Task<A>() {`, or those of a constant in an enum, as in `ADD(1) {`.
    pub(super) fn leads_unnamed_class(&self, last: usize) -> bool {
        let makes = self.java || self.groovy;
        if !(makes || self.kotlin) {
            return false;
        }
        let open = if self.mark(last) == b')' { self.words.partner(last) } else { None };
        let Some(mut at) = open.map_or(Some(last), |open| open.checked_sub(1)) else { return false };
        if self.scope_kind() == ScopeKind::Enum
            && self.at_bracket_depth()
            && self.is_name(at)
            && self.starts_constant(at)
        {
            return true;
        }
        if open.is_none() || !makes {
            return false;
        }
        at = self.before_angles(at);
        for _ in 0..REACH {
            if !self.is_name(at) || at == 0 {
                return false;
            }
            if self.mark(at - 1) != b'.' {
                return self.is(self.before_annotations(at).wrapping_sub(1), "new");
            }
            at = self.before_angles(at.saturating_sub(2));
        }
        false
    }

    /// Whether the word at `at` starts a class without a name whose brace does not follow at once: `object : Task {`,
    /// `class extends Task {`, `new class(1) {`.
    pub(super) fn is_unnamed_class(&self, at: usize) -> bool {
        let next = at + 1;
        match self.words.text(at) {
            "object" if self.kotlin => self.mark(next) == b':' && !self.words.is_pair(next, "::"),
            "class" if self.script || self.php => {
                let called = self.php && self.mark(next) == b'(';
                let typed = self.script && self.mark(next) == b'<';
                called || typed || matches!(self.keyword(next), "extends" | "implements")
            }
            _ => false,
        }
    }

    /// The word before `<...>` that ends at `last`, or `last` when nothing nearby opens it.
    pub(super) fn before_angles(&self, last: usize) -> usize {
        if self.mark(last) != b'>' {
            return last;
        }
        let (mut at, mut depth) = (last, 0);
        for _ in 0..REACH * 2 {
            match self.mark(at) {
                b'&' if !self.c_like && self.mark_before(at) == b'&' => return last,
                b'>' => depth += 1,
                b'<' => {
                    depth -= 1;
                    if depth == 0 {
                        return at.saturating_sub(1);
                    }
                }
                b',' | b'.' | b'?' | b'&' | b'[' | b']' | b':' | b'*' => {}
                b')' => at = self.words.partner(at).unwrap_or(at),
                _ if self.is_name(at)
                    || self.words.kind(at) == Some(Kind::Annotation)
                    || matches!(self.keyword(at), "extends" | "super" | "const" | "out" | "in") => {}
                _ => return last,
            }
            let Some(before) = at.checked_sub(1) else { return last };
            at = before;
        }
        last
    }

    /// Whether a constant of the enum around is due at `at`, or at the annotations in front of it.
    pub(super) fn starts_constant(&self, at: usize) -> bool {
        let Some(before) = self.before_annotations(at).checked_sub(1) else { return false };
        matches!(self.mark(before), b'{' | b',' | b';')
            || self.keyword(before) == "case"
            || (self.powershell && self.words.is_first(at))
    }

    /// The first of the annotations or attributes right in front of `at`, as `@A` in `@A @b.C(1) name` and `[` in
    /// `[A] name`; `at` itself without any.
    pub(super) fn before_annotations(&self, at: usize) -> usize {
        let mut first = at;
        for _ in 0..REACH {
            let Some(last) = first.checked_sub(1) else { break };
            let open = self.words.partner(last).filter(|open| *open < last);
            first = match (self.mark(last), open) {
                (b']', Some(open)) if self.rust && self.mark_before(open) == b'#' => open - 1,
                (b']', Some(open)) if self.language.name == "C#" => open,
                (b')', Some(open)) => match open.checked_sub(1).and_then(|name| self.annotation(name)) {
                    Some(start) => start,
                    None => break,
                },
                _ => match self.annotation(last) {
                    Some(start) => start,
                    None => break,
                },
            };
        }
        first
    }

    /// The word behind the annotation at `at`, as behind `@A`, `@a.B(1)` and `@field:B`.
    pub(super) fn after_annotation(&self, at: usize) -> usize {
        let mut next = at + 1;
        for _ in 0..REACH {
            let joins = self.mark(next) == b'.' || (self.kotlin && self.mark(next) == b':' && self.words.touch(at));
            if !joins || !self.is_name(next + 1) || !self.words.touch(next) {
                break;
            }
            next += 2;
        }
        next = self.after_angles(next);
        self.words.partner(next).filter(|_| self.mark(next) == b'(').map_or(next, |end| end + 1)
    }

    /// Where the annotation starts whose name ends at `last`: `@A`, `@a.b.C`.
    fn annotation(&self, last: usize) -> Option<usize> {
        let mut at = last;
        for _ in 0..REACH {
            if self.words.kind(at) == Some(Kind::Annotation) {
                return Some(at);
            }
            if !self.is_name(at) || !matches!(self.mark_before(at), b'.' | b':') {
                break;
            }
            at = at.checked_sub(2)?;
        }
        None
    }
}
