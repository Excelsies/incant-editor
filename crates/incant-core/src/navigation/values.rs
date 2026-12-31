//! Names in the values of attributes: what a value names, and the others of the file that name the same. Two of them are
//! one name only when the tables here say that both name the same kind of thing; no word of a script is one of them.

use super::markup::{local, resource};
use super::reader::{TEXT, is_code, kind_of};
use super::{SymbolKind, hash};
use crate::syntax::{Grammar, Highlighter, Kind, Token};
use crate::text::Text;
use std::collections::HashMap;
use std::ops::Range;

/// A place in the file that holds a name, and what it declares there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub start: usize,
    pub end: usize,
    pub declares: Option<SymbolKind>,
}

/// What a value names. Those of different kinds are different names, whatever their text is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Thing {
    /// An element, by its id; in Spring also by the names of a bean.
    Id,
    /// In HTML.
    Field,
    Frame,
    Map,
    /// Of Android, each kind apart.
    Resource,
    /// Parts of a schema or of the description of a service, each namespace apart.
    Type,
    Element,
    Attribute,
    Group,
    AttributeGroup,
    Key,
    Message,
    PortType,
    Binding,
    /// Of XSLT.
    Template,
    Mode,
    AttributeSet,
    /// Of Ant.
    Target,
}

/// How the value of an attribute holds names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// All of it is one.
    One,
    /// Several with blanks between them, with these, commas or semicolons, and with commas alone.
    Words,
    List,
    Commas,
    /// The one behind `#`, which starts the value.
    Fragment,
    /// Those behind `#` in a selector.
    Selector,
    /// Those in `url(#name)`.
    Url,
    /// Those that a script in it looks for by their id.
    Script,
    /// Several, each with the prefix of its namespace.
    Prefixed,
}

/// Whether the place declares what it names, what that is, and how the value holds it.
type Rule = (bool, Thing, Holds);

/// Namespaces that have a table of their own, each as its place here. The one without a name is the first.
const NAMESPACES: [&str; 6] = [
    "",
    "http://www.w3.org/2001/XMLSchema",
    "http://schemas.xmlsoap.org/wsdl/",
    "http://www.w3.org/1999/XSL/Transform",
    "http://www.springframework.org/schema/beans",
    "http://schemas.android.com/apk/res/android",
];
/// Bytes of a line that cost as much to read as the line itself.
const LINE: usize = 60;
/// What a script calls to find an element by its id.
const LOOKS_UP: &str = "getElementById";
const NO_NAMESPACE: u32 = 0;
const SCHEMA: u32 = 1;
const SERVICE: u32 = 2;
const STYLES: u32 = 3;
const SPRING: u32 = 4;
const ANDROID: u32 = 5;
/// The namespace of a prefix that nothing declares.
const UNKNOWN: u32 = u32::MAX;

/// What the outermost element says of a file.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Root {
    #[default]
    Unread,
    Ant,
    Spring,
    /// Resources of Android, whose names are used in the text of elements as well.
    Resources,
    Other,
}

/// What an element is to those right inside of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Parent {
    /// A schema, whose parts others refer to.
    Schema,
    /// The project of Ant.
    Project,
    /// `<antcall>`.
    Call,
    Other,
}

/// The attributes that hold names in HTML, by element.
fn in_html(element: &str, attribute: &str) -> Option<Rule> {
    use Holds::*;
    use Thing::*;
    // Tag libraries give `id` and `name` meanings of their own.
    if element.contains(':') {
        return None;
    }
    let is_field = matches!(element, "input" | "select" | "textarea" | "button" | "output" | "fieldset");
    Some(match attribute {
        "id" => (true, Id, One),
        "name" => match element {
            "a" => (true, Id, One),
            "map" => (true, Map, One),
            "iframe" | "frame" | "object" => (true, Frame, One),
            _ if is_field => (true, Field, One),
            _ => return None,
        },
        "for" if matches!(element, "label" | "output") => (false, Id, Words),
        "headers" if matches!(element, "td" | "th") => (false, Id, Words),
        "list" if element == "input" => (false, Id, One),
        "form" if is_field || matches!(element, "label" | "meter" | "progress" | "object" | "img") => (false, Id, One),
        "popovertarget" | "commandfor" | "contextmenu" => (false, Id, One),
        "itemref" => (false, Id, Words),
        "usemap" => (false, Map, Fragment),
        "target" if matches!(element, "a" | "area" | "form" | "base") => (false, Frame, One),
        "formtarget" => (false, Frame, One),
        "data-target" | "data-bs-target" | "data-parent" | "data-bs-parent" => (false, Id, Selector),
        _ if attribute.starts_with("on") => (false, Id, Script),
        _ => return in_any(attribute),
    })
}

/// Those that refer to an id in HTML and in any XML.
fn in_any(attribute: &str) -> Option<Rule> {
    use Holds::*;
    Some(match attribute {
        "href" | "xlink:href" => (false, Thing::Id, Fragment),
        "aria-activedescendant"
        | "aria-controls"
        | "aria-describedby"
        | "aria-details"
        | "aria-errormessage"
        | "aria-flowto"
        | "aria-labelledby"
        | "aria-owns" => (false, Thing::Id, Words),
        "style" | "fill" | "stroke" | "filter" | "mask" | "clip-path" | "cursor" | "marker" | "marker-start"
        | "marker-mid" | "marker-end" => (false, Thing::Id, Url),
        _ => return None,
    })
}

/// Those of any XML. What a format calls so itself goes before them.
fn in_xml(attribute: &str) -> Option<Rule> {
    use Holds::*;
    Some(match attribute {
        "id" | "xml:id" | "Id" | "ID" | "wsu:Id" => (true, Thing::Id, One),
        "idref" | "IDREF" | "refid" | "linkend" => (false, Thing::Id, One),
        "idrefs" | "IDREFS" | "linkends" => (false, Thing::Id, Words),
        "URI" => (false, Thing::Id, Fragment),
        _ => return in_any(attribute),
    })
}

/// Those of a schema. What is declared deeper inside has no other name in the file that means it.
fn in_schema(element: &str, attribute: &str, around: Parent) -> Option<Rule> {
    use Holds::*;
    use Thing::*;
    let part = match element {
        "element" => Element,
        "attribute" => Attribute,
        "group" => Group,
        "attributeGroup" => AttributeGroup,
        "complexType" | "simpleType" => Type,
        "key" | "unique" | "keyref" => Key,
        "alternative" | "extension" | "restriction" | "list" | "union" => Type,
        _ => return None,
    };
    Some(match attribute {
        "name" if matches!(element, "key" | "unique") => (true, Key, One),
        "name" if around == Parent::Schema => (true, part, One),
        "ref" if matches!(part, Element | Attribute | Group | AttributeGroup) => (false, part, Prefixed),
        "type" if matches!(element, "element" | "attribute" | "alternative") => (false, Type, Prefixed),
        "base" if matches!(element, "extension" | "restriction") => (false, Type, Prefixed),
        "itemType" if element == "list" => (false, Type, Prefixed),
        "memberTypes" if element == "union" => (false, Type, Prefixed),
        "substitutionGroup" if element == "element" => (false, Element, Prefixed),
        "refer" if element == "keyref" => (false, Key, Prefixed),
        _ => return None,
    })
}

/// Those of a service described in WSDL 1.1.
fn in_service(element: &str, attribute: &str) -> Option<Rule> {
    use Holds::*;
    use Thing::*;
    Some(match (element, attribute) {
        ("message", "name") => (true, Message, One),
        ("portType", "name") => (true, PortType, One),
        ("binding", "name") => (true, Binding, One),
        ("input" | "output" | "fault", "message") => (false, Message, Prefixed),
        ("part", "element") => (false, Element, Prefixed),
        ("part", "type") => (false, Type, Prefixed),
        ("binding", "type") => (false, PortType, Prefixed),
        ("port", "binding") => (false, Binding, Prefixed),
        _ => return None,
    })
}

/// Those of XSLT.
fn in_styles(element: &str, attribute: &str) -> Option<Rule> {
    use Holds::*;
    use Thing::*;
    Some(match (element, attribute) {
        ("template", "name") => (true, Template, One),
        ("call-template", "name") => (false, Template, One),
        ("template" | "apply-templates", "mode") => (false, Mode, Words),
        ("attribute-set", "name") => (true, AttributeSet, One),
        (_, "use-attribute-sets") => (false, AttributeSet, Words),
        _ => return None,
    })
}

/// Those of Spring. Parts of it in other namespaces name beans as well.
fn in_spring(element: &str, attribute: &str, is_beans: bool) -> Option<Rule> {
    use Holds::*;
    let id = Thing::Id;
    let own = match (element, attribute) {
        ("bean", "name") => Some((true, id, List)),
        ("bean", "depends-on") => Some((false, id, List)),
        ("bean", "parent" | "factory-bean")
        | ("ref" | "idref", "bean" | "local")
        | ("lookup-method", "bean")
        | ("replaced-method", "replacer")
        | ("alias", "name") => Some((false, id, One)),
        _ => None,
    };
    own.filter(|_| is_beans).or_else(|| match attribute {
        "alias" => Some((true, id, One)),
        "ref" | "transaction-manager" => Some((false, id, One)),
        _ => attribute.ends_with("-ref").then_some((false, id, One)),
    })
}

/// Those of Ant.
fn in_ant(element: &str, attribute: &str, around: Parent, own: Parent) -> Option<Rule> {
    use Holds::*;
    use Thing::Target;
    let is_target = matches!(element, "target" | "extension-point");
    Some(match attribute {
        "name" if is_target && around == Parent::Project => (true, Target, One),
        "name" if is_target && around == Parent::Call => (false, Target, One),
        "depends" if is_target => (false, Target, Commas),
        "extensionOf" if is_target => (false, Target, One),
        "default" if own == Parent::Project => (false, Target, One),
        "target" if own == Parent::Call || matches!(local(element), "foreach" | "runtarget") => (false, Target, One),
        _ if attribute.ends_with("pathref") => (false, Thing::Id, One),
        _ => return None,
    })
}

/// Where a value is without its quotes; empty when it does not end.
fn inner(lines: &str, value: Range<usize>) -> Range<usize> {
    let text = &lines[value.clone()];
    let Some(quote) = text.chars().next().filter(|c| matches!(c, '"' | '\'')) else { return value };
    if text.len() > 1 && text.ends_with(quote) { value.start + 1..value.end - 1 } else { value.start..value.start }
}

/// The parts of a list without the blanks around them.
fn parts(value: &str, is_end: impl Fn(char) -> bool) -> impl Iterator<Item = Range<usize>> {
    value.split(is_end).map(|part| {
        let part = part.trim();
        let start = part.as_ptr() as usize - value.as_ptr() as usize;
        start..start + part.len()
    })
}

/// The name in `url(#name)`, given what stands behind the bracket.
fn in_url(value: &str, at: usize) -> Option<Range<usize>> {
    let mut rest = value[at..].trim_start();
    let quote =
        ["\"", "'", "&quot;", "&#39;", "&apos;"].into_iter().find(|quote| rest.starts_with(quote)).unwrap_or("");
    rest = rest[quote.len()..].trim_start().strip_prefix('#')?;
    let end = if quote.is_empty() { rest.find([')', ' ', '\t', '\n'])? } else { rest.find(quote)? };
    let start = value.len() - rest.len();
    (rest[end + quote.len()..].trim_start().starts_with(')') && !rest[..end].contains(['{', '<', '\\']))
        .then_some(start..start + end)
}

/// A tag, as long as it is read. Places are in the text of its lines.
#[derive(Default)]
struct Tag {
    // The mark it starts with, and its name.
    mark: Mark,
    name: Range<usize>,
    attributes: Vec<(Range<usize>, Range<usize>)>,
    // The attribute whose value comes next, and whether `=` was behind it.
    attribute: Option<Range<usize>>,
    is_given: bool,
    // The quote of a value that goes on.
    quote: Option<u8>,
    // Where a mark ended that is no part of an attribute's name but changes what it means, as in `@name`.
    marked: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mark {
    /// Outside of all tags.
    #[default]
    None,
    Start,
    End,
    /// `<!` and `<?`.
    Other,
}

/// A name in the file. There may be millions of them, so it is small.
struct Value {
    start: u32,
    end: u32,
    hash: u16,
    declares: Option<SymbolKind>,
    thing: Thing,
    /// The namespace of a part of a schema, and the kind of a resource.
    space: u32,
}

const _: () = assert!(size_of::<Value>() == 16);

/// Finds the names in a file in steps, as [`super::OutlineReader`] does.
pub struct ReferenceReader {
    is_html: bool,
    next_line: usize,
    // The line that is read, and the lines from the start of the tag that is read on.
    line: String,
    tokens: Vec<Token>,
    lines: String,
    // Where the first of these lines starts.
    start: usize,
    tag: Tag,
    // The element that is read and holds no others.
    text: Option<&'static str>,
    // How much was read of `getElementById(` in a script, or of `url(` in a style sheet.
    called: u8,
    // The value that was taken for a name in a script, unless something else than `)` follows.
    unsure: bool,
    // The names since the last `{` or `;` of a style sheet, and whether each is one even if no rule starts there.
    selected: Vec<(Value, bool)>,
    values: Vec<Value>,
    // XML: the outermost element, what the open ones are, and where they are open.
    root: Root,
    open: Vec<Parent>,
    // The namespaces of a prefix, and the elements that declared one, by how many are around them.
    prefixes: HashMap<String, Vec<u32>>,
    declared: Vec<(u32, String)>,
    // The namespace that a schema or a service declares its parts in.
    targets: Vec<(u32, u32)>,
    spaces: HashMap<String, u32>,
}

impl ReferenceReader {
    /// Every line must be known to the highlighter.
    pub fn new(highlighter: &Highlighter) -> Self {
        let spaces = NAMESPACES.iter().zip(0..).map(|(name, number)| ((*name).to_owned(), number));
        Self {
            is_html: highlighter.language().embeds,
            // Nothing else has such names.
            next_line: if highlighter.language().grammar == Grammar::Markup { 0 } else { usize::MAX },
            line: String::new(),
            tokens: Vec::new(),
            lines: String::new(),
            start: 0,
            tag: Tag::default(),
            text: None,
            called: 0,
            unsure: false,
            selected: Vec::new(),
            values: Vec::new(),
            root: Root::default(),
            open: Vec::new(),
            prefixes: HashMap::new(),
            declared: Vec::new(),
            targets: Vec::new(),
            spaces: spaces.collect(),
        }
    }

    /// Reads about `amount` ordinary lines more; true at the end of the text. One line is read as a whole.
    pub fn advance(&mut self, text: &Text, highlighter: &Highlighter, amount: usize) -> bool {
        if self.next_line >= text.line_count() {
            return true;
        }
        let mut lines = text.lines_from(self.next_line);
        let mut left = amount;
        while left > 0 {
            if self.next_line >= text.line_count() {
                return true;
            }
            let offset = lines.offset();
            lines.next_into(&mut self.line);
            if self.tag.mark == Mark::None {
                self.lines.clear();
                self.start = offset;
            } else {
                // The bytes of the line break before it do not matter.
                self.lines.extend(std::iter::repeat_n('\n', offset - self.start - self.lines.len()));
            }
            let before = self.lines.len();
            self.lines.push_str(&self.line);
            highlighter.tokens(self.next_line, &self.line, &mut self.tokens);
            for at in 0..self.tokens.len() {
                let t = self.tokens[at];
                self.token(t.kind, before + t.start as usize..before + t.end as usize);
            }
            self.next_line += 1;
            left = left.saturating_sub(1 + self.line.len() / LINE);
        }
        false
    }

    /// The names that are the same as the one at `at`, or right before it, and this one, in order; nothing when there is
    /// none. Call it once [`Self::advance`] says that the end was reached.
    pub fn find(&self, text: &Text, at: usize) -> Option<Vec<Reference>> {
        let next = self.values.partition_point(|value| value.start as usize <= at);
        let own = self.values[..next].last().filter(|value| at <= value.end as usize)?;
        let name = |value: &Value| text.slice(value.start as usize..value.end as usize);
        let own_name = name(own);
        let is_same = |value: &&Value| {
            value.hash == own.hash && (value.thing, value.space) == (own.thing, own.space) && name(value) == own_name
        };
        let same: Vec<_> = self.values.iter().filter(is_same).collect();
        // Where nothing says what an `id` is, several elements with the same one are different things.
        let is_known = self.is_html || own.thing != Thing::Id || matches!(self.root, Root::Ant | Root::Spring);
        if !is_known && same.iter().filter(|value| value.declares.is_some()).count() > 1 {
            return None;
        }
        let place = |value: &Value| Reference {
            start: value.start as usize,
            end: value.end as usize,
            declares: value.declares,
        };
        Some(same.into_iter().map(place).collect())
    }

    fn token(&mut self, kind: Kind, range: Range<usize>) {
        if let Some(name) = self.text {
            let text = &self.lines[range.clone()];
            // A tag shows that code is over, also where it had no end.
            let is_tag = kind == Kind::Punctuation && text.starts_with('<');
            if !(is_tag && (is_code(name) || text == "</" && is_next(&self.lines[range.end..], name))) {
                match name {
                    "script" => self.script(kind, range),
                    "style" => self.style(kind, range),
                    _ => {}
                }
                return;
            }
            self.end_code();
        }
        self.markup(kind, range);
    }

    fn markup(&mut self, kind: Kind, range: Range<usize>) {
        let text = &self.lines[range.clone()];
        match kind {
            Kind::Punctuation if text.starts_with('<') => {
                self.tag = Tag {
                    mark: match text {
                        "<" => Mark::Start,
                        "</" => Mark::End,
                        _ => Mark::Other,
                    },
                    attributes: std::mem::take(&mut self.tag.attributes),
                    ..Tag::default()
                };
                self.tag.attributes.clear();
            }
            Kind::Punctuation if text == ">" => {
                let is_empty = self.lines[..range.start].ends_with('/');
                match self.tag.mark {
                    Mark::Start => self.start_element(is_empty),
                    Mark::End if !self.is_html => self.end_element(),
                    _ => {}
                }
                self.tag.mark = Mark::None;
            }
            Kind::Keyword if self.tag.name.is_empty() => self.tag.name = range,
            Kind::Property => {
                self.tag.attribute = (range.start != self.tag.marked).then_some(range);
                self.tag.is_given = false;
            }
            Kind::Operator if text == "=" => self.tag.is_given = true,
            Kind::Operator => (self.tag.marked, self.tag.attribute) = (range.end, None),
            Kind::String => self.value(range),
            _ => {}
        }
    }

    /// Takes the value of an attribute, or a part of it that stands on one line.
    fn value(&mut self, range: Range<usize>) {
        let bytes = &self.lines.as_bytes()[range.clone()];
        if let Some(quote) = self.tag.quote {
            if let Some((_, value)) = self.tag.attributes.last_mut() {
                value.end = range.end;
            }
            if bytes.last() == Some(&quote) {
                self.tag.quote = None;
            }
            return;
        }
        let Some(name) = self.tag.attribute.take().filter(|_| self.tag.is_given) else { return };
        let quote = bytes.first().copied().filter(|byte| matches!(byte, b'"' | b'\''));
        self.tag.quote = quote.filter(|quote| bytes.len() == 1 || bytes.last() != Some(quote));
        self.tag.attributes.push((name, range));
    }

    fn start_element(&mut self, is_empty: bool) {
        let attributes = std::mem::take(&mut self.tag.attributes);
        let lines = std::mem::take(&mut self.lines);
        let name = &lines[self.tag.name.clone()];
        if self.is_html {
            let name = name.to_ascii_lowercase();
            for (attribute, value) in &attributes {
                if let Some(rule) = in_html(&name, &lines[attribute.clone()].to_ascii_lowercase()) {
                    self.take(&name, rule, &lines, value.clone(), 0);
                }
            }
            // A drawing may close a title in its first tag.
            if !is_empty {
                self.text = TEXT.iter().copied().find(|text| *text == name);
                self.called = 0;
            }
        } else {
            self.start_xml(name, &attributes, &lines, is_empty);
        }
        (self.lines, self.tag.attributes) = (lines, attributes);
    }

    fn start_xml(&mut self, name: &str, attributes: &[(Range<usize>, Range<usize>)], lines: &str, is_empty: bool) {
        let depth = self.open.len() as u32;
        let inner = |value: &Range<usize>| inner(lines, value.clone());
        for (attribute, value) in attributes {
            let attribute = &lines[attribute.clone()];
            let prefix = attribute.strip_prefix("xmlns:").or((attribute == "xmlns").then_some(""));
            if let Some(prefix) = prefix {
                let space = self.space_of(&lines[inner(value)]);
                self.prefixes.entry(prefix.to_owned()).or_default().push(space);
                self.declared.push((depth, prefix.to_owned()));
            }
        }
        let element = local(name);
        let namespace = self.namespace(name);
        if self.root == Root::Unread {
            self.root = match name {
                "project" if namespace == NO_NAMESPACE => Root::Ant,
                "resources" => Root::Resources,
                _ if element == "beans" && matches!(namespace, NO_NAMESPACE | SPRING) => Root::Spring,
                _ => Root::Other,
            };
        }
        let has = |wanted: &str| attributes.iter().any(|(attribute, _)| &lines[attribute.clone()] == wanted);
        let parent = match (namespace, element) {
            (SCHEMA, "schema" | "redefine" | "override") => Parent::Schema,
            (NO_NAMESPACE, "project") if depth == 0 => Parent::Project,
            (NO_NAMESPACE, "ant" | "antcall") if !has("antfile") && !has("dir") => Parent::Call,
            _ => Parent::Other,
        };
        if matches!((namespace, element), (SCHEMA, "schema") | (SERVICE, "definitions")) {
            let target = attributes.iter().find(|(attribute, _)| &lines[attribute.clone()] == "targetNamespace");
            let space = target.map_or(NO_NAMESPACE, |(_, value)| self.space_of(&lines[inner(value)]));
            self.targets.push((depth, space));
        }
        let around = self.open.last().copied().unwrap_or(Parent::Other);
        let is_android = self.prefixes.get("android").and_then(|all| all.last()) == Some(&ANDROID);
        for (attribute, value) in attributes {
            if self.root == Root::Resources {
                break;
            }
            let (attribute, range) = (&lines[attribute.clone()], inner(value));
            if is_android && lines[range.clone()].starts_with('@') {
                self.take_resource(attribute, lines, range);
                continue;
            }
            if is_android && local(attribute) == "constraint_referenced_ids" {
                let space = self.space_of("@id");
                self.take(element, (false, Thing::Resource, Holds::List), lines, value.clone(), space);
                continue;
            }
            let rule = match (self.root, namespace) {
                (_, SCHEMA) => in_schema(element, attribute, around),
                (_, STYLES) => in_styles(element, attribute),
                (_, SERVICE) => in_service(element, attribute),
                (Root::Spring, _) => in_spring(element, attribute, matches!(namespace, SPRING | NO_NAMESPACE)),
                (Root::Ant, _) => in_ant(name, attribute, around, parent),
                // What a service adds of SOAP, and an element that a template puts out.
                _ => match (element, attribute) {
                    ("header" | "headerfault", "message") => Some((false, Thing::Message, Holds::Prefixed)),
                    (_, "xsl:use-attribute-sets") => Some((false, Thing::AttributeSet, Holds::Words)),
                    _ => None,
                },
            };
            if let Some(rule) = rule.or_else(|| in_xml(attribute)) {
                let space = match rule.1 {
                    Thing::Type
                    | Thing::Element
                    | Thing::Attribute
                    | Thing::Group
                    | Thing::AttributeGroup
                    | Thing::Key
                    | Thing::Message
                    | Thing::PortType
                    | Thing::Binding => self.targets.last().map_or(UNKNOWN, |target| target.1),
                    _ => 0,
                };
                self.take(element, rule, lines, value.clone(), space);
            }
        }
        self.open.push(parent);
        if is_empty {
            self.end_element();
        }
    }

    fn end_element(&mut self) {
        self.open.pop();
        let depth = self.open.len() as u32;
        while let Some((_, prefix)) = self.declared.pop_if(|declared| declared.0 >= depth) {
            if let Some(all) = self.prefixes.get_mut(&prefix) {
                all.pop();
            }
        }
        self.targets.pop_if(|target| target.0 >= depth);
    }

    /// The number of a namespace, or of another space of names.
    fn space_of(&mut self, name: &str) -> u32 {
        if let Some(&number) = self.spaces.get(name) {
            return number;
        }
        let number = self.spaces.len() as u32;
        self.spaces.insert(name.to_owned(), number);
        number
    }

    /// The namespace of a name by its prefix.
    fn namespace(&self, name: &str) -> u32 {
        let prefix = name.split_once(':').map_or("", |(prefix, _)| prefix);
        let declared = self.prefixes.get(prefix).and_then(|all| all.last()).copied();
        declared.unwrap_or(if prefix.is_empty() { NO_NAMESPACE } else { UNKNOWN })
    }

    /// Takes the name in `@+id/name` and the like. Those of Android itself and of other packages are none of this file.
    fn take_resource(&mut self, attribute: &str, lines: &str, range: Range<usize>) {
        let Some((kind, name)) = resource(&lines[range.clone()]).filter(|(kind, _)| !kind.contains([':', '.'])) else {
            return;
        };
        let space = self.space_of(&format!("@{kind}"));
        let declares = (attribute == "android:id").then_some(SymbolKind::Variable);
        self.add(range.end - name.len()..range.end, name, declares, Thing::Resource, space);
    }

    /// Takes the names in a value, which is given with its quotes.
    fn take(&mut self, element: &str, rule: Rule, lines: &str, range: Range<usize>, space: u32) {
        let (is_own, thing, holds) = rule;
        let mut range = inner(lines, range);
        let mut value = &lines[range.clone()];
        // What a template or an expression makes is known when it runs.
        if holds != Holds::Script && holds != Holds::Url && value.contains(['{', '<']) {
            return;
        }
        if !self.is_html {
            range.start += value.len() - value.trim_start().len();
            value = value.trim();
        }
        let declares = is_own.then(|| kind_of(element));
        let base = range.start;
        let mut add = |name: Range<usize>, space: u32| {
            let text = &value[name.clone()];
            self.add(base + name.start..base + name.end, text, declares, thing, space);
        };
        match holds {
            // `_blank` and its like are no frames.
            Holds::One if thing == Thing::Frame && value.starts_with('_') => {}
            Holds::One => add(0..value.len(), space),
            Holds::Words | Holds::List | Holds::Commas => {
                let is_end = |c: char| match c {
                    ',' => holds != Holds::Words,
                    ';' => holds == Holds::List,
                    _ => holds != Holds::Commas && c.is_ascii_whitespace(),
                };
                // `#default` is no mode.
                let is_name = |name: &Range<usize>| thing != Thing::Mode || !value[name.clone()].starts_with('#');
                parts(value, is_end).filter(is_name).for_each(|name| add(name, space));
            }
            Holds::Fragment if value.starts_with('#') => add(1..value.len(), space),
            Holds::Fragment => {}
            Holds::Selector => {
                for (at, _) in value.match_indices('#') {
                    let is_end = |c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_'));
                    let end = value[at + 1..].find(is_end).map_or(value.len(), |end| at + 1 + end);
                    // `\:` belongs to the name.
                    if !value[end..].starts_with('\\') {
                        add(at + 1..end, space);
                    }
                }
            }
            Holds::Url => {
                for (at, mark) in value.match_indices("url(") {
                    if let Some(name) = in_url(value, at + mark.len()) {
                        add(name, space);
                    }
                }
            }
            Holds::Script => {
                for (at, mark) in value.match_indices(LOOKS_UP) {
                    let rest = value[at + mark.len()..].trim_start();
                    let Some(rest) = rest.strip_prefix('(').map(str::trim_start) else { continue };
                    let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else { continue };
                    let start = value.len() - rest.len() + 1;
                    let Some(end) = value[start..].find(quote).map(|end| start + end) else { continue };
                    if value[end + 1..].trim_start().starts_with(')') && !value[start..end].contains('\\') {
                        add(start..end, space);
                    }
                }
            }
            Holds::Prefixed => {
                for part in parts(value, |c| c.is_ascii_whitespace()) {
                    let whole = &value[part.clone()];
                    let namespace = self.namespace(whole);
                    if namespace == SCHEMA {
                        continue;
                    }
                    let name = local(whole);
                    self.add(base + part.end - name.len()..base + part.end, name, declares, thing, namespace);
                }
            }
        }
    }

    fn add(&mut self, range: Range<usize>, name: &str, declares: Option<SymbolKind>, thing: Thing, space: u32) {
        if !range.is_empty() && space != UNKNOWN {
            let (start, end) = ((self.start + range.start) as u32, (self.start + range.end) as u32);
            self.values.push(Value { start, end, hash: hash(name), declares, thing, space });
        }
    }

    /// The id at a place in a script or a style sheet.
    fn id_at(&self, range: Range<usize>) -> Value {
        let (start, end) = ((self.start + range.start) as u32, (self.start + range.end) as u32);
        Value { start, end, hash: hash(&self.lines[range]), declares: None, thing: Thing::Id, space: 0 }
    }

    /// Takes `"name"` in `getElementById("name")`.
    fn script(&mut self, kind: Kind, range: Range<usize>) {
        let text = &self.lines[range.clone()];
        let is_unsure = std::mem::take(&mut self.unsure);
        if is_unsure && text != ")" && kind != Kind::Comment {
            self.values.pop();
        }
        match (self.called, kind) {
            (_, Kind::Comment) => self.unsure = is_unsure,
            (_, Kind::Function | Kind::Property) if text == LOOKS_UP => self.called = 1,
            (1, Kind::Punctuation) if text == "(" => self.called = 2,
            (2, Kind::String) => {
                self.called = 0;
                if let Some(name) = in_quotes(text) {
                    self.values.push(self.id_at(range.start + name.start..range.start + name.end));
                    self.unsure = true;
                }
            }
            _ => self.called = 0,
        }
    }

    /// Takes the `#name` of rules and of `url(#name)`. In front of `;` one may be a color.
    fn style(&mut self, kind: Kind, range: Range<usize>) {
        let text = &self.lines[range.clone()];
        let is_url = std::mem::take(&mut self.called) == 2;
        match kind {
            Kind::Punctuation if text == "(" && self.lines[..range.start].ends_with("url") => self.called = 2,
            // One that looks like a color has the kind of a number.
            Kind::Type | Kind::Number if text.starts_with('#') => {
                self.selected.push((self.id_at(range.start + 1..range.end), is_url));
            }
            Kind::String if is_url => {
                if let Some(name) = in_quotes(text).filter(|name| text[name.clone()].starts_with('#') && name.len() > 1)
                {
                    self.selected.push((self.id_at(range.start + name.start + 1..range.start + name.end), true));
                }
            }
            Kind::Punctuation if text == "{" => self.end_selected(true),
            Kind::Punctuation if matches!(text, ";" | "}") => self.end_selected(false),
            _ => {}
        }
    }

    fn end_selected(&mut self, is_rule: bool) {
        self.values.extend(self.selected.drain(..).filter(|(_, is_sure)| is_rule || *is_sure).map(|(value, _)| value));
    }

    /// Ends the script or style sheet that is read.
    fn end_code(&mut self) {
        self.text = None;
        self.end_selected(false);
        if std::mem::take(&mut self.unsure) {
            self.values.pop();
        }
    }
}

/// Whether the name of a tag comes next.
fn is_next(text: &str, name: &str) -> bool {
    text.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name))
}

/// Where the text of a string is, when nothing in it stands for something else.
fn in_quotes(string: &str) -> Option<Range<usize>> {
    let quote = string.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let text = string.strip_prefix(quote)?.strip_suffix(quote)?;
    (!text.is_empty()).then_some(1..1 + text.len())
}
