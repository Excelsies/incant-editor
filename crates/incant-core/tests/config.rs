//! The names of sections in `.editorconfig` files, against a matcher that tries every way there is.

use incant_core::config::Style;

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
        let style = Style::read([(path.as_str(), content.as_str())].into_iter()).unwrap();
        assert_eq!(style.indent == Some(3), want, "[{name}] and {path}");
        found[usize::from(want)] += 1;
    }
    assert!(found[0] > 10_000 && found[1] > 10_000, "{found:?}");
}
