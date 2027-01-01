//! What must hold for the index of types and what is asked by type.

use super::*;
pub(super) use crate::session::typed::FAILED;
use incant_core::navigation::{HAS_GAPS, NO_FILE, TypeIndex, has_types, name_at};
use incant_core::syntax::for_content;

/// Pieces of code with types and members that have few names.
#[rustfmt::skip]
const CODE: &[&str] = &[
    "class Foo ", "class Bar extends Foo ", "class Bar : Foo() ", "interface Foo ", "enum Bar { foo, bar; ", "object Foo ",
    "companion object ", "record Bar(Foo foo) ", "class Foo(val foo: Bar) ", "class Foo<T> ", "typealias Bar = Foo\n",
    "{\n", "{ ", "}\n", "}\n", "}\n", "} ", "(", ")", ";\n", "\n", ", ", " = ", ".", "?.", "::", "->", "<Foo>", "[0]", "\"$foo ${",
    "Foo foo", "Foo foo;\n", "val foo: Foo\n", "val foo = ", "var bar = ", "def foo = ", "Bar getFoo() { return ", "void setFoo(Foo foo) {\n",
    "int foo(Foo bar) {\n", "fun foo(bar: Foo): Bar = ", "fun Foo.bar() = ", "fun <T> T.foo() {\n", "static Foo foo = new Foo() {\n",
    "foo.foo", "bar.getFoo()", "foo().bar", "this.foo", "super.foo()", "new Foo()", "Foo()", "Foo.bar", "(Foo) bar", "foo as Bar",
    "bar.apply {\n", "foo { bar -> ", "if (foo is Bar) ", "for (Foo foo : bar) ", "catch (Foo foo) ", "bar -> ", "return foo",
    "package foo\n", "package foo;\n", "import foo.Foo;\n", "import foo.*\n", "import static foo.Foo.foo;\n", "@Foo(foo = bar) ",
    "override fun getFoo() = ", "context(Foo) ", "import Foo.foo\n", "import static Foo.foo;\n", "const val foo = 1\n", "`foo`",
    "@interface Foo ", "import foo.Foo as Bar\n", "import lombok.Data;\n", "@lombok.Data ", "boolean foo;\n", "bar.isFoo()",
    "bar.setFoo(foo)", "Foo.INSTANCE", "é", "\"foo\"", "/*", "*/", "// foo\n",
];

/// Files that know each other's declarations, over languages.
#[rustfmt::skip]
const TOGETHER: &[&[(&str, &str)]] = &[
    &[
        ("Foo.java", "public interface Foo { Bar getFoo(); void setFoo(Bar bar); }\n"),
        ("Bar.kt", "class Bar : Foo {\n override fun getFoo() = this\n fun getBar() = foo\n}\nfun foo(bar: Bar) = bar.foo\n"),
        ("Foo.groovy", "class Baz { def foo(Bar bar) { bar.foo + bar.bar } }\n"),
    ],
    &[
        ("Bar.kt", "package foo\nclass Bar {\n companion object { const val foo = 1 }\n fun Foo.bar() = foo\n}\n"),
        ("Foo.java", "package bar;\nimport static foo.Bar.foo;\nclass Foo { int bar = foo; }\n"),
        ("Foo.kt", "import foo.Bar.Companion.foo\nval bar = foo\n"),
    ],
    &[
        ("Foo.java", "class Foo { Bar foo; Bar getFoo() { return foo; } }\n"),
        ("Bar.java", "class Bar extends Foo { Bar bar(Foo foo) { return foo.getFoo().foo; } }\n"),
        ("Bar.kt", "fun bar(foo: Foo) = foo.foo.foo\ncontext(Foo) fun foo() = foo\n"),
    ],
    &[
        ("Foo.java", "class Foo { Bar foo; boolean isBar; }\n"),
        ("Bar.java", "import lombok.Data;\n@Data class Bar { Foo foo; Foo bar(Foo foo, Bar bar) { foo.getFoo(); return bar.getFoo(); } }\n"),
        ("Foo.kt", "object Baz\nfun bar(foo: Foo, bar: Bar) = foo.getFoo() + bar.getFoo() + bar.foo + foo.isBar\n"),
        ("Baz.java", "class Foo { Baz bar(Bar bar) { bar.setFoo(bar.getFoo()); return Baz.INSTANCE; } }\n"),
    ],
    &[
        ("Foo.kt", "package foo\nopen class Foo : Bar() { @get:JvmName(\"isBar\") val bar = 1\n companion object { const val foo = 1 } }\n"),
        ("Bar.java", "package foo; public class Bar { public static final int foo = 1; int bar(Foo foo) { return foo.isBar() + foo.getBar(); } }\n"),
        ("Foo.java", "package bar;\nimport static foo.Foo.foo;\nclass Foo { int bar = foo; }\n"),
        ("Bar.kt", "import foo.Foo as Baz\nimport foo.Foo.Companion.foo as bar\nval foo: Baz = Baz()\nval baz = bar + foo.bar\n"),
    ],
];

/// Code that can stand in code of its own kind, many times.
#[rustfmt::skip]
const NESTED: &[(&str, &str)] = &[
    ("foo(", ")"), ("foo(1, ", ")"), ("(", ")"), ("{ ", "}"), ("try (", ")"), ("for (foo in ", ")"), ("catch (", ")"),
    ("foo { bar -> ", "}"), ("foo.apply { ", "}"), ("\"${", "}\""), ("new Foo() { Foo foo = ", "; }"),
    ("class Bar { ", "}"), ("class Bar { fun foo(bar: Foo = object : Foo { ", "}) }"), ("@Foo(", ")"),
    ("when (val foo = ", ") { }"), ("switch (foo) { case bar -> ", "}"), ("if (bar instanceof Foo foo && ", ")"),
];

/// A file that asks for much: names that lead to many others each, or through many others to one, or code that is many
/// levels deep.
fn hard(random: &mut Random) -> (String, String) {
    if random.one_in(3) {
        // From some number of links on, nothing is known of the first ones.
        let count = 30 + random.below(30);
        let names: String = (0..count).map(|i| format!("typealias A{i} = A{}\n", i + 1)).collect();
        let uses: String = (0..count).map(|i| format!("fun bar(bar: A{i}) = bar.foo()\n")).collect();
        return ("Foo.kt".to_owned(), format!("{names}class A{count} {{ fun foo() = 1 }}\n{uses}"));
    }
    if random.one_in(2) {
        let (open, close) = *random.of(NESTED);
        let count = 1 + random.below(100);
        let (before, behind) = (*random.of(CODE), *random.of(CODE));
        let text = format!("class Foo {{ {before}{}foo{} foo {behind}", open.repeat(count), close.repeat(count));
        return (random.of::<&str>(&["Foo.java", "Foo.kt", "Foo.groovy"]).to_string(), text);
    }
    let count = 5 + random.below(21);
    let mut text = "class Foo {\nfun foo() = 1\n".to_owned();
    for i in 0..count {
        let path = format!(".A{}", i + 1).repeat(if random.one_in(8) { 1 } else { 2 });
        text.push_str(&format!("typealias A{i} = Foo{path}\n"));
    }
    text.push_str(&format!("typealias A{count} = Foo\n}}\nfun bar(foo: Foo.A0) = foo.foo()\n"));
    // From some number on, the types of a file are looked for in another way.
    (0..random.below(2) * 40 + random.below(40)).for_each(|i| text.push_str(&format!("class B{i}\n")));
    ("Foo.kt".to_owned(), text)
}

/// A file with types.
pub(super) fn file(random: &mut Random) -> (String, String) {
    if random.one_in(10) {
        return hard(random);
    }
    if random.one_in(3) {
        let files = *random.of(TOGETHER);
        let &(name, text) = random.of(files);
        return (name.to_owned(), text.to_owned());
    }
    let name = *random.of(&["Foo.java", "Bar.java", "Foo.kt", "Bar.kt", "Foo.groovy"]);
    let count = random.below(40);
    (name.to_owned(), (0..count).map(|_| *random.of(CODE)).collect())
}

/// The last index that was written, and what comes back of it.
#[derive(Default)]
pub(super) struct Stored {
    /// Bytes of the one that is being written.
    pub(super) written: Vec<u8>,
    last: Vec<u8>,
    given: BTreeMap<u32, (String, String)>,
    /// What is left to send.
    left: Vec<u8>,
    /// The bytes that came to the engine, and how many it was told of.
    sent: Option<(usize, Vec<u8>)>,
}

impl Stored {
    pub(super) fn has_more(&mut self, fields: &[u8]) -> Result<bool, String> {
        let mut fields = Fields(fields);
        fields.number()?;
        let more = fields.byte()? != 0;
        self.written.extend(fields.bytes()?);
        Ok(more)
    }

    pub(super) fn is_waiting(&self) -> bool {
        self.sent.is_some()
    }

    /// The fields that send the index, or the next part of it. Now and then a byte is another one.
    pub(super) fn part(&mut self, is_first: bool, random: &mut Random) -> Vec<u8> {
        let mut fields = Vec::new();
        if is_first {
            self.left.clone_from(&self.last);
            fields.extend(number(self.left.len()));
            if !self.left.is_empty() && random.one_in(4) {
                let at = random.below(self.left.len());
                self.left[at] ^= 1 << random.below(8);
            }
        }
        let most = if random.one_in(2) { self.left.len() } else { random.below(self.left.len() + 1) };
        let part: Vec<u8> = self.left.drain(..most).collect();
        fields.extend(number(part.len()));
        fields.extend(part);
        fields
    }
}

/// The most words of a text that are asked about at once, and the most places that each may lead to. With all of them,
/// a round takes minutes when a long text is full of names that are not known.
const MOST_WORDS: usize = 40;
const MOST_PLACES: usize = 4;

/// At most `most` of some things, from all over them.
fn some<T>(all: Vec<T>, most: usize, random: &mut Random) -> impl Iterator<Item = T> + use<T> {
    let step = all.len().div_ceil(most).max(1);
    all.into_iter().skip(random.below(step)).step_by(step)
}

/// A place in a reply to `follow` by type.
struct Declared {
    file: u32,
    mark: usize,
    start: usize,
    end: usize,
    line: usize,
}

impl Round {
    /// Notes what a request for the index changed there, and holds the index to it.
    pub(super) fn check_index(
        &mut self,
        operation: u8,
        file: usize,
        fields: &[u8],
        reply: &Reply,
    ) -> Result<(), String> {
        let mut read = Fields(fields);
        let file = file as u32;
        let mut wanted = 5;
        match operation {
            56 => {
                let (Ok(name), Ok(content)) = (read.text(), read.bytes()) else {
                    return if reply.kind == 0 { Ok(()) } else { Err("a file that ends early was taken".to_owned()) };
                };
                let encoding = if read.is_empty() { Ok("") } else { read.text() };
                let Ok(encoding) = encoding else {
                    return if reply.kind == 0 { Ok(()) } else { Err("a file that ends early was taken".to_owned()) };
                };
                let content = if encoding == "no-such" { b"\0" } else { content };
                let text = std::str::from_utf8(content).ok().filter(|text| !text.contains('\0'));
                match text.filter(|_| has_types(for_content(name, content))) {
                    // A mark is no part of the text.
                    Some(text) => {
                        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
                        _ = self.given.insert(file, (name.to_owned(), text.to_owned()));
                    }
                    None => {
                        self.given.remove(&file);
                        wanted = 0;
                    }
                }
            }
            57 => _ = self.given.remove(&file),
            58 => self.given.clear(),
            59 => {
                self.stored.last = std::mem::take(&mut self.stored.written);
                self.stored.given.clone_from(&self.given);
                wanted = 19;
            }
            _ => {
                let length = if operation == 60 { read.number() } else { Ok(0) };
                let (Ok(length), Ok(part)) = (length, read.bytes()) else {
                    return if reply.kind == 0 { Ok(()) } else { Err("a part that ends early was taken".to_owned()) };
                };
                wanted = self.take_stored(operation == 60, length, part, reply.kind);
            }
        }
        if operation < 60 {
            self.stored.sent = None;
        }
        if operation != 59 {
            self.older = None;
        }
        if reply.kind != wanted {
            return Err(format!("a request for the index gets {}", reply.kind));
        }
        let mut fresh = TypeIndex::new();
        for (&file, (name, text)) in &self.given {
            fresh.give(file, name, for_content(name, text.as_bytes()), text);
        }
        let counts = |index: &mut TypeIndex| {
            let sizes = index.sizes();
            (sizes.files, sizes.types, sizes.members, sizes.names)
        };
        let (is, wanted) = (counts(self.session.types.index()), counts(&mut fresh));
        if is == wanted { Ok(()) } else { Err(format!("the index holds {is:?} and not {wanted:?}")) }
    }

    /// Notes a part of an index that came, and tells what the answer has to be when it is `kind`.
    fn take_stored(&mut self, is_first: bool, length: usize, part: &[u8], kind: u8) -> u8 {
        if is_first {
            self.given.clear();
            self.stored.sent = Some((length, Vec::new()));
        }
        let Some((length, mut sent)) = self.stored.sent.take() else { return 0 };
        sent.extend(part);
        if sent.len() == length && sent == self.stored.last && length > 0 {
            self.given.clone_from(&self.stored.given);
            return 24;
        }
        // What is wrong in it may only show later.
        let is_right = self.stored.last.starts_with(&sent);
        if sent.len() >= length || kind == 0 && !is_right {
            return 0;
        }
        self.stored.sent = Some((length, sent));
        5
    }

    /// Asks for the uses of a declaration as it was before the document changed. It is found again, or it is said that
    /// it was not.
    fn ask_as_before(&mut self) -> Result<(), String> {
        let Some((file, mark, name)) = self.older.take() else { return Ok(()) };
        let own = [number(file as usize), number(mark), number(NO_FILE as usize)].concat();
        let reply = self.ask(11, EDITED[self.own], &[&number(0)[..], &number(0), &own].concat())?;
        let mut fields = Fields(&reply.fields);
        if reply.kind == 0 {
            let (said, reason) = (fields.text()?.to_owned(), fields.byte()?);
            return if reason == LOST { Ok(()) } else { Err(format!("{name} before gets {said}")) };
        }
        fields.byte()?;
        let found = fields.text()?;
        // Those without a name of their own go by another one.
        if found == name || matches!(&name[..], "object" | "constructor") {
            Ok(())
        } else {
            Err(format!("{name} before is {found} now"))
        }
    }

    /// Gives a few files to the index and asks what the words of the document mean, when its language has types.
    pub(super) fn ask_of_all(&mut self) -> Result<(), String> {
        let current = self.text();
        if !has_types(self.session.documents[&EDITED[self.own]].highlighter.language()) || current.len() > 2000 {
            return Ok(());
        }
        let mut files = TOGETHER.iter().filter(|files| files.iter().any(|file| file.1 == current));
        let files: Vec<_> = match files.next() {
            Some(files) => files.iter().filter(|file| file.1 != current).map(|f| (f.0.into(), f.1.into())).collect(),
            None => (0..1 + self.random.below(3)).map(|_| file(&mut self.random)).collect(),
        };
        let own = (EDITED[self.own], (self.name.clone(), current.clone()));
        let files = (OLDER..).zip(files).chain(self.random.one_in(2).then_some(own));
        for (number, (name, content)) in files.collect::<Vec<_>>() {
            let fields = [text(&name), text(&content)].concat();
            let reply = self.ask(56, number, &fields)?;
            self.check_index(56, number, &fields, &reply)?;
        }
        let is_part = |c: char| c.is_alphanumeric() || c == '_';
        let starts = |&(at, c): &(usize, char)| is_part(c) && !current[..at].ends_with(is_part);
        let words = current.char_indices().filter(starts).map(|(at, _)| at).collect();
        some(words, MOST_WORDS, &mut self.random).try_for_each(|at| self.ask_by_type(at))
    }

    /// Asks by type what a name means, and then for the uses of what that leads to.
    pub(super) fn ask_by_type(&mut self, at: usize) -> Result<(), String> {
        let (document, current) = (EDITED[self.own], self.text());
        let own = if self.random.one_in(2) { document } else { NO_FILE as usize };
        let reply = self.ask(10, document, &[number(at), number(0), number(own)].concat())?;
        let language = self.session.documents[&document].highlighter.language();
        let by_type = !self.given.is_empty() && has_types(language);
        if by_type && let Some(known) = self.given.get_mut(&(own as u32)).filter(|known| known.1 != current) {
            // The index takes the text at hand.
            *known = (self.name.clone(), current.clone());
            self.ask_as_before()?;
        }
        if reply.kind == 0 {
            return Ok(());
        }
        if (reply.kind == 23) != by_type {
            return Err(format!("`follow` by type gets {}", reply.kind));
        }
        if !by_type {
            return Ok(());
        }
        let mut fields = Fields(&reply.fields);
        let (name, what, count) = (fields.text()?.to_owned(), fields.byte()?, fields.number()?);
        let mut places = Vec::new();
        for _ in 0..count {
            let (file, start) = (fields.number()? as u32, fields.number()?);
            let (end, line) = (fields.number()?, fields.number()?);
            fields.byte()?;
            if (fields.byte()? == 1) != (what == 1) {
                return Err("a place is as sure as what is known".to_owned());
            }
            places.push(Declared { file, start, end, line, mark: fields.number()? });
        }
        if fields.byte()? != 0 || (what == 1) == places.is_empty() && what != 0 {
            return Err(format!("{what} and {count} places"));
        }
        let others = (0..fields.number()?).map(|_| fields.text().map(str::to_owned));
        let others = others.collect::<Result<Vec<_>, _>>()?;
        let open = &self.session.documents[&document];
        let asked = name_at(open.doc.text(), &open.highlighter, at.min(current.len())).map(|name| name.start);
        let mut to_ask = Vec::new();
        for place in places {
            let text = match self.given.get(&place.file) {
                _ if place.file == NO_FILE => &current,
                Some((_, text)) => text,
                None => return Err(format!("a place in file {}, which nobody gave", place.file)),
            };
            // That of a document may start with a byte order mark, which places in a file do not count.
            if text.starts_with('\u{feff}') {
                continue;
            }
            let is_there = text.get(place.start..place.end).is_some();
            if !is_there || text[..place.start].matches('\n').count() != place.line {
                return Err(format!("{name} is not at {} in line {}", place.start, place.line));
            }
            let file = if place.file == NO_FILE { own as u32 } else { place.file };
            if place.mark != 0 {
                // A host looks for it by the names that it is told.
                let declared = text[place.start..place.end].trim_matches('`').to_owned();
                let is_named = declared == name.trim_matches('`') || others.contains(&declared);
                if what == 1 && !is_named && !matches!(&declared[..], "object" | "constructor") {
                    return Err(format!("{name} leads to {declared}, which is none of its names {others:?}"));
                }
                to_ask.push((file, place, declared));
            } else if place.file != NO_FILE {
                return Err(format!("{name} at {} of file {file} has no mark", place.start));
            }
        }
        for (file, place, declared) in some(to_ask, MOST_PLACES, &mut self.random) {
            self.check_uses(file, &place, (own, asked.filter(|_| what == 1 && name != "object")))?;
            self.older = Some((file, place.mark, declared));
        }
        Ok(())
    }

    /// The uses of a declaration in its own file have the declaration, and are all by the names that are found. Those
    /// in the document have the place there that led to it, when it was asked about as the file `own`.
    fn check_uses(&mut self, file: u32, place: &Declared, (own, asked): (usize, Option<usize>)) -> Result<(), String> {
        let (document, (path, content), start) = (EDITED[self.own], self.given[&file].clone(), place.start);
        let declared = [number(file as usize), number(place.mark), number(file as usize)].concat();
        let fields = [&text("")[..], &text(&path), &text(&content), &number(0), &text(""), &declared].concat();
        self.session.types.has_run_out = false;
        let reply = self.ask(20, document, &fields)?;
        let (found, verdicts, has_gaps) = Self::read_uses(&reply)?;
        let name = &content[start..place.end];
        self.check_all(&path, &content, name, &found)?;
        // What has no name of its own is found nowhere, and what comes behind the time for a file is not known.
        let is_named = name.chars().any(char::is_alphanumeric) && name != "object";
        let has_run_out = self.session.types.has_run_out;
        let is_told = |verdict: u8| verdict == 1 || (verdict == 0 && has_run_out);
        if is_named && !found.iter().zip(&verdicts).any(|(&at, &verdict)| at == start && is_told(verdict)) {
            return Err(format!("the declaration at {start} of file {file} is no use of itself: {found:?}"));
        }
        // Those from one on are the rest of them, whatever was asked before. Only the time for a file may end at
        // another place.
        let mut starts = vec![1, found.len() / 2, found.len().saturating_sub(1)];
        starts.sort_unstable();
        starts.dedup();
        for from in starts {
            let Some(&first) = found.get(from).filter(|_| from > 0) else { continue };
            let fields = [&text("")[..], &text(&path), &text(&content), &number(first), &text(""), &declared].concat();
            let reply = self.ask(20, document, &fields)?;
            let (rest, own, has_own) = Self::read_uses(&reply)?;
            let has_run_out = self.session.types.has_run_out;
            let is_same = |(one, other)| one == other || (has_run_out && (one == 0 || other == 0));
            let are_same =
                own.len() == verdicts.len() - from && own.into_iter().zip(verdicts[from..].to_vec()).all(is_same);
            if rest != found[from..] || !are_same || (has_own && !has_gaps && !has_run_out) {
                return Err(format!("other uses from {first} on"));
            }
        }
        // The document's own ones, which may be of another language.
        let fields = [&number(0)[..], &number(0), &number(file as usize), &number(place.mark), &number(own)].concat();
        let reply = self.ask(11, document, &fields)?;
        let (found, verdicts, _) = Self::read_uses(&reply)?;
        if let Some(asked) = asked
            && !found.iter().zip(&verdicts).any(|(&at, &verdict)| at == asked && verdict != 2)
        {
            return Err(format!("{asked} leads to {start} of file {file}, whose uses are {found:?} with {verdicts:?}"));
        }
        let current = self.text();
        if found.iter().any(|&at| !current.is_char_boundary(at)) {
            Err("a use inside a character".to_owned())
        } else {
            Ok(())
        }
    }

    /// The uses by type in a file are all that there are by the name of the declaration, and by each other name of one.
    fn check_all(&mut self, path: &str, content: &str, name: &str, found: &[usize]) -> Result<(), String> {
        let of = |at: usize| {
            let rest = &content[at..];
            let quoted = rest.strip_prefix('`').and_then(|rest| rest.find('`')).map(|end| end + 2);
            let plain = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(rest.len());
            &rest[..quoted.unwrap_or(plain)]
        };
        let mut names: Vec<_> = found.iter().map(|&at| of(at)).chain([name]).collect();
        names.sort_unstable();
        names.dedup();
        for name in names {
            let fields = [text(name), text(path), text(content), number(0).to_vec()].concat();
            let reply = self.ask(20, EDITED[self.own], &fields)?;
            let mut fields = Fields(&reply.fields);
            fields.byte()?;
            fields.text()?;
            for _ in 0..fields.number()? {
                let at = fields.number()?;
                (0..3).try_for_each(|_| fields.number().map(|_| ()))?;
                fields.byte()?;
                fields.text()?;
                if found.binary_search(&at).is_err() {
                    return Err(format!("{name} at {at} is not among {found:?}"));
                }
            }
        }
        Ok(())
    }

    /// Where the uses start, their verdicts, and whether a file is missing.
    fn read_uses(reply: &Reply) -> Result<(Vec<usize>, Vec<u8>, bool), String> {
        let mut fields = Fields(&reply.fields);
        if reply.kind != 3 || fields.byte()? != 1 {
            return Err(format!("uses get {} {}", reply.kind, reply.fields.escape_ascii()));
        }
        fields.text()?;
        let mut found = Vec::new();
        for _ in 0..fields.number()? {
            found.push(fields.number()?);
            (0..3).try_for_each(|_| fields.number().map(|_| ()))?;
            fields.byte()?;
            fields.text()?;
        }
        if fields.byte()? != 0 || fields.number()? != found.len() || !found.is_sorted_by(|a, b| a < b) {
            return Err("uses out of order, or not as many as there are".to_owned());
        }
        let verdicts = (0..found.len()).map(|_| fields.byte()).collect::<Result<Vec<_>, _>>()?;
        if verdicts.iter().any(|&verdict| verdict > 2) {
            return Err(format!("the verdicts {verdicts:?}"));
        }
        let notes = fields.byte()?;
        if fields.is_empty() && notes < 8 {
            Ok((found, verdicts, notes & HAS_GAPS != 0))
        } else {
            Err(format!("{notes} follows the uses"))
        }
    }
}
