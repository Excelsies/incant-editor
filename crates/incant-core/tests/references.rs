use incant_core::document::Document;
use incant_core::navigation::{Outline, Reference, ReferenceReader, name_at, scan, uses};
use incant_core::syntax::{Highlighter, for_file};
use std::collections::BTreeMap;

#[path = "support/clock.rs"]
mod clock;

fn open(file: &str, source: &str) -> (Document, Highlighter) {
    let doc = Document::open(source.as_bytes()).unwrap();
    let mut highlighter = Highlighter::new(for_file(file), doc.text());
    while !highlighter.advance(doc.text(), 1000) {}
    (doc, highlighter)
}

/// The names of a file, read in steps of so many lines.
fn read(doc: &Document, highlighter: &Highlighter, step: usize) -> ReferenceReader {
    let mut reader = ReferenceReader::new(highlighter);
    while !reader.advance(doc.text(), highlighter, step) {}
    reader
}

/// Where a place is, and whether it declares its name.
type Place = (usize, bool);

fn places(found: Vec<Reference>) -> Vec<Place> {
    found.into_iter().map(|place| (place.start, place.declares.is_some())).collect()
}

/// What is added to the number of a name that has other places which are not found.
const LACKS: u32 = 1000;

/// The text without its marks, the places of each name by its number, and those that are no names.
fn unmark(marked: &str) -> (String, BTreeMap<u32, Vec<Place>>, Vec<usize>) {
    let (mut source, mut names, mut none) = (String::new(), BTreeMap::<u32, Vec<Place>>::new(), Vec::new());
    let mut rest = marked;
    while let Some((before, after)) = rest.split_once('⟦') {
        source.push_str(before);
        let (mark, after) = after.split_once('⟧').unwrap();
        match mark {
            "-" => none.push(source.len()),
            _ => {
                let number: u32 = mark.trim_start_matches(['+', '?']).parse().unwrap();
                let lacks = if mark.contains('?') { LACKS } else { 0 };
                names.entry(number + lacks).or_default().push((source.len(), mark.contains('+')));
            }
        }
        rest = after;
    }
    source.push_str(rest);
    (source, names, none)
}

#[test]
fn conformance() {
    let data = include_str!("../../../conformance/references.txt");
    let (mut cases, mut wrong) = (0, Vec::new());
    for case in data.split("\n=== ").skip(1) {
        let (head, marked) = case.split_once('\n').unwrap();
        let (source, names, none) = unmark(marked);
        let file = head.split(' ').next().unwrap();
        for source_of in [source.clone(), source.replace('\n', "\r\n")] {
            let moved =
                |at: usize| if source_of.len() > source.len() { at + source[..at].matches('\n').count() } else { at };
            let (doc, highlighter) = open(file, &source_of);
            let reader = read(&doc, &highlighter, if source_of.len() > source.len() { 1 } else { usize::MAX });
            let show = |at: usize| {
                let end = source_of[at..].char_indices().nth(12).map_or(source_of.len(), |(length, _)| at + length);
                format!("{}:{:?}", doc.text().line_of(at) + 1, &source_of[at..end])
            };
            let mut check = |at: usize, all: bool, expected: Option<Vec<Place>>| {
                let found = reader.find(doc.text(), at, all).map(places);
                if found != expected {
                    let list = |all: Option<Vec<Place>>| {
                        all.map(|all| all.iter().map(|&(a, own)| format!("{}{own}", show(a))).collect::<Vec<_>>())
                    };
                    wrong.push(format!("{head}: {} is {:?}, not {:?}", show(at), list(expected), list(found)));
                }
            };
            for (&number, places) in &names {
                let all: Vec<_> = places.iter().map(|&(at, own)| (moved(at), own)).collect();
                let own: Vec<_> = all.iter().copied().filter(|&(_, own)| own).collect();
                for &(at, _) in &all {
                    check(at, true, (number < LACKS).then(|| all.clone()));
                    check(at, false, Some(own.clone()));
                }
            }
            for &at in &none {
                check(moved(at), true, None);
                check(moved(at), false, None);
            }
        }
        cases += 1;
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    assert!(cases >= 12, "only {cases} cases were found");
}

/// What follows the uses of code finds nothing in values, and what stands in code is none of the names here.
#[test]
fn values_and_code_have_no_name_in_common() {
    let data = include_str!("../../../conformance/references.txt");
    let mut values = 0;
    for case in data.split("\n=== ").skip(1) {
        let (head, marked) = case.split_once('\n').unwrap();
        let (source, names, _) = unmark(marked);
        let file = head.split(' ').next().unwrap();
        let (doc, highlighter) = open(file, &source);
        let reader = read(&doc, &highlighter, usize::MAX);
        let is_code = |at: usize| {
            ["script", "style"].iter().any(|tag| {
                source[..at].matches(&format!("<{tag}>")).count() > source[..at].matches(&format!("</{tag}>")).count()
            })
        };
        for &(at, _) in names.values().flatten().filter(|(at, _)| !is_code(*at)) {
            assert_eq!(name_at(doc.text(), &highlighter, at), None, "{head}: {:?}", &source[at..]);
            let end = reader.name_at(at).unwrap().end;
            let starts = uses(doc.text(), &highlighter, &source[at..end]).into_iter().map(|place| place.start);
            let scanned = scan(&source, for_file(file), &source[at..end], 0, usize::MAX).into_iter().map(|p| p.start);
            assert!(starts.chain(scanned).all(is_code), "{head}: {:?}", &source[at..end]);
            values += 1;
        }
    }
    assert!(values > 100, "{values} values");
}

#[test]
fn files_of_other_languages_have_no_such_names() {
    for (file, source) in
        [("a.js", "\n\na = '<p id=\"b\">'; <p id='b'/>"), ("a.md", "<p id=\"b\">\n\n```html\n<p id=b>\n```\n")]
    {
        let (doc, highlighter) = open(file, source);
        let mut reader = ReferenceReader::new(&highlighter);
        assert!(reader.advance(doc.text(), &highlighter, 1), "{file} has nothing to read");
        assert!((0..=source.len()).all(|at| reader.find(doc.text(), at, true).is_none()), "{file}");
    }
}

#[test]
fn a_long_line_counts_as_many() {
    let line = "<p id=a>".repeat(1000) + "\n";
    let (doc, highlighter) = open("a.html", &line.repeat(20));
    let mut reader = ReferenceReader::new(&highlighter);
    let steps = (1..).take_while(|_| !reader.advance(doc.text(), &highlighter, 20)).count();
    assert!(steps >= 19, "all of it was read in {steps} steps");
}

/// A number that looks like chance and is the same every time.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }
}

/// Pieces of a page, a schema, a build file, beans and a layout, before and behind what they hold. In them `@` is a
/// name; it names what the letter behind it says, `-` when it names nothing, and `u` when that cannot be known.
#[rustfmt::skip]
const KINDS: &[(&str, &str, &str, &[&str])] = &[
    ("a.html", "<!DOCTYPE html>\n", "", &[
        "<p id=\"@i\">", "<p\n  id=@i\n>", "<P ID='@i' title='@-' class=\"@-\">@-</P>", "<a href=\"#@i\">", "<a name=@i href=#@i>",
        "<label for=\"@i\">", "<b aria-labelledby=\"@i @i\n @i\">", "<input name=\"@-\" id=\"@i\">", "<select name=@- form=@i></select>",
        "<iframe name=\"@-\"></iframe>", "<a target=@->", "<b data-x=\"@u\">", "<b x='a, #@u'>", "<b :id=\"@u.b\">", "<b ng-x=\"a.@-\">", "<c:set id='@u'/>", "<map name=\"@m\">", "<img usemap=\"#@m\">", "<meta name=\"@-\" content=\"@-\">",
        "<script>let @- = \"@-\"; document.getElementById('@i').@-; a.getElementById('@-'); x(\"#@-\") // @-\n</script>", "<style>#@i, .@- { fill: url(#@i); @-: @-; color: #abc }</style>",
        "<!-- <p id=\"@-\"> -->", "<textarea><p id=\"@-\"></textarea>", "<g fill=\"url(#@i)\" style='a: url( \"#@i\" )'/>",
        "<button data-target=\"#@i, .@-\" onclick=\"getElementById('@i').@-('@-')\">", "\r\n", "@- ", "</p>", "<i @- @-=\"x\">",
        "<form action=\"#@u\">", "<b on-x=\"@u()\">", "<b onclick=\"@-()\">", "<q cite=' #@u '>", "<q cite=\"a.html#@-\">", "<b aria-owns=\"a,@u\">", "<b data-target=\"[id=@u] #@i\">", "<b title=\"@- #@u\">",
    ]),
    ("a.xsd", "<x:schema xmlns:x=\"http://www.w3.org/2001/XMLSchema\" xmlns:t=\"urn:t\" xmlns:u=\"urn:u\" targetNamespace=\"urn:t\">\n", "</x:schema>", &[
        "<x:element name=\"@e\" type=\"t:@t\"/>", "<x:complexType name='@t'><x:element name=\"@-\" type=\"t:@t\"/></x:complexType>",
        "<x:simpleType name=\"@t\"><x:union memberTypes=\"t:@t x:@-\n u:@T t:@t\"/></x:simpleType>\n", "<x:group name=\"@g\"><x:element ref=\"t:@e\"/></x:group>",
        "<x:complexType name=\"@t\"><x:group ref=\"t:@g\"/><x:attribute ref=\"t:@a\"/></x:complexType>", "<x:attribute name=\"@a\" type=\"x:@-\"/>",
        "<x:element name=\"@e\" substitutionGroup=\"t:@e\"/>\n", "<!-- name=\"@-\" -->", "<x:element ref=\"u:@E\" fixed=\"@-\"/>", "<y name=\"@u\"/>", "<x:element name=\"@e\" u:a=\"t:@u\"/>", "<x:any notQName=\"t:@u\"/>",
    ]),
    ("build.xml", "<project name=\"x\">\n", "</project>", &[
        "<target name=\"@t\" depends=\"@t, @t\" if=\"@-\"/>\n", "<target name='@t'><antcall target=\"@t\"/><echo>@-</echo></target>", "<property name=\"@-\" value=\"@u\"/>", "<arg value=\"@-\"/>",
        "<path refid=\"@i\"/>", "<path id=\"@i\"/>", "<javac classpathref=\"@i\" srcdir=\"@-\"/>", "<ant antfile=\"@-\" target=\"@u\"/>", "<b loaderRef=\"@u\"/>", "<echo message=\"${toString:@u}\"/>", "<echo message=\"${@-}\"/>", "<arg value=\"-a ${toString:@u}\"/>",
    ]),
    ("a.xml", "<beans>\n", "</beans>", &[
        "<bean id=\"@i\" class=\"@-\"><property name=\"@-\" ref=\"@i\"/></bean>\n", "<bean name=\"@i,@i\" parent='@i' depends-on=\"@i @i\"/>", "<ref bean=\"@i\"/>",
        "<property name=\"@-\" value=\"@u\"/>", "<a:b id=\"@i\" c-ref=\"@i\"/>", "<a:b c=\"@u, x\"/>", "<bean class=\"#{@u.x}\"/>", "<b idrefs=\"a,@u\"/>", "<b URI=\"#xpointer(id('@u'))\"/>", "<alias name=\"@i\" alias=\"@i\"/>",
    ]),
    ("layout.xml", "<L xmlns:android=\"http://schemas.android.com/apk/res/android\">\n", "</L>", &[
        "<B android:id=\"@+id/@i\" android:text=\"@string/@s\" a=\"@id/@i\"/>\n", "<B b=\"@+id/@i\" c=\"@color/@c\" d=\"@android:color/@-\" e='@-'/>", "<B a=\"@string/@s\" b=\"@-\"/>", "<B a=\"@{@u.x}\"/>", "<B a=\"@com.v:id/@u\"/>", "<B a=\"@id/x, @id/@u\"/>",
    ]),
];

/// In invented files whose every place is known, a name has exactly the places it was given, and with a new name in them
/// it still has these, nothing else has changed, and no other name got or lost one. Where its text may name something
/// that is not known, it has none but its declarations.
#[test]
fn a_new_name_goes_to_the_places_of_the_old_one_and_no_others() {
    let mut random = Random(11);
    let mut renamed = 0;
    for round in 0..2000 {
        let &(file, before, after, pieces) = &KINDS[round % KINDS.len()];
        let mut truth = BTreeMap::<(&str, char), Vec<usize>>::new();
        let (mut source, mut none, mut unknown) = (before.to_owned(), Vec::new(), Vec::new());
        for _ in 0..1 + random.below(12) {
            // `@+id/` and its like are of the file; a name is `@` and the letter of what it names before a mark.
            let mut rest = random.of(pieces);
            while let Some(at) = rest.find('@') {
                source.push_str(&rest[..at]);
                let mut letters = rest[at + 1..].chars();
                let thing = letters.next().unwrap();
                if letters.next().is_some_and(char::is_alphabetic) || matches!(thing, '+' | '{') {
                    source.push('@');
                    rest = &rest[at + 1..];
                    continue;
                }
                let name = random.of(&["add", "b-1", "é", "total"]);
                match thing {
                    '-' => none.push(source.len()),
                    'u' => unknown.push(name),
                    _ => truth.entry((name, thing)).or_default().push(source.len()),
                }
                source.push_str(name);
                rest = &rest[at + 2..];
            }
            source.push_str(rest);
        }
        source.push_str(after);
        let (doc, highlighter) = open(file, &source);
        let reader = read(&doc, &highlighter, 1 + random.below(3));
        let starts = |reader: &ReferenceReader, doc: &Document, at: usize| {
            reader.find(doc.text(), at, true).map(|found| found.iter().map(|place| place.start).collect::<Vec<_>>())
        };
        for (name, places) in &truth {
            let expected = (!unknown.contains(&name.0)).then_some(places);
            for &at in places {
                assert_eq!(starts(&reader, &doc, at).as_ref(), expected, "{name:?} at {at} in {file}: {source}");
                let own = reader.find(doc.text(), at, false).expect("its declarations");
                assert!(own.iter().all(|place| places.contains(&place.start)), "{name:?} in {file}: {source}");
            }
        }
        for &at in &none {
            assert_eq!(starts(&reader, &doc, at), None, "{at} in {file}: {source}");
        }
        truth.retain(|(name, _), _| !unknown.contains(name));
        let Some((&(name, _), places)) = truth.iter().nth(random.below(truth.len().max(1))) else { continue };
        let mut changed = source.clone();
        places.iter().rev().for_each(|&at| changed.replace_range(at..at + name.len(), "zq"));
        let moved = |at: usize| {
            let gone = places.iter().filter(|&&place| place < at).count();
            at + 2 * gone - name.len() * gone
        };
        let (doc, highlighter) = open(file, &changed);
        let reader = read(&doc, &highlighter, usize::MAX);
        for places in truth.values() {
            let expected: Vec<_> = places.iter().map(|&at| moved(at)).collect();
            assert_eq!(starts(&reader, &doc, expected[0]).as_ref(), Some(&expected), "{name:?} in {file}: {changed}");
        }
        renamed += places.len();
    }
    assert!(renamed > 2_000, "{renamed} places");
}

/// Whatever stands in markup, small steps find what large ones do, every place has the name, and all places of a name
/// give the same ones.
#[test]
fn random_markup_has_the_same_names_from_every_place() {
    #[rustfmt::skip]
    let pieces = [
        "<p", "<a", "<label", "<x:element", "<target", "<bean", "<script", "</script>", "<style>", "</style>", "<textarea>", "</textarea>", "</a>", "</p>",
        ">", ">", "/>", " id=", " name=", " href=", " for=", " ref=", " type=", " depends=", " fill=", " data-target=", " onclick=", " a:b=", " xmlns:x=", "\"a\"",
        "'b'", "a", "\"#a\"", "'#b'", "\"a b\"", "'x:a, b '", "\"@id/a\"", "'url(#a) url(\"#b\")'", "\"getElementById('a')\"", "\"http://www.w3.org/2001/XMLSchema\"", "\"", "'", "\n", "\r\n",
        " ", "b", "<!--", "-->", "<![CDATA[", "]]>", "<?a ", "?>", "<!a ", "document.", "getElementById(", ")", "#a", "{", "}", ";", "url(", "é", "\\", "@", "<project>", "<beans>", "<x:schema>",
    ];
    let mut random = Random(7);
    let mut found = 0;
    for round in 0..4000 {
        let mut source = String::new();
        for _ in 0..random.below(40) {
            let (tag, attribute, value) =
                (pieces[random.below(7)], pieces[17 + random.below(12)], pieces[29 + random.below(11)]);
            match random.below(3) {
                0 => source.push_str(random.of(&pieces)),
                _ => source.extend([tag, attribute, value, ">"]),
            }
        }
        let file = ["a.html", "a.xml"][round % 2];
        let (doc, highlighter) = open(file, &source);
        let (whole, stepped) = (read(&doc, &highlighter, usize::MAX), read(&doc, &highlighter, 1));
        for at in (0..=source.len()).filter(|&at| source.is_char_boundary(at)) {
            let places = whole.find(doc.text(), at, true);
            assert_eq!(places, stepped.find(doc.text(), at, true), "{at} in {file}: {source:?}");
            let own = whole.find(doc.text(), at, false);
            assert_eq!(own, stepped.find(doc.text(), at, false), "{at} in {file}: {source:?}");
            let Some(places) = places else { continue };
            let declared: Vec<_> = places.iter().filter(|place| place.declares.is_some()).cloned().collect();
            assert_eq!(own, Some(declared), "{at} in {file}: {source:?}");
            assert!(places.windows(2).all(|pair| pair[0].end < pair[1].start), "{at} in {file}: {source:?}");
            let own = places.iter().find(|place| place.start <= at && at <= place.end).expect("its own place");
            let name = &source[own.start..own.end];
            for place in &places {
                assert_eq!(&source[place.start..place.end], name, "{at} in {file}: {source:?}");
                assert_eq!(
                    whole.find(doc.text(), place.start, true).as_ref(),
                    Some(&places),
                    "{at} in {file}: {source:?}"
                );
            }
            found += places.len();
        }
        // The outline reads the same file in its own way.
        drop(Outline::read(doc.text(), &highlighter));
    }
    assert!(found > 10_000, "{found} places");
}

#[test]
fn time_grows_with_the_input_and_not_with_its_square() {
    let pieces = [
        ("a.html", "<p id=a>"),
        ("a.html", "<b id=a>\n"),
        ("a.html", "<p for='a a' "),
        ("a.html", " id=a\n"),
        ("a.html", "<p id='a\n"),
        ("a.html", "<p data-target='#a#a"),
        ("a.html", "<p data-target='#a#a'>"),
        ("a.html", "<p onclick=\"getElementById('a\">"),
        ("a.html", "getElementById('"),
        ("a.html", "document.getElementById('a', "),
        ("a.html", "this .window  .document\t. getElementById("),
        ("a.html", "url(#a"),
        ("a.html", "url( &quot;#a "),
        ("a.html", "url('#a"),
        ("a.html", "a.b:c "),
        ("a.html", "@a #a "),
        ("a.html", "#[\\a,"),
        ("a.html", "<label for='a a a a'>"),
        ("a.html", "<script></script id=a>"),
        ("a.xml", "<a id='a'/>"),
        ("a.xml", "<a id='a' "),
        ("a.xml", "<a xmlns:a='a' "),
        ("a.xml", "<a xmlns:a='a'>"),
        ("a.xml", "<a xmlns:a='a'/>"),
        ("a.xml", " style='url(#"),
        ("a.xml", "url(#a) "),
        ("a.xml", "url(#a"),
        ("a.xml", "< #a"),
        ("a.xml", "<b #a "),
        ("a.xml", "<a:a"),
        ("a.xml", "<b:schema xmlns:b='http://www.w3.org/2001/XMLSchema'><b:element name='a' type='a'>"),
    ];
    for (file, piece) in pieces {
        // An attribute is read once its tag ends.
        for (head, tail) in [
            ("<a>", ""),
            ("<script>document.getElementById('a'); ", "</script>"),
            ("<style>", "</style>"),
            ("<a style='", "'>"),
            ("<a style=\"", "\">"),
            ("<a onclick=\"", "\">"),
            ("<a aria-owns='", "'>"),
            ("<a href='#", "'>"),
            ("<a data-target=\"", "\">"),
            ("<a x='", "'>"),
        ] {
            let look = |(doc, highlighter): &mut (Document, Highlighter)| {
                drop(read(doc, highlighter, 500).find(doc.text(), doc.text().len() / 2, true));
            };
            let source = |n: usize| [head, &piece.repeat(n), tail].concat();
            clock::grows(&format!("{file}: {head}{piece:?}"), 8_000, |n| open(file, &source(n)), look);
        }
    }
    // A name that nearly stands at every place of a value.
    for (piece, length) in [("aa/", 20), ("aa/", usize::MAX), ("a", usize::MAX)] {
        let open = |n: usize| {
            let (doc, highlighter) = open(
                "a.html",
                &format!(
                    "<p id='{}'><b x='b{}'>",
                    &piece.repeat(length.min(n))[piece.len() / 2..],
                    piece.repeat(3 * n)
                ),
            );
            let reader = read(&doc, &highlighter, 500);
            (doc, reader)
        };
        let look = |(doc, reader): &mut (Document, ReferenceReader)| drop(reader.find(doc.text(), 8, true));
        clock::grows(&format!("up to {length} bytes of {piece:?}"), 30_000, open, look);
    }
}
