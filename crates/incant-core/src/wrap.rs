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

/// What a character is where a row may end beside it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Blank,
    /// Two cells wide.
    Wide,
    Other,
}

fn is_closing(c: char) -> bool {
    matches!(c, ')' | ',' | '.' | ':' | ';' | '!' | '?' | ']' | '}' | '"' | '\'' | '’' | '”' | '»' | '›')
        || matches!(c, '、' | '。' | '〉' | '》' | '」' | '』' | '】' | '〕' | '〗' | '〙' | '〛' | '〞' | '〟')
        || matches!(c, '！' | '）' | '，' | '．' | '：' | '；' | '？' | '］' | '｝' | '｠' | '｡' | '｣' | '､')
}

fn is_opening(c: char) -> bool {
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

impl Wrap {
    /// Nothing when the width is not 10 to 1,000 or the tab not 1 to 16.
    pub fn new(width: usize, tab: usize) -> Option<Self> {
        ((10..=1000).contains(&width) && (1..=16).contains(&tab)).then_some(Self { width, tab })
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
        (self.tab - column % self.tab).min(self.width.saturating_sub(column)).max(1)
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
        if rest.len() <= room {
            return text.len();
        }
        if near[room] == b' ' {
            return at + room + 1;
        }
        let first = near.iter().position(|&b| b != b' ').unwrap_or(room);
        let last_blank = near[..room].iter().rposition(|&b| b == b' ');
        at + last_blank.filter(|&blank| blank > first).map_or(room, |blank| blank + 1)
    }

    fn end_by_characters(&self, text: &str, at: usize, indent: usize) -> usize {
        let (mut column, mut here) = (indent, at);
        // The last place that fits, and whether there is more than blanks before it.
        let (mut best, mut filled) = (None, false);
        let (mut before, mut opens) = (Side::Other, false);
        while here < text.len() {
            let (next, cells) = self.next(text, here, column);
            let byte = text.as_bytes()[here];
            let side = match cells {
                _ if matches!(byte, b' ' | b'\t') && next == here + 1 => Side::Blank,
                2 if byte != b'\t' => Side::Wide,
                _ => Side::Other,
            };
            if cells > 0 && side != Side::Blank {
                let c = text[here..].chars().next().unwrap_or(' ');
                let beside = side == Side::Wide || before == Side::Wide;
                if filled && (before == Side::Blank || beside && !opens && !is_closing(c)) {
                    best = Some(here);
                }
                opens = is_opening(c);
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

    /// The number of rows `text` takes from `from` on, which starts one. It is the line's first when `from` is 0 and
    /// `starts` holds. Ends early once `enough` bytes are passed; gives where, too.
    pub fn count(&self, text: &str, starts: bool, indent: usize, enough: usize) -> (usize, usize) {
        let (mut at, mut rows) = (0, 0);
        while rows == 0 || at < text.len() && at < enough {
            at = self.end(text, at, if starts && rows == 0 { 0 } else { indent });
            rows += 1;
        }
        (rows, at)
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
