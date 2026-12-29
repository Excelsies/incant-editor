//! Reading a file part by part, so that its bytes and its text are not held at the same time.

use crate::document::{Document, OpenError};
use crate::encoding::{Decoder, Encoding, UTF_8, by_content, of_unicode};
use crate::text::Text;

/// Bytes that an encoding is found by. With fewer, more are waited for, so that it is the same however a file is cut.
const SAMPLE: usize = 1 << 16;
/// Bytes that stand before those an encoding is found by, as a letter is judged by those beside it.
const BEFORE: usize = 64;
/// Text is taken in by pieces of about this size.
const PIECE: usize = 1 << 16;

enum Reading {
    /// Nothing was read.
    Start,
    /// All of it was ASCII, which nearly every encoding has the same bytes for.
    Ascii,
    As(Decoder),
}

/// A file on its way to become a document.
pub struct Opening {
    // What the host said it is in.
    given: Option<Encoding>,
    reading: Reading,
    encoding: Encoding,
    has_mark: bool,
    // Bytes that come before the next part, as there were too few of them.
    waiting: Vec<u8>,
    // The last ones that were read as ASCII.
    last: Vec<u8>,
    // Bytes read before those that the decoder counts from.
    before: usize,
    piece: String,
    text: Text,
    crlf: usize,
    ends_with_cr: bool,
}

impl Opening {
    /// Reads a file in the encoding given, or finds one that its bytes are text in.
    pub fn new(encoding: Option<Encoding>) -> Self {
        Self {
            given: encoding,
            reading: Reading::Start,
            encoding: encoding.unwrap_or(UTF_8),
            has_mark: false,
            waiting: Vec::new(),
            last: Vec::new(),
            before: 0,
            piece: String::new(),
            text: Text::new(""),
            crlf: 0,
            ends_with_cr: false,
        }
    }

    /// Bytes of text so far.
    pub fn len(&self) -> usize {
        self.text.len() + self.piece.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Takes in the next bytes, of which those of the last part end the file. Only an empty file has an empty last part.
    pub fn push(&mut self, bytes: &[u8], is_last: bool) -> Result<(), OpenError> {
        if self.waiting.is_empty() {
            return self.read(bytes, is_last);
        }
        self.waiting.extend_from_slice(bytes);
        if self.waiting.len() < SAMPLE && !is_last {
            return Ok(());
        }
        let all = std::mem::take(&mut self.waiting);
        self.read(&all, is_last)
    }

    fn read(&mut self, mut bytes: &[u8], is_last: bool) -> Result<(), OpenError> {
        if matches!(self.reading, Reading::Start) {
            if bytes.len() < SAMPLE && !is_last {
                self.waiting = bytes.to_vec();
                return Ok(());
            }
            let sample = &bytes[..bytes.len().min(SAMPLE)];
            let found = match self.given {
                Some(encoding) => {
                    let mark = encoding.mark();
                    Some((encoding, if sample.starts_with(mark) { mark.len() } else { 0 }))
                }
                // Those that ASCII is not one byte each in, and what says so itself.
                None => of_unicode(sample, is_last && bytes.len() <= SAMPLE),
            };
            self.reading = Reading::Ascii;
            if let Some((encoding, mark)) = found {
                self.has_mark = mark > 0;
                self.before = mark;
                bytes = &bytes[mark..];
                self.read_as(encoding);
            }
        }
        if matches!(self.reading, Reading::Ascii) {
            let plain = bytes.iter().position(|b| !b.is_ascii()).unwrap_or(bytes.len());
            if let Some(at) = bytes[..plain].iter().position(|&b| b == 0) {
                return Err(OpenError::Binary(self.before + at));
            }
            for part in bytes[..plain].chunks(PIECE) {
                self.piece.push_str(std::str::from_utf8(part).unwrap_or_default());
                self.take_in(false);
            }
            self.before += plain;
            self.last.extend_from_slice(&bytes[plain.saturating_sub(BEFORE)..plain]);
            self.last.drain(..self.last.len().saturating_sub(BEFORE));
            let rest = &bytes[plain..];
            if rest.is_empty() {
                return Ok(());
            }
            if rest.len() < SAMPLE && !is_last {
                self.waiting = rest.to_vec();
                return Ok(());
            }
            if let Some(at) = rest[..rest.len().min(SAMPLE)].iter().position(|&b| b == 0) {
                return Err(OpenError::Binary(self.before + at));
            }
            let mut sample = std::mem::take(&mut self.last);
            sample.extend_from_slice(&rest[..rest.len().min(SAMPLE)]);
            let (encoding, _) = by_content(&sample, is_last && rest.len() <= SAMPLE).ok_or(OpenError::NotText)?;
            self.read_as(encoding);
            bytes = rest;
        }
        for part in bytes.chunks(PIECE) {
            self.decode(part)?;
        }
        Ok(())
    }

    fn read_as(&mut self, encoding: Encoding) {
        self.encoding = encoding;
        self.reading = Reading::As(Decoder::new(encoding));
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<(), OpenError> {
        let Reading::As(decoder) = &mut self.reading else { return Ok(()) };
        // No other character has such a byte where ASCII is one byte each. What is wrong before it goes first, as it does
        // when the file is cut there.
        let zero = if self.encoding.holds_ascii() { bytes.iter().position(|&b| b == 0) } else { None };
        let (from, taken) = (self.piece.len(), decoder.taken());
        let read = decoder.push(&bytes[..zero.unwrap_or(bytes.len())], &mut self.piece);
        if self.piece.as_bytes()[from..].contains(&0) {
            return Err(OpenError::NotText);
        }
        read.map_err(|at| self.encoding.refuses(self.before + at))?;
        if let Some(at) = zero {
            return Err(OpenError::Binary(self.before + taken + at));
        }
        self.take_in(false);
        Ok(())
    }

    /// Puts what was read in the text once it is a piece, or in any case.
    fn take_in(&mut self, is_last: bool) {
        if self.piece.len() < PIECE && !is_last {
            return;
        }
        self.crlf +=
            self.piece.matches("\r\n").count() + usize::from(self.ends_with_cr && self.piece.starts_with('\n'));
        self.ends_with_cr = self.piece.ends_with('\r');
        self.text.append(&self.piece);
        self.piece.clear();
    }

    /// The document, once the last part was taken in.
    pub fn finish(mut self) -> Result<Document, OpenError> {
        if let Reading::As(decoder) = &self.reading {
            decoder.finish().map_err(|at| self.encoding.refuses(self.before + at))?;
            if !decoder.is_exact() {
                return Err(OpenError::NotExact(self.encoding));
            }
        }
        self.take_in(true);
        Ok(Document::of(self.text, self.encoding, self.has_mark, self.crlf))
    }
}
