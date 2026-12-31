//! Names that Groovy declares without a word such as `def`. No mark tells there where a statement ends, and `add sum, 3`
//! is a call, so what stands before a name on its line decides.

use super::{OutlineReader, ScopeKind};
use crate::navigation::SymbolKind;
use crate::syntax::Kind;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

impl OutlineReader {
    /// `Type name`, `final name`, `Type name(...)`, constructors, and what a script assigns to.
    pub(super) fn groovy_name(&mut self, at: usize) {
        let (open, next) = (at + 1, self.mark(at + 1));
        let in_code = self.in_code();
        let outside = !in_code && self.at_bracket_depth();
        let assigns = next == b'=' && !["==", "=~", "=>"].iter().any(|pair| self.words.is_pair(open, pair));
        let before = at.checked_sub(1).filter(|_| !self.words.is_first(at) && !self.words.follows_literal(at));
        let lead = before.map_or("", |before| self.keyword(before));
        let is_marked = matches!(
            lead,
            "abstract"
                | "final"
                | "private"
                | "protected"
                | "public"
                | "static"
                | "synchronized"
                | "transient"
                | "volatile"
        );
        // In code a name in small letters calls, and so does `list.add`.
        let is_typed = before.is_some_and(|before| {
            let calls = matches!(self.words.kind(before), Some(Kind::Name | Kind::Function | Kind::Property));
            self.is_type_end(before) && (self.in_type() && outside || !calls)
        });
        if next == b'(' {
            let constructs =
                self.in_type() && self.is_named_as_owner(at) && lead != "new" && self.mark_before(at) != b'.';
            if outside && (constructs || is_marked || is_typed) {
                self.add_owner(at, SymbolKind::Function, ScopeKind::Function);
                self.parameters(open);
            }
            return;
        }
        if before.is_none() {
            if outside && self.scope() == 0 && assigns && self.words.is_first(at) && self.is_new(at) {
                self.add_value(at);
            }
            return;
        }
        let walks = self.loops == self.brackets && (next == b':' || self.is(open, "in"));
        let ends = assigns || walks || matches!(next, b';' | b',' | b')' | b'}') || self.words.is_first(open);
        let declares = is_marked || is_typed || (walks && self.mark_before(at) == b'(');
        // Parameters were declared with their function, and are no names of the script.
        let is_own = self.pending.last().is_none_or(|p| p.1 >= self.brackets) || self.at_bracket_depth();
        if ends && declares && is_own {
            self.add_value(at);
            if (self.at_bracket_depth() || self.loops == self.brackets) && matches!(next, b'=' | b',') {
                self.start_list();
            }
        }
    }

    /// Whether the line that starts at `at` does not go on with the head of a class or a function, which has no body then.
    pub(super) fn starts_groovy_statement(&self, at: usize) -> bool {
        let goes_on = |at: usize| matches!(self.keyword(at), "extends" | "implements" | "permits" | "throws");
        self.starts_statement(at) && !goes_on(at) && !goes_on(at.wrapping_sub(1))
    }

    /// Whether nothing in the script around has the name at `at` yet.
    fn is_new(&self, at: usize) -> bool {
        !self.known.contains(&hash(self.words.text(at)))
    }
}

/// Of a name of the script, as another value for it declares nothing.
pub(super) fn hash(name: &str) -> u64 {
    BuildHasherDefault::<DefaultHasher>::default().hash_one(name)
}
