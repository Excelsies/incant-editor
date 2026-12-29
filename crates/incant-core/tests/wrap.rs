use incant_core::cells;
use incant_core::text::floor_char_boundary;
use incant_core::wrap::{AHEAD, MAX_ROW, Wrap};

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

/// The rows of a line with their indents.
fn rows(wrap: Wrap, line: &str) -> Vec<(usize, &str)> {
    let (indent, mut at, mut rows) = (wrap.indent(line), 0, Vec::new());
    while rows.is_empty() || at < line.len() {
        let own = if rows.is_empty() { 0 } else { indent };
        let end = wrap.end(line, at, own);
        rows.push((own, &line[at..end]));
        at = end;
    }
    let count = wrap.count(line, true, indent);
    assert_eq!((count.rows, count.last), (rows.len(), rows.last().unwrap().1.len()));
    assert!(!wrap.is_short(line) || rows.len() == 1, "{line:?} is not short");
    rows
}

#[test]
fn conformance() {
    let data = include_str!("../../../conformance/layout.txt");
    let (mut count, mut wrong) = (0, Vec::new());
    for case in data.split("\n=== ").skip(1) {
        let (title, body) = case.split_once('\n').unwrap();
        let text = |s: &str| s.replace('⇥', "\t").replace('␠', " ").replace('␍', "\r");
        let (line, expected) = body.trim_end_matches('\n').split_once("\n---\n").unwrap();
        let (line, expected) = (text(line), text(expected));
        let number = |i: usize| title.split(' ').nth(i).unwrap().parse().unwrap();
        let found = rows(Wrap::new(number(0), number(1)).unwrap(), &line);
        let found: Vec<_> = found.iter().map(|(indent, row)| format!("{}{row}|", "·".repeat(*indent))).collect();
        count += 1;
        if found.join("\n") != expected {
            wrong.push(format!("{title}\n{}\n--- instead of\n{expected}", found.join("\n")));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n\n"));
    assert!(count >= 30, "only {count} cases were found");
}

/// The rules of docs/protocol.md word for word, one place after another, for rows that are not too long in bytes.
fn rows_by_the_rules(line: &str, width: usize, tab: usize) -> Vec<(usize, String)> {
    let mut characters = Vec::new();
    let mut at = 0;
    while at < line.len() {
        let (end, cells) = cells::next(line, at);
        characters.push((&line[at..end], cells));
        at = end;
    }
    let is_blank = |c: &str| c == " " || c == "\t";
    let is_wide = |c: (&str, usize)| c.1 == 2;
    let first = |c: &str| c.chars().next().unwrap();
    let closes = |c: &str| ")，。」,.:;!?]}\"'".contains(first(c));
    let opens = |c: &str| "(「[{\"'".contains(first(c));
    let mut indent = 0;
    for c in line.chars().take_while(|c| [' ', '\t'].contains(c)) {
        indent += if c == '\t' { tab - indent % tab } else { 1 };
    }
    let indent = indent.min(width / 2);
    let mut rows = Vec::new();
    let mut start = 0;
    while start < characters.len() || rows.is_empty() {
        let own = if rows.is_empty() { 0 } else { indent };
        let (mut column, mut fits, mut hangs) = (own, start, false);
        for &(c, cells) in &characters[start..] {
            let cells = if c.starts_with('\t') { (tab - column % tab).min(width - column).max(1) } else { cells };
            if column + cells > width {
                hangs = is_blank(c);
                break;
            }
            column += cells;
            fits += 1;
        }
        let may_end = |end: usize| {
            let seen: Vec<_> = characters[start..end].iter().filter(|c| c.1 > 0).copied().collect();
            let (Some(&left), right) = (seen.last(), characters[end]) else { return false };
            let filled = seen.iter().any(|c| !is_blank(c.0));
            let beside = (is_wide(left) || is_wide(right)) && !closes(right.0) && !opens(left.0);
            filled && right.1 > 0 && (is_blank(left.0) || beside && !is_blank(right.0))
        };
        let end = if hangs {
            fits + 1
        } else if fits == characters.len() {
            fits
        } else {
            (start + 1..=fits).rev().find(|&end| may_end(end)).unwrap_or(fits)
        };
        rows.push((own, characters[start..end].iter().map(|c| c.0).collect()));
        start = end;
    }
    rows
}

#[test]
fn random_lines_follow_the_rules() {
    let pieces = [
        "a",
        "bc",
        "word",
        "longerword",
        " ",
        " ",
        "  ",
        "\t",
        "é",
        "e\u{301}",
        "日",
        "本語",
        "「",
        "」",
        "。",
        "(",
        ")",
        ",",
        "\"",
        "👩‍👩‍👧",
        "🇫🇷",
        "❤️",
        "\u{301}",
        "\u{200B}",
        " \u{301}",
        "\r",
        "가",
        "ｱ",
    ];
    let mut random = Random(42);
    for round in 0..60_000 {
        // Plain text takes another way through the code.
        let kinds = if round % 3 == 0 { 7 } else { pieces.len() };
        let line: String = (0..random.below(40)).map(|_| pieces[random.below(kinds)]).collect();
        let (width, tab) = (10 + random.below(25), 1 + random.below(16));
        let found = rows(Wrap::new(width, tab).unwrap(), &line);
        let found: Vec<_> = found.into_iter().map(|(indent, row)| (indent, row.to_owned())).collect();
        assert_eq!(found, rows_by_the_rules(&line, width, tab), "{line:?} in {width} cells with tabs of {tab}");
    }
}

#[test]
fn a_row_is_limited_in_bytes_and_ends_the_same_with_the_text_cut_behind_it() {
    let wrap = Wrap::new(10, 4).unwrap();
    for piece in ["\u{301}", "a\u{301}", "\u{200B}", "日\u{301}\u{301}\u{301}", "👩‍👩‍👧", "word \u{200D}"]
    {
        let line = piece.repeat(20_000 / piece.len());
        let mut at = 0;
        while at < line.len() {
            let end = wrap.end(&line, at, 0);
            assert!(end > at && end - at <= MAX_ROW, "{piece:?} at {at}");
            let near = &line[..floor_char_boundary(&line, (at + AHEAD).min(line.len()))];
            assert_eq!(wrap.end(near, at, 0), end);
            at = end;
        }
    }
}

#[test]
fn a_column_leads_to_its_byte_and_back() {
    let wrap = Wrap::new(20, 4).unwrap();
    let row = "a\t日e\u{301} b";
    let columns: Vec<_> = [0, 1, 2, 5, 8, 9, 10].iter().map(|&at| wrap.column(row, 3, at)).collect();
    assert_eq!(columns, [3, 4, 8, 10, 11, 12, 13]);
    let bytes: Vec<_> = (0..14).map(|column| wrap.byte(row, 3, column, false)).collect();
    assert_eq!(bytes, [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 5, 8, 9, 10]);
    // What is behind the last character is in the next row.
    assert_eq!(wrap.byte(row, 3, 13, true), 9);
}

#[test]
fn a_width_or_tab_out_of_bounds_is_none() {
    let cases = [(9, 4), (1001, 4), (0, 4), (80, 0), (80, 17), (usize::MAX, 4)];
    assert!(cases.iter().all(|&(width, tab)| Wrap::new(width, tab).is_none()));
    assert!(Wrap::new(10, 16).is_some() && Wrap::new(1000, 1).is_some());
}

#[test]
fn a_row_and_a_character_may_be_as_long_as_the_limit() {
    let wrap = Wrap::new(10, 4).unwrap();
    // 3 bytes each and 4 for the last, all without a cell.
    let full = "\u{200B}".repeat((MAX_ROW - 4) / 3) + "\u{1D173}";
    assert_eq!(full.len(), MAX_ROW);
    assert_eq!(wrap.end(&full, 0, 0), MAX_ROW);
    let longer = full.clone() + "\u{200B}x";
    assert_eq!(wrap.end(&longer, 0, 0), MAX_ROW);
    // Nor does a blank, which may otherwise stand past the end of a row.
    assert_eq!(wrap.end(&(full.clone() + " x"), 0, 0), MAX_ROW);
    // A letter and marks of 2 bytes, or one of 3 at the end, which does not fit any more.
    let letter = "e".to_owned() + &"\u{301}".repeat((cells::MAX_BYTES - 1) / 2);
    assert_eq!(letter.len(), cells::MAX_BYTES);
    for more in ["", "x", "\u{301}", "\u{E31}"] {
        assert_eq!(cells::next(&(letter.clone() + more), 0), (cells::MAX_BYTES, 1), "{more:?}");
    }
    let shorter = &letter[..letter.len() - 2];
    assert_eq!(cells::next(&(shorter.to_owned() + "\u{E31}"), 0), (cells::MAX_BYTES - 2, 1));
}
