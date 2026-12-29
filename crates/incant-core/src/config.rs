//! Reads `.editorconfig` files, by the specification at spec.editorconfig.org.

use crate::text::MAX_CHAR;
use std::collections::HashMap;

/// Bytes of a file's path, and of the name of a section; a longer name matches nothing.
const MAX_NAME: usize = 4096;
/// What all of the patterns together may take, counted in characters of the path. A path of 100 characters and a file
/// of 10 kB take far less than a million.
const MAX_STEPS: usize = 10_000_000;
/// Bytes of all files together.
const MAX_CONTENT: usize = 256 * 1024;
/// Files that are looked at.
pub const MAX_FILES: usize = 1000;
/// Steps for a line, and more for one with the name of a section.
const LINE: usize = 10;
const SECTION: usize = 50;
/// Steps for each byte of a name, which has to be split into its parts first.
const SPLIT: usize = 80;
/// Steps for a digit of a number.
const DIGIT: usize = 4;
/// The widest step of indentation and tab that count as said.
const MAX_WIDTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineBreak {
    Lf,
    CrLf,
    Cr,
}

/// How a project wants one of its files, as far as it says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub tabs: Option<bool>,
    /// Columns of a step of indentation.
    pub indent: Option<usize>,
    /// Columns of a tab.
    pub tab_width: Option<usize>,
    pub line_break: Option<LineBreak>,
    /// Whether blanks at line ends go.
    pub trims: Option<bool>,
    /// Whether the text ends in a line break.
    pub ends: Option<bool>,
}

/// The files say more than can be looked at while somebody waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooMuch;

impl Style {
    /// Reads what files say, the nearest one first, each given with the path below its folder of the file it is about.
    /// Not all of them are UTF-8, and a character that is not is no name's.
    pub fn read(files: &[(&str, &[u8])]) -> Result<Self, TooMuch> {
        if files.len() > MAX_FILES {
            return Err(TooMuch);
        }
        let (mut steps, mut left) = (MAX_STEPS, MAX_CONTENT);
        let mut said: HashMap<String, String> = HashMap::new();
        for (path, content) in files {
            // Nothing is copied before its size is known.
            left = left.checked_sub(content.len()).ok_or(TooMuch)?;
            if path.len() > MAX_NAME * MAX_CHAR {
                return Err(TooMuch);
            }
            let path: Vec<char> = path.chars().collect();
            if path.len() > MAX_NAME {
                return Err(TooMuch);
            }
            steps = steps.checked_sub(path.len()).ok_or(TooMuch)?;
            let content = String::from_utf8_lossy(content);
            let content = content.as_ref();
            let mut own: HashMap<String, &str> = HashMap::new();
            let (mut is_root, mut section) = (false, None);
            for line in content.strip_prefix('\u{FEFF}').unwrap_or(content).lines() {
                steps = steps.checked_sub(LINE + line.len()).ok_or(TooMuch)?;
                let line = line.trim();
                if line.starts_with([';', '#']) {
                    continue;
                }
                // What is left of a broken name does not belong to the section before it.
                if let Some(name) = line.strip_prefix('[') {
                    let name = name.strip_suffix(']').filter(|name| name.len() <= MAX_NAME);
                    section = Some(name.map_or(Ok(false), |name| matches(name, &path, &mut steps))?);
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else { continue };
                let (key, value) = (key.trim(), value.trim());
                if section.is_none() && key.eq_ignore_ascii_case("root") {
                    is_root = value.eq_ignore_ascii_case("true");
                } else if section == Some(true) && KEYS.iter().any(|known| key.eq_ignore_ascii_case(known)) {
                    own.insert(key.to_ascii_lowercase(), value);
                }
            }
            for (key, value) in own {
                said.entry(key).or_insert_with(|| value.to_owned());
            }
            if is_root {
                break;
            }
        }
        Ok(Self::of(|key| said.get(key).map(|value| value.to_ascii_lowercase())))
    }

    /// Puts values together, of which each may be missing, `unset` or nonsense.
    fn of(said: impl Fn(&str) -> Option<String>) -> Self {
        let choice = |key: &str, choices: &[&str]| {
            let value = said(key)?;
            choices.iter().position(|&choice| choice == value)
        };
        let columns = |value: &str| value.parse().ok().filter(|columns| (1..=MAX_WIDTH).contains(columns));
        let tabs = choice("indent_style", &["space", "tab"]).map(|at| at == 1);
        let size = said("indent_size").or_else(|| (tabs == Some(true)).then(|| "tab".to_owned()));
        let width = said("tab_width");
        let indent = size.as_deref().and_then(columns);
        let tab_width = width.as_deref().map_or(indent, columns);
        Self {
            tabs,
            indent: if size.as_deref() == Some("tab") { tab_width } else { indent },
            tab_width,
            line_break: choice("end_of_line", &["lf", "crlf", "cr"])
                .map(|at| [LineBreak::Lf, LineBreak::CrLf, LineBreak::Cr][at]),
            trims: choice("trim_trailing_whitespace", &["false", "true"]).map(|at| at == 1),
            ends: choice("insert_final_newline", &["false", "true"]).map(|at| at == 1),
        }
    }
}

const KEYS: [&str; 6] =
    ["indent_style", "indent_size", "tab_width", "end_of_line", "trim_trailing_whitespace", "insert_final_newline"];

/// A part of a pattern.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    Char(char),
    /// `?`
    Any,
    /// `*`
    Star,
    /// `**`
    Stars,
    /// `**/`, which also stands for no folder at all.
    Folders,
    /// `[a-z]` and `[!a-z]`
    Set(bool, Vec<(char, char)>),
    /// `{1..9}`
    Numbers(i64, i64),
    Open,
    Comma,
    Close,
}

/// Whether a path is one that a section's name stands for.
fn matches(name: &str, path: &[char], steps: &mut usize) -> Result<bool, TooMuch> {
    // Even an empty name goes over the path once.
    *steps = steps.checked_sub(SECTION + name.len() * SPLIT + path.len()).ok_or(TooMuch)?;
    let mut parts = parts(name);
    let anchored = parts.iter().any(|part| matches!(part, Part::Char('/') | Part::Folders));
    if anchored && parts[0] == Part::Char('/') {
        parts.remove(0);
    }
    // Where the parts read so far may end. Each part moves all of these places at once, so that a pattern takes no more
    // than its length times that of the path, however many ways there are to match it.
    let mut now = vec![false; path.len() + 1];
    now[0] = true;
    if !anchored {
        path.iter().enumerate().filter(|(_, c)| **c == '/').for_each(|(at, _)| now[at + 1] = true);
    }
    // For each open bracket, where it starts and where the alternatives read so far end.
    let mut open: Vec<(Vec<bool>, Vec<bool>)> = Vec::new();
    let mut is_dead = false;
    for part in &parts {
        // Nothing can match before the next alternative.
        if is_dead && !matches!(part, Part::Open | Part::Comma | Part::Close) {
            continue;
        }
        *steps = steps.checked_sub(now.len()).ok_or(TooMuch)?;
        match part {
            Part::Open => open.push((now.clone(), vec![false; now.len()])),
            Part::Comma | Part::Close => {
                if let Some((start, ends)) = open.last_mut() {
                    ends.iter_mut().zip(&now).for_each(|(end, now)| *end |= now);
                    now.clone_from(if *part == Part::Comma { start } else { ends });
                }
                if *part == Part::Close {
                    open.pop();
                }
            }
            Part::Star => spread(&mut now, |at| path[at] != '/'),
            Part::Stars => spread(&mut now, |_| true),
            Part::Folders => {
                let first = now.iter().position(|&is| is).unwrap_or(path.len());
                for at in 0..now.len() {
                    now[at] = at >= first && (at == 0 || path[at - 1] == '/');
                }
            }
            Part::Numbers(low, high) => now = after_numbers(&now, path, *low..=*high, steps)?,
            Part::Char(c) => step(&mut now, |at| path[at] == *c),
            Part::Any => step(&mut now, |at| path[at] != '/'),
            Part::Set(not, ranges) => {
                let places = now.iter().filter(|&&is| is).count();
                *steps = steps.checked_sub(places * ranges.len()).ok_or(TooMuch)?;
                step(&mut now, |at| ranges.iter().any(|&(low, high)| (low..=high).contains(&path[at])) != *not);
            }
        }
        is_dead = !now.contains(&true);
    }
    Ok(now[path.len()])
}

/// Goes one character on from every place where the next one fits.
fn step(now: &mut [bool], fits: impl Fn(usize) -> bool) {
    for at in (1..now.len()).rev() {
        now[at] = now[at - 1] && fits(at - 1);
    }
    now[0] = false;
}

/// Goes on from every place for as long as the characters fit.
fn spread(now: &mut [bool], fits: impl Fn(usize) -> bool) {
    for at in 1..now.len() {
        now[at] |= now[at - 1] && fits(at - 1);
    }
}

fn after_numbers(
    now: &[bool],
    path: &[char],
    numbers: std::ops::RangeInclusive<i64>,
    steps: &mut usize,
) -> Result<Vec<bool>, TooMuch> {
    let mut after = vec![false; now.len()];
    let most = numbers.start().unsigned_abs().max(numbers.end().unsigned_abs());
    for start in (0..path.len()).filter(|&at| now[at]) {
        let digits = start + usize::from(path[start] == '-');
        let mut value = 0u64;
        for at in digits..path.len() {
            *steps = steps.checked_sub(DIGIT).ok_or(TooMuch)?;
            let Some(digit) = path[at].to_digit(10) else { break };
            // `060` is not a number, and neither is `-0`.
            if at > digits && value == 0 || at == digits && digit == 0 && digits > start {
                break;
            }
            value = value.saturating_mul(10).saturating_add(u64::from(digit));
            if value > most {
                break;
            }
            let signed = if digits > start { 0i64.checked_sub_unsigned(value) } else { i64::try_from(value).ok() };
            after[at + 1] |= signed.is_some_and(|value| numbers.contains(&value));
        }
    }
    Ok(after)
}

/// Splits a section's name. A mark without its partner is plain, and so are the brackets of `{one}` and of a set with a
/// slash in it.
fn parts(name: &str) -> Vec<Part> {
    let name: Vec<char> = name.chars().collect();
    // Where the next `]` and the next slash are, from each place on.
    let mut next = vec![(usize::MAX, usize::MAX); name.len() + 1];
    let mut escapes = vec![false; name.len() + 1];
    (0..name.len()).for_each(|at| escapes[at + 1] = name[at] == '\\' && !escapes[at]);
    for at in (0..name.len()).rev() {
        next[at] = next[at + 1];
        match name[at] {
            ']' if !escapes[at] => next[at].0 = at,
            '/' => next[at].1 = at,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    // The open brackets: which part each is, where it is in the name, and whether a comma is in it.
    let mut open: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut at = 0;
    while at < name.len() {
        let c = name[at];
        at += 1;
        match c {
            '\\' if at < name.len() => {
                parts.push(Part::Char(name[at]));
                at += 1;
            }
            '?' => parts.push(Part::Any),
            '*' if name.get(at) == Some(&'*') => {
                at += name[at..].iter().take_while(|&&c| c == '*').count();
                let folders = name.get(at) == Some(&'/');
                at += usize::from(folders);
                parts.push(if folders { Part::Folders } else { Part::Stars });
            }
            '*' => parts.push(Part::Star),
            '[' => {
                let not = usize::from(name.get(at) == Some(&'!'));
                let (end, slash) = next[at];
                if end == usize::MAX || end == at + not || slash < end {
                    parts.push(Part::Char('['));
                } else {
                    parts.push(Part::Set(not == 1, ranges(&name[at + not..end])));
                    at = end + 1;
                }
            }
            '{' => {
                open.push((parts.len(), at, Vec::new()));
                parts.push(Part::Char('{'));
            }
            ',' => {
                if let Some((.., commas)) = open.last_mut() {
                    commas.push(parts.len());
                }
                parts.push(Part::Char(','));
            }
            '}' => {
                let numbers = open.last().and_then(|&(_, start, _)| numbers(&name[start..at - 1]));
                match (open.pop(), numbers) {
                    (Some((start, ..)), Some((low, high))) => {
                        parts.truncate(start);
                        parts.push(Part::Numbers(low, high));
                    }
                    (Some((start, _, commas)), None) if !commas.is_empty() => {
                        parts[start] = Part::Open;
                        commas.into_iter().for_each(|comma| parts[comma] = Part::Comma);
                        parts.push(Part::Close);
                    }
                    _ => parts.push(Part::Char('}')),
                }
            }
            c => parts.push(Part::Char(c)),
        }
    }
    parts
}

/// The characters of a set, as ranges.
fn ranges(set: &[char]) -> Vec<(char, char)> {
    let mut ranges = Vec::new();
    // Each with whether a backslash made it plain.
    let mut chars = Vec::new();
    let mut at = 0;
    while at < set.len() {
        let escaped = set[at] == '\\' && at + 1 < set.len();
        at += usize::from(escaped);
        chars.push((set[at], escaped));
        at += 1;
    }
    let mut at = 0;
    while at < chars.len() {
        let to = chars.get(at + 2).filter(|_| chars[at + 1] == ('-', false));
        ranges.push((chars[at].0, to.unwrap_or(&chars[at]).0));
        at += if to.is_some() { 3 } else { 1 };
    }
    ranges
}

/// The numbers of `1..9`, of which the first has to be the smaller one.
fn numbers(name: &[char]) -> Option<(i64, i64)> {
    // Two numbers of 64 bits are not longer.
    let text: String = if name.len() > 50 { return None } else { name.iter().collect() };
    let (low, high) = text.split_once("..")?;
    let number = |text: &str| {
        let digits = text.strip_prefix('-').unwrap_or(text);
        digits.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse::<i64>().ok())?
    };
    let (low, high) = (number(low)?, number(high)?);
    (low < high).then_some((low, high))
}
