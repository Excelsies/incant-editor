//! The open documents and what each request does to them.

use crate::wire::{Fields, Frame};
use incant_core::document::{Document, LineEdit, OpenError, Selection, StateId, Unit};
use incant_core::navigation::{Outline, SymbolKind, name_at, uses};
use incant_core::syntax::{Highlighter, Kind, for_file};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

const MAX_ROW: usize = 20_000;
const MAX_ROWS: usize = 2_000;
/// Lines read between looking for the next request.
const SLICE: usize = 500;

struct Open {
    doc: Document,
    highlighter: Highlighter,
    first: usize,
    count: usize,
    // The rows last sent held guessed colors.
    guessed: bool,
    saves: Vec<StateId>,
    // The outline of the text as it stands.
    outline: Option<Outline>,
    broken: bool,
}

pub struct Session {
    documents: HashMap<usize, Open>,
    started: Instant,
}

impl Session {
    pub fn new() -> Self {
        Self { documents: HashMap::new(), started: Instant::now() }
    }

    /// Answers one request.
    pub fn answer(&mut self, frame: &[u8]) -> Result<Frame, String> {
        let mut fields = Fields(frame);
        let (request, operation, number) = (fields.number()?, fields.byte()?, fields.number()?);
        let now = self.started.elapsed().as_millis() as u64;
        let done = catch_unwind(AssertUnwindSafe(|| self.run(request, operation, number, &mut fields, now)));
        let failed = done.unwrap_or_else(|_| {
            if let Some(open) = self.documents.get_mut(&number) {
                open.broken = true;
            }
            Err("the engine failed on this document; it can only be saved or closed".to_owned())
        });
        Ok(failed.unwrap_or_else(|message| {
            let mut frame = Frame::new(request, 0);
            frame.text(&message);
            frame
        }))
    }

    fn run(
        &mut self,
        request: usize,
        operation: u8,
        number: usize,
        fields: &mut Fields,
        now: u64,
    ) -> Result<Frame, String> {
        if operation == 1 {
            let (name, content) = (fields.text()?, fields.bytes()?);
            return self.open(request, number, name, content);
        }
        let open = self.documents.get_mut(&number).ok_or("no such document")?;
        if open.broken && !matches!(operation, 2 | 13) {
            return Err("the engine failed on this document; it can only be saved or closed".to_owned());
        }
        match operation {
            2 => {
                self.documents.remove(&number);
                return Ok(Frame::new(request, 5));
            }
            3 => (open.first, open.count) = (fields.number()?, fields.number()?.min(MAX_ROWS)),
            4 => {
                let count = fields.number()?;
                let mut selections = Vec::new();
                for _ in 0..count {
                    selections.push(Selection { anchor: fields.number()?, head: fields.number()? });
                }
                open.doc.select(&selections);
            }
            5 => {
                let text = fields.text()?;
                if text.contains('\0') {
                    return Err("text cannot hold a zero byte".to_owned());
                }
                let edits = open.doc.insert(text, now);
                open.follow_edits(edits);
            }
            6 => {
                let edits = open.doc.insert_line_break(now);
                open.follow_edits(edits);
            }
            7 => {
                let (direction, unit) = (fields.byte()?, fields.byte()?);
                let unit = *[Unit::Character, Unit::Word, Unit::Line].get(unit as usize).ok_or("no such unit")?;
                let edits = match direction {
                    0 => open.doc.erase_backward(unit, now),
                    1 => open.doc.erase_forward(unit, now),
                    _ => return Err("no such direction".to_owned()),
                };
                open.follow_edits(edits);
            }
            8 => {
                let edits = open.doc.undo();
                open.follow_edits(edits);
            }
            9 => {
                let edits = open.doc.redo();
                open.follow_edits(edits);
            }
            10 | 11 => return open.places(request, fields.number()?, operation == 10),
            12 => return Ok(open.whole_outline(request)),
            13 => {
                open.saves.push(open.doc.save_point());
                let mut frame = Frame::new(request, 4);
                frame.number(open.saves.len() - 1);
                frame.pieces(open.doc.file_pieces().map(str::len).sum(), open.doc.file_pieces());
                return Ok(frame);
            }
            14 => {
                let state = *open.saves.get(fields.number()?).ok_or("no such save")?;
                open.doc.saved(state);
                return Ok(Frame::new(request, 5));
            }
            _ => return Err("no such operation".to_owned()),
        }
        Ok(open.rows(request, number))
    }

    fn open(&mut self, request: usize, number: usize, name: &str, content: &[u8]) -> Result<Frame, String> {
        if self.documents.contains_key(&number) {
            return Err("this document number is in use".to_owned());
        }
        let doc = Document::open(content).map_err(|e| match e {
            OpenError::NotUtf8(at) => format!("not UTF-8 text (byte {at})"),
            OpenError::Binary(at) => format!("not a text file (zero byte at {at})"),
        })?;
        let highlighter = Highlighter::new(for_file(name), doc.text());
        let mut frame = Frame::new(request, 1);
        frame.text(highlighter.language().name);
        frame.byte(u8::from(doc.line_break() == "\r\n"));
        let open = Open {
            doc,
            highlighter,
            first: 0,
            count: 0,
            guessed: false,
            saves: Vec::new(),
            outline: None,
            broken: false,
        };
        self.documents.insert(number, open);
        Ok(frame)
    }

    /// Reads on in one document that has unread lines. Gives the rows to send again when guessed colors became known,
    /// and whether there is more to read.
    pub fn read_on(&mut self) -> (Option<Frame>, bool) {
        let unread = |o: &Open| !o.broken && !o.highlighter.is_known(o.doc.text().line_count() - 1);
        let Some((&number, open)) = self.documents.iter_mut().find(|(_, o)| unread(o)) else { return (None, false) };
        let read = catch_unwind(AssertUnwindSafe(|| open.highlighter.advance(open.doc.text(), SLICE)));
        open.broken = read.is_err();
        let last = (open.first + open.count).min(open.doc.text().line_count());
        let known = open.guessed && !open.broken && open.highlighter.is_known(last.saturating_sub(1));
        (known.then(|| open.rows(0, number)), true)
    }
}

impl Open {
    fn follow_edits(&mut self, edits: Vec<LineEdit>) {
        if edits.is_empty() {
            return;
        }
        edits.into_iter().for_each(|edit| self.highlighter.edited(edit));
        self.outline = None;
        // Usually enough to know the rows in view again.
        self.highlighter.advance(self.doc.text(), SLICE);
    }

    fn rows(&mut self, request: usize, number: usize) -> Frame {
        let text = self.doc.text();
        let mut frame = Frame::new(request, 2);
        frame.number(number);
        frame.number(text.line_count());
        frame.byte(u8::from(self.doc.is_modified()));
        frame.number(self.doc.selections().len());
        for s in self.doc.selections() {
            frame.number(s.anchor);
            frame.number(s.head);
        }
        let first = self.first.min(text.line_count() - 1);
        let last = (first + self.count).min(text.line_count());
        frame.number(first);
        frame.number(last - first);
        let (mut line, mut tokens) = (String::new(), Vec::new());
        let mut lines = text.lines_from(first);
        self.guessed = false;
        for at in first..last {
            let start = lines.offset();
            lines.next_into(&mut line);
            let cut = line.len() > MAX_ROW;
            if cut {
                line.truncate(line.floor_char_boundary(MAX_ROW));
            }
            let known = self.highlighter.is_known(at);
            self.guessed |= !known;
            self.highlighter.tokens(at, &line, &mut tokens);
            frame.number(start);
            frame.text(&line);
            frame.byte(u8::from(known) | u8::from(cut) << 1);
            frame.number(tokens.len());
            for t in &tokens {
                frame.number(t.start as usize);
                frame.number(t.end as usize);
                frame.byte(token_number(t.kind));
            }
        }
        frame
    }

    fn outline(&mut self) -> &Outline {
        while !self.highlighter.advance(self.doc.text(), usize::MAX) {}
        self.outline.get_or_insert_with(|| Outline::read(self.doc.text(), &self.highlighter))
    }

    fn places(&mut self, request: usize, at: usize, follow: bool) -> Result<Frame, String> {
        if at > self.doc.text().len() {
            return Err("no such position".to_owned());
        }
        self.outline();
        let text = self.doc.text();
        let outline = self.outline.as_ref().ok_or("no outline")?;
        let name = name_at(text, &self.highlighter, text.clamp(at)).ok_or("there is no name here")?;
        let found = if follow { outline.definitions(text, &name) } else { Vec::new() };
        let mut frame = Frame::new(request, 3);
        let itself = found.iter().any(|&i| outline.symbols()[i].start == name.start);
        if !found.is_empty() && !itself {
            frame.byte(0);
            frame.text(&text.slice(name));
            frame.number(found.len());
            for i in found {
                let s = &outline.symbols()[i];
                self.place(&mut frame, [s.start, s.end, s.line, s.depth], symbol_number(s.kind));
            }
            return Ok(frame);
        }
        let name = text.slice(name);
        let found = uses(text, &self.highlighter, &name);
        frame.byte(1);
        frame.text(&name);
        frame.number(found.len());
        for u in found {
            self.place(&mut frame, [u.start, u.end, u.line, 0], 255);
        }
        Ok(frame)
    }

    fn whole_outline(&mut self, request: usize) -> Frame {
        self.outline();
        let mut frame = Frame::new(request, 3);
        frame.byte(2);
        frame.text("");
        let symbols = self.outline.as_ref().map_or(&[][..], Outline::symbols);
        let shown = |kind| !matches!(kind, SymbolKind::Parameter | SymbolKind::Import);
        frame.number(symbols.iter().filter(|s| shown(s.kind)).count());
        for s in symbols.iter().filter(|s| shown(s.kind)) {
            self.place(&mut frame, [s.start, s.end, s.line, s.depth], symbol_number(s.kind));
        }
        frame
    }

    fn place(&self, frame: &mut Frame, numbers: [usize; 4], kind: u8) {
        numbers.into_iter().for_each(|n| frame.number(n));
        frame.byte(kind);
        let mut line = self.doc.text().line(numbers[2]);
        line.truncate(line.floor_char_boundary(400));
        frame.text(&line);
    }
}

fn token_number(kind: Kind) -> u8 {
    match kind {
        Kind::Comment => 0,
        Kind::String => 1,
        Kind::Escape => 2,
        Kind::Number => 3,
        Kind::Keyword => 4,
        Kind::Type => 5,
        Kind::Function => 6,
        Kind::Constant => 7,
        Kind::Name => 8,
        Kind::Property => 9,
        Kind::Annotation => 10,
        Kind::Directive => 11,
        Kind::Operator => 12,
        Kind::Punctuation => 13,
    }
}

fn symbol_number(kind: SymbolKind) -> u8 {
    match kind {
        SymbolKind::Module => 0,
        SymbolKind::Type => 1,
        SymbolKind::Function => 2,
        SymbolKind::Variable => 3,
        SymbolKind::Parameter => 4,
        SymbolKind::Member => 5,
        SymbolKind::Import => 6,
    }
}
