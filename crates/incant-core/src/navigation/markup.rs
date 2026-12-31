//! What the attributes of XML and HTML are to the outline and to names in code.

use crate::syntax::{Grammar, Highlighter, Kind, Language, Token};

/// How well an attribute names its element, which goes by the highest number when it has several; nothing for others.
/// Both are given in small letters in HTML, and the element without a prefix.
pub(super) fn named_by(is_html: bool, element: &str, attribute: &str) -> Option<u8> {
    Some(match attribute {
        "name" | "Name" | "android:name" => {
            // Parts of a schema refer to each other by name, whatever their `id` is.
            let is_schema =
                matches!(element, "element" | "attribute" | "complexType" | "simpleType" | "group" | "attributeGroup");
            if is_schema { 4 } else { 2 }
        }
        "id" | "xml:id" => 3,
        _ if is_html => return None,
        "Id" | "ID" | "fx:id" | "wsu:Id" | "rdf:ID" | "x:Name" | "x:Key" | "android:id" => 3,
        "match" if element == "template" => 1,
        _ => return None,
    })
}

/// A name without the prefix of its namespace.
pub(super) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Takes the names of attributes out of the names, given all tokens of a line of a document. `start` is the language
/// that the line starts in.
pub(super) fn hide_attributes(document: &Language, start: &Language, line: &str, tokens: &mut [Token]) {
    if document.grammar != Grammar::Markup {
        return;
    }
    let text = |t: &Token| &line[t.start as usize..t.end as usize];
    // What follows a tag may be a script, whose properties are names.
    let mut in_code = start.grammar != Grammar::Markup;
    for t in tokens {
        match t.kind {
            Kind::Punctuation if text(t) == ">" => in_code = true,
            Kind::Punctuation if text(t).starts_with('<') => in_code = false,
            Kind::Property if !in_code => t.kind = Kind::Keyword,
            _ => {}
        }
    }
}

/// Makes names of the values that may name an element, for the outline.
pub(super) fn show_names(document: &Language, line: &str, tokens: &mut [Token]) {
    if document.grammar != Grammar::Markup {
        return;
    }
    let is_html = document.embeds;
    for at in 2..tokens.len() {
        let text = |at: usize| &line[tokens[at].start as usize..tokens[at].end as usize];
        // `@name="f()"` and `[id]="a.b"` hold code.
        let has_mark = at > 2
            && tokens[at - 3].end == tokens[at - 2].start
            && !matches!(tokens[at - 3].kind, Kind::String | Kind::Punctuation);
        if tokens[at].kind != Kind::String || tokens[at - 2].kind != Kind::Property || text(at - 1) != "=" || has_mark {
            continue;
        }
        let attribute = text(at - 2);
        let lower;
        let attribute = if is_html && attribute.contains(|c: char| c.is_ascii_uppercase()) {
            lower = attribute.to_ascii_lowercase();
            &lower
        } else {
            attribute
        };
        // Which element this is does not matter yet.
        if named_by(is_html, "template", attribute).is_none() {
            continue;
        }
        let whole = text(at);
        let quote = usize::from(whole.starts_with(['"', '\'']));
        let end = whole.len() - quote;
        // One that goes on below names nothing.
        if quote == 1 && (end == 0 || whole.as_bytes()[0] != whole.as_bytes()[end]) {
            continue;
        }
        let mut name = whole[quote..end].trim();
        if !is_html {
            name = resource(name).map_or(name, |(_, name)| name);
        }
        if !name.is_empty() {
            let start = tokens[at].start + (name.as_ptr() as usize - whole.as_ptr() as usize) as u32;
            tokens[at] = Token { start, end: start + name.len() as u32, kind: Kind::Name };
        }
    }
}

/// Bytes in front of a place that show an `=` before it.
const NEAR: usize = 100;

/// Whether what is typed at `at` of a line may be the name of an attribute. The place is in a tag or in code.
pub(crate) fn is_at_attribute(highlighter: &Highlighter, number: usize, line: &str, at: usize) -> bool {
    if highlighter.language().grammar != Grammar::Markup || at > line.len() {
        return false;
    }
    let (from, start) = highlighter.place_before(number, line, at.saturating_sub(NEAR));
    let mut tokens = Vec::new();
    highlighter.tokens_in(number, line, from..at, &mut tokens);
    tokens.truncate(tokens.partition_point(|t| t.end as usize <= at));
    let is = |t: &Token, mark: &str| line[t.start as usize..t.end as usize].starts_with(mark);
    let is_mark = |t: &&Token| t.kind == Kind::Punctuation && (is(t, "<") || is(t, ">"));
    let in_tag = tokens.iter().rfind(is_mark).map_or(start.grammar == Grammar::Markup, |t| is(t, "<"));
    in_tag && !tokens.last().is_some_and(|t| is(t, "="))
}

/// The kind and the name in `@+id/name` and `@style/name`, as Android refers to what it calls resources.
pub(super) fn resource(value: &str) -> Option<(&str, &str)> {
    let path = value.strip_prefix("@+").or(value.strip_prefix('@'))?;
    let (kind, name) = path.rsplit_once('/')?;
    let is_kind = kind.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'_'));
    (is_kind && !kind.is_empty() && !name.contains(char::is_whitespace)).then_some((kind, name))
}
