//! Writes an index as bytes and reads it back. They are for the engine that wrote them only: a line in front holds its
//! version and a number for its sources, and any other one refuses them. A sum of all bytes shows damage. What passes
//! it is not trusted either, as anybody can write a file with a sum that fits: each number is held to its limits.
//!
//! After the line come the counts of names and files; the names in the order of their numbers, which start from 1; the
//! files in that of theirs, each with the words of its record; and the sum.

use super::names::{MAX_NAME, Name};
use super::record::Record;
use super::{NO_FILE, TypeIndex};

const LINE: &str = concat!("incant-types ", env!("CARGO_PKG_VERSION"), " ", env!("INCANT_SOURCES"), "\n");
/// How the line starts in every version.
const MARK: usize = "incant-types ".len();
const COUNTS: usize = 8;
const SUM: usize = 8;
/// The number of a file and the length of its record.
const FILE: usize = 8;

/// Why bytes are refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// Another engine wrote them.
    OtherVersion,
    Damaged,
}

/// Any change of one word changes it, and most others do.
#[derive(Clone)]
struct Sum(u64);

impl Sum {
    fn new() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }

    fn mix(&mut self, word: u64) {
        self.0 = (self.0 ^ word).wrapping_mul(0xFF51_AFD7_ED55_8CCD).rotate_left(29);
    }

    /// Adds one piece; how the bytes are cut into pieces counts.
    fn add(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        words.iter().for_each(|&word| self.mix(u64::from_le_bytes(word)));
        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        self.mix(u64::from_le_bytes(last));
        self.mix(bytes.len() as u64);
    }
}

/// Writes an index in parts. The index must not change until the last one.
pub struct IndexWriter {
    /// The number of each name in the bytes, where none is left out. They keep their order.
    numbers: Vec<Name>,
    next: Next,
    sum: Sum,
}

#[derive(Clone, Copy)]
enum Next {
    Start,
    Name(usize),
    File(u32),
}

impl IndexWriter {
    pub fn new(index: &TypeIndex) -> Self {
        Self { numbers: index.names.numbers(), next: Next::Start, sum: Sum::new() }
    }

    /// Adds the next bytes to `out`, up to about `amount` and one more file; true when these are the last ones.
    pub fn write(&mut self, index: &TypeIndex, amount: usize, out: &mut Vec<u8>) -> bool {
        let end = out.len() + amount;
        while out.len() < end {
            let from = out.len();
            match self.next {
                Next::Start => {
                    out.extend(LINE.as_bytes());
                    out.extend((index.names.len() as u32).to_le_bytes());
                    out.extend((index.len() as u32).to_le_bytes());
                    self.next = Next::Name(1);
                }
                Next::Name(at) if at < self.numbers.len() => {
                    self.next = Next::Name(at + 1);
                    if self.numbers[at] == 0 {
                        continue;
                    }
                    let name = index.names.text(at as Name);
                    out.extend((name.len() as u16).to_le_bytes());
                    out.extend(name.as_bytes());
                }
                Next::Name(_) => {
                    self.next = Next::File(0);
                    continue;
                }
                Next::File(from) => {
                    let Some((&file, record)) = index.files.range(from..).next() else {
                        out.extend(self.sum.0.to_le_bytes());
                        self.numbers = Vec::new();
                        return true;
                    };
                    let mut record = record.clone();
                    record.map_names(|name| self.numbers[name as usize]);
                    out.extend(file.to_le_bytes());
                    out.extend((record.words().len() as u32).to_le_bytes());
                    out.extend(record.words().iter().flat_map(|word| word.to_le_bytes()));
                    // No file has the largest number.
                    self.next = Next::File(file.saturating_add(1));
                }
            }
            self.sum.add(&out[from..]);
        }
        false
    }
}

enum Stage {
    Start,
    Names(u32),
    Files,
    Sum,
    Done,
}

/// Reads the bytes of an index, which come in parts.
pub struct IndexReader {
    /// Bytes that did not come yet.
    missing: usize,
    /// Those that came and may not be read yet, from `at` on.
    bytes: Vec<u8>,
    at: usize,
    stage: Stage,
    /// Files that are not read yet, and the lowest number that the next one may have.
    files: u32,
    lowest: u32,
    sum: Sum,
    index: TypeIndex,
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

impl IndexReader {
    /// For so many bytes in all.
    pub fn new(length: usize) -> Self {
        Self {
            missing: length,
            bytes: Vec::new(),
            at: 0,
            stage: Stage::Start,
            files: 0,
            lowest: 0,
            sum: Sum::new(),
            index: TypeIndex::new(),
        }
    }

    /// Takes the next bytes, which are read by [`Self::advance`]. False when there are more than was said.
    pub fn push(&mut self, part: &[u8]) -> bool {
        self.bytes.drain(..self.at);
        self.at = 0;
        self.bytes.extend_from_slice(part);
        let left = self.missing.checked_sub(part.len());
        self.missing = left.unwrap_or(0);
        left.is_some()
    }

    /// Whether the last byte came.
    pub fn is_whole(&self) -> bool {
        self.missing == 0
    }

    /// Reads about `amount` bytes of those that came; true when it needs more of them, or has read all.
    pub fn advance(&mut self, amount: usize) -> Result<bool, StoreError> {
        let end = self.at + amount;
        while self.at < end {
            let Some(length) = self.piece()? else {
                let is_done = matches!(self.stage, Stage::Done) && self.at == self.bytes.len();
                return if self.is_whole() && !is_done { Err(StoreError::Damaged) } else { Ok(true) };
            };
            self.at += length;
        }
        Ok(false)
    }

    /// The index, once all is read.
    pub fn finish(self) -> Option<TypeIndex> {
        (self.is_whole() && matches!(self.stage, Stage::Done)).then_some(self.index)
    }

    /// Reads what comes next, when all of it is there, and gives its length.
    fn piece(&mut self) -> Result<Option<usize>, StoreError> {
        let bytes = &self.bytes[self.at..];
        let length = match self.stage {
            Stage::Start => {
                let known = bytes.len().min(LINE.len());
                if bytes[..known] != LINE.as_bytes()[..known] {
                    let is_other = known >= MARK && bytes[..MARK] == LINE.as_bytes()[..MARK];
                    return Err(if is_other { StoreError::OtherVersion } else { StoreError::Damaged });
                }
                let (Some(names), Some(files)) = (number(bytes, LINE.len()), number(bytes, LINE.len() + 4)) else {
                    return Ok(None);
                };
                self.files = files;
                self.stage = Stage::Names(names);
                LINE.len() + COUNTS
            }
            Stage::Names(0) => {
                self.stage = Stage::Files;
                return Ok(Some(0));
            }
            Stage::Names(left) => {
                let Some(&length) = bytes.first_chunk() else { return Ok(None) };
                let end = 2 + usize::from(u16::from_le_bytes(length));
                if end > 2 + MAX_NAME {
                    return Err(StoreError::Damaged);
                }
                let Some(name) = bytes.get(2..end) else { return Ok(None) };
                let name = std::str::from_utf8(name).map_err(|_| StoreError::Damaged)?;
                // One that was there before has its number, and an empty one has none.
                let names = &mut self.index.names;
                if names.hold(name) as usize != names.len() || name.is_empty() {
                    return Err(StoreError::Damaged);
                }
                self.stage = Stage::Names(left - 1);
                end
            }
            Stage::Files if self.files == 0 => {
                self.stage = Stage::Sum;
                return Ok(Some(0));
            }
            Stage::Files => {
                let (Some(file), Some(count)) = (number(bytes, 0), number(bytes, 4)) else { return Ok(None) };
                let end = (count as usize).checked_mul(4).and_then(|length| length.checked_add(FILE));
                let end = end.ok_or(StoreError::Damaged)?;
                let Some(words) = bytes.get(FILE..end) else { return Ok(None) };
                let words = words.as_chunks().0.iter().map(|&word| u32::from_le_bytes(word)).collect();
                let names = self.index.names.len();
                let record = Record::from_words(words, names).filter(|_| file >= self.lowest && file != NO_FILE);
                let mut record = record.ok_or(StoreError::Damaged)?;
                record.map_names(|name| self.index.names.hold_again(name));
                self.index.swap(file, Some(record));
                self.lowest = file + 1;
                self.files -= 1;
                end
            }
            Stage::Sum => {
                let Some(&sum) = bytes.first_chunk() else { return Ok(None) };
                if u64::from_le_bytes(sum) != self.sum.0 || !self.index.names.let_go_once() {
                    return Err(StoreError::Damaged);
                }
                self.stage = Stage::Done;
                return Ok(Some(SUM));
            }
            Stage::Done => return Ok(None),
        };
        self.sum.add(&self.bytes[self.at..self.at + length]);
        Ok(Some(length))
    }
}

#[cfg(test)]
mod tests;
