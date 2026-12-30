//! Which attributes of XML and HTML hold names, and where the element is that one refers to.

use super::{Outline, Symbol, SymbolKind, hash};
use crate::syntax::{Grammar, Kind, Language, Token};
use crate::text::Text;
use std::ops::Range;

/// Bytes in front of a name in which the attribute it belongs to is looked for.
const NEAR: usize = 1000;

/// How an attribute holds names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    /// The name of its element; the element goes by the highest number when it has several.
    Own(u8),
    /// Another one: all of the value.
    One,
    /// Several, with blanks or commas between them.
    Several,
    /// The same, each behind the prefix of its namespace.
    Prefixed,
    /// The one behind `#`.
    Fragment,
}

/// What an attribute of an element holds. Both are given in small letters in HTML, and the element without a prefix. One
/// whose name stands on a line above is given as an empty text, and may be any.
pub(super) fn held_by(is_html: bool, element: &str, attribute: &str) -> Option<Holds> {
    let of = |names: &[&str]| element.is_empty() || names.contains(&element);
    Some(match attribute {
        "name" | "Name" | "android:name" => {
            // Parts of a schema refer to each other by name, whatever their `id` is.
            let is_schema = !is_html
                && matches!(
                    element,
                    "element" | "attribute" | "complexType" | "simpleType" | "group" | "attributeGroup"
                );
            Holds::Own(if is_schema { 4 } else { 2 })
        }
        "id" | "xml:id" => Holds::Own(3),
        "refid" | "idref" => Holds::One,
        "for"
        | "aria-activedescendant"
        | "aria-controls"
        | "aria-describedby"
        | "aria-details"
        | "aria-errormessage"
        | "aria-flowto"
        | "aria-labelledby"
        | "aria-owns" => Holds::Several,
        "href" | "xlink:href" | "usemap" | "data-target" | "data-bs-target" => Holds::Fragment,
        "ref" if is_html => Holds::One,
        "commandfor" | "form" | "headers" | "itemref" | "list" | "popovertarget" if is_html => Holds::Several,
        _ if is_html => return None,
        "Id" | "ID" | "fx:id" | "wsu:Id" | "rdf:ID" | "x:Name" | "x:Key" | "android:id" => Holds::Own(3),
        "match" if of(&["template"]) => Holds::Own(1),
        // Ant and Spring.
        "bean" | "factory-bean" | "parent" => Holds::One,
        "default" if of(&["project"]) => Holds::One,
        "target" if of(&["ant", "antcall"]) => Holds::One,
        "depends" | "depends-on" => Holds::Several,
        // Schemas and descriptions of services.
        "ref" | "refer" | "substitutionGroup" | "itemType" | "memberTypes" => Holds::Prefixed,
        "type" if of(&["element", "attribute", "part", "binding"]) => Holds::Prefixed,
        "base" if of(&["extension", "restriction"]) => Holds::Prefixed,
        "element" if of(&["part"]) => Holds::Prefixed,
        "message" if of(&["input", "output", "fault", "header"]) => Holds::Prefixed,
        "binding" if of(&["port"]) => Holds::Prefixed,
        _ => return None,
    })
}

/// A name without the prefix of its namespace.
pub(super) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Makes names of what stands in the values of attributes, given all tokens of a line of a document, and none of the
/// attributes themselves. `start` is the language that the line starts in.
pub(super) fn show_names(document: &Language, start: &Language, line: &str, tokens: &mut Vec<Token>) {
    if document.grammar != Grammar::Markup {
        return;
    }
    let is_html = document.embeds;
    let text = |t: &Token| &line[t.start as usize..t.end as usize];
    let lower = |name: &str| if is_html { name.to_ascii_lowercase() } else { name.to_owned() };
    // The element whose tag is being read. Its name is empty when it stands on a line above.
    let mut element = (start.grammar == Grammar::Markup).then(String::new);
    // What follows a tag may be a script, whose properties are names.
    let mut in_code = start.grammar != Grammar::Markup;
    // `@name="f()"` and `[id]="a.b"` hold code.
    let has_mark = |tokens: &[Token], at: usize| {
        at > 0
            && tokens[at - 1].end == tokens[at].start
            && !matches!(tokens[at - 1].kind, Kind::String | Kind::Punctuation)
    };
    let mut more = Vec::new();
    for at in 0..tokens.len() {
        let t = tokens[at];
        match t.kind {
            Kind::Punctuation if text(&t) == ">" => (element, in_code) = (None, true),
            Kind::Punctuation if text(&t).starts_with('<') => {
                in_code = false;
                let name = tokens.get(at + 1).filter(|next| next.kind == Kind::Keyword && text(&t) == "<");
                element = name.map(|name| lower(local(text(name))));
            }
            Kind::Property if !in_code => tokens[at].kind = Kind::Keyword,
            Kind::String if at > 1 && text(&tokens[at - 1]) == "=" && !has_mark(tokens, at - 2) => {
                let Some(element) = &element else { continue };
                let attribute = text(&tokens[at - 2]);
                let mut is_first = true;
                names_in(is_html, element, &lower(attribute), text(&t), |name| {
                    let (start, end) = (t.start + name.start as u32, t.start + name.end as u32);
                    let name = Token { start, end, kind: Kind::Name };
                    if std::mem::take(&mut is_first) { tokens[at] = name } else { more.push(name) }
                });
            }
            _ => {}
        }
    }
    if !more.is_empty() {
        tokens.append(&mut more);
        tokens.sort_by_key(|t| t.start);
    }
}

/// Whether what is typed at the end of `before`, the start of a line, may be the name of an attribute. The place is in a
/// tag or in code. `tokens` are those of the line.
pub(crate) fn is_at_attribute(document: &Language, start: &Language, before: &str, tokens: &[Token]) -> bool {
    let tokens = &tokens[..tokens.partition_point(|t| t.end as usize <= before.len())];
    let is = |t: &Token, mark: &str| before[t.start as usize..t.end as usize].starts_with(mark);
    let is_mark = |t: &&Token| t.kind == Kind::Punctuation && (is(t, "<") || is(t, ">"));
    let in_tag = tokens.iter().rfind(is_mark).map_or(start.grammar == Grammar::Markup, |t| is(t, "<"));
    document.grammar == Grammar::Markup && in_tag && !tokens.last().is_some_and(|t| is(t, "="))
}

/// Finds the names in the value of an attribute, given with its quotes. One that goes on below has none.
fn names_in(is_html: bool, element: &str, attribute: &str, value: &str, mut take: impl FnMut(Range<usize>)) {
    let from = usize::from(value.starts_with(['"', '\'']));
    let to = value.len() - from;
    if from == 1 && (to == 0 || value.as_bytes()[0] != value.as_bytes()[to]) {
        return;
    }
    let value = &value[from..to];
    let mut take = |name: Range<usize>| {
        if !name.is_empty() {
            take(from + name.start..from + name.end);
        }
    };
    if let Some(name) = resource(value).filter(|_| !is_html) {
        return take(value.len() - name.len()..value.len());
    }
    match held_by(is_html, element, attribute) {
        Some(Holds::Own(_) | Holds::One) => {
            let start = value.len() - value.trim_start().len();
            take(start..start.max(value.trim_end().len()));
        }
        Some(Holds::Fragment) if value.starts_with('#') => take(1..value.len()),
        Some(Holds::Several) => parts(value).for_each(take),
        Some(Holds::Prefixed) => {
            for part in parts(value) {
                let name = local(&value[part.clone()]);
                // Those of the schema language are declared nowhere.
                if !matches!(&value[part.start..part.end - name.len()], "xs:" | "xsd:") {
                    take(part.end - name.len()..part.end);
                }
            }
        }
        // `fill="url(#a)"` and `style="fill: url('#a')"` in drawings.
        _ => {
            for (at, mark) in value.match_indices("url(") {
                let rest = value[at + mark.len()..].trim_start_matches(['"', '\'']);
                let Some(name) = rest.strip_prefix('#') else { continue };
                let start = value.len() - name.len();
                let length = name.find([')', '(', '"', '\'', ' ', ';']).unwrap_or(0);
                take(start..start + length);
            }
        }
    }
}

/// The name in `@+id/name` and `@style/name`, as Android refers to what it calls resources.
fn resource(value: &str) -> Option<&str> {
    let path = value.strip_prefix("@+").or(value.strip_prefix('@'))?;
    let (kind, name) = path.rsplit_once('/')?;
    let is_kind = kind.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'_'));
    (is_kind && !kind.is_empty() && !name.contains(char::is_whitespace)).then_some(name)
}

/// The words of a list.
fn parts(value: &str) -> impl Iterator<Item = Range<usize>> {
    let mut next = 0;
    value.split([' ', '\t', ',']).map(move |part| {
        let at = next;
        next += part.len() + 1;
        at..at + part.len()
    })
}

/// The attribute whose value a name at `at` is in, by what stands before it on its line.
fn attribute_of(text: &Text, at: usize) -> Option<String> {
    let start = text.line_start(text.line_of(at)).max(text.clamp(at.saturating_sub(NEAR)));
    let before = text.slice(start..at);
    before.rsplit_once('=')?.0.split_whitespace().next_back().map(str::to_ascii_lowercase)
}

impl Outline {
    /// The elements that a name in the value of an attribute may refer to. Names in scripts and style
    /// sheets mean none.
    pub(super) fn elements(&self, text: &Text, word: &Range<usize>) -> Vec<usize> {
        // The scopes are the scripts and style sheets.
        if self.scopes[1..].iter().any(|code| (code.start as usize..code.end as usize).contains(&word.start)) {
            return Vec::new();
        }
        if let Ok(own) = self.symbols.binary_search_by_key(&word.start, |s| s.start) {
            return vec![own];
        }
        let name = text.slice(word.clone());
        let hash = hash(&name);
        // Headings are called by no name.
        let is_named = |s: &Symbol| {
            s.hash == hash
                && s.kind != SymbolKind::Module
                && s.end - s.start == name.len()
                && text.slice(s.start..s.end) == name
        };
        let named: Vec<_> = (0..self.symbols.len()).filter(|&i| is_named(&self.symbols[i])).collect();
        // In a schema an element and its type often have the same name.
        let is_type = |name: String| matches!(local(&name), "type" | "base" | "itemtype" | "membertypes");
        let wants_type = attribute_of(text, word.start).is_some_and(is_type);
        let fits = |&i: &usize| (self.symbols[i].kind == SymbolKind::Type) == wants_type;
        if named.iter().any(fits) { named.into_iter().filter(fits).collect() } else { named }
    }
}
