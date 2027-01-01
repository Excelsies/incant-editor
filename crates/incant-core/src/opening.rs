//! Reading a file part by part, so that its bytes and its text are not held at the same time, and reading one again
//! beside the text it had before.

use crate::document::{Document, Form, LineEdit, OpenError, StateId, as_text};
use crate::encoding::{Decoder, Encoder, Encoding, UTF_8, by_bytes, by_name, of_unicode};
use crate::navigation::{Finder, may_ignore_case};
use crate::syntax::for_content;
use crate::text::{Text, floor_char_boundary};
use std::borrow::Cow;

/// Bytes that an encoding is found by. With fewer, more are waited for, so that it is the same however a file is cut.
const SAMPLE: usize = 1 << 16;
/// Bytes that stand before those an encoding is found by, as a letter is judged by those beside it.
const BEFORE: usize = 64;
/// The most text that is read again when the encoding that a file names turns out wrong. That takes the same again in
/// memory for a moment, and nothing else is done meanwhile.
const MOST_AGAIN: usize = 1 << 22;
/// Text is taken in by pieces of about this size.
const PIECE: usize = 1 << 16;
/// A file that is not opened is read in parts of this size.
const PART: usize = 1 << 20;

/// The text of a file that is not opened, as it would open in parts. One that holds none of some names is empty, unless
/// its encoding is given: then it is read in that, or refused. `None` says that the text is longer than `most` bytes.
pub fn text_of<'a>(
    file: &str,
    content: &'a [u8],
    encoding: Option<Encoding>,
    names: &[&str],
    most: usize,
) -> Result<Cow<'a, str>, Option<OpenError>> {
    let decoded = || {
        let (mut opening, mut left) = (Opening::new(encoding), content.len());
        for part in content.chunks(PART) {
            left -= part.len();
            opening.push(part, left == 0)?;
            if opening.len() > most {
                return Err(None);
            }
        }
        Ok(opening.finish()?.text().to_string().into())
    };
    if encoding.is_some_and(|encoding| encoding != UTF_8) {
        return decoded();
    }
    let has_zero = content.contains(&0);
    // The bytes of a name of ASCII characters are its own wherever a file holds it: in all encodings that have no zeros.
    // Finding out which one a file is in takes far longer than looking for them.
    let is_nowhere = |name: &&str| {
        let is_plain = || name.is_ascii() && !has_zero;
        let ignores_case = || may_ignore_case(for_content(file, content));
        name.is_empty() || (is_plain() && !Finder::new(name).is_in(ignores_case(), &String::from_utf8_lossy(content)))
    };
    match std::str::from_utf8(content) {
        Ok(text) if !has_zero => Ok(text.strip_prefix('\u{FEFF}').unwrap_or(text).into()),
        _ if encoding.is_none() && !names.is_empty() && names.iter().all(is_nowhere) => Ok("".into()),
        _ => decoded(),
    }
}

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
    // What the file says itself, unless that turned out wrong.
    named: Option<Encoding>,
    names_wrong: bool,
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
    // All of it but for what is at the start of the text at hand, too, when there is one.
    text: Text,
    same: usize,
    crlf: usize,
    ends_with_cr: bool,
}

/// A file as it is now, with what its start has in common with the text of a document left out.
pub(crate) struct Newer {
    pub(crate) same: usize,
    pub(crate) rest: Text,
    pub(crate) form: Form,
}

/// A document's file on its way to be read again. It holds nothing of what is as it was up to the first difference.
pub struct Reloading {
    opening: Opening,
    state: StateId,
}

impl Opening {
    /// Reads a file in the encoding given, or finds one that its bytes are text in.
    pub fn new(encoding: Option<Encoding>) -> Self {
        Self {
            given: encoding,
            named: None,
            names_wrong: false,
            reading: Reading::Start,
            encoding: encoding.unwrap_or(UTF_8),
            has_mark: false,
            waiting: Vec::new(),
            last: Vec::new(),
            before: 0,
            piece: String::new(),
            text: Text::new(""),
            same: 0,
            crlf: 0,
            ends_with_cr: false,
        }
    }

    /// Bytes of text so far.
    pub fn len(&self) -> usize {
        self.same + self.text.len() + self.piece.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Takes in the next bytes, of which those of the last part end the file. Only an empty file has an empty last part.
    pub fn push(&mut self, bytes: &[u8], is_last: bool) -> Result<(), OpenError> {
        self.push_beside(None, bytes, is_last)
    }

    /// The same beside the text the file had before.
    fn push_beside(&mut self, old: Option<&Text>, bytes: &[u8], is_last: bool) -> Result<(), OpenError> {
        if self.waiting.is_empty() {
            return self.read(old, bytes, is_last);
        }
        self.waiting.extend_from_slice(bytes);
        if self.waiting.len() < SAMPLE && !is_last {
            return Ok(());
        }
        let all = std::mem::take(&mut self.waiting);
        self.read(old, &all, is_last)
    }

    fn read(&mut self, old: Option<&Text>, mut bytes: &[u8], is_last: bool) -> Result<(), OpenError> {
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
            } else if !self.names_wrong {
                self.named = by_name(sample);
            }
        }
        if matches!(self.reading, Reading::Ascii) {
            let plain = bytes.iter().position(|b| !b.is_ascii()).unwrap_or(bytes.len());
            if let Some(at) = bytes[..plain].iter().position(|&b| b == 0) {
                return Err(OpenError::Binary(self.before + at));
            }
            for part in bytes[..plain].chunks(PIECE) {
                self.piece.push_str(std::str::from_utf8(part).unwrap_or_default());
                self.take_in(old, false);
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
            let is_whole = is_last && rest.len() <= SAMPLE;
            let encoding = by_bytes(self.named, &sample, is_whole).ok_or(OpenError::NotText)?;
            self.read_as(encoding);
            bytes = rest;
        }
        for (i, part) in bytes.chunks(PIECE).enumerate() {
            let (text, held) = (self.piece.len(), self.held());
            if let Err(error) = self.decode(old, part) {
                self.piece.truncate(text);
                return self.guess_again(old, &held, &bytes[i * PIECE..], is_last, error);
            }
        }
        match &self.reading {
            Reading::As(decoder) if is_last => match decoder.finish() {
                Ok(()) => Ok(()),
                Err(at) => self.guess_again(old, &self.held(), &[], true, self.encoding.refuses(self.before + at)),
            },
            _ => Ok(()),
        }
    }

    /// The start of a character that the next bytes end.
    fn held(&self) -> Vec<u8> {
        if let Reading::As(decoder) = &self.reading { decoder.held().to_vec() } else { Vec::new() }
    }

    /// Reads the file again as if it named no encoding, when it is not text in the one that it names. What was read is
    /// written as it was in that: the text, and the bytes `held` behind it.
    fn guess_again(
        &mut self,
        old: Option<&Text>,
        held: &[u8],
        rest: &[u8],
        is_last: bool,
        error: OpenError,
    ) -> Result<(), OpenError> {
        let is_exact = matches!(&self.reading, Reading::As(decoder) if decoder.is_exact());
        let is_other = matches!(error, OpenError::NotIn(..)) && self.named == Some(self.encoding);
        if !is_other || !is_exact || self.len() > MOST_AGAIN {
            return Err(error);
        }
        let encoder = Encoder::new(self.encoding);
        let mut again = Self { names_wrong: true, ..Self::new(None) };
        let (mut bytes, mut left) = (Vec::new(), self.same);
        let same = old.into_iter().flat_map(Text::chunks).map_while(|text| {
            let both = text.len().min(left);
            left -= both;
            (both > 0).then(|| &text[..both])
        });
        for text in same.chain(self.text.chunks()).chain([&self.piece[..]]) {
            encoder.push(text, &mut bytes).map_err(|_| OpenError::NotText)?;
            again.push_beside(old, &bytes, false)?;
            bytes.clear();
        }
        again.push_beside(old, &[held, rest].concat(), is_last)?;
        *self = again;
        Ok(())
    }

    fn read_as(&mut self, encoding: Encoding) {
        self.encoding = encoding;
        self.reading = Reading::As(Decoder::new(encoding));
    }

    fn decode(&mut self, old: Option<&Text>, bytes: &[u8]) -> Result<(), OpenError> {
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
        self.take_in(old, false);
        Ok(())
    }

    /// Puts what was read in the text once it is a piece, or in any case.
    fn take_in(&mut self, old: Option<&Text>, is_last: bool) {
        if self.piece.len() < PIECE && !is_last {
            return;
        }
        self.crlf +=
            self.piece.matches("\r\n").count() + usize::from(self.ends_with_cr && self.piece.starts_with('\n'));
        self.ends_with_cr = self.piece.ends_with('\r');
        let mut new = &self.piece[..];
        if let Some(old) = old
            && self.text.is_empty()
        {
            let same = floor_char_boundary(new, old.same_from(self.same, new.as_bytes()));
            self.same += same;
            new = &new[same..];
        }
        self.text.append(new);
        self.piece.clear();
    }

    /// The document, once the last part was taken in.
    pub fn finish(self) -> Result<Document, OpenError> {
        let new = self.finish_beside(None)?;
        Ok(Document::of(new.rest, new.form))
    }

    fn finish_beside(mut self, old: Option<&Text>) -> Result<Newer, OpenError> {
        let is_presumed = self.given.is_none() && !matches!(self.reading, Reading::As(_));
        if is_presumed && let Some(encoding) = by_bytes(self.named, b"", true) {
            self.encoding = encoding;
        }
        if let Reading::As(decoder) = &self.reading {
            decoder.finish().map_err(|at| self.encoding.refuses(self.before + at))?;
            if !decoder.is_exact() {
                return Err(OpenError::NotExact(self.encoding));
            }
        }
        self.take_in(old, true);
        let breaks = old.map_or(0, |old| old.line_of(self.same)) + self.text.line_count() - 1;
        let form = Form::of(self.encoding, is_presumed, self.has_mark, self.crlf, breaks);
        Ok(Newer { same: self.same, rest: self.text, form })
    }
}

impl Newer {
    /// Bytes of its text.
    fn len(&self) -> usize {
        self.same + self.rest.len()
    }
}

impl Document {
    /// Takes over what the file holds now, byte for byte, as one undo step, and counts as saved. Only what differs
    /// changes, so marks and selections stay on their text.
    pub fn reload(&mut self, bytes: &[u8], now_ms: u64) -> Result<Vec<LineEdit>, OpenError> {
        self.reload_within(bytes, usize::MAX, now_ms).map(Option::unwrap_or_default)
    }

    /// The same, but nothing when the text would be larger than `most`.
    pub fn reload_within(
        &mut self,
        bytes: &[u8],
        most: usize,
        now_ms: u64,
    ) -> Result<Option<Vec<LineEdit>>, OpenError> {
        let mut coming = self.begin_reload();
        if self.settled_encoding() == Some(UTF_8) {
            let (text, has_mark) = as_text(bytes)?;
            coming.opening.has_mark = has_mark;
            let mut rest = text;
            while !rest.is_empty() {
                let (piece, behind) = rest.split_at(floor_char_boundary(rest, PIECE));
                coming.opening.piece.push_str(piece);
                coming.opening.take_in(Some(self.text()), true);
                rest = behind;
            }
        } else {
            self.reload_part(&mut coming, bytes, true)?;
        }
        self.finish_reload(coming, most, now_ms)
    }

    /// Begins to read the file again, part by part: in the encoding of the document, or as a file that is opened when the
    /// text shows none.
    pub fn begin_reload(&self) -> Reloading {
        Reloading { opening: Opening::new(self.settled_encoding()), state: self.state() }
    }

    /// Whether the document is as it was when that began. If not, it has to begin anew.
    pub fn is_as_before(&self, coming: &Reloading) -> bool {
        self.state() == coming.state && self.settled_encoding() == coming.opening.given
    }

    /// Takes in the next bytes of the file, as [`Opening::push`] does. The document stays as it is.
    pub fn reload_part(&self, coming: &mut Reloading, bytes: &[u8], is_last: bool) -> Result<(), OpenError> {
        debug_assert!(self.is_as_before(coming), "the text is another one");
        coming.opening.push_beside(Some(self.text()), bytes, is_last)
    }

    /// Takes over the file once its last part is there, as [`Self::reload`] does. Nothing when its text is larger than
    /// `most`.
    pub fn finish_reload(
        &mut self,
        coming: Reloading,
        most: usize,
        now_ms: u64,
    ) -> Result<Option<Vec<LineEdit>>, OpenError> {
        let new = coming.opening.finish_beside(Some(self.text()))?;
        Ok((new.len() <= most).then(|| self.take_over(new, now_ms)))
    }
}

impl Reloading {
    /// Bytes of text so far.
    pub fn len(&self) -> usize {
        self.opening.len()
    }

    pub fn is_empty(&self) -> bool {
        self.opening.is_empty()
    }
}
