//! Text in other encodings than UTF-8: reading it piece by piece, and writing it as it was.

mod gb18030;
mod guess;
mod named;
mod single;

pub(crate) use guess::{by_bytes, of_unicode};
pub use guess::{by_content, likely};
pub(crate) use named::by_name;

use crate::document::OpenError;
use gb18030::RUNS;
use single::SINGLE;

/// How bytes stand for characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Utf8,
    Utf16 {
        big: bool,
    },
    Utf32 {
        big: bool,
    },
    /// One byte each; the number of its table.
    Single(usize),
    ShiftJis,
    EucJp,
    Gb18030,
    Big5,
    EucKr,
}

/// An encoding by its name, as on the web where that has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encoding(Form);

pub const UTF_8: Encoding = Encoding(Form::Utf8);

/// Those with a name of their own here; the others are in `SINGLE`.
const NAMED: [(&str, Form); 10] = [
    ("UTF-8", Form::Utf8),
    ("UTF-16LE", Form::Utf16 { big: false }),
    ("UTF-16BE", Form::Utf16 { big: true }),
    ("UTF-32LE", Form::Utf32 { big: false }),
    ("UTF-32BE", Form::Utf32 { big: true }),
    ("Shift_JIS", Form::ShiftJis),
    ("EUC-JP", Form::EucJp),
    ("GB18030", Form::Gb18030),
    ("Big5", Form::Big5),
    ("EUC-KR", Form::EucKr),
];

/// Pairs of bytes and their characters, two bytes for each, 0 where there is none.
struct Pairs {
    table: &'static [u8],
    first: u8,
    // The first and the last second byte.
    second: (u8, u8),
}

static SHIFT_JIS: Pairs = Pairs { table: include_bytes!("encoding/shift_jis.bin"), first: 0x81, second: (0x40, 0xFC) };
static JIS_0208: Pairs = Pairs { table: include_bytes!("encoding/jis_0208.bin"), first: 0xA1, second: (0xA1, 0xFE) };
static JIS_0212: Pairs = Pairs { table: include_bytes!("encoding/jis_0212.bin"), first: 0xA1, second: (0xA1, 0xFE) };
static GBK: Pairs = Pairs { table: include_bytes!("encoding/gbk.bin"), first: 0x81, second: (0x40, 0xFE) };
static BIG5: Pairs = Pairs { table: include_bytes!("encoding/big5.bin"), first: 0x81, second: (0x40, 0xFE) };
static EUC_KR: Pairs = Pairs { table: include_bytes!("encoding/euc_kr.bin"), first: 0x81, second: (0x41, 0xFE) };

impl Pairs {
    fn width(&self) -> usize {
        usize::from(self.second.1 - self.second.0) + 1
    }

    fn char(&self, first: u8, second: u8) -> Option<char> {
        let column = usize::from(second.checked_sub(self.second.0)?);
        let row = usize::from(first.checked_sub(self.first)?);
        let at = (row * self.width() + column) * 2;
        let code = self.table.get(at..at + 2).filter(|_| column < self.width())?;
        char::from_u32(u32::from(u16::from_le_bytes([code[0], code[1]]))).filter(|&c| c != '\0')
    }

    /// Every pair that has a character.
    fn all(&self) -> impl Iterator<Item = (char, [u8; 2])> {
        let width = self.width();
        self.table.as_chunks::<2>().0.iter().enumerate().filter_map(move |(at, code)| {
            let c = char::from_u32(u32::from(u16::from_le_bytes(*code))).filter(|&c| c != '\0')?;
            Some((c, [self.first + (at / width) as u8, self.second.0 + (at % width) as u8]))
        })
    }
}

/// What the next bytes are.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Char(char, usize),
    /// The start of a character that goes on behind them.
    More,
    Wrong,
}

/// Katakana of one cell, which two Japanese encodings write with one byte.
fn half_width(byte: u8) -> char {
    char::from_u32(0xFF61 + u32::from(byte) - 0xA1).unwrap_or('\u{FFFD}')
}

/// The character that four bytes of GB18030 stand for.
fn gb18030_four(bytes: [u8; 4]) -> Option<char> {
    let digit = |b: u8, first: u8, count: u32| Some(u32::from(b.checked_sub(first)?)).filter(|&d| d < count);
    let (a, b) = (digit(bytes[0], 0x81, 126)?, digit(bytes[1], 0x30, 10)?);
    let (c, d) = (digit(bytes[2], 0x81, 126)?, digit(bytes[3], 0x30, 10)?);
    let number = ((a * 10 + b) * 126 + c) * 10 + d;
    if number >= FOUR_BYTES_BEYOND {
        return char::from_u32(number - FOUR_BYTES_BEYOND + 0x10000);
    }
    let run = RUNS.partition_point(|&(first, _)| u32::from(first) <= number).checked_sub(1)?;
    let (first, code) = RUNS[run];
    if number > 39419 || code == 0 { None } else { char::from_u32(u32::from(code) + number - u32::from(first)) }
}

/// The number of the four bytes for U+10000; all behind it follow in order.
const FOUR_BYTES_BEYOND: u32 = 189_000;

fn gb18030_bytes(number: u32) -> [u8; 4] {
    let (rest, d) = (number / 10, number % 10);
    let (rest, c) = (rest / 126, rest % 126);
    [0x81 + (rest / 10) as u8, 0x30 + (rest % 10) as u8, 0x81 + c as u8, 0x30 + d as u8]
}

impl Encoding {
    pub fn named(name: &str) -> Option<Self> {
        let named = NAMED.iter().find(|(own, _)| own.eq_ignore_ascii_case(name)).map(|&(_, form)| form);
        let single = || SINGLE.iter().position(|(own, _)| own.eq_ignore_ascii_case(name)).map(Form::Single);
        named.or_else(single).map(Self)
    }

    /// All there are.
    pub fn all() -> impl Iterator<Item = Self> {
        let named = NAMED.iter().map(|&(_, form)| form);
        named.chain((0..SINGLE.len()).map(Form::Single)).map(Self)
    }

    pub fn name(self) -> &'static str {
        match self.0 {
            Form::Single(table) => SINGLE[table].0,
            form => NAMED.iter().find(|(_, own)| *own == form).map_or("", |(name, _)| name),
        }
    }

    /// The bytes of a byte order mark; none in an encoding that has no such character.
    pub fn mark(self) -> &'static [u8] {
        match self.0 {
            Form::Utf8 => b"\xEF\xBB\xBF",
            Form::Utf16 { big: false } => b"\xFF\xFE",
            Form::Utf16 { big: true } => b"\xFE\xFF",
            Form::Utf32 { big: false } => b"\xFF\xFE\0\0",
            Form::Utf32 { big: true } => b"\0\0\xFE\xFF",
            _ => b"",
        }
    }

    /// Why a file is not opened in it.
    pub(crate) fn refuses(self, at: usize) -> OpenError {
        if self == UTF_8 { OpenError::NotUtf8(at) } else { OpenError::NotIn(self, at) }
    }

    /// Whether it is none of Unicode's own.
    pub fn is_older(self) -> bool {
        self.holds_ascii() && self != UTF_8
    }

    /// Whether ASCII is one byte each, as everywhere but in UTF-16 and UTF-32.
    pub(crate) fn holds_ascii(self) -> bool {
        !matches!(self.0, Form::Utf16 { .. } | Form::Utf32 { .. })
    }
}

/// Reads bytes in an encoding, cut anywhere.
#[derive(Clone)]
pub struct Decoder {
    encoding: Encoding,
    // The upper half of an encoding with one byte each.
    single: Vec<char>,
    // A bit for each pair that is not what `Encoder` writes for its character, none when there is no such pair, and
    // whether one was read.
    odd: Vec<u64>,
    is_exact: bool,
    // The start of a character that was cut, and how much of it there is.
    held: [u8; 4],
    holds: usize,
    // Bytes read before those.
    read: usize,
}

impl Decoder {
    pub fn new(encoding: Encoding) -> Self {
        Self { odd: odd_pairs(encoding.0), ..Self::reading(encoding) }
    }

    /// One that does not say whether the text is exact, which takes a while to get ready for.
    fn reading(encoding: Encoding) -> Self {
        let single = match encoding.0 {
            Form::Single(table) => SINGLE[table].1.chars().collect(),
            _ => Vec::new(),
        };
        Self { encoding, single, odd: Vec::new(), is_exact: true, held: [0; 4], holds: 0, read: 0 }
    }

    /// Puts the text of the next bytes behind `out`. The error is the byte, counted from the first one read, at which
    /// they are no text in this encoding.
    pub fn push(&mut self, mut bytes: &[u8], out: &mut String) -> Result<(), usize> {
        while self.holds > 0 {
            let Some((&first, rest)) = bytes.split_first() else { return Ok(()) };
            // One more byte at a time ends the character, or shows that it is none.
            self.held[self.holds] = first;
            match self.next(&self.held[..self.holds + 1]) {
                Next::More => {
                    self.holds += 1;
                    bytes = rest;
                }
                Next::Char(c, length) => {
                    out.push(c);
                    let character = self.held;
                    self.notice(&character[..length]);
                    bytes = &bytes[length - self.holds..];
                    self.read += length;
                    self.holds = 0;
                }
                Next::Wrong => return Err(self.read),
            }
        }
        if self.encoding == UTF_8 {
            return self.push_utf8(bytes, out);
        }
        let mut at = 0;
        while at < bytes.len() {
            if self.encoding.holds_ascii() {
                let plain = bytes[at..].iter().position(|b| !b.is_ascii()).unwrap_or(bytes.len() - at);
                out.push_str(std::str::from_utf8(&bytes[at..at + plain]).unwrap_or_default());
                at += plain;
                if at == bytes.len() {
                    break;
                }
            }
            match self.next(&bytes[at..]) {
                Next::Char(c, length) => {
                    out.push(c);
                    self.notice(&bytes[at..at + length]);
                    at += length;
                }
                Next::More => {
                    self.hold(&bytes[at..]);
                    break;
                }
                Next::Wrong => return Err(self.read + at),
            }
        }
        self.read += at;
        Ok(())
    }

    fn push_utf8(&mut self, bytes: &[u8], out: &mut String) -> Result<(), usize> {
        match std::str::from_utf8(bytes) {
            Ok(text) => {
                out.push_str(text);
                self.read += bytes.len();
            }
            Err(e) => {
                let valid = e.valid_up_to();
                out.push_str(std::str::from_utf8(&bytes[..valid]).unwrap_or_default());
                self.read += valid;
                if e.error_len().is_some() {
                    return Err(self.read);
                }
                self.hold(&bytes[valid..]);
            }
        }
        Ok(())
    }

    fn notice(&mut self, character: &[u8]) {
        // Of the pairs behind 0x8F in EUC-JP, those with a zero bit at the front, which no other pair there has.
        let (first, second) = match *character {
            [first, second] => (first, second),
            [0x8F, first, second] => (first & 0x7F, second),
            _ => return,
        };
        if let Some(bits) = self.odd.get(usize::from(first) << 2 | usize::from(second) >> 6)
            && bits >> (second & 63) & 1 == 1
        {
            self.is_exact = false;
        }
    }

    /// Whether `Encoder` writes the text with the same bytes. A few encodings have several for one character.
    pub fn is_exact(&self) -> bool {
        self.is_exact
    }

    fn hold(&mut self, rest: &[u8]) {
        self.held[..rest.len()].copy_from_slice(rest);
        self.holds = rest.len();
    }

    /// The start of a character that was cut, which is no text yet.
    pub(crate) fn held(&self) -> &[u8] {
        &self.held[..self.holds]
    }

    /// Bytes it was given.
    pub(crate) fn taken(&self) -> usize {
        self.read + self.holds
    }

    /// Whether the last character is whole; else where it starts.
    pub fn finish(&self) -> Result<(), usize> {
        if self.holds == 0 { Ok(()) } else { Err(self.read) }
    }

    fn next(&self, bytes: &[u8]) -> Next {
        let Some(&first) = bytes.first() else { return Next::More };
        let pair = |table: &Pairs| {
            let Some(&second) = bytes.get(1) else { return Next::More };
            table.char(first, second).map_or(Next::Wrong, |c| Next::Char(c, 2))
        };
        match self.encoding.0 {
            Form::Utf8 => match std::str::from_utf8(&bytes[..bytes.len().min(4)]) {
                Ok(text) => text.chars().next().map_or(Next::More, |c| Next::Char(c, c.len_utf8())),
                Err(e) if e.valid_up_to() > 0 => {
                    let text = std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default();
                    text.chars().next().map_or(Next::Wrong, |c| Next::Char(c, c.len_utf8()))
                }
                Err(e) if e.error_len().is_none() => Next::More,
                Err(_) => Next::Wrong,
            },
            Form::Utf16 { big } => {
                let unit = |at: usize| {
                    let two = [*bytes.get(at)?, *bytes.get(at + 1)?];
                    Some(if big { u16::from_be_bytes(two) } else { u16::from_le_bytes(two) })
                };
                let Some(first) = unit(0) else { return Next::More };
                if !(0xD800..0xE000).contains(&first) {
                    return char::from_u32(u32::from(first)).map_or(Next::Wrong, |c| Next::Char(c, 2));
                }
                if first >= 0xDC00 {
                    return Next::Wrong;
                }
                let Some(second) = unit(2) else { return Next::More };
                let mut both = char::decode_utf16([first, second]);
                both.next().and_then(Result::ok).map_or(Next::Wrong, |c| Next::Char(c, 4))
            }
            Form::Utf32 { big } => {
                let Some(&four) = bytes.first_chunk::<4>() else { return Next::More };
                let code = if big { u32::from_be_bytes(four) } else { u32::from_le_bytes(four) };
                char::from_u32(code).map_or(Next::Wrong, |c| Next::Char(c, 4))
            }
            _ if first.is_ascii() => Next::Char(char::from(first), 1),
            Form::Single(_) => match self.single[usize::from(first - 0x80)] {
                char::REPLACEMENT_CHARACTER => Next::Wrong,
                c => Next::Char(c, 1),
            },
            Form::ShiftJis if (0xA1..=0xDF).contains(&first) => Next::Char(half_width(first), 1),
            Form::ShiftJis => pair(&SHIFT_JIS),
            Form::EucJp if first == 0x8E => match bytes.get(1) {
                None => Next::More,
                Some(&second @ 0xA1..=0xDF) => Next::Char(half_width(second), 2),
                Some(_) => Next::Wrong,
            },
            Form::EucJp if first == 0x8F => match bytes {
                [_] | [_, 0xA1..=0xFE] => Next::More,
                [_, second, third, ..] => JIS_0212.char(*second, *third).map_or(Next::Wrong, |c| Next::Char(c, 3)),
                _ => Next::Wrong,
            },
            Form::EucJp => pair(&JIS_0208),
            Form::Gb18030 => match bytes {
                [0x81..=0xFE, 0x30..=0x39, rest @ ..] => match rest {
                    [] | [0x81..=0xFE] => Next::More,
                    [third, fourth, ..] => {
                        gb18030_four([first, bytes[1], *third, *fourth]).map_or(Next::Wrong, |c| Next::Char(c, 4))
                    }
                    _ => Next::Wrong,
                },
                _ => pair(&GBK),
            },
            Form::Big5 => pair(&BIG5),
            Form::EucKr => pair(&EUC_KR),
        }
    }
}

/// The characters of an encoding with their bytes, ascending; of those with several pairs, each one.
fn written(form: Form) -> Vec<(char, [u8; 2])> {
    let mut all: Vec<(char, [u8; 2])> = match form {
        Form::ShiftJis => SHIFT_JIS.all().collect(),
        Form::EucJp => JIS_0208.all().collect(),
        Form::Gb18030 => GBK.all().collect(),
        Form::Big5 => BIG5.all().collect(),
        Form::EucKr => EUC_KR.all().collect(),
        Form::Single(table) => {
            let bytes = SINGLE[table].1.chars().zip(0x80..=0xFF);
            bytes.filter(|&(c, _)| c != char::REPLACEMENT_CHARACTER).map(|(c, byte)| (c, [byte, 0])).collect()
        }
        _ => Vec::new(),
    };
    all.sort_unstable_by_key(|&(c, bytes)| (c, rank(form, bytes), bytes));
    all
}

/// Which of several pairs for one character is written, the lowest: in Shift_JIS not the copies that NEC has of IBM's
/// characters, and in Big5 not the numerals that are also among the ordinary characters.
fn rank(form: Form, bytes: [u8; 2]) -> u8 {
    match form {
        Form::ShiftJis => u8::from(matches!(bytes[0], 0xED | 0xEE)),
        Form::Big5 => u8::from(matches!(bytes, [0xA2, 0xCC | 0xCE])),
        _ => 0,
    }
}

/// A bit for each pair that is read as a character which is written with another one.
fn odd_pairs(form: Form) -> Vec<u64> {
    if matches!(form, Form::Single(_)) {
        return Vec::new();
    }
    let mut odd = Vec::new();
    for two in written(form).windows(2).filter(|two| two[0].0 == two[1].0) {
        odd.resize(1 << 10, 0);
        let [first, second] = two[1].1;
        odd[usize::from(first) << 2 | usize::from(second) >> 6] |= 1 << (second & 63);
    }
    if form == Form::EucJp {
        // Some characters have three bytes as well.
        let short: std::collections::HashSet<char> = JIS_0208.all().map(|(c, _)| c).collect();
        for (_, [first, second]) in JIS_0212.all().filter(|(c, _)| short.contains(c)) {
            odd[usize::from(first & 0x7F) << 2 | usize::from(second) >> 6] |= 1 << (second & 63);
        }
    }
    odd
}

/// Writes text in an encoding.
pub struct Encoder {
    encoding: Encoding,
    // The bytes of each character by its number, both 0 where it has none, and the second one where that is one byte.
    // Empty in Unicode's own encodings.
    table: Vec<[u8; 2]>,
    // The same for the characters of EUC-JP that have three bytes, without the first.
    long: Vec<[u8; 2]>,
}

impl Encoder {
    pub fn new(encoding: Encoding) -> Self {
        let (mut table, mut long) = (Vec::new(), Vec::new());
        if encoding.is_older() {
            table = vec![[0; 2]; 1 << 16];
            // Of several for one character the first is written, so it goes last.
            written(encoding.0).into_iter().rev().for_each(|(c, bytes)| table[c as usize] = bytes);
        }
        if encoding.0 == Form::EucJp {
            long = vec![[0; 2]; 1 << 16];
            JIS_0212.all().for_each(|(c, bytes)| long[c as usize] = bytes);
        }
        Self { encoding, table, long }
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Puts the bytes of `text` behind `out`. The error is where in the text the first character stands that the
    /// encoding does not have.
    pub fn push(&self, text: &str, out: &mut Vec<u8>) -> Result<(), usize> {
        if self.encoding == UTF_8 {
            out.extend_from_slice(text.as_bytes());
            return Ok(());
        }
        let mut at = 0;
        while at < text.len() {
            if self.encoding.holds_ascii() {
                let rest = &text.as_bytes()[at..];
                let plain = rest.iter().position(|b| !b.is_ascii()).unwrap_or(rest.len());
                out.extend_from_slice(&rest[..plain]);
                at += plain;
            }
            let Some(c) = text[at..].chars().next() else { break };
            self.push_char(c, out).ok_or(at)?;
            at += c.len_utf8();
        }
        Ok(())
    }

    /// Whether the encoding has all characters of `text`; else where the first one is that it lacks.
    pub fn check(&self, text: &str) -> Result<(), usize> {
        if matches!(self.encoding.0, Form::Utf8 | Form::Utf16 { .. } | Form::Utf32 { .. } | Form::Gb18030) {
            return Ok(());
        }
        let mut bytes = Vec::with_capacity(4);
        for (at, c) in text.char_indices().filter(|(_, c)| !c.is_ascii()) {
            bytes.clear();
            self.push_char(c, &mut bytes).ok_or(at)?;
        }
        Ok(())
    }

    fn push_char(&self, c: char, out: &mut Vec<u8>) -> Option<()> {
        let code = u32::from(c);
        match self.encoding.0 {
            Form::Utf16 { big } => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.extend(if big { unit.to_be_bytes() } else { unit.to_le_bytes() });
                }
                return Some(());
            }
            Form::Utf32 { big } => {
                out.extend(if big { code.to_be_bytes() } else { code.to_le_bytes() });
                return Some(());
            }
            Form::ShiftJis if (0xFF61..=0xFF9F).contains(&code) => {
                out.push((code - 0xFF61) as u8 + 0xA1);
                return Some(());
            }
            Form::EucJp if (0xFF61..=0xFF9F).contains(&code) => {
                out.extend([0x8E, (code - 0xFF61) as u8 + 0xA1]);
                return Some(());
            }
            _ => {}
        }
        match self.table.get(code as usize) {
            None | Some([0, _]) => {}
            Some(&[first, 0]) => {
                out.push(first);
                return Some(());
            }
            Some(pair) => {
                out.extend(pair);
                return Some(());
            }
        }
        match self.encoding.0 {
            Form::Gb18030 if code >= 0x10000 => out.extend(gb18030_bytes(code - 0x10000 + FOUR_BYTES_BEYOND)),
            Form::Gb18030 => {
                // The runs ascend, and so do their characters.
                let run = RUNS.partition_point(|&(_, first)| u32::from(first) <= code).checked_sub(1)?;
                let number = u32::from(RUNS[run].0) + code - u32::from(RUNS[run].1);
                let bytes = gb18030_bytes(number);
                if gb18030_four(bytes) != Some(c) {
                    return None;
                }
                out.extend(bytes);
            }
            Form::EucJp => {
                let pair = self.long.get(code as usize).filter(|pair| pair[0] != 0)?;
                out.push(0x8F);
                out.extend(pair);
            }
            _ => return None,
        }
        Some(())
    }
}
