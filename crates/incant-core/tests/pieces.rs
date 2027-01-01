//! Every short text made of the marks and words of a language, read by everything that reads code. What a text starts or
//! ends with is where a step back or ahead leaves it, and long texts hold few such places.

use incant_core::brackets::{Partner, bracket_at};
use incant_core::complete::complete;
use incant_core::folds::folds;
use incant_core::navigation::{Found, Outline, ReferenceReader, name_at, scan, uses};
use incant_core::syntax::{Grammar, Highlighter, LONG_LINE, Language, languages};
use incant_core::text::Text;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

const MARKS: &str = "( ) [ ] { } < > . , ; : = ? ! @ # $ % & * + - / \\ | ~ ^ ' \" `";
/// Those that the shapes of declarations turn on.
const COMMON: [&str; 13] = ["(", ")", "{", "}", "<", ">", ".", ",", ":", "=", "?", "@", "*"];
/// Words that lead to a name or stand behind one, as far as a language has them.
const LEADING: &str = "class new def fun function func fn var let val type enum object operator constructor record case \
    get set init use import for lambda extends in when is restrict final const create typedef my package delete catch";
/// What means something in one language only, such as words that are names to the colors and lead in some places.
const OWN: [(&str, &str); 7] = [
    ("Batch", "%%a %a% !a! :: ^ rem goto"),
    ("SQL", "$$ $a$ as do declare begin"),
    ("Groovy", "record permits new"),
    ("Java", "record permits"),
    ("Kotlin", "get set"),
    ("PHP", "get set"),
    ("Swift", "get set"),
];
/// What leads to names in values.
const MARKUP: [&str; 14] = [
    "<p id=\"a\">",
    "<a href=\"#a\" ",
    "<p ",
    "</p>",
    " id=",
    " for='a b'",
    " x=\"a\"",
    " style='url(#a)'",
    "<style>",
    "#a{",
    "<script>",
    "document.getElementById(\"a\")",
    "</script>",
    "<h1>",
];
/// A name, a type, a number, and characters of 2, 3 and 4 bytes.
const OTHERS: [&str; 7] = ["a", "B", "it", "1", "é", "—", "😀"];

struct Pieces {
    /// For texts of one and two pieces.
    all: Vec<String>,
    /// For longer ones, which hold one of the words at most.
    few: Vec<String>,
    words: Vec<String>,
}

fn pieces(language: &Language) -> Pieces {
    let own_words = |list: &'static str| list.split_whitespace();
    let has = |word: &&str| own_words(language.keywords).any(|own| own.eq_ignore_ascii_case(word));
    let own = OWN.iter().filter(|(name, _)| *name == language.name).flat_map(|(_, words)| own_words(words));
    let mut leading: Vec<&str> = LEADING.split_whitespace().filter(has).chain(own).collect();
    if language.directives {
        leading.push("#error a");
    }
    if language.grammar == Grammar::Markup {
        leading.extend(MARKUP);
    }
    let quotes = language.quotes.iter().flat_map(|quote| [quote.open, quote.close]);
    let comment = language.block_comment.iter().flat_map(|comment| [comment.open, comment.close]);
    let marks = quotes.chain(comment).chain(language.line_comments.iter().copied()).chain([language.arrow]);
    let marks: Vec<&str> = marks.chain(language.name_leads.iter().copied()).collect();
    let every = |list: &'static str, most: usize| {
        own_words(list).step_by((own_words(list).count() / most).max(1)).take(most).collect::<Vec<_>>()
    };
    let all = MARKS.split(' ').chain(OTHERS).chain(marks.iter().copied()).chain(leading.iter().copied());
    let all =
        all.chain(every(language.keywords, 6)).chain(every(language.types, 2)).chain(every(language.constants, 2));
    let first_quote = language.quotes.first().map_or("\"", |quote| quote.open);
    let few = COMMON.into_iter().chain(["a", "é", first_quote, language.arrow]);
    let ready = |list: &mut dyn Iterator<Item = &str>| {
        let mut ready: Vec<String> = Vec::new();
        for piece in list.chain(["\n"]) {
            if !piece.is_empty() && !ready.iter().any(|known| known == piece) {
                ready.push(piece.to_owned());
            }
        }
        ready
    };
    Pieces {
        all: ready(&mut { all }),
        few: ready(&mut { few }),
        words: leading.iter().map(|&word| word.to_owned()).collect(),
    }
}

/// Tells the text that something panicked over.
struct Reading<'a>(&'a str, &'a str);

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("in {}: {:?}", self.0, self.1);
        }
    }
}

/// Asks for what is at every place from `from` on. `scans` says whether the text is read as a file that is not open as well.
fn check(language: &'static Language, source: &str, from: usize, scans: bool) {
    let _reading = Reading(language.name, source);
    let text = Text::new(source);
    let mut highlighter = Highlighter::new(language, &text);
    highlighter.advance(&text, usize::MAX);
    let is_inside = |range: &Range<usize>| range.start < range.end && source.get(range.clone()).is_some();
    let mut tokens = Vec::new();
    for number in 0..text.line_count() {
        let line = text.line(number);
        highlighter.tokens(number, &line, &mut tokens);
        let mut end = 0;
        for token in &tokens {
            assert!(end <= token.start && token.start < token.end, "{token:?} behind {end}");
            assert!(line.get(token.start as usize..token.end as usize).is_some(), "{token:?}");
            end = token.end;
        }
    }
    let outline = Outline::read(&text, &highlighter);
    let mut end = 0;
    for symbol in outline.symbols() {
        assert!(is_inside(&(symbol.start..symbol.end)) && end <= symbol.start, "{symbol:?} behind {end}");
        assert_eq!(symbol.line, text.line_of(symbol.start));
        end = symbol.start + 1;
    }
    for fold in folds(&text, &highlighter) {
        assert!(fold.first < fold.last && fold.last < text.line_count(), "{fold:?}");
    }
    let mut references = ReferenceReader::new(&highlighter);
    while !references.advance(&text, &highlighter, 1) {}
    let mut known = Vec::new();
    for at in (from..=source.len()).filter(|&at| source.is_char_boundary(at)) {
        if let Some((from, partner)) = bracket_at(&text, &highlighter, at) {
            let to = if let Partner::At(to) = partner { to } else { from };
            assert!(is_inside(&(from..from + 1)) && is_inside(&(to..to + 1)), "{from} {partner:?}");
        }
        let completion = complete(&text, &highlighter, at);
        assert!(completion.part.end == at && source.get(completion.part.clone()).is_some(), "{:?}", completion.part);
        let declared = references.find(&text, at, false);
        assert!(declared.is_none() || language.grammar == Grammar::Markup);
        if let Some(places) = references.find(&text, at, true) {
            let own = references.name_at(at).expect("the name of the places");
            assert!(places.iter().all(|place| source[place.start..place.end] == source[own.clone()]), "{places:?}");
            assert!(places.iter().any(|place| (place.start..place.end) == own), "{places:?}");
            let places = places.into_iter().filter(|place| place.declares.is_some());
            assert_eq!(declared, Some(places.collect()));
        }
        let Some(name) = name_at(&text, &highlighter, at) else { continue };
        assert!(is_inside(&name), "{name:?}");
        if known.contains(&name) {
            continue;
        }
        let word = &source[name.clone()];
        let places = uses(&text, &highlighter, word);
        assert!(places.iter().any(|place| (place.start..place.end) == name), "{word:?} at {name:?}: {places:?}");
        assert!(places.iter().all(|place| is_inside(&(place.start..place.end))), "{places:?}");
        let count = outline.symbols().len();
        assert!(outline.definitions(&text, &highlighter, &name).iter().all(|&symbol| symbol < count));
        known.push(name.clone());
        if !scans {
            continue;
        }
        let same = |found: &Found| (found.start, found.end, found.line);
        let found: Vec<_> = scan(source, language, word, 0, usize::MAX).iter().map(same).collect();
        assert_eq!(found, places.iter().map(|place| (place.start, place.end, place.line)).collect::<Vec<_>>());
    }
}

/// Reads every text that has one piece of each list, with and without blanks between them. Gives how many there were.
fn read_all(language: &'static Language, lists: &[&[String]]) -> usize {
    let (mut text, all) = (String::new(), lists.iter().map(|list| list.len()).product());
    let blanks = &["", " "][..lists.len().min(2)];
    for number in 0..all {
        for blank in blanks {
            let mut rest = number;
            text.clear();
            for list in lists {
                text.push_str(if text.is_empty() { "" } else { blank });
                text.push_str(&list[rest % list.len()]);
                rest /= list.len();
            }
            check(language, &text, 0, lists.len() < 3);
        }
    }
    all * blanks.len()
}

#[test]
fn every_short_text_can_be_read() {
    let (next, read) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let work = || {
        while let Some(language) = languages().get(next.fetch_add(1, Ordering::Relaxed)) {
            let Pieces { all, few, words } = pieces(language);
            let (all, few, words) = (&all[..], &few[..], &words[..]);
            let short: [&[&[String]]; 2] = [&[all], &[all, all]];
            let long = [[few, few, few], [words, few, few], [few, words, few], [few, few, words]];
            let lists = short.into_iter().chain(long.iter().map(|lists| &lists[..]));
            read.fetch_add(lists.map(|lists| read_all(language, lists)).sum(), Ordering::Relaxed);
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(work);
        }
    });
    let read = read.into_inner();
    assert!(read > 5000 * languages().len(), "{read} texts");
    println!("{read} texts");
}

/// Lines that long are read in parts, and a part ends before, in or behind the pieces.
#[test]
fn short_texts_far_along_a_line_can_be_read() {
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some(language) = languages().get(next.fetch_add(1, Ordering::Relaxed)) {
            let Pieces { all, few, words } = pieces(language);
            // Each reads its whole line many times, so not every pair is read. Names in front would all be uses.
            let ends = few.iter().chain(&words).cycle();
            for (number, (piece, end)) in all.iter().zip(ends).enumerate() {
                let mut text = "1 ".repeat(LONG_LINE / 2 - number % 4);
                let from = text.len();
                text.extend([piece, end, " a"]);
                check(language, &text, from, true);
            }
        }
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| (0..threads).for_each(|_| _ = scope.spawn(work)));
}
