//! Sends random requests on random texts, and checks after each one what must hold whatever was asked.
//!
//! A normal test run does a few rounds from a fixed seed. INCANT_FUZZ_SECONDS makes it go on for that long, and
//! INCANT_FUZZ_SEED starts it elsewhere. A round that fails tells its own seed, which as INCANT_FUZZ_SEED repeats that
//! round first. The texts are cut from the files of this repository, so that holds for the same commit only.

mod laid_out;
mod rows;
mod typed;

use super::*;
use incant_core::brackets::REACH;
use incant_core::document::HISTORY_BYTES;
use incant_core::layout::LONG;
use incant_core::syntax::{COLORED, Language, Token, for_file};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;
use std::time::Duration;

/// Rounds of a normal test run.
const ROUNDS: u64 = 1000;
const SEED: u64 = 1;
/// Two documents that are edited, the second one opened with the other line break. Then one that keeps the text the
/// first one started with, and one that the engine failed on.
const EDITED: [usize; 2] = [1, 2];
const OLDER: usize = 3;
const FAILED: usize = 4;
/// Texts over this many bytes are made to take long.
const LARGE: usize = 12_000;
/// Processor time that no request, and no slice of reading, takes on the texts here, by far. A round in which one does is
/// repeated, so often at most, as another program may be to blame.
const SLOW: Duration = Duration::from_millis(700);
const HELD_UP: &str = "this held up others for";
const REPEATS: usize = 3;
/// Reads of one slice that no text here needs.
const ENDLESS: usize = 100_000;

/// Parts of `.editorconfig` files.
const SETTINGS: [&str; 19] = [
    "[",
    "]",
    "[*]\n",
    "[*.js]\n",
    "{a,b}",
    "**/",
    "/",
    "{1..3}",
    "*",
    "=",
    "\n",
    "\r\n",
    "\\",
    "unset",
    "indent_style=tab\n",
    "indent_size=3\ntab_width=2\n",
    "indent_style=space\n",
    "end_of_line=crlf\n",
    "end_of_line=lf\n",
];

/// What opens, closes, escapes or breaks something in one language or another, and characters of many sizes.
#[rustfmt::skip]
const PIECES: &[&str] = &[
    "\n", "\r\n", "\r", "\t", " ", "    ", "(", ")", "[", "]", "{", "}", "<", ">", "\"", "'", "`", "\"\"\"", "'''",
    "/*", "*/", "//", "#", "--", "\\", "$", "${", "é", "👩‍👩‍👧", "\u{301}", "\u{feff}", "日本", "\u{2028}", "a", "foo",
    "class ", "fn ", "if ", "0", "1.5e", "=", ":", ";", ",", ".", "<!--", "-->", "<a>", "</a>", "<b/>", "<![CDATA[",
    "]]>", "```", "- ", "> ", "1. ", "|", "**", "_", "~~", "![", "](", "&amp;", "r#\"", "R\"x(", "=>", "->", "::", "?>",
    "<?php ", "@media", "url(", "\u{1}", "İ", "ß", "\u{200d}", "🇫🇷",
    "=<a b='", "return <A.b>", "/>", "</A.b>", "{<i>", "#a", "it's ", "print!(\"{a}", "{a:b$}", "\\(",
    ".foo, a{", "@media a{", "%foo", "#{", "resource \"a\" \"foo\" {", "locals {", "foo ::", "\nfoo a = ",
    "\ndata Foo ",
    "$'", "''$", "'''", "qq{$foo ", "s/$foo/", "private $foo", "\n@foo 1", "foo ->\n", "{foo} <- ", "\\(foo)",
    "error{foo}!", "(foo) {", "read foo ", "\nset foo ", "__END__\n", "    return foo", "# foo",
    "\nclass foo {\n", "this.#foo", "r#foo", "`foo`", "@\"foo\"", "self::$foo", "$this->foo", "\"$a->foo", "Foo", ".foo ",
    "<a>{", "a={`${", "`}", "}</a>)",
    "as $a$ ", "do $$ ", "$a$", "declare foo int;", "delimiter $$\n",
    "%foo%", "%%~nxf", "\nset foo=", "goto foo", "\n:foo\n", "if a==b (\n", "^", "^\n",
    "set /", "set /é=", "if /", "if /日 ", "set /a ", "%~", "%%~", "!",
    "$", "€", "😀", "<?xml version='1.0'?>", "<html>", "# coding: koi8-r\n",
    "<meta charset=shift_jis>",
    "<p id=foo>", "<h1>foo</h1>", " id='foo'", "<a href=\"#foo\">", " for=\"a foo\"", "url(#foo)", "<script>", "</script>",
    "<li><td>", "</p>", "@id/foo", "<label for=foo>", "<style>#foo {", "getElementById('foo')", "<target name=\"foo\" depends='foo'>",
    "<x:schema xmlns:x='http://www.w3.org/2001/XMLSchema'>", "<x:element name='foo' type='foo'/>", "\n<p id='foo\n",
    "\n```bat\nset Foo=", "\n```ps1\nFoo ", "\n> ```ps1\n> Foo ", "\n```js\nthis.#",
];
/// Names in values, and what they stand in.
#[rustfmt::skip]
const MARKUP: &[&str] = &[
    "<p id=foo>\n", "<b id=\"a\" name='foo'>", "<a href=\"#foo\">foo</a>\n", "<label for='foo'>", "<i aria-owns=\"a foo\n foo\">\n", "<img usemap=#foo>",
    "<style>#foo { fill: url(#foo) }</style>\n", "<script>foo = document.getElementById('foo');\n</script>", "<i onclick=\"getElementById('foo')\">", "<!-- <p id=foo> -->",
    "<x:schema xmlns:x='http://www.w3.org/2001/XMLSchema'>\n", "<x:element name='foo' type=\"foo\" ref='x:foo'/>\n", "<x:complexType name='foo'/>",
    "<project default='foo'>\n", "<target name=\"foo\" depends='a, foo'/>\n", "<beans>", "<bean id='foo' parent=\"foo\" depends-on='foo a'/>\n", "<a refid='foo'/>", "<b x='foo, a'/>", "<i data-x=\"#a\">",
    "<a xmlns:android='http://schemas.android.com/apk/res/android' android:id='@+id/foo' b='@id/foo'/>\n", "</p>", "</project>", "\n", "<", ">", "\"", "'",
];
/// What is looked at of a line to tell what it holds ends after so many bytes, and so do its parts, colors and searches.
const LIMITS: &[usize] = &[17, 200, 1_000, 2_000, 2_000, 2_000, 2_000, 8_192, 20_000, 65_536];
const LINE_LIMITS: usize = 7;
/// What a name, a mark or a text of any length may follow.
#[rustfmt::skip]
const BEFORE_LONG: &[&str] = &[
    "cat <<", "\nRUN a <<", "\n```sh\ncat <<-'", "$a = <<<", "x = <<~", "do $", "\ndelimiter ", "\ngoto ", "\n:",
    "if defined ", "\nset ", "%", "&", "x = <", "x = <A<", "x = /", "R\"", "R\"(", "[", "{-", "{-#", "~s(", "$h{", "a:", "a.",
    "\"$", "\"{", "\n", "\n# ", "\n```", "`", "*", "class ",
    "<p id=\"", "<p id=", "<a href=\"#", "<label for='a ", "<style>#", "def \"",
];
#[rustfmt::skip]
const PATTERNS: &[&str] = &[
    "a*", "(a|b)*c", "\\b", "^", "$", "\\n", "(?:a?){5}", "[^a-z]+", "(\\w+)\\s(\\w+)", "", "x{2,3}?", "\\s*$",
    "(?<x>\\w)(?<y>.)?", "(|a)+", "(a*)*", "é|\\u00e9", "[\\]-a]", "^\\s*\\n", "((a)|(b))+?", "\\B.", "[İß]", "(",
];
/// How many pieces of markup are of one page.
const PAGE: usize = 10;
const KEYS: &[&str] = &["(", ")", "[", "]", "{", "}", "\"", "'", "`", "\n", "a", "é", ":"];
/// Every operation but open and close; what edits stands more than once.
#[rustfmt::skip]
const ASKED: &[u8] = &[
    3, 4, 4, 5, 5, 6, 7, 7, 8, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 22, 23, 24, 25, 26, 27, 27,
    27, 28, 30, 31, 32, 33, 34, 35, 36, 37, 37, 38, 41, 41, 42,
    43, 43, 39, 39, 40, 40, 44, 44, 45, 46, 46, 46, 47, 47, 48, 51, 51, 52, 52, 53,
    54, 54, 50, 50, 50, 50, 55, 56, 56, 57, 58, 59, 59, 60, 60, 61, 61, 61, 62, 62, 62, 62,
];
/// Those that change nothing. Some are sent before others are done, so that they wait or go by guessed colors.
const READING: &[u8] = &[3, 3, 10, 10, 11, 11, 12, 12, 17, 18, 18, 18, 24, 25, 26, 32, 33, 34, 35, 39, 39, 47, 62];

struct Random(u64);

impl Random {
    /// Seeds next to each other give rounds that have nothing in common.
    fn new(seed: u64) -> Self {
        let mut random = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        (0..5).for_each(|_| _ = random.below(2));
        random
    }

    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn one_in(&mut self, count: usize) -> bool {
        self.below(count) == 0
    }

    fn of<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.below(list.len())]
    }

    fn place(&mut self, text: &str) -> usize {
        floor_char_boundary(text, self.below(text.len() + 1))
    }

    /// Part of a text, of at most `most` bytes.
    fn part<'a>(&mut self, text: &'a str, most: usize) -> &'a str {
        let start = self.place(text);
        &text[start..floor_char_boundary(text, start + self.below(most))]
    }

    /// A few pieces of code or marks, one after another.
    fn mixture(&mut self, sources: &Sources) -> String {
        let mut mixture = String::new();
        for _ in 0..1 + self.below(4) {
            if self.one_in(6) {
                let (_, text) = self.of(&sources.files);
                mixture.push_str(self.part(text, 200));
            } else if self.one_in(20) {
                mixture.push_str(&self.long_run(LIMITS));
            } else {
                mixture.push_str(self.of::<&str>(PIECES));
            }
        }
        mixture
    }

    /// A word, a mark or blanks about as long as something is looked at, which may end in the middle of a character.
    fn long_run(&mut self, limits: &[usize]) -> String {
        let length = *self.of(limits) + 10 - self.below(21);
        let letter = *self.of(&["x", "x", "é", "日", "😀", " ", "-", "\\", "é", "日", "😀", "ab "]);
        let starts = if self.one_in(3) { PIECES } else { BEFORE_LONG };
        let before = *self.of(starts);
        let shift = "x".repeat(self.below(4));
        before.to_owned() + &shift + &letter.repeat(length / letter.len()) + self.of::<&str>(PIECES)
    }

    /// A text of many lines, of long ones, or of both, which shows what takes far too long.
    fn large(&mut self, sources: &Sources) -> String {
        let mut large = String::new();
        for _ in 0..1 + self.below(3) {
            let piece = match self.below(3) {
                0 => "\n".to_owned(),
                1 => self.of(&["a", "é", "foo ", "a.", "日本"]).to_string(),
                _ => self.mixture(sources),
            };
            let size = [2_000, 30_000, 100_000][self.below(3)];
            large.push_str(&piece.repeat(size / piece.len().max(1)));
        }
        large
    }

    /// The first byte of the rows' part of each line, and how many.
    fn columns(&mut self) -> Vec<u8> {
        let (furthest, most) = (*self.of(&[1, 40, 150_000]), *self.of(&[60, 30_000, usize::MAX >> 32]));
        let (first, count) = (self.below(furthest), self.below(most));
        [number(first), number(count)].concat()
    }

    /// The name of a file in any language.
    fn name(&mut self) -> String {
        // What is in these says which language they have.
        if self.one_in(20) {
            return self.of(&["x.h", "x"]).to_string();
        }
        let language: &Language = self.of(languages());
        let extensions = language.extensions.split_whitespace().map(|e| format!("x.{e}"));
        let names: Vec<_> = extensions.chain(language.file_names.split_whitespace().map(str::to_owned)).collect();
        // One that only stands inside others has no names; the file is plain text then.
        if names.is_empty() { "x.txt".to_owned() } else { self.of(&names).clone() }
    }
}

/// Texts to start from, each with a file name: this repository's own files, and the cases in `conformance/`.
struct Sources {
    files: Vec<(String, String)>,
    cases: Vec<(String, String)>,
    /// Those of `format.txt`. Almost no other text follows its language so well that it can be formatted.
    layouts: Vec<(String, String)>,
}

impl Sources {
    fn read() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut sources = Self { files: Vec::new(), cases: Vec::new(), layouts: Vec::new() };
        for folder in ["conformance", "crates", "docs"] {
            sources.read_folder(&root.join(folder));
        }
        let counts = (sources.files.len(), sources.cases.len(), sources.layouts.len());
        assert!(counts.0 > 30 && counts.1 > 200 && counts.2 > 40, "texts to start from are missing: {counts:?}");
        sources
    }

    fn read_folder(&mut self, folder: &Path) {
        let mut paths: Vec<_> = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
        // Folders are listed in any order, and a seed has to find the same texts every time.
        paths.sort();
        for path in paths {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if path.is_dir() {
                self.read_folder(&path);
            } else if [".rs", ".toml", ".md", ".txt"].iter().any(|end| name.ends_with(end)) {
                let text = std::fs::read_to_string(&path).unwrap();
                if folder.ends_with("conformance") {
                    self.read_cases(&name, &text);
                }
                self.files.push((name, text));
            }
        }
    }

    fn read_cases(&mut self, file: &str, text: &str) {
        for case in text.split("\n=== ").skip(1) {
            let (title, body) = case.split_once('\n').unwrap();
            let name = title.split(' ').next().filter(|word| word.contains('.')).unwrap_or("a.md");
            let source = body.split("\n---\n").next().unwrap().split("\n-->\n").next().unwrap();
            let mut source = source.replace('␍', "\r").replace('␊', "\n");
            // Without the numbers of names.
            while let Some((before, (_, after))) =
                source.split_once('⟦').and_then(|s| Some((s.0, s.1.split_once('⟧')?)))
            {
                source = [before, after].concat();
            }
            if file == "format.txt" {
                // Without the marks of cursors.
                self.layouts.push((name.to_owned(), source.replace(['|', '^'], "")));
            } else {
                self.cases.push((name.to_owned(), source));
            }
        }
    }
}

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_le_bytes()
}

/// Tells the processor time this thread took so far, so that a busy machine does not look like a slow request.
struct Clock(Option<File>);

impl Clock {
    fn start() -> Self {
        Self(File::open("/proc/thread-self/schedstat").ok())
    }

    fn now(&mut self) -> Duration {
        // The system counts it when the thread stops running.
        std::thread::yield_now();
        self.used().unwrap_or_else(|| std::time::UNIX_EPOCH.elapsed().unwrap())
    }

    fn used(&mut self) -> Option<Duration> {
        let (file, mut line) = (self.0.as_mut()?, [0; 60]);
        file.rewind().ok()?;
        let length = file.read(&mut line).ok()?;
        str::from_utf8(&line[..length]).ok()?.split(' ').next()?.parse().ok().map(Duration::from_nanos)
    }
}

/// The text with the other line break.
fn turned(text: &str) -> String {
    let plain = text.replace("\r\n", "\n");
    if plain.len() < text.len() { plain } else { plain.replace('\n', "\r\n") }
}

fn text(value: &str) -> Vec<u8> {
    [&number(value.len())[..], value.as_bytes()].concat()
}

/// Where `old` stands in a text, never overlapping.
fn places(text: &str, old: &str) -> Vec<usize> {
    text.match_indices(old).map(|(at, _)| at).collect()
}

/// The text after `change places` or `rewrite` with these fields, where `is_same` says whether a place that has another
/// case holds a name too; nothing when they have to be refused.
fn changed_places(text: &str, own: &str, is_same: impl Fn(usize, &str) -> bool, fields: &[u8]) -> Option<String> {
    let mut fields = Fields(fields);
    let (old, new) = (fields.text().ok()?, fields.text().ok()?);
    let mut starts = (0..fields.number().ok()?).map(|_| fields.number()).collect::<Result<Vec<_>, _>>().ok()?;
    starts.sort_unstable();
    let new = new.replace("\r\n", "\n").replace('\r', "\n").replace('\n', own);
    let inside = |at: usize| text[..at].ends_with('\r') && text[at..].starts_with('\n');
    let (mut out, mut last) = (String::new(), 0);
    for at in starts {
        let end = at + old.len();
        let is_old = |there: &str| there == old || there.eq_ignore_ascii_case(old) && is_same(at, old);
        if at < last || old.is_empty() || !text.get(at..end).is_some_and(is_old) || inside(at) || inside(end) {
            return None;
        }
        out = out + &text[last..at] + &new;
        last = end;
    }
    (!old.is_empty() && !new.contains('\0')).then(|| out + &text[last..])
}

/// Whether a name is the same as what stands at a place.
fn is_same(text: &str, language: &'static Language) -> impl Fn(usize, &str) -> bool {
    let text = Text::new(text);
    let mut colors = Highlighter::new(language, &text);
    colors.advance(&text, usize::MAX);
    move |at, name| navigation::is_same_at(&text, &colors, at, name)
}

/// The text with every line indented by `blanks`, or with these for all others too, which changes it in many places.
fn with_blanks(text: &str, blanks: &str, everywhere: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let rest = line.trim_start_matches([' ', '\t']);
        out.push_str(blanks);
        match everywhere {
            true => out.push_str(&rest.split(' ').filter(|word| !word.is_empty()).collect::<Vec<_>>().join(blanks)),
            false => out.push_str(rest),
        }
    }
    out
}

/// The answer to a request.
#[derive(PartialEq)]
struct Reply {
    kind: u8,
    fields: Vec<u8>,
}

/// A document that is edited.
struct Edited {
    /// The text that was opened.
    first: String,
    /// The text and the selections when all was last checked and well.
    good: (String, Vec<Selection>),
    /// About the most that undo may hold by now.
    history: usize,
}

/// A file of which this many bytes were sent, and the text that it is to take the place of.
struct Again {
    file: Vec<u8>,
    sent: usize,
    old: (String, Encoding, bool),
    // How it is read, and nothing when it is refused.
    form: Option<(Encoding, bool)>,
    // Whether that text did not show its encoding.
    is_presumed: bool,
    changed: bool,
    // Whether nothing was asked since but what reads.
    quiet: bool,
}

struct Round {
    session: Session,
    random: Random,
    name: String,
    edited: [Edited; 2],
    /// Which of the two the next request is for.
    own: usize,
    /// The requests since all was last checked and well.
    since: Vec<String>,
    requests: usize,
    /// Those that have no answer yet.
    waiting: Vec<usize>,
    clock: Clock,
    /// What the parts of the last save held.
    saved: Vec<u8>,
    /// The operations that were done while the document was laid out.
    laid_out: BTreeSet<u8>,
    /// The files that are being reloaded in parts.
    coming: [Option<Again>; 2],
    /// The files that the index of types knows, with their names.
    given: BTreeMap<u32, (String, String)>,
    /// A declaration that was found by type: its file, where it was, and its name.
    older: Option<(u32, usize, String)>,
    stored: typed::Stored,
    /// How many files took the place of a text whose encoding was only presumed: with ASCII alone, and with more.
    found_again: [usize; 2],
}

/// How a file is read whose encoding nobody knows, and nothing when it is refused.
fn form_of(file: &[u8]) -> Option<(Encoding, bool)> {
    let mut opening = Opening::new(None);
    opening.push(file, true).ok()?;
    let doc = opening.finish().ok()?;
    Some((doc.encoding(), doc.has_byte_order_mark()))
}

impl Round {
    fn new(seed: u64, sources: &Sources) -> Self {
        let mut random = Random::new(seed);
        let (name, first) = match random.below(8) {
            _ if random.one_in(20) => (random.name(), random.large(sources)),
            // Few, as they take long: a line that is laid out in several parts, between others.
            _ if random.one_in(60) => {
                let part =
                    random.mixture(sources).replace(['\r', '\n'], "") + *random.of(&["x", " ", "日", "🇦", "e\u{301}"]);
                let bytes = LONG + random.below(3 * LONG);
                let line = part.repeat(bytes / part.len());
                (random.name(), [random.mixture(sources), line, random.mixture(sources)].join("\n"))
            }
            // A few of the languages have types that an index knows.
            _ if random.one_in(5) => typed::file(&mut random),
            // Each of these limits is met in many ways.
            _ if random.one_in(10) => {
                let lines: Vec<_> = (0..40).map(|_| random.long_run(&LIMITS[..LINE_LIMITS])).collect();
                (random.name(), lines.join("\n"))
            }
            0 => random.of(&sources.cases).clone(),
            1 => random.of(&sources.layouts).clone(),
            2 | 3 => {
                let (name, text) = random.of(&sources.files);
                let name = if random.one_in(2) { name.clone() } else { random.name() };
                (name, random.part(text, LARGE).to_owned())
            }
            4 => {
                let name = random.of(&["x.html", "x.xml", "x.svg", "x.vue"]).to_string();
                let count = 1 + random.below(12);
                // The first ones are of one page, where nothing else may mean a name.
                let is_page = random.one_in(2);
                let text = (0..count).map(|_| match random.below(4) {
                    _ if is_page => random.of::<&str>(&MARKUP[..PAGE]).to_string(),
                    0 => random.mixture(sources),
                    _ => random.of::<&str>(MARKUP).to_string(),
                });
                (name, text.collect())
            }
            _ => {
                let count = random.below(12);
                (random.name(), (0..count).map(|_| random.mixture(sources)).collect())
            }
        };
        let texts = [first.clone(), turned(&first)];
        let edited = texts.map(|first| Edited { good: (first.clone(), Vec::new()), first, history: 0 });
        let (since, waiting) = (Vec::new(), Vec::new());
        Self {
            session: Session::new(),
            random,
            name,
            edited,
            own: 0,
            since,
            requests: 0,
            waiting,
            clock: Clock::start(),
            saved: Vec::new(),
            laid_out: BTreeSet::new(),
            coming: [None, None],
            given: BTreeMap::new(),
            older: None,
            stored: typed::Stored::default(),
            found_again: [0; 2],
        }
    }

    fn document(&self) -> &Document {
        &self.session.documents[&EDITED[self.own]].doc
    }

    fn text(&self) -> String {
        self.document().text().to_string()
    }

    fn run(&mut self, sources: &Sources) -> Result<(), String> {
        let [first, mut second] = [0, 1].map(|i| self.edited[i].first.clone());
        if self.random.one_in(2) {
            second.retain(|c| c.is_ascii());
        }
        for (document, content) in [(EDITED[0], &first), (EDITED[1], &second), (OLDER, &first), (FAILED, &first)] {
            if document == EDITED[1] {
                self.open_in_parts(document, content)?;
                continue;
            }
            let fields = [text(&self.name), text(content)].concat();
            if self.ask(1, document, &fields)?.kind != 1 {
                return Err("the text does not open".to_owned());
            }
        }
        self.session.documents.get_mut(&FAILED).unwrap().fail();
        // What the document calls its text is without a byte order mark.
        for own in [1, 0] {
            self.own = own;
            self.edited[own].first = self.text();
        }
        // Few rounds have files that know each other, so each of those asks of a few sets.
        for _ in 0..4 {
            self.ask_of_all()?;
        }
        let steps = if first.len() > 4000 { 8 } else { 25 };
        for i in 0..steps {
            // Formatted before anything else, as edits soon leave a text that is refused.
            let format = i == 0 && has_formatter(language(&self.name, &Text::new(&first)).name);
            let operation = if format { 22 } else { *self.random.of(ASKED) };
            self.own = usize::from(!format && self.random.one_in(4));
            let is_presumed = self.document().settled_encoding().is_none();
            let operation =
                if is_presumed && self.random.one_in(2) { *self.random.of(&[36, 54, 50]) } else { operation };
            // Only the next part of an index that is on its way is taken.
            let operation = if self.stored.is_waiting() && self.random.one_in(4) { 61 } else { operation };
            if format && self.random.one_in(2) {
                self.step(46, sources)?;
            }
            if first.len() > LARGE || self.random.one_in(4) {
                self.ask_and_go_on(sources)?;
            }
            self.step(operation, sources)?;
            // Colors are not read every time, so that edits also meet some that are out of date.
            let all = self.random.one_in(3);
            self.check(all)?;
        }
        self.check(true)?;
        for own in 0..2 {
            self.own = own;
            self.check_history()?;
        }
        Ok(())
    }

    /// Does part of the engine's work, which must not hold up the next request for long.
    fn timed<T>(&mut self, work: impl FnOnce(&mut Session) -> T) -> Result<T, String> {
        let before = self.clock.now();
        let done = work(&mut self.session);
        let took = self.clock.now().saturating_sub(before);
        if took > SLOW { Err(format!("{HELD_UP} {took:?}")) } else { Ok(done) }
    }

    /// Sends one request, and gives its number and what is said at once.
    fn send(&mut self, operation: u8, document: usize, fields: &[u8]) -> Result<(usize, Vec<Frame>), String> {
        self.requests += 1;
        self.waiting.push(self.requests);
        let shown = fields[..fields.len().min(2000)].escape_ascii();
        self.since.push(format!("{operation} on {document}, {} bytes: b\"{shown}\"", fields.len()));
        let frame = [&number(self.requests)[..], &[operation], &number(document), fields].concat();
        let mut frames = self.timed(|session| session.answer(&frame))??;
        // The parts of a save come at once and become one answer.
        let mut count = 0;
        self.saved.clear();
        self.stored.written.clear();
        while let Some(next) = if count == 0 && operation == 51 { frames.pop() } else { self.session.next_part() } {
            let mut whole = Vec::new();
            next.send(&mut whole).unwrap();
            let part = whole.split_off(8);
            let mut fields = Fields(&part);
            if fields.byte()? != 19 {
                frames.push(Frame::of(self.requests, &part));
                break;
            }
            fields.number()?;
            let more = fields.byte()? != 0;
            self.saved.extend(fields.bytes()?);
            count += 1;
            if !more {
                frames.push(Frame::of(self.requests, &part));
                break;
            }
        }
        if self.session.next_part().is_some() {
            return Err("a part after the last one".to_owned());
        }
        Ok((self.requests, frames))
    }

    /// Opens a text as the file it would be in some encoding that has all of its characters, cut anywhere.
    fn open_in_parts(&mut self, document: usize, content: &str) -> Result<(), String> {
        let all: Vec<_> = Encoding::all().collect();
        let encoding = Some(*self.random.of(&all)).filter(|&own| Encoder::new(own).check(content).is_ok());
        let encoding = encoding.unwrap_or(UTF_8);
        // One that says itself what it is in, or that it is UTF-8.
        let mut name = if encoding == UTF_8 { "" } else { encoding.name() };
        let mut file = if self.random.one_in(2) { encoding.mark().to_vec() } else { Vec::new() };
        Encoder::new(encoding).push(content, &mut file).unwrap();
        if file.is_ascii() && !file.contains(&0) && !self.random.one_in(4) {
            name = "";
        }
        let mut rest = &file[..];
        let mut is_first = true;
        loop {
            let most = if self.random.one_in(2) { 9 } else { rest.len() + 1 };
            let (part, next) = rest.split_at(self.random.below(most.min(rest.len() + 1)));
            let start = [text(&self.name), text(name), number(file.len()).to_vec()].concat();
            let fields =
                [if is_first { start } else { Vec::new() }, number(part.len()).to_vec(), part.to_vec()].concat();
            let reply = self.ask(if is_first { 49 } else { 50 }, document, &fields)?;
            (rest, is_first) = (next, false);
            match reply.kind {
                18 if rest.is_empty() => break,
                5 if !rest.is_empty() => {}
                kind => return Err(format!("a part of a file in {} gets {kind}", encoding.name())),
            }
        }
        self.ask(51, document, &[0])?;
        if self.saved != file { Err(format!("a file in {} is saved otherwise", encoding.name())) } else { Ok(()) }
    }

    /// The bytes of the file as it is now, when its encoding has all of the text.
    fn file(&self) -> Option<Vec<u8>> {
        let (doc, encoder) = (self.document(), Encoder::new(self.document().encoding()));
        let mut file = if doc.has_byte_order_mark() { doc.encoding().mark().to_vec() } else { Vec::new() };
        encoder.push(&self.text(), &mut file).ok().map(|()| file)
    }

    /// Requests that only read, one after another. The engine gets to little of what they leave to do before the next.
    fn ask_and_go_on(&mut self, sources: &Sources) -> Result<(), String> {
        for _ in 0..1 + self.random.below(4) {
            let operation = *self.random.of(READING);
            let fields = self.fields(operation, sources);
            let (_, mut frames) = self.send(operation, EDITED[self.own], &fields)?;
            for _ in 0..self.random.below(3) {
                frames.extend(self.timed(Session::read_on)?.0);
            }
            self.take_in(frames, 0)?;
        }
        Ok(())
    }

    /// Sends one request and gives its answer, which may take some reading. An engine that failed is an error here.
    fn ask(&mut self, operation: u8, document: usize, fields: &[u8]) -> Result<Reply, String> {
        let (request, mut frames) = self.send(operation, document, fields)?;
        let mut reads = 0;
        loop {
            let (more, busy) = self.timed(Session::read_on)?;
            frames.extend(more);
            // An answer to the next request may come before all is read, or a layout counted.
            let answered = |&request: &usize| frames.iter().any(|frame| frame.request() == request && frame.is_last());
            if !busy && self.timed(Session::read_on)?.1 {
                return Err("it goes on after it came to rest".to_owned());
            }
            if !busy || self.waiting.iter().all(answered) && self.random.one_in(4) {
                break;
            }
            reads += 1;
            if reads > ENDLESS {
                return Err("reading does not end".to_owned());
            }
        }
        let answer = self.take_in(frames, request)?;
        if !self.waiting.is_empty() {
            return Err(format!("no answer to {:?}", self.waiting));
        }
        let answer = answer.ok_or("no answer")?;
        // Where the whole text may be another one, what is in it says the language as when it is opened.
        let open = self.session.documents.get(&document).filter(|_| answer.kind != 0 && operation != 2);
        if let Some(open) = open
            && (matches!(operation, 1 | 36 | 50 | 54) && answer.kind != 5
                || open.changes_language && matches!(operation, 8 | 9))
            && !std::ptr::eq(open.highlighter.language(), language(&self.name, open.doc.text()))
        {
            return Err(format!("the language is still {}", open.highlighter.language().name));
        }
        Ok(answer)
    }

    /// Checks that every reply answers a request that waits, and gives the one to `request`.
    fn take_in(&mut self, frames: Vec<Frame>, wanted: usize) -> Result<Option<Reply>, String> {
        let mut answer = None;
        for frame in frames {
            let mut bytes = Vec::new();
            frame.send(&mut bytes).unwrap();
            let mut fields = Fields(&bytes[4..]);
            let (request, kind) = (fields.number()?, fields.byte()?);
            let fields = fields.0.to_vec();
            if kind == 0 && matches!(Fields(&fields).text()?, BROKEN | typed::FAILED) {
                return Err("the engine failed; the message above says where".to_owned());
            }
            // Rows may come again on their own.
            if request == 0 && matches!(kind, 2 | 17) {
                continue;
            }
            let Some(at) = self.waiting.iter().position(|&waits| waits == request) else {
                return Err(format!("an answer too many, of kind {kind} to request {request}"));
            };
            // An index is written while others are answered.
            if kind == 19 && self.stored.has_more(&fields)? {
                continue;
            }
            self.waiting.remove(at);
            if request == wanted {
                answer = Some(Reply { kind, fields });
            }
        }
        Ok(answer)
    }

    fn step(&mut self, mut operation: u8, sources: &Sources) -> Result<(), String> {
        let own = EDITED[self.own];
        let mut fields = self.fields(operation, sources);
        let (mut ends_early, mut odd) = (false, false);
        if self.random.one_in(40) {
            // A part that was made for it is not sent.
            self.coming[self.own] = None;
            // Also reaches operations that are not known here yet. A document that was closed has nothing to check.
            operation = *self.random.of(&OPERATIONS);
            operation = if operation == 2 { 30 } else { operation };
            fields = (0..self.random.below(20)).map(|_| self.random.below(5) as u8).collect();
            odd = true;
        } else if !fields.is_empty() && self.random.one_in(40) {
            fields.truncate(self.random.below(fields.len()));
            ends_early = !Self::has_all_it_needs(operation, &fields);
        }
        // Typing goes on in the step before it, unless a save came between.
        let typing = matches!(operation, 5 | 7 | 27);
        // One that lacks a character is no save.
        let apart = !typing || self.random.one_in(2) && self.ask(13, own, &[])?.kind == 4;
        let state = |round: &Self| (round.text(), round.document().selections().to_vec());
        let (before, marks, view) = (state(self), self.document().marks().to_vec(), self.view());
        let form = |round: &Self| (round.document().encoding(), round.document().has_byte_order_mark());
        let old_form = form(self);
        let is_presumed = self.document().settled_encoding().is_none();
        let counted = self.session.documents[&own].is_counting();
        let reply = self.ask(operation, own, &fields)?;
        let after = state(self);
        self.edited[self.own].history += if before.0 == after.0 { 0 } else { (before.0.len() + after.0.len()) * 64 };
        if reply.kind == 0 && (after != before || self.document().marks() != marks) {
            return Err("a request that was refused changed something".to_owned());
        }
        // A layout that was still counted may have taken its place.
        let counts = self.session.documents[&own].is_counting();
        // The tab of `configure` is for typing: the cells of one in a layout are those the host asked for.
        if (reply.kind == 0 || operation == 45) && !counted && !counts && self.view() != view {
            return Err("a request that was refused, or only sets how to type, changed the rows".to_owned());
        }
        if view.is_some() && reply.kind != 0 {
            self.laid_out.insert(operation);
        }
        if ends_early && reply.kind != 0 {
            return Err("a request that ends early was answered".to_owned());
        }
        let names_failed = || Fields(&fields).number() == Ok(FAILED);
        if matches!(operation, 34 | 35 | 43) && !ends_early && !odd && names_failed() {
            let said = [&text(OTHER_BROKEN)[..], &[0]].concat();
            if reply.kind != 0 || reply.fields != said {
                return Err(format!("the other document failed, and the answer is {:?}", reply.fields.escape_ascii()));
            }
        }
        self.check_reload(operation, &reply, odd || ends_early)?;
        if reply.kind == 2 {
            self.check_rows(&reply)?;
        }
        match operation {
            33 if reply.kind != 0 && !odd && !ends_early => self.check_read(&fields, &reply)?,
            4 if reply.kind != 0 => self.check_sides(&fields)?,
            46 if reply.kind != 0 && Self::has_too_many(&fields) => return Err("a list was too long".to_owned()),
            10..=12 if reply.kind != 0 && !odd && !ends_early => self.check_places(operation, &fields, &reply)?,
            62 if reply.kind != 0 && !odd && !ends_early => {
                self.check_places(operation, &fields, &reply)?;
                self.check_references(&before.0, &fields)?;
            }
            20 if !odd && !ends_early => {
                self.check_places(operation, &fields, &reply)?;
                self.check_scan(&fields, &reply)?;
            }
            56..=61 => self.check_index(operation, own, &fields, &reply)?,
            39 if reply.kind != 0 => {
                self.check_names(&before.0, &fields, &reply.fields)?;
                if self.random.one_in(2) {
                    self.take_name(&before.0, &reply.fields)?;
                }
            }
            45 if reply.kind != 0 => {
                let same = before.0 == after.0 && before.1 == after.1;
                let line_break = self.document().line_break();
                let said = reply.fields[9];
                if !same || reply.fields.len() != 12 || (said == 1 || said == 2) && said as usize != line_break.len() {
                    return Err(format!("wrong settings: {:?}", reply.fields));
                }
            }
            44 if reply.kind != 0 && !fields.is_empty() => {
                self.check_tidy(&before.0, &after.0, fields[0])?;
                let again = self.ask(44, own, &fields)?;
                if again.kind == 0 || self.document().text().to_string() != after.0 {
                    return Err("tidying again changes the text".to_owned());
                }
            }
            43 if reply.kind != 0 => self.check_taken(&before.0, &after.0, &fields)?,
            41 if !ends_early && fields.len() >= 12 => {
                let colors = &self.session.documents[&own].highlighter;
                let is_same = is_same(&before.0, colors.language());
                let wanted = changed_places(&before.0, self.document().line_break(), is_same, &fields);
                if (reply.kind != 0) != wanted.is_some() || after.0 != wanted.unwrap_or(before.0.clone()) {
                    return Err(format!("places were changed to {:?}", after.0));
                }
            }
            42 if !ends_early && fields.len() > 20 => {
                let given = Fields(&reply.fields).number()? == 0 && reply.kind == 4;
                let given = given.then(|| String::from_utf8(reply.fields[8..].to_vec()).unwrap());
                // Places count from behind a byte order mark.
                let body = before.0.strip_prefix('\u{feff}').unwrap_or(&before.0);
                let mark = &before.0[..before.0.len() - body.len()];
                let crlf = body.matches("\r\n").count() * 2 > body.matches('\n').count();
                let own = if crlf { "\r\n" } else { "\n" };
                let is_named = Self::length_needed(42, &fields) < fields.len();
                let own_language = if is_named { language(&self.name, &Text::new(body)) } else { for_file("") };
                let is_same = is_same(body, own_language);
                let wanted = changed_places(body, own, is_same, &fields).map(|text| mark.to_owned() + &text);
                // What is not ASCII is not written into a file whose name of an encoding counts.
                let (encoding, _) = by_content(before.0.as_bytes(), true).unwrap_or((UTF_8, 0));
                let is_kept = |text: &String| text.is_ascii() || !before.0.is_ascii() || !encoding.is_older();
                if given != wanted.filter(is_kept) {
                    return Err(format!("the rewritten file is {given:?}"));
                }
            }
            25 if reply.kind != 0 && !odd => self.check_bracket(&fields, &reply)?,
            22 if reply.kind != 0 => self.check_format(&before.0, &after.0)?,
            51 if !odd && !fields.is_empty() => {
                let wanted = if fields[0] == 1 { Some(before.0.clone().into_bytes()) } else { self.file() };
                if fields[0] == 1 && self.document().has_byte_order_mark() && self.document().encoding() == UTF_8 {
                    self.saved.drain(..3);
                }
                if (reply.kind != 0) != wanted.is_some() || reply.kind != 0 && Some(&self.saved) != wanted.as_ref() {
                    return Err(format!("a save gives {:?}", self.saved.escape_ascii()));
                }
            }
            52 if reply.kind != 0 && !odd && fields.len() > 5 => {
                let mut said = Fields(&reply.fields);
                let (name, mark) = (said.text()?, said.byte()?);
                let wanted = Fields(&fields).text()?;
                if !name.eq_ignore_ascii_case(wanted) || mark > fields[fields.len() - 1] || before != after {
                    return Err(format!("the encoding is {name} and not {wanted}"));
                }
                let file = self.file().ok_or("the text is not in its encoding")?;
                if form(self) == old_form {
                    return Ok(());
                }
                self.ask(8, own, &[])?;
                if form(self) != old_form || state(self) != before {
                    return Err("undo does not give the encoding back".to_owned());
                }
                self.ask(9, own, &[])?;
                if state(self) != after || self.file() != Some(file) {
                    return Err("redo does not change the encoding again".to_owned());
                }
            }
            36 if reply.kind != 0 => {
                let file = Fields(&fields).bytes()?;
                self.ask(13, own, &[])?;
                if self.file().as_deref() != Some(file) || self.document().is_modified() {
                    return Err("the document is not the file that was reloaded".to_owned());
                }
                if is_presumed {
                    self.check_found_again(file, form_of(file))?;
                }
            }
            36 if is_presumed && !odd && !ends_early && form_of(Fields(&fields).bytes()?).is_some() => {
                return Err("a file that opens is not read again".to_owned());
            }
            _ => {}
        }
        if operation == 10 && !odd && !ends_early || self.random.one_in(8) {
            let at = self.random.below(after.0.len() + 3);
            self.ask_by_type(at)?;
        }
        if before.0 != after.0 && apart && !matches!(operation, 8 | 9) {
            for (operation, name, wanted) in [(8, "undo", &before), (9, "redo", &after)] {
                self.ask(operation, own, &[])?;
                if state(self) != *wanted {
                    return Err(format!("{name} gives {:?} and not {wanted:?}", state(self)));
                }
            }
        }
        Ok(())
    }

    /// A file has the same places in another encoding.
    fn check_scan(&mut self, fields: &[u8], reply: &Reply) -> Result<(), String> {
        let mut given = Fields(fields);
        let (name, file, content) = (given.text()?, given.text()?, given.text()?);
        let wide: Vec<u8> = "\u{FEFF}"
            .encode_utf16()
            .chain(content.strip_prefix('\u{FEFF}').unwrap_or(content).encode_utf16())
            .flat_map(u16::to_be_bytes)
            .collect();
        let mut rest = given.0.to_vec();
        if rest.len() > 4 {
            rest.truncate(4);
            rest.extend(text("UTF-16BE"));
        }
        let fields = [&text(name)[..], &text(file), &number(wide.len()), &wide, &rest].concat();
        let other = self.ask(20, EDITED[self.own], &fields)?;
        if other == *reply { Ok(()) } else { Err(format!("in UTF-16 it is {:?}", other.fields.escape_ascii())) }
    }

    /// All places of a name in values have it and say the same, and so they do with a new name. Where only its
    /// declarations are told, others may be missing.
    fn check_references(&mut self, before: &str, fields: &[u8]) -> Result<(), String> {
        let own = EDITED[self.own];
        let ask = |round: &mut Self, at: usize| -> Result<_, String> {
            let reply = round.ask(62, own, &[&number(at)[..], &[1]].concat())?;
            let mut said = Fields(&reply.fields);
            if reply.kind != 3 || said.byte()? != 1 {
                return Err(format!("the name at {at} is lost: {}", reply.fields.escape_ascii()));
            }
            let (name, count) = (said.text()?.to_owned(), said.number()?);
            let mut places = Vec::new();
            for _ in 0..count {
                places.push((said.number()?, said.number()?));
                // Line, depth, kind and the text of the line.
                said.number()?;
                said.number()?;
                said.byte()?;
                said.text()?;
            }
            Ok((name, places))
        };
        let at = Fields(fields).number()?;
        if fields.get(4) == Some(&0) {
            let reply = self.ask(62, own, &[&number(at)[..], &[1]].concat())?;
            if reply.kind == 0 && reply.fields.starts_with(&text(NO_NAME)) {
                return Ok(());
            }
        }
        let (name, places) = ask(self, at)?;
        let wrong = places.iter().find(|place| before.get(place.0..place.1) != Some(&name));
        if name.is_empty() || places.is_empty() || wrong.is_some() || places.windows(2).any(|p| p[0].1 >= p[1].0) {
            return Err(format!("{name:?} is not at {places:?}"));
        }
        let from = self.random.of(&places).0;
        if ask(self, from)? != (name.clone(), places.clone()) {
            return Err(format!("{name:?} has other places from {from}"));
        }
        if places.len() == MAX_PLACES || before.contains("zq") {
            return Ok(());
        }
        let starts: Vec<_> = places.iter().flat_map(|place| number(place.0)).collect();
        self.ask(41, own, &[&text(&name)[..], &text("zq"), &number(places.len()), &starts].concat())?;
        let after = self.text();
        self.edited[self.own].history += (before.len() + after.len()) * 64;
        self.coming[self.own].iter_mut().for_each(|again| again.quiet = false);
        let moved = |(i, place): (usize, &(usize, usize))| {
            let start = place.0 + 2 * i - name.len() * i;
            (start, start + 2)
        };
        let wanted: Vec<_> = places.iter().enumerate().map(moved).collect();
        let found = ask(self, wanted[0].0)?;
        if found != ("zq".to_owned(), wanted) || after.replace("zq", &name) != before {
            return Err(format!("{name:?} at {places:?} got a new name, which is at {:?}: {after:?}", found.1));
        }
        self.ask(8, own, &[])?;
        if self.text() != before { Err("undo does not take the name away".to_owned()) } else { Ok(()) }
    }

    /// The places from one on are those of all of them that start there or behind it.
    fn check_places(&mut self, operation: u8, fields: &[u8], reply: &Reply) -> Result<(), String> {
        let needed = Self::length_needed(operation, fields);
        let Some(last) = fields.get(needed..).filter(|last| !last.is_empty()) else { return Ok(()) };
        let from = Fields(last).number()?;
        let whole = self.ask(operation, EDITED[self.own], &fields[..needed])?;
        let read = |fields: &[u8], from: usize| -> Result<_, String> {
            let mut fields = Fields(fields);
            let (what, name, count) = (fields.byte()?, fields.text()?.to_owned(), fields.number()?);
            let mut places = Vec::new();
            for _ in 0..count {
                let place = (fields.number()?, fields.number()?, fields.number()?, fields.number()?, fields.byte()?);
                let line = fields.text()?.to_owned();
                places.extend((place.0 >= from).then_some((place, line)));
            }
            Ok(((what, name, places), fields.0.to_vec()))
        };
        let (all, none) = read(&whole.fields, from)?;
        let (some, more) = read(&reply.fields, 0)?;
        // All of them may be more than the whole reply holds.
        let is_cut = read(&whole.fields, 0)?.0.2.len() == MAX_PLACES;
        let same = if is_cut { some.2.starts_with(&all.2) } else { some.2 == all.2 && more == [0] };
        if !same || (some.0, &some.1) != (all.0, &all.1) || !none.is_empty() || more.len() != 1 {
            let counts = (some.2.len(), all.2.len());
            return Err(format!("{counts:?} places from {from} on, then {more:?}; without the field {none:?} follows"));
        }
        Ok(())
    }

    /// Whether only what a host may leave out is cut off.
    /// Whether a file that comes in parts takes the place of the text with the last of them, and of no other text.
    /// `is_cut` is when the request was not what the round thinks it is.
    fn check_reload(&mut self, operation: u8, reply: &Reply, is_cut: bool) -> Result<(), String> {
        let is_part = matches!(operation, 50 | 54);
        let Some(mut again) = self.coming[self.own].take_if(|_| !(is_cut && is_part) && operation != 55) else {
            self.coming[self.own] = None;
            return Ok(());
        };
        if is_part && again.changed {
            return if reply.kind == 0 { Ok(()) } else { Err("a part came in place of another text".to_owned()) };
        }
        let is_last = again.sent == again.file.len();
        if is_part && again.form.is_none() && reply.kind == 0 {
            return Ok(());
        }
        if is_part && !(if is_last { [2, 17] } else { [5; 2] }).contains(&reply.kind) {
            // The text may have changed to what it was.
            let is_told = reply.kind == 0 && Fields(&reply.fields).text()? == CHANGED && !again.quiet;
            return if is_told {
                Ok(())
            } else {
                Err(format!("a part of {} gets {}", again.file.escape_ascii(), reply.fields.escape_ascii()))
            };
        }
        let doc = self.document();
        if is_part && is_last {
            let is_file = self.file().as_ref() == Some(&again.file) && !doc.is_modified();
            if !is_file {
                return Err("the document is not the file that came in parts".to_owned());
            }
            return if again.is_presumed { self.check_found_again(&again.file, again.form) } else { Ok(()) };
        }
        again.changed |= again.old != (self.text(), doc.encoding(), doc.has_byte_order_mark());
        again.quiet &= is_part || READING.contains(&operation);
        self.coming[self.own] = Some(again);
        Ok(())
    }

    /// A document whose encoding was only presumed is now as if its file had been opened.
    fn check_found_again(&mut self, file: &[u8], wanted: Option<(Encoding, bool)>) -> Result<(), String> {
        let doc = self.document();
        let (form, is_settled) = ((doc.encoding(), doc.has_byte_order_mark()), doc.settled_encoding().is_some());
        if Some(form) != wanted || is_settled == (file.is_ascii() && !file.contains(&0)) {
            return Err(format!("the file is read again as {form:?} and not {wanted:?}, settled: {is_settled}"));
        }
        self.found_again[usize::from(is_settled)] += 1;
        Ok(())
    }

    fn has_all_it_needs(operation: u8, fields: &[u8]) -> bool {
        let needed = Self::length_needed(operation, fields);
        // Behind the place to start from may come more.
        fields.len() == needed || (operation == 20 && fields.len() == needed + 4)
    }

    /// How long the fields are without those that a host may leave out, for operations that have some.
    fn length_needed(operation: u8, fields: &[u8]) -> usize {
        let count = |at: usize| Fields(fields.get(at..).unwrap_or_default()).number().unwrap_or_default();
        match operation {
            3 => 8,
            4 | 33 => 4 + 8 * count(0),
            10 | 11 | 25 => 4,
            62 => 5,
            12 => 0,
            16 => 6,
            24 => 8,
            56 => 8 + count(0) + count(4 + count(0)),
            20 => {
                let below = 8 + count(0) + count(4 + count(0));
                below + 4 + count(below)
            }
            42 => {
                let starts = 8 + count(0) + count(4 + count(0));
                let content = starts + 4 + 4 * count(starts);
                content + 4 + count(content)
            }
            46 => {
                let below = 28 + 8 * count(24);
                below + 4 + 4 * count(below)
            }
            _ => usize::MAX,
        }
    }

    /// What a request of this kind takes, with places and numbers a little past the end now and then.
    fn fields(&mut self, operation: u8, sources: &Sources) -> Vec<u8> {
        if matches!(operation, 46 | 47) {
            return self.laid_out_fields(operation);
        }
        let current = self.text();
        let past = current.len() + 3;
        let row_ends = if matches!(operation, 4 | 16) { self.row_ends() } else { Vec::new() };
        // One to compare with or to take lines from.
        let other = match self.random.below(20) {
            0 => self.random.below(6),
            1 => FAILED,
            2..8 => EDITED[1 - self.own],
            _ => OLDER,
        };
        let other_lines = self.session.documents.get(&other).map_or(0, |open| open.doc.text().line_count());
        let shown = if self.random.one_in(4) { self.document().text().line_count() + 3 } else { 60 };
        let random = &mut self.random;
        let mut out = Vec::new();
        match operation {
            3 | 24 => {
                (0..2).for_each(|_| out.extend(number(random.below(shown))));
                // The options of `blocks`, which a host may leave out.
                if operation == 24 && random.one_in(2) {
                    out.push(random.below(4) as u8);
                }
                if operation == 3 && random.one_in(2) {
                    out.extend(random.columns());
                }
            }
            4 => {
                let count = 1 + random.below(4);
                out.extend(number(count));
                for _ in 0..count {
                    let mut place = || {
                        if row_ends.is_empty() || random.one_in(2) { random.below(past) } else { *random.of(&row_ends) }
                    };
                    let (anchor, other) = (place(), place());
                    let head = if random.one_in(2) { anchor } else { other };
                    out.extend([number(anchor), number(head)].concat());
                }
                // Those at the ends of rows, which a host may leave out.
                if random.one_in(2) {
                    let mut ends: Vec<_> = (0..count).filter(|_| random.one_in(2)).collect();
                    if random.one_in(2) {
                        ends.reverse();
                    }
                    out.extend(number(ends.len()));
                    ends.into_iter().for_each(|i| out.extend(number(i)));
                }
            }
            5 => out = text(&random.mixture(sources)),
            7 => out = vec![random.below(2) as u8, random.below(3) as u8],
            25 => {
                out.extend(number(random.below(past)));
                out.extend(random.one_in(2).then_some(1));
            }
            10..=12 => {
                if operation != 12 {
                    out.extend(number(random.below(past)));
                }
                if random.one_in(2) {
                    out.extend(number(random.below(past)));
                }
            }
            62 => {
                // Most other places have no name.
                let is_value = |&at: &usize| current[..at].ends_with(['=', '"', '\'', '#']);
                let words: Vec<_> = current.match_indices("foo").map(|(at, _)| at).filter(is_value).collect();
                let at = if words.is_empty() || random.one_in(4) { random.below(past) } else { *random.of(&words) };
                out = [&number(at)[..], &[*random.of(&[0, 0, 0, 1, 1, 1, 2])]].concat();
                if random.one_in(2) {
                    out.extend(number(random.below(past)));
                }
            }
            14 | 32 => out.extend(number(random.below(3))),
            15 => {
                out = vec![random.below(2) as u8, random.below(5) as u8];
                out.extend(number(random.below(4)));
                out.push(random.below(2) as u8);
            }
            16 => {
                let place =
                    if row_ends.is_empty() || random.one_in(2) { random.below(past) } else { *random.of(&row_ends) };
                out.extend(number(place));
                out.extend([*random.of(&[0, 1, 2, 4]), random.below(2) as u8]);
                out.extend((0..random.below(2)).map(|_| 1));
            }
            18 | 28 => {
                // The highest bit asks `find` only, and `replace` ignores it.
                let options = random.below(16) as u8;
                out = text(random.of::<&str>(if options & 4 != 0 { PATTERNS } else { PIECES }));
                out.push(options);
                if operation == 28 {
                    out.extend(text(random.of::<&str>(&["", "x", "$1", "$0$0", "${y}${x}", "\n", "$$\r\n"])));
                    out.push(random.below(2) as u8);
                }
            }
            19 => out.push(random.below(8) as u8),
            20 => {
                let names = ["foo", "foo", "a", "x", "é", "e\u{301}", "$a", "日本", "return", "-", ""];
                out = [text(random.of::<&str>(&names)), text(&self.name), text(&current)].concat();
                if random.one_in(2) {
                    out.extend(number(random.below(past)));
                    if random.one_in(2) {
                        // The bytes are UTF-8 whether it is said or not.
                        out.extend(text(random.of::<&str>(&["", "utf-8"])));
                    }
                }
            }
            56 => {
                let (name, content) = if random.one_in(2) { (self.name.clone(), current) } else { typed::file(random) };
                out = [text(&name), text(&content)].concat();
                if random.one_in(3) {
                    out.extend(text(random.of::<&str>(&["", "UTF-8", "no-such"])));
                }
            }
            60 | 61 => out = self.stored.part(operation == 60, random),
            // Mostly one goes on, and without one a part is not due.
            50 => {
                let part = match &mut self.coming[self.own] {
                    Some(again) => {
                        let left = again.file.len() - again.sent;
                        let most = if random.one_in(2) { left } else { random.below(left + 1) };
                        again.sent += most;
                        again.file[again.sent - most..again.sent].to_vec()
                    }
                    None => b"a".to_vec(),
                };
                out = [number(part.len()).to_vec(), part].concat();
            }
            23 | 36 | 54 => {
                let mut new = current.clone();
                for _ in 0..random.below(4) {
                    let start = random.place(&new);
                    if random.one_in(2) {
                        let end = floor_char_boundary(&new, start + random.below(80));
                        new.replace_range(start..end, "");
                    } else {
                        new.insert_str(start, &random.mixture(sources));
                    }
                }
                if random.one_in(5) {
                    new = new.replace("\r\n", "\n");
                }
                if random.one_in(5) {
                    new = with_blanks(&new, random.of::<&str>(&["", " ", "    ", "\t"]), random.one_in(3));
                }
                // Another program writes the file in the encoding it is in.
                let own = &self.session.documents[&EDITED[self.own]].doc;
                let is_presumed = own.settled_encoding().is_none();
                let mut encoding = own.encoding();
                if is_presumed && operation != 23 {
                    // Or in any other, with its name or without.
                    let all: Vec<_> = Encoding::all().collect();
                    encoding = *random.of(&all);
                    if random.one_in(2) {
                        new.retain(|c| c.is_ascii());
                    } else if random.one_in(2) {
                        let (encoder, start) = (Encoder::new(encoding), random.below(0x3000));
                        let letters = ('\u{A0}'..='\u{FFFF}').cycle().skip(start).take(0x10000);
                        let has = |c: &char| encoder.check(c.encode_utf8(&mut [0; 4])).is_ok();
                        let mut more: Vec<char> = letters.filter(has).take(200).collect();
                        more.truncate(1 + random.below(200));
                        new.extend(more);
                    }
                    if random.one_in(2) {
                        new.insert_str(0, &format!("# coding: {}\n", encoding.name()));
                    }
                }
                let mut file = if random.one_in(3) { encoding.mark().to_vec() } else { Vec::new() };
                let is_whole = operation != 23 && Encoder::new(encoding).push(&new, &mut file).is_ok();
                let file = if is_whole { file } else { new.into_bytes() };
                out = [number(file.len()).to_vec(), file.clone()].concat();
                if operation == 54 {
                    let sent = random.below(file.len() + 1);
                    out = [&number(file.len())[..], &number(sent), &file[..sent]].concat();
                    let old = (current, own.encoding(), own.has_byte_order_mark());
                    let form = if is_presumed { form_of(&file) } else { Some((old.1, old.2)) };
                    let again = Again { file, sent, old, form, is_presumed, changed: false, quiet: true };
                    // A file in another encoding is refused, or is what its bytes are in this one.
                    self.coming[self.own] = (is_whole || is_presumed).then_some(again);
                }
            }
            48 => {
                let start = random.below(current.len() + 1);
                let bytes: Vec<u8> =
                    current.bytes().skip(start).take(5000).chain((0..random.below(9)).map(|i| i as u8 * 31)).collect();
                out = [&number(bytes.len())[..], &bytes, &[random.below(2) as u8]].concat();
            }
            51 => out.push(random.below(2) as u8),
            52 => {
                let all: Vec<_> = Encoding::all().map(Encoding::name).chain([""]).collect();
                out = [text(random.of::<&str>(&all)), vec![random.below(2) as u8]].concat();
            }
            27 => out = text(random.of::<&str>(KEYS)),
            31 => {
                let count = random.below(6);
                out.extend([number(random.below(2)), number(count)].concat());
                for id in 0..count {
                    out.extend([number(random.below(past)), number(random.below(past)), number(id)].concat());
                }
            }
            33 => {
                out.extend(number(2));
                (0..2).for_each(|_| out.extend([number(random.below(50)), number(random.below(20))].concat()));
                if random.one_in(2) {
                    out.extend(random.columns());
                }
            }
            34 | 35 => {
                out.extend(number(other));
                (0..if operation == 35 { 4 } else { 0 }).for_each(|_| out.extend(number(random.below(12))));
                out.push(random.below(2) as u8);
            }
            37 => out.push(random.below(2) as u8),
            39 => out.extend(number(random.below(past))),
            40 => out = text(random.of::<&str>(&["name", "$name", "é", "", "a\nb"])),
            43 => {
                out.extend(number(other));
                for count in [other_lines, current.split_inclusive('\n').count()] {
                    let first = random.below(count + 2);
                    out.extend([number(first), number(random.below(count + 3 - first))].concat());
                }
            }
            41 | 42 => {
                let old = random.part(&current, 6);
                // Places that hold the text, most of the time all of them.
                let mut starts: Vec<_> = if old.is_empty() { Vec::new() } else { places(&current, old) };
                starts.retain(|_| !random.one_in(8));
                if random.one_in(6) {
                    starts.push(random.below(past));
                }
                let new: &str = random.of::<&str>(&["", "x", "é\n", "\r", "longer than it was", "\0"]);
                let old = if random.one_in(4) { old.to_ascii_uppercase() } else { old.to_owned() };
                out = [&text(&old)[..], &text(new), &number(starts.len())].concat();
                starts.iter().for_each(|&at| out.extend(number(at)));
                if operation == 42 {
                    out.extend(text(&current));
                    if random.one_in(2) {
                        out.extend(text(&self.name));
                    }
                }
            }
            44 => out.push(random.below(4) as u8),
            45 => {
                let count = random.below(3);
                out.extend(number(count));
                for _ in 0..count {
                    let mut content = String::new();
                    (0..random.below(12)).for_each(|_| content.push_str(random.of::<&str>(&SETTINGS)));
                    out.extend([text(random.of::<&str>(&["a.js", "b/a.js", ""])), text(&content)].concat());
                }
            }
            38 => (0..2).for_each(|_| out.extend(number(random.below(40)))),
            _ => {}
        }
        out
    }

    /// Heads that `select` puts at one place are all at the end of a row or none is, as the caret says or else any.
    fn check_sides(&self, fields: &[u8]) -> Result<(), String> {
        let mut fields = Fields(fields);
        let doc = self.document();
        let mut heads = Vec::new();
        for _ in 0..fields.number()? {
            fields.number()?;
            heads.push((doc.text().clamp(fields.number()?), false));
        }
        for _ in 0..if fields.is_empty() { 0 } else { fields.number()? } {
            heads[fields.number()?].1 = true;
        }
        for (i, s) in doc.selections().iter().enumerate() {
            let last = heads.last().filter(|(head, _)| *head == s.head);
            let wanted = last.map_or_else(|| heads.contains(&(s.head, true)), |last| last.1);
            if doc.is_at_row_end(i) != wanted {
                return Err(format!("a head at {} is on the wrong side of it", s.head));
            }
        }
        Ok(())
    }

    /// Tidying takes away blanks at line ends and line breaks at the end of the text, and leaves the rest.
    fn check_tidy(&self, before: &str, after: &str, options: u8) -> Result<(), String> {
        let bare = |text: &str| -> String {
            let lines = text.trim_end_matches([' ', '\t', '\r', '\n']).split('\n');
            lines.map(|line| line.trim_end_matches('\r').trim_end_matches([' ', '\t'])).collect::<Vec<_>>().join("\n")
        };
        if bare(before) != bare(after) {
            return Err("tidying changed more than blanks".to_owned());
        }
        if options & 1 == 0 && !before.starts_with(after.trim_end_matches(['\r', '\n'])) {
            return Err("tidying took blanks that nobody asked about".to_owned());
        }
        if options & 2 == 0 && before.matches('\n').count() != after.matches('\n').count() {
            return Err("tidying took line breaks that nobody asked about".to_owned());
        }
        if options & 2 != 0 && !(after.is_empty() || after.ends_with(['\r', '\n'])) {
            return Err("tidying left no line break at the end".to_owned());
        }
        Ok(())
    }

    /// The names given start with what is before the position, stand somewhere in the text, and come once each.
    fn check_names(&self, text: &str, asked: &[u8], names: &[u8]) -> Result<(), String> {
        let (at, mut names) = (Fields(asked).number()?, Fields(names));
        let (start, end) = (names.number()?, names.number()?);
        let part = text.get(start..end).ok_or("a wrong part of a name")?;
        let mut given = Vec::new();
        for _ in 0..names.number()? {
            given.push(names.text()?);
            if names.byte()? > 13 {
                return Err("a name of a wrong kind".to_owned());
            }
        }
        let language = self.session.documents[&EDITED[self.own]].highlighter.language();
        // Whether two words that differ in case are the same name there.
        let any_case = is_same(&[&text[..start], " a ", &text[end..]].concat(), language)(start + 1, "A");
        let is_same = |one: &str, other: &str| one == other || any_case && one.eq_ignore_ascii_case(other);
        let starts = |name: &str| name.get(..part.len()).is_some_and(|start| is_same(start, part));
        // Between double quotes, SQL has names that differ only in case.
        let may_differ = any_case && text[..start].ends_with('"');
        let fits = |name: &&str| starts(name) && !name.is_empty() && text.contains(*name);
        let is_known =
            |name: &str, given: &[&str]| given.iter().any(|one| name == *one || !may_differ && is_same(name, one));
        let once = (1..given.len()).all(|i| !is_known(given[i], &given[..i]));
        if end != self.document().text().clamp(at) || given.len() > 50 || !given.iter().all(fits) || !once {
            return Err(format!("wrong names for {part:?} at {start}: {given:?}"));
        }
        Ok(())
    }

    /// The partner is the one that a count of all brackets gives. Only a search nearby may say that it does not know.
    fn check_bracket(&self, asked: &[u8], reply: &Reply) -> Result<(), String> {
        let (content, far) = (self.document().text(), asked.get(4).is_some_and(|options| options & 1 != 0));
        let mut colors = Highlighter::new(self.session.documents[&EDITED[self.own]].highlighter.language(), content);
        colors.advance(content, usize::MAX);
        let (mut found, mut tokens) = (Vec::new(), Vec::new());
        for i in 0..content.line_count() {
            let line = content.line(i);
            colors.read(&line, colors.start(i), &mut tokens);
            tokens.retain(|t| matches!(t.kind, Kind::Comment | Kind::String | Kind::Escape));
            for (at, byte) in line.bytes().enumerate().filter(|(_, b)| b"()[]{}".contains(b)) {
                if !tokens.iter().any(|t| (t.start as usize..t.end as usize).contains(&at)) {
                    found.push((content.line_start(i) + at, byte));
                }
            }
        }
        let at = content.clamp(Fields(asked).number()?);
        let own = [Some(at), at.checked_sub(1)].into_iter().flatten();
        let own = own.filter_map(|at| found.iter().position(|b| b.0 == at)).next();
        let wanted = own.map(|own| {
            let (at, byte) = found[own];
            let pair = [b"()", b"[]", b"{}"].into_iter().find(|pair| pair.contains(&byte)).unwrap();
            let mut depth = 0;
            let mut ends = |b: &&(usize, u8)| {
                depth += i32::from(b.1 == pair[0]) - i32::from(b.1 == pair[1]);
                depth == 0
            };
            let partner = if byte == pair[0] {
                found[own..].iter().find(&mut ends)
            } else {
                found[..=own].iter().rfind(&mut ends)
            };
            (if partner.is_some() { 1 } else { 2 }, at, partner.map_or(0, |b| b.0))
        });
        let mut fields = Fields(&reply.fields);
        let given = (fields.byte()?, fields.number()?, fields.number()?);
        // A far one does not either in a line that goes on behind its colors, or past one.
        let is_long = |i| content.line_end(i) - content.line_start(i) > COLORED;
        let may_miss = if far { (0..content.line_count()).any(is_long) } else { content.len() > REACH / 32 };
        if given == wanted.unwrap_or((0, 0, 0)) || given.0 == 3 && may_miss {
            return Ok(());
        }
        Err(format!("the bracket is {given:?} and not {wanted:?}"))
    }

    /// Any of the names given stands in place of the part before the caret once it is taken.
    fn take_name(&mut self, before: &str, names: &[u8]) -> Result<(), String> {
        let mut names = Fields(names);
        let (start, end, count) = (names.number()?, names.number()?, names.number()?);
        if count == 0 {
            return Ok(());
        }
        for _ in 0..self.random.below(count) {
            names.text()?;
            names.byte()?;
        }
        let (name, own) = (names.text()?, EDITED[self.own]);
        self.ask(4, own, &[number(1), number(end), number(end)].concat())?;
        self.ask(40, own, &text(name))?;
        self.edited[self.own].history += (before.len() + self.text().len()) * 64;
        let (head, now) = (before[..start].to_owned() + name, self.text());
        // The end of a name in marks goes with the start of it.
        let rest =
            [Some(&before[end..]), before[end..].strip_prefix(['`', '"']).filter(|_| name.ends_with(['`', '"']))];
        if !now.strip_prefix(&head).is_some_and(|tail| rest.contains(&Some(tail))) {
            let near = floor_char_boundary(before, start.saturating_sub(20));
            return Err(format!("{name:?} was put in behind {:?}: {:?}", &before[near..end], now.get(near..)));
        }
        // One that stood there already is no step.
        if now == before {
            return Ok(());
        }
        // A file that comes in parts may have ended with that.
        self.coming[self.own].iter_mut().for_each(|again| again.quiet = false);
        self.ask(8, own, &[])?;
        if self.text() != before { Err("undo does not take the name away".to_owned()) } else { Ok(()) }
    }

    /// The lines taken stand where they should, between the others.
    fn check_taken(&self, before: &str, after: &str, fields: &[u8]) -> Result<(), String> {
        let mut fields = Fields(fields);
        let mut numbers = [0; 5];
        for number in &mut numbers {
            *number = fields.number()?;
        }
        let [other, first, count, at, gone] = numbers;
        let lines = |text| -> Vec<&str> { str::split_inclusive(text, '\n').collect() };
        let other = self.session.documents[&other].doc.text().to_string();
        let (old, other) = (lines(before), lines(&other));
        let part = |lines: &[&str], from: usize, to: usize| lines[from.min(lines.len())..to.min(lines.len())].concat();
        let (head, tail) = (part(&old, 0, at), part(&old, at + gone, usize::MAX));
        let middle = after.strip_prefix(&head).and_then(|rest| rest.strip_suffix(&tail));
        // Line breaks are the document's own, and one may be needed on either side.
        let plain = |text: &str| text.replace('\r', "");
        let wanted = part(&other, first, first + count);
        let middle = middle.map(plain);
        let start = if head.is_empty() || head.ends_with('\n') || wanted.is_empty() { "" } else { "\n" };
        let end = if tail.is_empty() || wanted.is_empty() || wanted.ends_with('\n') { "" } else { "\n" };
        if middle != Some(plain(&format!("{start}{wanted}{end}"))) {
            return Err(format!("the lines taken are {middle:?} and not {wanted:?}"));
        }
        Ok(())
    }

    /// Formatting changes blanks only, and nothing when it is done again.
    fn check_format(&mut self, before: &str, after: &str) -> Result<(), String> {
        let solid = |text: &str| text.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        if solid(before) != solid(after) {
            return Err(format!("formatting changed more than blanks: {after:?}"));
        }
        self.ask(22, EDITED[self.own], &[])?;
        if self.text() != after {
            return Err(format!("formatting {after:?} again gives {:?}", self.text()));
        }
        Ok(())
    }

    /// What must hold at any time; with `colors` also that those kept up to date are those of the text read anew.
    fn check(&mut self, colors: bool) -> Result<(), String> {
        let current = self.own;
        for own in 0..2 {
            self.own = own;
            self.check_laid_out(colors)?;
            self.check_document(colors)?;
        }
        self.own = current;
        if colors {
            self.since.clear();
        }
        Ok(())
    }

    fn check_document(&mut self, colors: bool) -> Result<(), String> {
        let open = self.session.documents.get_mut(&EDITED[self.own]).unwrap();
        let (doc, content) = (&open.doc, open.doc.text());
        let whole = content.to_string();
        if whole.len() != content.len() || whole.matches('\n').count() + 1 != content.line_count() {
            return Err("the text miscounts its bytes or lines".to_owned());
        }
        let mut last = 0;
        for (i, selection) in doc.selections().iter().enumerate() {
            let range = selection.range();
            let inside = [range.start, range.end].iter().all(|&at| content.clamp(at) == at);
            if !inside || i > 0 && range.start < last {
                return Err(format!("wrong selections: {:?}", doc.selections()));
            }
            last = range.end;
        }
        for mark in doc.marks() {
            let (start, end) = (mark.start as usize, mark.end as usize);
            if start > end || content.clamp(start) != start || content.clamp(end) != end {
                return Err(format!("a wrong mark: {mark:?}"));
            }
        }
        if !colors {
            return Ok(());
        }
        let mut fresh = Highlighter::new(open.highlighter.language(), content);
        fresh.advance(content, usize::MAX);
        open.highlighter.advance(content, usize::MAX);
        let (mut lines, mut line) = (content.lines_from(0), String::new());
        let (mut kept, mut tokens) = (Vec::new(), Vec::<Token>::new());
        for i in 0..content.line_count() {
            lines.next_into(&mut line);
            open.highlighter.tokens(i, &line, &mut kept);
            fresh.tokens(i, &line, &mut tokens);
            if open.highlighter.start(i) != fresh.start(i) || kept != tokens {
                return Err(format!("line {i} has colors that are out of date"));
            }
            let mut last = 0;
            for token in &tokens {
                let (start, end) = (token.start as usize, token.end as usize);
                if start < last || end <= start || line.get(start..end).is_none() {
                    return Err(format!("a wrong token in {line:?}: {token:?}"));
                }
                last = end;
            }
        }
        self.edited[self.own].good = (whole, doc.selections().to_vec());
        Ok(())
    }

    /// Undoing everything gives the text that was opened, and redoing it the last one.
    fn check_history(&mut self) -> Result<(), String> {
        // A new change takes away what could be redone.
        let last = self.text() + ".";
        self.ask(23, EDITED[self.own], &text(&last))?;
        let (last, first) = (self.text(), self.edited[self.own].first.clone());
        // What undo holds is limited, and then the first steps are gone.
        if self.edited[self.own].history + last.len() * 128 > HISTORY_BYTES {
            return Ok(());
        }
        let requests = self.requests;
        for (operation, name, wanted) in [(8, "undoing", &first), (9, "redoing", &last)] {
            for _ in 0..requests {
                self.ask(operation, EDITED[self.own], &[])?;
            }
            if self.text() != *wanted {
                return Err(format!("{name} everything gives {:?} and not {wanted:?}", self.text()));
            }
            self.check(true)?;
        }
        Ok(())
    }

    fn report(&self, seed: u64, failure: &str) -> String {
        let mut report = format!("{failure}\n\nINCANT_FUZZ_SEED={seed} repeats this.\nfile: {}\n", self.name);
        for (document, edited) in EDITED.iter().zip(&self.edited) {
            let (text, selections) = &edited.good;
            let start = &text[..floor_char_boundary(text, 4000)];
            report += &format!("text {document} before, of {} bytes: {start:?}\n", text.len());
            report += &format!("selections {document} before: {selections:?}\n");
        }
        report + "requests since then, the last one failed:\n  " + &self.since.join("\n  ") + "\n"
    }
}

#[test]
fn random_requests_leave_every_document_in_order() {
    let setting = |name: &str| {
        let value = std::env::var(name).ok().filter(|value| !value.is_empty())?;
        Some(value.parse::<u64>().unwrap_or_else(|_| panic!("{name} is not a number: {value}")))
    };
    let (first, time) = (setting("INCANT_FUZZ_SEED").unwrap_or(SEED), setting("INCANT_FUZZ_SECONDS"));
    println!("INCANT_FUZZ_SEED={first}");
    let (sources, started) = (Sources::read(), Instant::now());
    let (mut rounds, mut requests, mut laid_out, mut found_again) = (0, 0, BTreeSet::new(), [0; 2]);
    let mut held_up = 0;
    let has_time = |rounds| time.map_or(rounds < ROUNDS, |seconds| started.elapsed() < Duration::from_secs(seconds));
    while held_up > 0 || has_time(rounds) {
        let seed = first.wrapping_add(rounds);
        let mut round = Round::new(seed, &sources);
        // A check may also find something that makes the engine's own code fail.
        let done = catch_unwind(AssertUnwindSafe(|| round.run(&sources)));
        if let Err(failure) = done.unwrap_or_else(|_| Err("a check failed; the message above says where".to_owned())) {
            held_up += 1;
            if failure.starts_with(HELD_UP) && held_up <= REPEATS {
                continue;
            }
            panic!("{}", round.report(seed, &failure));
        }
        held_up = 0;
        rounds += 1;
        requests += round.requests;
        laid_out.append(&mut round.laid_out);
        (0..2).for_each(|i| found_again[i] += round.found_again[i]);
    }
    if time.is_none() {
        // Blocks are those of Markdown, of which there is little here, and have nothing to do with rows.
        laid_out.insert(24);
        let missing: Vec<_> = ASKED.iter().filter(|&operation| !laid_out.contains(operation)).collect();
        assert!(missing.is_empty(), "never done while a document is laid out: {missing:?}");
        assert!(found_again.iter().all(|&count| count > 100), "encodings found again: {found_again:?}");
    }
    println!(
        "{rounds} rounds, {requests} requests, {found_again:?} found again, {:.1} s",
        started.elapsed().as_secs_f64()
    );
}

/// As when a part of a save fails, after which no request comes for the document.
#[test]
fn a_failure_answers_what_waits_for_the_document() {
    let mut session = Session::new();
    let mut ask = |request: usize, operation: u8, fields: &[u8]| {
        session.answer(&[&number(request)[..], &[operation], &number(1), fields].concat()).unwrap()
    };
    ask(1, 1, &[text("a.rs"), text("fn a() {}")].concat());
    assert!(ask(2, 12, &[]).is_empty(), "the outline is read later");
    session.documents.get_mut(&1).unwrap().fail();
    let of = |replies: Vec<Frame>| replies.iter().map(Frame::request).collect::<Vec<_>>();
    let (replies, more) = session.read_on();
    assert!(more, "another document may wait");
    assert_eq!(of(replies), [2]);
    assert!(session.read_on().0.is_empty());
    // The same when it is closed first.
    session.documents.remove(&1);
    session.answer(&[&number(3)[..], &[1], &number(1), &text("a.rs"), &text("fn a() {}")].concat()).unwrap();
    session.answer(&[&number(4)[..], &[12], &number(1)].concat()).unwrap();
    session.documents.get_mut(&1).unwrap().fail();
    let closed = session.answer(&[&number(5)[..], &[2], &number(1)].concat()).unwrap();
    assert_eq!(of(closed), [5, 4]);
}

/// Also in the last step, in which the answer is written.
#[test]
fn a_failure_in_the_last_step_answers_too() {
    for operation in [10, 11] {
        let mut session = Session::new();
        let mut ask = |request: usize, operation: u8, fields: &[u8]| {
            session.answer(&[&number(request)[..], &[operation], &number(1), fields].concat()).unwrap()
        };
        ask(1, 1, &[text("a.rs"), text("fn a() {}")].concat());
        assert!(ask(2, operation, &number(3)).is_empty(), "{operation} is answered later");
        assert!(ask(3, 12, &[]).is_empty());
        // The declarations are those of a longer text.
        let longer = Text::new(&("\n".repeat(50) + "fn a() {}"));
        let mut colors = Highlighter::new(for_file("a.rs"), &longer);
        colors.advance(&longer, SLICE);
        let mut reader = OutlineReader::new(&longer, &colors);
        while !reader.advance(&longer, &colors, SLICE) {}
        session.documents.get_mut(&1).unwrap().jobs[0].reader = Some(reader);
        let (replies, more) = session.read_on();
        let mut found: Vec<_> = replies.iter().map(Frame::request).collect();
        found.sort_unstable();
        assert_eq!((found, more), (vec![2, 3], true), "{operation}");
        assert!(session.documents[&1].broken && !session.read_on().1);
    }
}
