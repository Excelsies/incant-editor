//! Finds a name in the text of a file that is not open, in one pass over it.

use super::quoted::{Name, Running, is_sql};
use super::words::{Words, behind_quotes, follow};
use super::{Symbol, SymbolKind, is_name, last_of, may_ignore_case, names_ignore_case, reader::OutlineReader};
use crate::syntax::{Language, Lexer, Shape, State, Token};
use std::ops::Range;

/// Where a name stands in the code of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    /// Its line, without the line break.
    pub around: Range<usize>,
    /// What it declares there.
    pub declares: Option<SymbolKind>,
}

/// How much of a text is read without a use before its words are not kept any more. They take several times the memory of
/// the text, and a name that is only in comments needs none.
const PATIENCE: usize = 1024 * 1024;

/// The first `most` places from `from` on at which `name` stands in the code of `text`, in order: those that
/// [`super::uses`] finds in a document, with what the outline says of them. In SQL a name may have its double quotes.
pub fn scan(text: &str, language: &'static Language, name: &str, from: usize, most: usize) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let Some(last) = last_of(may_ignore_case(language), text, name).filter(|_| !name.is_empty()) else { return found };
    let has_outline = language.shape != Shape::None;
    let lexer = Lexer::new(language);
    let (mut words, mut tokens) = (has_outline.then(|| Words::over(text)), Vec::new());
    let (mut state, mut start) = (State::default(), 0);
    let mut quotes = Running::new(text, &lexer);
    for (number, whole) in text.split_inclusive('\n').enumerate() {
        // Without a use there is nothing to tell of the rest, and nothing more to find without words to keep.
        if start > last && (found.is_empty() || words.is_none()) {
            break;
        }
        let line = without_break(whole);
        let own = lexer.language_of(line, state);
        let holds = found.len() < most && start + line.len() > from && super::holds(names_ignore_case(own), line, name);
        let quotes = quotes.as_mut().filter(|_| is_sql(own));
        if holds || words.is_some() || quotes.is_some() {
            state = follow(&lexer, line, state, &mut tokens);
        } else {
            state = lexer.follow(line, state, None);
        }
        let settled = quotes.and_then(|q| q.read(start, line, behind_quotes(language, line, &mut tokens)));
        if holds {
            let name = Name::asked(own, name);
            let is_use = |t: &&Token| {
                let (at, end) = (t.start as usize, t.end as usize);
                start + at >= from && is_name(t.kind) && Name::at(own, line, at..end).is_same(name, own)
            };
            found.extend(settled.as_ref().unwrap_or(&tokens).iter().filter(is_use).take(most - found.len()).map(|t| {
                Found {
                    start: start + t.start as usize,
                    end: start + t.end as usize,
                    line: number,
                    around: start..start + line.len(),
                    declares: None,
                }
            }));
        }
        start += whole.len();
        if found.is_empty() && start > PATIENCE {
            words = None;
        }
        if let Some(words) = &mut words {
            words.take_line(whole, &tokens);
        }
    }
    if has_outline && !found.is_empty() {
        let words = words.unwrap_or_else(|| words_of(text, &lexer));
        let symbols = OutlineReader::declared(language, words);
        for place in &mut found {
            let declared = symbols.binary_search_by_key(&place.start, |s: &Symbol| s.start);
            // A rule is declared by all of its selector, not by the name it starts with.
            place.declares = declared.ok().filter(|&i| symbols[i].end == place.end).map(|i| symbols[i].kind);
        }
    }
    found
}

/// The words of all of a text.
fn words_of(text: &str, lexer: &Lexer) -> Words {
    let (mut words, mut tokens, mut state) = (Words::over(text), Vec::new(), State::default());
    for whole in text.split_inclusive('\n') {
        let line = without_break(whole);
        state = follow(lexer, line, state, &mut tokens);
        words.take_line(whole, &tokens);
    }
    words
}

pub(super) fn without_break(line: &str) -> &str {
    line.strip_suffix('\n').map_or(line, |line| line.strip_suffix('\r').unwrap_or(line))
}
