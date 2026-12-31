//! Declarations of XML and HTML: elements that have a name, and headings by their text. Elements inside of a listed one
//! are a step deeper. The code in scripts and style sheets declares nothing here.

use super::super::markup::{local, named_by};
use super::{OutlineReader, SymbolKind};
use crate::syntax::Kind;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::ops::Range;

const NONE: u32 = u32::MAX;

/// An element whose end tag has not come. There may be millions of them, so it is small.
struct Element {
    /// The hash of its name.
    name: u64,
    /// The place in the list of the one around it that has the same name; [`NONE`] when there is none.
    before: u32,
    /// How many listed elements there are up to it.
    depth: u32,
}

/// An element that goes by its text.
struct Title {
    element: usize,
    depth: u32,
    /// Where the text that comes next starts; [`usize::MAX`] in a tag.
    from: usize,
    found: Option<Range<usize>>,
}

#[derive(Default)]
pub(super) struct Elements {
    // The word that names the element whose tag is read.
    tag: Option<usize>,
    // The value that names it, and how well that does.
    own: Option<(usize, u8)>,
    // Innermost last.
    open: Vec<Element>,
    // The innermost open one of each name.
    last: HashMap<u64, u32>,
    title: Option<Title>,
    // The element that is read and holds no others.
    text: Option<&'static str>,
    hasher: RandomState,
}

impl Elements {
    fn hash(&self, name: &str) -> u64 {
        self.hasher.hash_one(name)
    }

    /// The place of the innermost open element with one of these names.
    fn last_of(&self, names: &[&str]) -> Option<u32> {
        names.iter().filter_map(|name| self.last.get(&self.hash(name)).copied()).max()
    }

    fn push(&mut self, name: &str, depth: u32) {
        let name = self.hash(name);
        let before = self.last.insert(name, self.open.len() as u32).unwrap_or(NONE);
        self.open.push(Element { name, before, depth });
    }

    /// Ends the element at `at` and all inside of it.
    fn close(&mut self, at: u32) {
        let ended = &self.open[at as usize..];
        if ended.len() > self.last.capacity() {
            // Millions may end at once, and going from one to the next of the same name takes no search.
            self.last.retain(|_, last| {
                while *last != NONE && *last >= at {
                    *last = self.open[*last as usize].before;
                }
                *last != NONE
            });
        } else {
            for element in ended.iter().rev() {
                match element.before {
                    NONE => self.last.remove(&element.name),
                    before => self.last.insert(element.name, before),
                };
            }
        }
        self.open.truncate(at as usize);
    }
}

/// Elements of HTML that hold nothing and have no end tag.
#[rustfmt::skip]
const EMPTY: &[&str] = &[
    "area", "base", "basefont", "br", "col", "embed", "frame", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Elements of HTML in which marks of elements are text, or code.
pub(in crate::navigation) const TEXT: &[&str] =
    &["script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes"];

/// Elements of HTML that end a paragraph.
#[rustfmt::skip]
const BLOCKS: &[&str] = &[
    "address", "article", "aside", "blockquote", "center", "details", "dir", "div", "dl", "fieldset", "figcaption",
    "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hgroup", "hr", "main", "menu", "nav",
    "ol", "p", "pre", "search", "section", "table", "ul",
];

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// Those that keep a paragraph around them open.
const KEEPS: &[&str] = &["td", "th", "button", "caption", "object", "template", "marquee", "applet"];

/// The elements of HTML that need no end tag before `name` starts, and those around `name` that keep the ones outside
/// of them open. Paragraphs are left out.
fn ends(name: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match name {
        "li" => (&["li"], &["ul", "ol", "menu", "dir"]),
        "dt" | "dd" => (&["dt", "dd"], &["dl"]),
        "td" | "th" => (&["td", "th"], &["table", "tr"]),
        "tr" => (&["tr", "caption", "colgroup"], &["table"]),
        "thead" | "tbody" | "tfoot" => (&["thead", "tbody", "tfoot", "caption", "colgroup"], &["table"]),
        "option" => (&["option"], &["select", "datalist", "optgroup"]),
        "optgroup" => (&["optgroup", "option"], &["select"]),
        "rt" | "rp" => (&["rt", "rp"], &["ruby"]),
        _ => return None,
    })
}

/// What an element is, by its name without a prefix.
pub(in crate::navigation) fn kind_of(element: &str) -> SymbolKind {
    match element {
        "complexType" | "simpleType" | "portType" | "class" | "interface" | "enum" => SymbolKind::Type,
        "target" | "macrodef" | "template" | "function" | "operation" | "method" => SymbolKind::Function,
        "attribute" | "field" | "column" | "property" | "option" | "part" | "data" => SymbolKind::Member,
        _ => SymbolKind::Variable,
    }
}

/// Where the text in what stands between two tags is, without comments.
fn bare(text: &str) -> Range<usize> {
    let (mut start, mut end) = (0, text.len());
    loop {
        let rest = &text[start..end];
        let trimmed = rest.trim_start();
        start += rest.len() - trimmed.len();
        start += match trimmed.strip_prefix("<!--") {
            Some(comment) => comment.find("-->").map_or(trimmed.len(), |at| at + 7),
            None if trimmed.starts_with("&nbsp;") => 6,
            None => break,
        };
    }
    loop {
        let trimmed = text[start..end].trim_end();
        end = start + trimmed.len();
        let comment = || trimmed.ends_with("-->").then(|| trimmed.rfind("<!--")).flatten();
        match trimmed.strip_suffix("&nbsp;").map(str::len).or_else(comment) {
            Some(length) => end = start + length,
            None => return start..end,
        }
    }
}

/// Whether an element that holds no others holds code, whose colors show where it ends.
pub(in crate::navigation) fn is_code(element: &str) -> bool {
    matches!(element, "script" | "style")
}

impl OutlineReader {
    fn is_html(&self) -> bool {
        self.language.embeds
    }

    /// The name of an element as it is compared.
    fn element(&self, word: usize) -> String {
        let name = self.words.text(word);
        if self.is_html() { name.to_ascii_lowercase() } else { name.to_owned() }
    }

    pub(super) fn markup(&mut self, at: usize) {
        match self.words.kind(at) {
            Some(Kind::Punctuation) => {}
            Some(Kind::Name) if self.elements.tag.is_some() && self.mark_before(at) == b'=' => return self.value(at),
            _ => return,
        }
        if self.words.text(at).starts_with('<') && self.words.kind(at + 1) == Some(Kind::Keyword) {
            match self.elements.text {
                // A tag shows that code is over, also where it had no end.
                Some(name) if self.words.is(at, "</") && self.element(at + 1) == name || is_code(name) => {
                    self.elements.text = None;
                }
                Some(_) => return,
                None => self.read_title(self.words.start(at)),
            }
            if let Some(title) = &mut self.elements.title {
                title.from = usize::MAX;
            }
            self.elements.tag = None;
            match self.words.text(at) {
                "<" => (self.elements.tag, self.elements.own) = (Some(at + 1), None),
                "</" => {
                    let name = self.element(at + 1);
                    let own = [&*name];
                    let is_heading = self.is_html() && HEADINGS.contains(&own[0]);
                    if let Some(open) = self.elements.last_of(if is_heading { HEADINGS } else { &own }) {
                        self.close(open);
                    }
                }
                _ => {}
            }
        } else if self.mark(at) == b'>' && self.elements.text.is_none() {
            let end = self.words.end(at);
            if let Some(title) = &mut self.elements.title {
                title.from = end;
            }
            if let Some(tag) = self.elements.tag.take() {
                let is_empty = self.mark_before(at) == b'/' && self.words.touch(at - 1);
                self.start_element(tag, end, is_empty);
            }
        }
    }

    /// Takes a value that may name the element.
    fn value(&mut self, at: usize) {
        let (Some(tag), true) = (self.elements.tag, at > 1) else { return };
        let (element, attribute) = (self.element(tag), self.element(at - 2));
        if let Some(fit) = named_by(self.is_html(), local(&element), &attribute)
            && self.elements.own.is_none_or(|own| own.1 < fit)
        {
            self.elements.own = Some((at, fit));
        }
    }

    /// Declares the element whose tag ends at `end`.
    fn start_element(&mut self, tag: usize, end: usize, is_empty: bool) {
        let (name, is_html) = (self.element(tag), self.is_html());
        if is_html {
            if let Some((ended, around)) = ends(&name) {
                self.close_all(ended, around);
            }
            if BLOCKS.contains(&&*name) || matches!(&*name, "li" | "dt" | "dd") {
                self.close_all(&["p"], KEEPS);
            }
            let innermost = self.elements.open.len().wrapping_sub(1) as u32;
            if HEADINGS.contains(&&*name) && self.elements.last_of(HEADINGS) == Some(innermost) {
                self.close(innermost);
            }
        }
        let mut depth = self.elements.open.last().map_or(0, |element| element.depth);
        let refers = match local(&name) {
            "meta" | "param" => is_html,
            "call-template" | "with-param" | "include" | "exclude" => !is_html,
            _ => false,
        };
        if let Some((value, _)) = self.elements.own.filter(|_| !refers) {
            self.top_mut().depth = depth;
            self.add(value, kind_of(local(&name)), 0);
            depth += 1;
        }
        if is_empty || is_html && EMPTY.contains(&&*name) {
            return;
        }
        let parent = |parent: &str| self.elements.open.last().is_some_and(|e| e.name == self.elements.hash(parent));
        let has_title = match &*name {
            _ if HEADINGS.contains(&&*name) => is_html,
            // Maven calls things by an element in them.
            "artifactId" => !is_html,
            "id" => !is_html && (parent("profile") || parent("execution")),
            _ => false,
        };
        if has_title {
            self.end_title();
            let element = self.elements.open.len();
            self.elements.title = Some(Title { element, depth, from: end, found: None });
        }
        // A drawing has titles as well, but these may hold others.
        if is_html && (name != "title" || self.elements.last_of(&["svg"]).is_none()) {
            self.elements.text = TEXT.iter().copied().find(|text| *text == name);
        }
        self.elements.push(&name, depth);
    }

    /// Ends the open elements with one of these names, up to one of those `around`.
    fn close_all(&mut self, ended: &[&str], around: &[&str]) {
        while let Some(open) = self.elements.last_of(ended)
            && self.elements.last_of(around).is_none_or(|around| around < open)
        {
            self.close(open);
        }
    }

    /// Declares a heading that has no end at the end of the text.
    pub(super) fn end_markup(&mut self) {
        if self.elements.text.is_none() {
            self.read_title(self.words.text_len());
        }
        self.end_title();
    }

    fn close(&mut self, open: u32) {
        self.elements.close(open);
        if self.elements.title.as_ref().is_some_and(|title| title.element >= open as usize) {
            self.end_title();
        }
    }

    /// Takes the text up to the tag at `to` into the title that is read.
    fn read_title(&mut self, to: usize) {
        let Some(title) = self.elements.title.as_mut().filter(|title| title.from <= to) else { return };
        let text = bare(self.words.slice(title.from..to));
        if !text.is_empty() {
            let (start, end) = (title.from + text.start, title.from + text.end);
            title.found = Some(title.found.as_ref().map_or(start, |found| found.start)..end);
        }
    }

    /// Declares an element by its text, up to the end of the first line of it.
    fn end_title(&mut self) {
        if let Some(Title { depth, found: Some(found), .. }) = self.elements.title.take() {
            self.top_mut().depth = depth;
            self.add_range(found.start..self.words.end_of_line(found.start, found.end), SymbolKind::Module, 0);
        }
    }
}
