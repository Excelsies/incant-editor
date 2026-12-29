use incant_core::document::{Document, LineEdit, Selection, Unit};
use incant_core::lines::LineAction;
use incant_core::motion::{Motion, Pick};
use incant_core::syntax::{Highlighter, for_file};

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

/// Requests in any order leave the selections ordered and on characters, the colors as if read afresh, and a
/// history that leads back to the first byte and forward again.
fn random_requests(seeds: std::ops::Range<u64>) {
    let source = "fn a() {\r\n    // é👩‍💻\n\tlet x = \"s\";\n\n  /* b\n */ y\r\n}\nend";
    let units = [Motion::Character, Motion::Word, Motion::LineEdge, Motion::Line, Motion::Document];
    let picks = [Pick::Cursor, Pick::Word, Pick::Line, Pick::Document];
    let actions = [
        LineAction::Indent,
        LineAction::Outdent,
        LineAction::Comment("//"),
        LineAction::MoveUp,
        LineAction::MoveDown,
        LineAction::Duplicate,
        LineAction::Delete,
    ];
    for seed in seeds {
        let mut random = Random(seed * 7919 + 1);
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let mut colors = Highlighter::new(for_file("a.rs"), doc.text());
        colors.advance(doc.text(), usize::MAX);
        for step in 0..60 {
            let edits = match random.below(8) {
                0..=2 => {
                    let (unit, count) = (units[random.below(5)], random.below(4));
                    doc.move_heads(random.below(2) == 0, unit, count, random.below(2) == 0);
                    Vec::new()
                }
                3 => {
                    let at = random.below(doc.text().len() + 1);
                    doc.pick(at, picks[random.below(4)], random.below(3) > 0, random.below(4) == 0);
                    Vec::new()
                }
                4 => doc.insert(["x", "\n", "é", "*/", ""][random.below(5)], step * 400),
                5 => doc.erase_backward(Unit::Character, step * 400),
                _ if doc.text().len() > 4000 => doc.undo(),
                _ => doc.edit_touched_lines(actions[random.below(7)], usize::MAX, step * 400).unwrap(),
            };
            colors.edited(&edits);
            colors.advance(doc.text(), usize::MAX);
            let selections = doc.selections();
            assert!(selections.windows(2).all(|w| w[0].range().end <= w[1].range().start), "seed {seed} step {step}");
            for s in selections {
                assert_eq!((doc.text().clamp(s.anchor), doc.text().clamp(s.head)), (s.anchor, s.head), "seed {seed}");
            }
            assert!(selections.iter().any(|s| s.head == doc.caret()));
            let mut fresh = Highlighter::new(for_file("a.rs"), doc.text());
            fresh.advance(doc.text(), usize::MAX);
            let (mut a, mut b) = (Vec::new(), Vec::new());
            for line in 0..doc.text().line_count() {
                let text = doc.text().line(line);
                colors.tokens(line, &text, &mut a);
                fresh.tokens(line, &text, &mut b);
                assert_eq!(a, b, "seed {seed} step {step} line {line}");
            }
        }
        let text = |doc: &Document| doc.file_pieces().collect::<String>();
        let (last, selections) = (text(&doc), doc.selections().to_vec());
        while !doc.redo().is_empty() {}
        let last = if text(&doc) == last { last } else { text(&doc) };
        while !doc.undo().is_empty() {}
        assert_eq!(text(&doc), source, "seed {seed}");
        while !doc.redo().is_empty() {}
        assert_eq!(text(&doc), last, "seed {seed}");
        assert!(!selections.is_empty());
    }
}

#[test]
fn random_requests_a() {
    random_requests(0..300);
}

#[test]
fn random_requests_b() {
    random_requests(300..600);
}

#[test]
fn random_requests_c() {
    random_requests(600..900);
}

#[test]
fn a_line_edit_that_changes_nothing_is_not_a_step() {
    let mut doc = Document::open(b"a\nb").unwrap();
    doc.select(&[Selection { anchor: 0, head: 3 }]);
    assert!(doc.edit_touched_lines(LineAction::Outdent, 0, 0).unwrap().is_empty());
    assert!(!doc.is_modified());
    assert_eq!(doc.selections(), [Selection { anchor: 0, head: 3 }]);
}

#[test]
fn undo_after_two_line_edits_goes_back_one_at_a_time() {
    let mut doc = Document::open(b"a\nb\nc").unwrap();
    doc.edit_touched_lines(LineAction::MoveDown, 0, 0).unwrap();
    doc.edit_touched_lines(LineAction::MoveDown, 0, 10).unwrap();
    doc.undo();
    assert_eq!(doc.text().slice(0..5), "b\na\nc");
}

/// Toggled twice, comments leave every byte and selection where it was, and undo goes back one toggle at a time.
#[test]
fn comments_toggled_twice_leave_the_text_as_it_was() {
    let pieces = [
        ("a.css", "a {|  b: \"x\";  |\t}||  |/* c */|/*|*/|x /* y */ z|é: -1;\t|/|*"),
        (
            "a.html",
            "<p>|  a--b  |\t</p>||<div|  class=\"a\"|>|<!-- c -->|<!--|-->|<script>|let a = `|</script>|<style>|a {}|/*",
        ),
        ("a.html", "<script>|let a;|  // b||</script>|<style>|  a {}  |\tb {}|/* c */|</style>|<p>"),
        ("a.xml", "<a>|  b - |</a>||<![CDATA[|]]>|<!-- c -->|<!--|-->|\"|x--y|<b"),
        ("a.md", "# a|- b  |  > c||```js|```|let a;|```css|~~~|<!-- c -->|<!--|-->|> ```py|    d"),
    ];
    let (mut toggled, mut wrapped) = (0, 0);
    for seed in 0..6000 {
        let mut random = Random(seed * 7919 + 1);
        let (name, lines) = pieces[random.below(pieces.len())];
        let lines: Vec<_> = lines.split('|').collect();
        let mut source = String::new();
        for _ in 0..1 + random.below(10) {
            source += lines[random.below(lines.len())];
            source += ["\n", "\r\n"][random.below(2)];
        }
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let mut colors = Highlighter::new(for_file(name), doc.text());
        colors.advance(doc.text(), usize::MAX);
        let cursors = 1 + random.below(3);
        let mut place = || doc.text().clamp(random.below(source.len() + 1));
        let selections: Vec<_> = (0..cursors).map(|_| Selection { anchor: place(), head: place() }).collect();
        doc.select(&selections);
        let text = |doc: &Document| doc.file_pieces().collect::<String>();
        let before = doc.selections().to_vec();
        // A mixture is made even by the first toggle, so only the one after it can be taken back by another.
        let result = doc.toggle_comments(&colors, usize::MAX, 0);
        let Ok(edits) = result else {
            assert_eq!((text(&doc), doc.selections()), (source, &before[..]), "seed {seed}");
            continue;
        };
        if edits.is_empty() {
            continue;
        }
        toggled += 1;
        colors.edited(&edits);
        colors.advance(doc.text(), usize::MAX);
        let (once, between) = (text(&doc), doc.selections().to_vec());
        let had = ["/* c", "<!-- c", "// b"].iter().any(|mark| source.contains(mark));
        match doc.toggle_comments(&colors, usize::MAX, 0) {
            Ok(_) if !had => {
                wrapped += 1;
                assert_eq!((text(&doc), doc.selections()), (source.clone(), &before[..]), "seed {seed}");
                doc.undo();
                assert_eq!((text(&doc), doc.selections()), (once, &between[..]), "seed {seed}");
            }
            Ok(edits) if !edits.is_empty() => drop(doc.undo()),
            Ok(_) => {}
            // Only a comment that starts between the cursors, and that the first toggle brought out, may do this.
            Err(why) => assert!(cursors > 1 || had, "seed {seed}: {why}"),
        }
        doc.undo();
        assert_eq!((text(&doc), doc.selections()), (source, &before[..]), "seed {seed}");
        assert!(doc.undo().is_empty(), "seed {seed}");
    }
    assert!(toggled > 1500 && wrapped > 800, "{toggled} toggled, {wrapped} wrapped");
}

#[test]
fn comments_take_no_more_room_than_there_is() {
    let mut doc = Document::open(b"a\n\nb").unwrap();
    let colors = Highlighter::new(for_file("a.css"), doc.text());
    doc.select(&[Selection { anchor: 0, head: 4 }]);
    assert_eq!(doc.toggle_comments(&colors, 11, 0), Err("the document would grow too large".to_owned()));
    assert!(!doc.is_modified());
    assert_eq!(doc.toggle_comments(&colors, 12, 0).unwrap().len(), 4);
    assert_eq!(doc.text().slice(0..doc.text().len()), "/* a */\n\n/* b */");
    // Code in a page has line comments of its own.
    let page = "<script>\na\nb\n</script>\n";
    let mut doc = Document::open(page.as_bytes()).unwrap();
    let mut colors = Highlighter::new(for_file("a.html"), doc.text());
    while !colors.advance(doc.text(), 100) {}
    doc.select(&[Selection { anchor: 9, head: 12 }]);
    assert_eq!(doc.toggle_comments(&colors, 5, 0), Err("the document would grow too large".to_owned()));
    assert!(!doc.is_modified());
    assert_eq!(doc.toggle_comments(&colors, 6, 0).unwrap().len(), 2);
    assert_eq!(doc.text().to_string(), page.replace("a\nb", "// a\n// b"));
}

/// What adds text says so when there is no room for it, and with one byte more it does as it is asked.
#[test]
fn edits_take_no_more_room_than_there_is() {
    let lines = |action: LineAction| move |doc: &mut Document, room: usize| doc.edit_touched_lines(action, room, 0);
    let key = |doc: &mut Document, key: &str, room: usize| {
        let mut colors = Highlighter::new(for_file("a.js"), doc.text());
        while !colors.advance(doc.text(), 100) {}
        doc.type_text(key, &colors, room, 0)
    };
    let tidy = |doc: &mut Document, room: usize| {
        let mut colors = Highlighter::new(for_file("a.js"), doc.text());
        doc.tidy(true, true, &mut colors, room, 0)
    };
    let line_break = |doc: &mut Document, room: usize| doc.insert_line_break(room, 0);
    let (indent, duplicate) = (lines(LineAction::Indent), lines(LineAction::Duplicate));
    let (outdent, comment) = (lines(LineAction::Outdent), lines(LineAction::Comment("//")));
    type Edit<'a> = &'a dyn Fn(&mut Document, usize) -> Option<Vec<LineEdit>>;
    let run = |name: &str, text: &str, own: &[(usize, usize)], edit: Edit, room: usize, new: &str| {
        let ready = || {
            let mut doc = Document::open(text.as_bytes()).unwrap();
            doc.select(&own.iter().map(|&(anchor, head)| Selection { anchor, head }).collect::<Vec<_>>());
            doc
        };
        if room > 0 {
            let mut doc = ready();
            assert_eq!(edit(&mut doc, room - 1), None, "{name}");
            assert_eq!((doc.text().to_string().as_str(), doc.is_modified()), (text, false), "{name}");
        }
        let mut doc = ready();
        assert!(edit(&mut doc, room).is_some(), "{name}");
        assert_eq!(doc.text().to_string(), new, "{name}");
    };
    run("indent", "a\n\nb", &[(0, 4)], &indent, 8, "    a\n\n    b");
    run("indent at cursors", "a\nb", &[(1, 1), (2, 2)], &indent, 7, "a   \n    b");
    run("outdent", "    a", &[(0, 5)], &outdent, 0, "a");
    run("comment", "a\nb", &[(0, 3)], &comment, 6, "// a\n// b");
    run("comments gone", "// a", &[(0, 0)], &comment, 0, "a");
    run("duplicate", "a\nlong line\n", &[(0, 0)], &duplicate, 2, "a\na\nlong line\n");
    run("duplicate the last line", "a\r\nb", &[(3, 3)], &duplicate, 3, "a\r\nb\r\nb");
    run("line break", "  a", &[(3, 3)], &line_break, 3, "  a\n  ");
    run("line break over text", "abc", &[(0, 3)], &line_break, 0, "\n");
    run("enter in brackets", "{}", &[(1, 1)], &|doc, room| key(doc, "\n", room), 6, "{\n    \n}");
    run("a bracket and its partner", "", &[(0, 0)], &|doc, room| key(doc, "(", room), 2, "()");
    run("quotes around", "ab", &[(0, 2)], &|doc, room| key(doc, "\"", room), 2, "\"ab\"");
    run("a partner stepped over", "()", &[(1, 1)], &|doc, room| key(doc, ")", room), 1, "())");
    let over = |doc: &mut Document, room: usize| {
        key(doc, "(", 2).unwrap();
        key(doc, ")", room)
    };
    run("a partner that typing added", "", &[(0, 0)], &over, 0, "()");
    run("letters", "ab", &[(0, 0), (2, 2)], &|doc, room| doc.insert_within("xy", room, 0), 4, "xyabxy");
    run("a letter over text", "abc", &[(0, 2)], &|doc, room| key(doc, "x", room), 0, "xc");
    run("a letter", "", &[(0, 0)], &|doc, room| key(doc, "x", room), 1, "x");
    let name = |doc: &mut Document, room: usize| {
        let colors = Highlighter::new(for_file("a.js"), doc.text());
        doc.put_name("total", &colors, room, 0)
    };
    run("a name", "to to", &[(2, 2), (5, 5)], &name, 6, "total total");
    run("a name over text", "long names", &[(0, 10)], &name, 0, "total");
    run("two cursors in one name", "tota", &[(2, 2), (4, 4)], &name, 6, "totaltotal");
    let break_in = |doc: &mut Document, room: usize| doc.insert_within("\n", room, 0);
    run("a line break of two bytes", "a\r\nb", &[(0, 0), (3, 3)], &break_in, 4, "\r\na\r\n\r\nb");
    run("enter in a file with such breaks", " a\r\n", &[(2, 2)], &line_break, 3, " a\r\n \r\n");
    run("a line break at the end", "a", &[(0, 0)], &tidy, 1, "a\n");
    run("blanks taken away", "a  \n", &[(0, 0)], &tidy, 0, "a\n");
}

/// Adding places one after another selects what looking at every place in turn does.
#[test]
fn occurrences_are_those_that_a_plain_search_finds() {
    let pieces = ["a", "b", "ab", "é", " ", "\n", "\r\n", "\r", "_", "aa"];
    let (mut added, mut words, mut over_lines) = (0, 0, 0);
    for seed in 0..20_000 {
        let mut random = Random(seed * 7919 + 1);
        let source: String = (0..random.below(16)).map(|_| pieces[random.below(pieces.len())]).collect();
        let mut doc = Document::open(source.as_bytes()).unwrap();
        let mut place = || random.below(source.len() + 1);
        let start: Vec<_> = (0..1 + seed % 2).map(|_| Selection { anchor: place(), head: place() }).collect();
        doc.select(&start);
        let mut whole = false;
        for _ in 0..4 {
            let (before, last) = (doc.selections().to_vec(), doc.selections()[doc.primary()]);
            let leave = random.below(3) == 0;
            doc.add_occurrence(leave);
            let touches = |at: usize| {
                let word = |c: char| c.is_alphanumeric() || c == '_';
                source[..at].chars().next_back().is_some_and(word) || source[at..].chars().next().is_some_and(word)
            };
            if before.iter().any(|s| s.is_empty() && touches(s.head)) {
                whole = last.is_empty();
                words += 1;
                assert!(doc.selections().iter().all(|s| !s.is_empty() || !touches(s.head)), "seed {seed}");
                continue;
            }
            let (range, clamp) = (last.range(), |at: usize| doc.text().clamp(at) == at);
            let fits = |at: usize| {
                let end = at + range.len();
                let free = |s: &Selection| s.is_empty() || s.range().end <= at || s.range().start >= end;
                source.get(at..end) == Some(&source[range.clone()])
                    && clamp(at)
                    && clamp(end)
                    && before.iter().all(free)
                    && !(whole && [at, end].iter().any(|&at| edge_in_word(&source, at)))
            };
            let mut places = (range.end..source.len()).chain(0..range.start);
            let expected = if range.is_empty() { None } else { places.find(|&at| fits(at)) };
            let Some(at) = expected else {
                assert_eq!(doc.selections(), before, "seed {seed}");
                break;
            };
            added += 1;
            over_lines += usize::from(source[range.clone()].contains('\n'));
            let mut wanted = before.clone();
            let joins = |s: &Selection| s.is_empty() && at <= s.head && s.head <= at + range.len();
            wanted.retain(|s| !(leave && *s == last || joins(s)));
            wanted.push(Selection { anchor: at, head: at + range.len() });
            wanted.sort_by_key(|s| s.range().start);
            assert_eq!(doc.selections(), wanted, "seed {seed}: {source:?} {before:?}");
            assert_eq!(doc.caret(), at + range.len(), "seed {seed}");
        }
    }
    assert!(added > 3000 && words > 1500 && over_lines > 300, "{added} {words} {over_lines}");
}

fn edge_in_word(source: &str, at: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    source[..at].chars().next_back().is_some_and(word) && source[at..].chars().next().is_some_and(word)
}

#[test]
fn a_line_with_a_wide_character_far_in_can_be_broken() {
    // As far as blanks are looked for, one that takes three bytes begins and ends in every way.
    for before in 996..=1001 {
        let line = format!("  {}\u{feff}x", "a".repeat(before));
        let mut doc = Document::open(line.as_bytes()).unwrap();
        doc.select(&[Selection::cursor(line.len())]);
        doc.insert_line_break(usize::MAX, 0).unwrap();
        assert_eq!(doc.text().to_string(), format!("{line}\n  "));
    }
}
