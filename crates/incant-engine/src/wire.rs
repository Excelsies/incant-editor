//! Frames and their fields, as described in docs/protocol.md.

use std::io::{self, Read, Write};

/// Room for the largest file that opens.
const MAX_FRAME: usize = 257 * 1024 * 1024;

/// The next frame; nothing when the input ended between frames.
pub fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    let first = input.read(&mut length)?;
    if first == 0 {
        return Ok(None);
    }
    input.read_exact(&mut length[first..])?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the frame is too large"));
    }
    // The length is a claim; memory is taken as bytes arrive.
    let mut frame = Vec::with_capacity(length.min(1 << 20));
    input.take(length as u64).read_to_end(&mut frame)?;
    if frame.len() < length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Some(frame))
}

pub struct Fields<'a>(pub &'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let (head, rest) = self.0.split_at_checked(count).ok_or("the request ends early")?;
        self.0 = rest;
        Ok(head)
    }

    pub fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub fn number(&mut self) -> Result<usize, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
    }

    pub fn eight(&mut self) -> Result<[u8; 8], String> {
        let bytes = self.take(8)?;
        Ok(std::array::from_fn(|at| bytes[at]))
    }

    /// Whether nothing is left, as when a host leaves out what it does not know of.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn bytes(&mut self) -> Result<&'a [u8], String> {
        let count = self.number()?;
        self.take(count)
    }

    pub fn text(&mut self) -> Result<&'a str, String> {
        std::str::from_utf8(self.bytes()?).map_err(|_| "a text field is not UTF-8".to_owned())
    }
}

/// A frame being written. The first four bytes are its length, filled in when it is sent.
pub struct Frame(Vec<u8>);

impl Frame {
    pub fn new(request: usize, kind: u8) -> Self {
        let mut frame = Self(vec![0; 4]);
        frame.number(request);
        frame.byte(kind);
        frame
    }

    /// One with a kind and fields that were read.
    #[cfg(test)]
    pub fn of(request: usize, rest: &[u8]) -> Self {
        let mut frame = Self(vec![0; 4]);
        frame.number(request);
        frame.0.extend_from_slice(rest);
        frame
    }

    #[cfg(test)]
    pub fn request(&self) -> usize {
        u32::from_le_bytes([self.0[4], self.0[5], self.0[6], self.0[7]]) as usize
    }

    /// Whether no other part of the answer comes behind this one.
    #[cfg(test)]
    pub fn is_last(&self) -> bool {
        self.0[8] != 19 || self.0[13] == 0
    }

    pub fn byte(&mut self, value: u8) {
        self.0.push(value);
    }

    pub fn number(&mut self, value: usize) {
        self.0.extend_from_slice(&(value as u32).to_le_bytes());
    }

    /// Two numbers and a byte.
    pub fn token(&mut self, start: u32, end: u32, kind: u8) {
        let mut token = [kind; 9];
        token[..4].copy_from_slice(&start.to_le_bytes());
        token[4..8].copy_from_slice(&end.to_le_bytes());
        self.0.extend_from_slice(&token);
    }

    pub fn text(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    pub fn bytes(&mut self, value: &[u8]) {
        self.number(value.len());
        self.0.extend_from_slice(value);
    }

    pub fn pieces<'a>(&mut self, length: usize, pieces: impl Iterator<Item = &'a str>) {
        self.number(length);
        pieces.for_each(|piece| self.0.extend_from_slice(piece.as_bytes()));
    }

    pub fn send(mut self, output: &mut impl Write) -> io::Result<()> {
        let length = (self.0.len() - 4) as u32;
        self.0[..4].copy_from_slice(&length.to_le_bytes());
        output.write_all(&self.0)?;
        output.flush()
    }
}
