//! The names of sections in `.editorconfig` files, against a matcher that tries every way there is.

use incant_core::config::{MAX_FILES, Style, TooMuch};

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// A pattern and all that it stands for, without its brackets and with a blank behind every part: marks that come
/// together when brackets go are not read as one.
fn pattern(random: &mut Random, depth: usize) -> (String, Vec<String>) {
    let mut name = String::new();
    let mut plain = vec![String::new()];
    for _ in 0..random.below(5) {
        let (part, meant) = if depth > 0 && random.below(4) == 0 {
            let choices: Vec<_> = (0..2 + random.below(2)).map(|_| pattern(random, depth - 1)).collect();
            let names: Vec<_> = choices.iter().map(|choice| choice.0.as_str()).collect();
            (format!("{{{}}}", names.join(",")), choices.iter().flat_map(|choice| choice.1.clone()).collect())
        } else {
            let part = ["a", "b", "/", "*", "**", "**/", "?", "[ab]", "[!a]"][random.below(9)].to_owned();
            // Three marks in a row would be one of another kind.
            let part = if name.ends_with('*') { "a".to_owned() } else { part };
            (part.clone(), vec![part + " "])
        };
        name += &part;
        plain = plain.iter().flat_map(|before| meant.iter().map(move |after| before.clone() + after)).collect();
    }
    (name, plain)
}

/// Whether a pattern without brackets stands for all of `path` from `at` on.
fn matches(pattern: &str, path: &str, at: usize) -> bool {
    let pattern = pattern.trim_start();
    let rest = |part: &str| pattern.strip_prefix(part);
    let passed = || (at..=path.len()).map(|end| (&path[at..end], end));
    if let Some(rest) = rest("**/") {
        let starts = at == 0 || path[..at].ends_with('/');
        return starts && matches(rest, path, at)
            || passed().any(|(passed, end)| passed.ends_with('/') && matches(rest, path, end));
    }
    if let Some(rest) = rest("**") {
        return passed().any(|(_, end)| matches(rest, path, end));
    }
    if let Some(rest) = rest("*") {
        return passed().any(|(passed, end)| !passed.contains('/') && matches(rest, path, end));
    }
    let Some(first) = path[at..].chars().next() else { return pattern.is_empty() };
    let one = [("[ab]", "ab"), ("[!a]", "b/"), ("?", "ab"), ("a", "a"), ("b", "b"), ("/", "/")];
    let next = one.iter().find_map(|(part, fits)| Some((rest(part)?, fits)));
    next.is_some_and(|(rest, fits)| fits.contains(first) && matches(rest, path, at + 1))
}

#[test]
fn names_of_sections_stand_for_the_files_that_every_way_to_read_them_gives() {
    let (mut random, mut found) = (Random(1), [0, 0]);
    for _ in 0..200_000 {
        let (name, plain) = pattern(&mut random, 2);
        let path: String = (0..1 + random.below(6)).map(|_| ["a", "b", "/"][random.below(3)]).collect();
        if name.is_empty() || path.contains("//") || path.starts_with('/') || plain.len() > 50 {
            continue;
        }
        let tied = name.contains('/');
        let own = |pattern: &String| {
            let pattern = if name.starts_with('/') { &pattern[1..] } else { pattern };
            let below = path.match_indices('/').any(|(at, _)| matches(pattern, &path, at + 1));
            matches(pattern, &path, 0) || !tied && below
        };
        let want = plain.iter().any(own);
        let content = format!("[{name}]\nindent_size=3");
        let style = Style::read(&[(path.as_str(), content.as_bytes())]).unwrap();
        assert_eq!(style.indent == Some(3), want, "[{name}] and {path}");
        found[usize::from(want)] += 1;
    }
    assert!(found[0] > 10_000 && found[1] > 10_000, "{found:?}");
}

fn indent(path: &str, name: &str) -> Result<Option<usize>, TooMuch> {
    Style::read(&[(path, format!("[{name}]\nindent_size=3").as_bytes())]).map(|style| style.indent)
}

#[test]
fn names_and_paths_have_a_longest_length() {
    assert_eq!(indent(&"é".repeat(4096), "*"), Ok(Some(3)));
    assert_eq!(indent(&"é".repeat(4097), "*"), Err(TooMuch));
    // One of many, so that a name this long is quick to look at.
    let name = |length: usize| format!("{{{},a}}", "b,".repeat(length / 2 - 2) + &"b".repeat(length % 2));
    assert_eq!((name(4096).len(), name(4097).len()), (4096, 4097));
    assert_eq!(indent("a", &name(4096)), Ok(Some(3)));
    // It is passed over, and what it says does not count.
    assert_eq!(indent("a", &name(4097)), Ok(None));
}

#[test]
fn all_that_takes_time_is_counted() {
    let long = "a".repeat(4000);
    // A set is looked at in every place, a number is read in every place, and an empty name goes over the path too.
    assert_eq!(indent(&long, &format!("*[{}]", "b".repeat(2000))), Ok(None));
    assert_eq!(indent(&long, &format!("*[{}]", "b".repeat(4000))), Err(TooMuch));
    let digits = "1".repeat(4000);
    let numbers = |count: usize| "*{1..9223372036854775807}".repeat(count);
    assert_eq!(indent(&digits, &numbers(10)), Ok(Some(3)));
    assert_eq!(indent(&digits, &numbers(60)), Err(TooMuch));
    let read = |path: &str, content: &str| Style::read(&[(path, content.as_bytes())]);
    assert_eq!(read(&long, &"[]\n".repeat(1000)), Ok(Style::default()));
    assert_eq!(read(&long, &"[]\n".repeat(80_000)), Err(TooMuch));
    // Lines without a name take little, but that adds up.
    let lines = |names: usize, empty: usize| "[]\n".repeat(names) + &"\n".repeat(empty);
    assert_eq!(read(&long, &lines(0, 256 * 1024)), Ok(Style::default()));
    assert_eq!(read(&long, &lines(0, 256 * 1024 + 1)), Err(TooMuch));
    assert_eq!(read(&long, &lines(2300, 1000)), Ok(Style::default()));
    assert_eq!(read(&long, &lines(2300, 200_000)), Err(TooMuch));
    // So does the path of every file.
    let files = |path: &str| {
        let names = "[]\n".repeat(1600);
        let mut files = vec![(path, &b""[..]); MAX_FILES];
        files[0] = (&long, names.as_bytes());
        Style::read(&files)
    };
    assert_eq!(files("a"), Ok(Style::default()));
    assert_eq!(files(&long), Err(TooMuch));
}

#[test]
fn files_are_not_without_number() {
    let own = b"[*]\nindent_size=3";
    let files = |path: &'static str, count: usize| {
        let mut files = vec![(path, &b""[..]); count - 1];
        files.push(("a", own));
        Style::read(&files).map(|style| style.indent)
    };
    assert_eq!(files("a", MAX_FILES), Ok(Some(3)));
    assert_eq!(files("a", MAX_FILES + 1), Err(TooMuch));
}
