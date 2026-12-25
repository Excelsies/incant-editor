//! Breaks a line into rows of a set width; docs/protocol.md has the rules. Where a row ends depends only on the text from
//! its start on, on its indent and on where the text ends.

use crate::cells;

/// Bytes of a row at most, as characters without a width would never fill one.
pub const MAX_ROW: usize = 4096;
/// Text that has to be at hand behind the start of a row, unless the line ends sooner, to see where it ends.
pub const AHEAD: usize = MAX_ROW + 2 * cells::MAX_BYTES;

/// The width of rows and of a tab, in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wrap {
    width: usize,
    tab: usize,
}

/// What counting found.
pub struct Count {
    pub rows: usize,
    /// Where it ended.
    pub bytes: usize,
    /// The bytes of the last row.
    pub last: usize,
    /// What it cost, in steps of 10 to 20 ns.
    pub steps: usize,
}

/// What a character is where a row may end beside it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Blank,
    /// Two cells wide.
    Wide,
    Other,
}

/// Whether `c` is a letter of Chinese, Japanese or Korean, which is neither an opening nor a closing mark.
fn is_wide_letter(c: char) -> bool {
    ('\u{3041}'..'\u{D7FF}').contains(&c)
}

fn is_closing(c: char) -> bool {
    if is_wide_letter(c) {
        return false;
    }
    matches!(c, ')' | ',' | '.' | ':' | ';' | '!' | '?' | ']' | '}' | '"' | '\'' | '’' | '”' | '»' | '›')
        || matches!(c, '、' | '。' | '〉' | '》' | '」' | '』' | '】' | '〕' | '〗' | '〙' | '〛' | '〞' | '〟')
        || matches!(c, '！' | '）' | '，' | '．' | '：' | '；' | '？' | '］' | '｝' | '｠' | '｡' | '｣' | '､')
}

fn is_opening(c: char) -> bool {
    if is_wide_letter(c) {
        return false;
    }
    matches!(c, '(' | '[' | '{' | '"' | '\'' | '‘' | '“' | '«' | '‹')
        || matches!(
            c,
            '〈' | '《' | '「' | '『' | '【' | '〔' | '〖' | '〘' | '〚' | '〝' | '（' | '［' | '｛' | '｟' | '｢'
        )
}

/// Whether each byte is a character of one cell.
fn is_plain(bytes: &[u8]) -> bool {
    // Without leaving early, which lets the compiler look at many bytes at once.
    bytes.iter().fold(true, |plain, &b| plain & (b.is_ascii() & (b != b'\t')))
}

/// Where a row of `room` cells ends that `rest` starts with, of which each byte takes one.
fn end_of_plain(rest: &[u8], room: usize) -> usize {
    if rest.len() <= room {
        return rest.len();
    }
    if rest[room] == b' ' {
        return room + 1;
    }
    let Some(blank) = rest[..room].iter().rposition(|&b| b == b' ') else { return room };
    // Not after the blanks it starts with.
    if rest[0] != b' ' || rest[..blank].iter().any(|&b| b != b' ') { blank + 1 } else { room }
}

impl Wrap {
    /// Nothing when the width is not 10 to 1,000 or the tab not 1 to 16.
    pub fn new(width: usize, tab: usize) -> Option<Self> {
        ((10..=1000).contains(&width) && (1..=16).contains(&tab)).then_some(Self { width, tab })
    }

    /// The cells of a row.
    pub fn width(&self) -> usize {
        self.width
    }

    /// The indent of the rows that go on in a line that starts with `line`, of which half the width is enough.
    pub fn indent(&self, line: &str) -> usize {
        let (half, mut column) = (self.width / 2, 0);
        for b in line.bytes().take_while(|b| matches!(b, b' ' | b'\t')) {
            column += if b == b'\t' { self.tab - column % self.tab } else { 1 };
            if column >= half {
                return half;
            }
        }
        column
    }

    /// The cells of a tab at `column`.
    fn tab(&self, column: usize) -> usize {
        // Dividing numbers of 32 bits is much faster on many processors.
        let past = column as u32 % self.tab as u32;
        (self.tab - past as usize).min(self.width.saturating_sub(column)).max(1)
    }

    /// The end of the character at `at` of `text`, which stands at `column`, and its cells.
    fn next(&self, text: &str, at: usize, column: usize) -> (usize, usize) {
        let (end, cells) = cells::next(text, at);
        // A mark may stand on a tab.
        if text.as_bytes()[at] == b'\t' { (end, self.tab(column)) } else { (end, cells) }
    }

    /// Whether `line` is one row, seen at a glance; no says nothing.
    pub fn is_short(&self, line: &str) -> bool {
        // No character but a tab takes more cells than bytes.
        line.len() <= self.width && !line.as_bytes().contains(&b'\t')
    }

    /// Where the row ends that starts at `at` of `text`. `text` goes on to the line's end or `AHEAD` bytes from there.
    pub fn end(&self, text: &str, at: usize, indent: usize) -> usize {
        let room = self.width - indent;
        let rest = &text.as_bytes()[at..];
        // The one after a blank past the width may be a mark on it.
        let near = &rest[..rest.len().min(room + 2)];
        if !is_plain(near) {
            return self.end_by_characters(text, at, indent);
        }
        at + end_of_plain(rest, room)
    }

    fn end_by_characters(&self, text: &str, at: usize, indent: usize) -> usize {
        let (mut column, mut here) = (indent, at);
        // The last place that fits, and whether there is more than blanks before it.
        let (mut best, mut filled) = (None, false);
        // What the last visible character is, and where it starts; a blank leaves that as it was.
        let (mut before, mut last) = (Side::Other, None);
        let first = |at: usize| text[at..].chars().next().unwrap_or(' ');
        while here < text.len() {
            let (next, cells) = self.next(text, here, column);
            let byte = text.as_bytes()[here];
            let side = match cells {
                _ if matches!(byte, b' ' | b'\t') && next == here + 1 => Side::Blank,
                2 if byte != b'\t' => Side::Wide,
                _ => Side::Other,
            };
            if cells > 0 && side != Side::Blank {
                let fits = || {
                    let beside = side == Side::Wide || before == Side::Wide;
                    beside && !last.is_some_and(|last| is_opening(first(last))) && !is_closing(first(here))
                };
                if filled && (before == Side::Blank || fits()) {
                    best = Some(here);
                }
                last = Some(here);
            }
            let long = next - at > MAX_ROW;
            if long || column + cells > self.width {
                if side == Side::Blank && !long {
                    return next;
                }
                return best.unwrap_or(here);
            }
            if cells > 0 {
                filled |= side != Side::Blank;
                before = side;
            }
            (here, column) = (next, column + cells);
        }
        here
    }

    /// The rows `text` takes, the first of which starts the line when `starts` holds. Ends early once `enough` bytes are
    /// passed.
    pub fn count(&self, text: &str, starts: bool, indent: usize, enough: usize) -> Count {
        let (mut at, mut rows, mut last) = (0, 0, 0);
        if is_plain(text.as_bytes()) {
            while rows == 0 || at < text.len() && at < enough {
                let indent = if starts && rows == 0 { 0 } else { indent };
                last = end_of_plain(&text.as_bytes()[at..], self.width - indent);
                (at, rows) = (at + last, rows + 1);
            }
            return Count { rows, bytes: at, last, steps: 2 * rows + at / 16 };
        }
        while rows == 0 || at < text.len() && at < enough {
            let end = self.end(text, at, if starts && rows == 0 { 0 } else { indent });
            (at, rows, last) = (end, rows + 1, end - at);
        }
        Count { rows, bytes: at, last, steps: 2 * rows + at }
    }

    /// Goes over the characters of a row: the start and the end of each, the cells before it and its own.
    pub fn characters<'a>(
        &self,
        row: &'a str,
        indent: usize,
    ) -> impl Iterator<Item = (std::ops::Range<usize>, usize, usize)> + use<'a> {
        let (own, mut at, mut column) = (*self, 0, indent);
        std::iter::from_fn(move || {
            if at >= row.len() {
                return None;
            }
            let (end, cells) = own.next(row, at, column);
            let character = (at..end, column, cells);
            (at, column) = (end, column + cells);
            Some(character)
        })
    }

    /// The cells in front of byte `at` of a row.
    pub fn column(&self, row: &str, indent: usize, at: usize) -> usize {
        let last = self.characters(row, indent).take_while(|(range, _, _)| range.end <= at).last();
        last.map_or(indent, |(_, column, cells)| column + cells)
    }

    /// The byte of a row that stands at or before cell `column`. In a row that goes on it is before the last character,
    /// as what is behind that belongs to the next row.
    pub fn byte(&self, row: &str, indent: usize, column: usize, goes_on: bool) -> usize {
        let mut last = 0;
        for (range, before, cells) in self.characters(row, indent) {
            last = range.start;
            if before + cells > column {
                return last;
            }
        }
        if goes_on { last } else { row.len() }
    }
}
