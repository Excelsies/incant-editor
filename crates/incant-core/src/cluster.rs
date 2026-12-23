//! Boundaries of what a reader sees as one character: a letter with its accents, a flag, a joined emoji.
//! Covers combining marks, variation selectors, skin tones, joiners and flags; Indic conjuncts and Hangul
//! letters typed one by one count as separate characters.

fn extends(c: char) -> bool {
    matches!(c as u32,
        0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5BD | 0x610..=0x61A | 0x64B..=0x65F | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF | 0x200D | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0x1F3FB..=0x1F3FF
        | 0xE0020..=0xE007F | 0xE0100..=0xE01EF)
}

fn is_flag_half(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

/// The end of the character that starts at `at`; the end of `line` when there is none.
pub fn next(line: &str, at: usize) -> usize {
    if let [a, b, ..] = line.as_bytes()[at..]
        && a.is_ascii()
        && b.is_ascii()
    {
        return at + 1;
    }
    let mut chars = line[at..].char_indices();
    let Some((_, first)) = chars.next() else { return line.len() };
    let (mut previous, mut flag) = (first, is_flag_half(first));
    for (i, c) in chars {
        let joins = extends(c) || previous == '\u{200D}' || (flag && is_flag_half(c));
        if !joins {
            return at + i;
        }
        flag = false;
        previous = c;
    }
    line.len()
}

/// The start of the character that ends at `at`; 0 when there is none.
pub fn previous(line: &str, at: usize) -> usize {
    // Flags pair from the start of their run, so the search begins where no character can span.
    let mut start = at;
    for (i, c) in line[..at].char_indices().rev() {
        start = i;
        if c.is_ascii() {
            break;
        }
    }
    loop {
        let end = next(line, start);
        if end >= at || end == start {
            return start;
        }
        start = end;
    }
}
