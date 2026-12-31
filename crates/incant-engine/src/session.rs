//! The open documents and what each request does to them.

#[cfg(test)]
mod fuzz;
mod laid_out;
mod typed;

use crate::blocks::blocks;
use crate::wire::{Fields, Frame};
use incant_core::brackets::{Pairing, Partner, bracket_at};
use incant_core::changes::{Change, ChangeKind, changed_words, changes};
use incant_core::complete::complete;
use incant_core::config::{LineBreak, MAX_FILES, Style, TooMuch};
use incant_core::document::{Document, LineEdit, LinesError, OpenError, SavePoint, Selection, Unit};
use incant_core::encoding::{Encoder, Encoding, UTF_8, by_content};
use incant_core::files::{Class, identify};
use incant_core::folds::{FoldKind, folds};
use incant_core::format::has_formatter;
use incant_core::lines::LineAction;
use incant_core::marks::Mark;
use incant_core::motion::{Motion, Pick};
use incant_core::navigation::{
    self, Outline, OutlineReader, Reference, ReferenceReader, Symbol, SymbolKind, has_types, name_at, name_to_ask, uses,
};
use incant_core::opening::{Opening, Reloading, text_of};
use incant_core::replace::{ReplaceError, Search};
use incant_core::search::Finding;
use incant_core::syntax::{
    COLORED, Highlighter, JUDGED, Kind, LONG_LINE, Language, Token, for_content, for_file, languages, open_name,
};
use incant_core::text::{Text, floor_char_boundary};
use laid_out::LaidOut;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;
use typed::{DAMAGED, Declared, MOVED, OTHER_VERSION, Question, Types, declared, write_found};

/// Every operation there is.
const OPERATIONS: [u8; 61] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 30, 31, 32,
    33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61,
    62,
];
/// Bytes of a row for a host that does not say which part of a line it wants, the most of any row, and after how many in
/// one reply each row has no more than the first.
const MAX_ROW: usize = 20_000;
const MAX_PART: usize = 1024 * 1024;
const MAX_TEXT: usize = 8 * 1024 * 1024;
const MAX_ROWS: usize = 2_000;
/// Bytes of long lines that are read for the colors of the rows in one reply, about 15 ms. Rows that need more are sent
/// again, so that other documents do not wait for them.
const FOR_ROWS: usize = 512 * 1024;
/// Places in one reply.
const MAX_PLACES: usize = 10_000;
/// The largest file that opens in one request, and the largest that opens in parts.
const MAX_FILE: usize = 256 * 1024 * 1024;
const MAX_LARGE: usize = 1024 * 1024 * 1024;
/// About as much of a file as one of the replies to `save in parts` holds.
const PART: usize = if cfg!(test) { 5000 } else { 1024 * 1024 };
/// What one paste may add over all cursors.
const MAX_PASTE: usize = 64 * 1024 * 1024;
/// The largest file whose declarations are read; that takes several times its size in memory.
const MAX_OUTLINE: usize = 32 * 1024 * 1024;
const BROKEN: &str = "the engine failed on this document; it can only be rescued or closed";
const OTHER_BROKEN: &str = "the engine failed on the other document; it can only be rescued or closed";
const CHANGED: &str = "the text changed";
const NO_NAME: &str = "there is no name here";
const REPLACED: &str = "a later request took its place";
const CLOSED: &str = "the document was closed";
/// What a host may want to tell apart, numbered from 1; every other error is a 0.
const REASONS: [&str; 4] = [BROKEN, CHANGED, REPLACED, CLOSED];
/// The reason that comes with a place in the text.
const LACKS: u8 = 5;
/// That of a file that is to be opened in parts, as its text would not be written in its encoding.
const NOT_UTF_8: u8 = 6;
/// The reason for the bytes of an index that this engine did not write, or that are damaged.
const NOT_OURS: u8 = 7;
/// The reason for a declaration that cannot be found again, as its file changed.
const LOST: u8 = 8;
/// The number of a save that is none, so that a rescued text never counts as saved.
const NO_SAVE: usize = u32::MAX as usize;
const NO_LINES: &str = "no such lines";
const TOO_LARGE: &str = "the document would grow too large";
const TOO_LARGE_FOR_THIS: &str = "the document is too large for this";
const TOO_LARGE_FILE: &str = "the file is too large";
const NO_PARTS: &str = "no parts are due for this document";
const TOO_LONG: &str = "the parts are longer than the file";
/// How much of a file is looked at to tell what it is.
const MAX_START: usize = 1024 * 1024;
const MAX_EXCERPT: usize = 400;
/// Lines that are read one after another rather than looked for.
const FAR: usize = 100;
/// Lines read between looking for the next request.
const SLICE: usize = 500;
/// Steps a search takes at once, about 10 ms: most are done by then and answered in their turn.
const FIRST_SEARCH: usize = 2_000_000;
/// Steps of a longer search between looking for the next request.
const SEARCH_SLICE: usize = 300_000;

struct Open {
    doc: Document,
    name: String,
    // Bytes that its text may have, which a host that opened it at once can also save at once.
    most: usize,
    highlighter: Highlighter,
    // A name for a file whose content says what it is.
    open_name: Option<&'static str>,
    // The text of a reload has another language than the one before, so that `undo` may bring that one back.
    changes_language: bool,
    first: usize,
    count: usize,
    // The part of each line that rows hold, and whether the host asked for it.
    columns: Columns,
    // The rows last sent held guessed colors.
    guessed: bool,
    // Most documents have no layout.
    laid_out: Option<Box<LaidOut>>,
    saves: Vec<SavePoint>,
    // The file as it is now, on its way.
    reload: Reload,
    // Requests that are answered once enough was read, the first one first.
    jobs: Vec<Job>,
    // Those that get no answer, and why.
    dropped: Vec<(usize, &'static str)>,
    broken: bool,
}

/// The part of a line that a row holds.
#[derive(Clone, Copy)]
struct Columns {
    first: usize,
    count: usize,
    // Replies end with where the parts start and how long the lines are.
    are_told: bool,
}

impl Columns {
    const START: Self = Self { first: 0, count: MAX_ROW, are_told: false };

    /// The last fields of a request for rows, which hosts may leave out.
    fn read(fields: &mut Fields) -> Result<Self, String> {
        if fields.is_empty() {
            return Ok(Self::START);
        }
        Ok(Self { first: fields.number()?, count: fields.number()?.min(MAX_PART), are_told: true })
    }
}

/// A request that needs the whole file read.
struct Job {
    request: usize,
    want: Want,
    reader: Option<OutlineReader>,
    typed: Option<Question>,
    /// Its place among what goes by the index, or 0 when it does not.
    turn: u64,
    references: Option<ReferenceReader>,
}

/// Where the places of a reply start, when the host says it. Such a reply says whether there are more behind them.
type From = Option<usize>;

impl Want {
    /// Whether it asks for something that the index knows.
    fn goes_by_types(&self) -> bool {
        matches!(self, Self::Follow(_, _, Some(_)) | Self::Uses(_, _, Some(_)))
    }
}

enum Want {
    Outline(From),
    /// With the number of the document in the index when it goes by type.
    Follow(usize, From, Option<u32>),
    /// With the declaration when it goes by type.
    Uses(usize, From, Option<Declared>),
    /// The position, and whether only declarations are wanted.
    References(usize, bool, From),
    Find(Box<Seek>),
    Bracket(Pairing),
}

/// A search on its way.
struct Seek {
    pattern: String,
    finding: Finding,
    // Whether the answer says if there are more matches than it holds.
    tells_more: bool,
}

impl Seek {
    fn new(pattern: &str, options: u8, length: usize) -> Result<Self, String> {
        let (search, tells_more) = (search(pattern, options), options & 8 != 0);
        // One more than fit shows that there are more.
        let limit = MAX_PLACES + usize::from(tells_more);
        let finding = if search.regex {
            Finding::pattern(pattern, search.match_case, search.whole_words, limit, length)
                .map_err(|e| refusal(ReplaceError::Pattern(e)))?
        } else {
            Finding::literal(pattern, search.match_case, search.whole_words, limit)
        };
        Ok(Self { pattern: pattern.to_owned(), finding, tells_more })
    }

    fn advance(&mut self, text: &Text, work: usize) -> Result<bool, String> {
        self.finding.advance(text, work).map_err(|e| refusal(e.into()))
    }

    fn answer(self, request: usize, text: &Text) -> Frame {
        let found = self.finding.finish();
        let mut frame = Frame::new(request, 3);
        frame.byte(3);
        frame.text(&self.pattern);
        let places = found.into_iter().map(|r| (r.start, r.end, text.line_of(r.start), 0, 254));
        write_places(&mut frame, text, places.collect(), self.tells_more.then_some(0));
        frame
    }
}

/// A file of which not all parts are there.
struct Coming {
    opening: Opening,
    name: String,
    // Bytes of the parts to come.
    left: usize,
}

/// The parts of a file that take the place of the text once all are there.
enum Reload {
    None,
    /// With the bytes of the parts to come.
    Coming(Box<Reloading>, usize),
    /// The document changed, which the next part is told.
    Ended,
}

/// A save whose parts are being sent.
struct Saving {
    request: usize,
    document: usize,
    save: usize,
    encoder: Encoder,
    // The piece of the text that the next part starts with.
    next: usize,
}

pub struct Session {
    documents: HashMap<usize, Open>,
    coming: HashMap<usize, Coming>,
    saving: Option<Saving>,
    types: Types,
    started: Instant,
}

impl Session {
    pub fn new() -> Self {
        Self {
            documents: HashMap::with_capacity(64),
            coming: HashMap::with_capacity(64),
            saving: None,
            types: Types::default(),
            started: Instant::now(),
        }
    }

    /// Answers one request, unless it needs more reading: then `read_on` gives the answer.
    pub fn answer(&mut self, frame: &[u8]) -> Result<Vec<Frame>, String> {
        let mut fields = Fields(frame);
        let (request, operation, number) = (fields.number()?, fields.byte()?, fields.number()?);
        let now = self.started.elapsed().as_millis() as u64;
        if matches!(operation, 56..=61) {
            return Ok(self.ask_types(request, |types| types.take(request, operation, number as u32, &mut fields)));
        }
        if operation == 20 {
            return Ok(self.scan(request, &mut fields).unwrap_or_else(|message| vec![error(request, &message)]));
        }
        let done = catch_unwind(AssertUnwindSafe(|| self.run(request, operation, number, &mut fields, now)));
        let done = done.unwrap_or_else(|_| {
            if let Some(open) = self.documents.get_mut(&number) {
                open.fail();
            }
            Err(BROKEN.to_owned())
        });
        let mut replies = Vec::new();
        match done {
            Ok(reply) => replies.extend(reply),
            Err(message) => replies.push(error(request, &message)),
        }
        if operation == 2
            && let Some(closed) = self.documents.remove(&number)
        {
            replies.extend(closed.jobs.iter().map(|job| error(job.request, CLOSED)));
            replies.extend(closed.dropped.iter().map(|&(request, why)| error(request, why)));
        }
        if let Some(open) = self.documents.get_mut(&number) {
            open.end_old_reload();
            let is_new = |job: &&mut Job| job.turn == 0 && job.want.goes_by_types();
            open.jobs.iter_mut().filter(is_new).for_each(|job| job.turn = self.types.turn());
            replies.extend(open.dropped.drain(..).map(|(request, why)| error(request, why)));
        }
        Ok(replies)
    }

    /// The uses of a name in a file that is not open, or those of a declaration.
    fn scan(&mut self, request: usize, fields: &mut Fields) -> Result<Vec<Frame>, String> {
        let (name, file, content, from) = (fields.text()?, fields.text()?, fields.bytes()?, from(fields)?);
        let encoding = given_encoding(fields)?;
        let Some(of) = declared(fields)? else {
            let found = catch_unwind(|| scan(request, name, file, (content, encoding), from));
            return found.unwrap_or_else(|_| Err(BROKEN.to_owned())).map(|frame| vec![frame]);
        };
        Ok(self.ask_types(request, |types| types.scan(request, file, (content, encoding), from.unwrap_or(0), of)))
    }

    fn ask_types(&mut self, request: usize, ask: impl FnOnce(&mut Types) -> Result<(), String>) -> Vec<Frame> {
        let types = &mut self.types;
        let mut replies = Vec::new();
        match catch_unwind(AssertUnwindSafe(|| ask(types))) {
            Ok(Ok(())) => {}
            Ok(Err(message)) => replies.push(error(request, &message)),
            Err(_) => replies.extend(self.types.fail()),
        }
        // What is all there is to do is done at once when it is short.
        if self.types.is_first() && !self.documents.values().any(|o| o.waits(u64::MAX)) {
            replies.extend(self.go_on_with_types(true));
        }
        while self.types.has_too_much() {
            replies.extend(self.go_on(true));
        }
        replies
    }

    fn go_on_with_types(&mut self, at_once: bool) -> Vec<Frame> {
        let types = &mut self.types;
        let done = catch_unwind(AssertUnwindSafe(|| types.step(at_once)));
        done.map_or_else(|_| self.types.fail(), |reply| reply.into_iter().collect())
    }

    /// The next part of a save. The host gets all of them before anything else, so the text stays as it is until then.
    pub fn next_part(&mut self) -> Option<Frame> {
        let mut saving = self.saving.take()?;
        let open = self.documents.get_mut(&saving.document)?;
        let mut bytes = Vec::with_capacity(PART + PART / 16);
        let written = AssertUnwindSafe(|| open.doc.write(&saving.encoder, saving.next, PART, &mut bytes));
        let next = match catch_unwind(written) {
            Ok(Ok(next)) => next,
            Ok(Err(_)) => return Some(error(saving.request, "the encoding lacks a character")),
            Err(_) => {
                open.fail();
                return Some(error(saving.request, BROKEN));
            }
        };
        let mut frame = Frame::new(saving.request, 19);
        frame.number(saving.save);
        frame.byte(u8::from(next.is_some()));
        frame.bytes(&bytes);
        if let Some(next) = next {
            saving.next = next;
            self.saving = Some(saving);
        }
        Some(frame)
    }

    /// Takes in a part of a file, and opens it once that was the last one.
    fn take_part(&mut self, request: usize, number: usize, mut coming: Coming, part: &[u8]) -> Result<Frame, String> {
        coming.left = coming.left.checked_sub(part.len()).ok_or(TOO_LONG)?;
        coming.opening.push(part, coming.left == 0).map_err(not_text)?;
        // Some texts take more bytes than their files.
        if coming.opening.len() > MAX_LARGE {
            return Err(TOO_LARGE_FILE.to_owned());
        }
        if coming.left > 0 {
            self.coming.insert(number, coming);
            return Ok(Frame::new(request, 5));
        }
        let doc = coming.opening.finish().map_err(not_text)?;
        let (encoding, has_mark) = (doc.encoding(), doc.has_byte_order_mark());
        let mut frame = self.start(request, 18, number, &coming.name, doc, MAX_LARGE);
        frame.text(encoding.name());
        frame.byte(u8::from(has_mark));
        Ok(frame)
    }

    fn find(&self, number: usize) -> Result<&Document, String> {
        match self.documents.get(&number) {
            None => Err("no such document".to_owned()),
            Some(open) if open.broken => Err(BROKEN.to_owned()),
            Some(open) => Ok(&open.doc),
        }
    }

    /// The document a request names beside its own one. Its failure is not that of the request's document, for which a
    /// host would take the reason that goes with [`BROKEN`].
    fn find_other(&self, number: usize) -> Result<&Document, String> {
        let broken = self.documents.get(&number).is_some_and(|open| open.broken);
        if broken { Err(OTHER_BROKEN.to_owned()) } else { self.find(number) }
    }

    /// Lines of another document for this one, and those they take the place of.
    fn taken(&self, number: usize, fields: &mut Fields) -> Result<(String, Range<usize>), String> {
        let doc = self.find(number)?;
        let other = fields.number()?;
        if other == number {
            return Err("a document takes no lines from itself".to_owned());
        }
        let (other, new, old) = (self.find_other(other)?, lines(fields)?, lines(fields)?);
        let (Some(added), Some(removed)) = (other.size_of(new.clone()), doc.size_of(old.clone())) else {
            return Err(NO_LINES.to_owned());
        };
        // Before they are copied. Their breaks may become a byte shorter each.
        if added.saturating_sub(new.len()) > removed.saturating_add(self.documents[&number].room()) {
            return Err(TOO_LARGE.to_owned());
        }
        Ok((other.lines(new).unwrap_or_default(), old))
    }

    /// What changed from another document to this one.
    fn compare(&self, request: usize, operation: u8, number: usize, fields: &mut Fields) -> Result<Frame, String> {
        let (new, old) = (self.find(number)?, self.find_other(fields.number()?)?);
        if new.text().len().max(old.text().len()) > MAX_FILE {
            return Err(TOO_LARGE_FOR_THIS.to_owned());
        }
        let marked = (old.has_byte_order_mark(), new.has_byte_order_mark());
        let (new, old) = (new.text(), old.text());
        if operation == 34 {
            let ignore_blanks = fields.byte()? & 1 != 0;
            let found = changes(old, new, ignore_blanks);
            let mut frame = Frame::new(request, 13);
            frame.number(found.len());
            for change in found {
                for value in [change.old.start, change.old.len(), change.new.start, change.new.len()] {
                    frame.number(value);
                }
                frame.byte(match change.kind {
                    ChangeKind::Text => 0,
                    ChangeKind::Blanks => 1,
                    ChangeKind::LineBreaks => 2,
                });
            }
            frame.byte(u8::from(marked.0) | u8::from(marked.1) << 1);
            return Ok(frame);
        }
        let change = Change { old: lines(fields)?, new: lines(fields)?, kind: ChangeKind::Text };
        let words = changed_words(old, new, &change, fields.byte()? & 1 != 0);
        let mut frame = Frame::new(request, 14);
        for side in [words.0, words.1] {
            frame.number(side.len());
            for range in side {
                frame.number(range.start);
                frame.number(range.end);
            }
        }
        Ok(frame)
    }

    /// The answer; nothing when it comes later.
    fn run(
        &mut self,
        request: usize,
        operation: u8,
        number: usize,
        fields: &mut Fields,
        now: u64,
    ) -> Result<Option<Frame>, String> {
        if matches!(operation, 18 | 25) {
            let open = self.documents.get_mut(&number).ok_or("no such document")?;
            return if operation == 18 { open.find(request, fields) } else { open.bracket(request, fields) };
        }
        if matches!(operation, 10..=12 | 62) {
            let open = self.documents.get_mut(&number).ok_or("no such document")?;
            let want = match operation {
                10 => Want::Follow(fields.number()?, from(fields)?, from(fields)?.map(|own| own as u32)),
                11 => Want::Uses(fields.number()?, from(fields)?, declared(fields)?),
                62 => Want::References(fields.number()?, fields.byte()? == 0, from(fields)?),
                _ => Want::Outline(from(fields)?),
            };
            return open.begin(request, want).map(|()| None);
        }
        self.answer_now(request, operation, number, fields, now).map(Some)
    }

    fn answer_now(
        &mut self,
        request: usize,
        operation: u8,
        number: usize,
        fields: &mut Fields,
        now: u64,
    ) -> Result<Frame, String> {
        if operation == 1 {
            let (name, content) = (fields.text()?, fields.bytes()?);
            self.has_free(number)?;
            let doc = read(content)?;
            return Ok(self.start(request, 1, number, name, doc, MAX_FILE));
        }
        if operation == 49 {
            let (name, encoding, length) = (fields.text()?, fields.text()?, fields.number()?);
            let part = fields.bytes()?;
            self.has_free(number)?;
            let encoding = chosen(encoding)?;
            if length > MAX_LARGE {
                return Err(TOO_LARGE_FILE.to_owned());
            }
            let coming = Coming { opening: Opening::new(encoding), name: name.to_owned(), left: length };
            return self.take_part(request, number, coming, part);
        }
        if operation == 50 && !self.documents.contains_key(&number) {
            // A file whose part is refused is not opened any more.
            let coming = self.coming.remove(&number).ok_or(NO_PARTS)?;
            let part = fields.bytes()?;
            return self.take_part(request, number, coming, part);
        }
        if operation == 2 && self.coming.remove(&number).is_some() {
            return Ok(Frame::new(request, 5));
        }
        if operation == 30 {
            return Ok(hello(request));
        }
        if operation == 48 {
            let (start, is_whole) = (fields.bytes()?, fields.byte()? != 0);
            let enough = start.len().min(MAX_START);
            return Ok(identity(request, &start[..enough], is_whole && enough == start.len()));
        }
        if operation == 53 {
            let mut frame = Frame::new(request, 22);
            write_encodings(&mut frame, Encoding::all());
            return Ok(frame);
        }
        if operation == 42 {
            return rewrite(request, fields);
        }
        if matches!(operation, 34 | 35) {
            return self.compare(request, operation, number, fields);
        }
        let (taken, replaced) = if operation == 43 { self.taken(number, fields)? } else { Default::default() };
        let open = self.documents.get_mut(&number).ok_or("no such document")?;
        if open.broken && !matches!(operation, 2 | 21 | 51) {
            return Err(BROKEN.to_owned());
        }
        // These take all of the text at once, and would hold up everything else for long.
        if open.doc.text().len() > MAX_FILE {
            if matches!(operation, 22 | 23 | 26 | 36 | 44) {
                return Err(TOO_LARGE_FOR_THIS.to_owned());
            }
            if matches!(operation, 17 | 19) && open.touched() > MAX_FILE {
                return Err("too much is selected for this".to_owned());
            }
        }
        match operation {
            2 => return Ok(Frame::new(request, 5)),
            3 => {
                let (first, count) = (fields.number()?, fields.number()?.min(MAX_ROWS));
                (open.first, open.count, open.columns) = (first, count, Columns::read(fields)?);
                open.view_laid_out();
            }
            4 => {
                let count = fields.number()?;
                let mut selections = Vec::new();
                for _ in 0..count {
                    selections.push(Selection { anchor: fields.number()?, head: fields.number()? });
                }
                let mut at_ends = Vec::new();
                let count = if fields.is_empty() { 0 } else { fields.number()? };
                for _ in 0..count {
                    let number = fields.number()?;
                    if number >= selections.len() {
                        return Err("no such selection".to_owned());
                    }
                    at_ends.push(number);
                }
                open.doc.select_at_row_ends(&selections, &at_ends);
            }
            5 => {
                let text = fields.text()?;
                if text.contains('\0') {
                    return Err("text cannot hold a zero byte".to_owned());
                }
                let edits = open.doc.insert_within(text, open.room(), now).ok_or(TOO_LARGE)?;
                open.follow_edits(edits);
            }
            6 => {
                let edits = open.doc.insert_line_break(open.room(), now).ok_or(TOO_LARGE)?;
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
                open.judge_reloaded();
            }
            9 => {
                let edits = open.doc.redo();
                open.follow_edits(edits);
                open.judge_reloaded();
            }
            21 => {
                return content(request, NO_SAVE, &open.doc, UTF_8);
            }
            13 => {
                let encoder = Encoder::new(open.doc.encoding());
                if let Err(at) = open.doc.check(&encoder) {
                    return Ok(lacks(request, &open.doc, open.doc.encoding(), at));
                }
                let frame = content(request, open.saves.len(), &open.doc, open.doc.encoding())?;
                open.saves.push(open.doc.save_point());
                return Ok(frame);
            }
            14 => {
                let point = *open.saves.get(fields.number()?).ok_or("no such save")?;
                open.doc.saved(point);
                return Ok(Frame::new(request, 5));
            }
            15 => {
                let (direction, unit) = (fields.byte()?, fields.byte()?);
                let (count, extend) = (fields.number()?, fields.byte()? != 0);
                let units = [Motion::Character, Motion::Word, Motion::LineEdge, Motion::Line, Motion::Document];
                let unit = *units.get(unit as usize).ok_or("no such unit")?;
                if direction > 1 {
                    return Err("no such direction".to_owned());
                }
                open.move_heads(direction == 1, unit, count, extend);
            }
            16 => {
                let (at, unit, add) = (fields.number()?, fields.byte()?, fields.byte()? != 0);
                let unit = match unit {
                    0 => Pick::Cursor,
                    1 => Pick::Word,
                    2 => Pick::Line,
                    4 => Pick::Document,
                    _ => return Err("no such unit".to_owned()),
                };
                let is_at_row_end = !fields.is_empty() && fields.byte()? != 0;
                open.doc.pick(at, unit, add, is_at_row_end);
            }
            17 => {
                let (whole, text) = open.doc.copied();
                let mut frame = Frame::new(request, 6);
                frame.byte(u8::from(whole));
                frame.text(&text);
                return Ok(frame);
            }
            19 => {
                let action = match fields.byte()? {
                    0 => LineAction::Indent,
                    1 => LineAction::Outdent,
                    2 => {
                        open.read_touched();
                        let edits = open.doc.toggle_comments(&open.highlighter, open.room(), now)?;
                        open.follow_edits(edits);
                        return Ok(open.rows(request, number));
                    }
                    3 => LineAction::MoveUp,
                    4 => LineAction::MoveDown,
                    5 => LineAction::Duplicate,
                    6 => LineAction::Delete,
                    _ => return Err("no such action".to_owned()),
                };
                let edits = open.doc.edit_touched_lines(action, open.room(), now).ok_or(TOO_LARGE)?;
                open.follow_edits(edits);
            }
            22 => {
                let edits = open.doc.format(open.highlighter.language().name, open.room(), now)?;
                open.follow_edits(edits);
            }
            23 => {
                let text = fields.text()?;
                if text.contains('\0') {
                    return Err("text cannot hold a zero byte".to_owned());
                }
                let edits = open.doc.replace_all(text, open.room(), now).ok_or(TOO_LARGE)?;
                open.follow_edits(edits);
            }
            24 => {
                let (first, count) = (fields.number()?, fields.number()?);
                let lines = first..first.saturating_add(count);
                // An older host ends the request here.
                let extras = !fields.is_empty() && fields.byte()? & 1 != 0;
                return blocks(request, open.doc.text(), open.highlighter.language(), lines, extras);
            }
            26 => {
                let found = folds(open.doc.text(), &open.highlighter);
                let mut frame = Frame::new(request, 9);
                frame.number(found.len());
                for fold in found {
                    frame.number(fold.first);
                    frame.number(fold.last);
                    frame.byte(match fold.kind {
                        FoldKind::Block => 0,
                        FoldKind::Comment => 1,
                        FoldKind::Imports => 2,
                        FoldKind::Section => 3,
                    });
                }
                return Ok(frame);
            }
            27 => {
                let text = fields.text()?;
                if text.contains('\0') {
                    return Err("text cannot hold a zero byte".to_owned());
                }
                open.read_to(open.doc.caret());
                let edits = open.doc.type_text(text, &open.highlighter, open.room(), now).ok_or(TOO_LARGE)?;
                open.follow_edits(edits);
            }
            28 => {
                let (pattern, options, with) = (fields.text()?, fields.byte()?, fields.text()?);
                let inside = match fields.byte()? {
                    0 => false,
                    1 => true,
                    _ => return Err("no such scope".to_owned()),
                };
                if with.contains('\0') {
                    return Err("text cannot hold a zero byte".to_owned());
                }
                let edits = open
                    .doc
                    .replace_matches(search(pattern, options), with, inside, open.room(), now)
                    .map_err(refusal)?;
                open.follow_edits(edits);
            }
            31 => {
                let (layer, count) = (fields.number()?, fields.number()?);
                let mut marks = Vec::new();
                for _ in 0..count {
                    let (start, end, id) = (fields.number()?, fields.number()?, fields.number()?);
                    marks.push(Mark {
                        start: start as u32,
                        end: end as u32,
                        id: id as u32,
                        layer: layer as u32,
                        changed: false,
                    });
                }
                if !open.doc.set_marks(layer as u32, &marks) {
                    return Err("the document has too many marks".to_owned());
                }
            }
            32 => {
                let layer = fields.number()? as u32;
                let mut frame = Frame::new(request, 11);
                write_marks(&mut frame, open.doc.marks().iter().filter(|m| m.layer == layer));
                return Ok(frame);
            }
            33 => {
                let mut parts = Vec::new();
                for _ in 0..fields.number()? {
                    parts.push((fields.number()?, fields.number()?));
                }
                return open.read(request, &parts, Columns::read(fields)?);
            }
            36 => {
                let content = fields.bytes()?;
                if content.len() > MAX_FILE {
                    return Err(TOO_LARGE_FILE.to_owned());
                }
                // Some texts take more bytes than their files.
                let edits = open.doc.reload_within(content, open.most, now).map_err(not_text)?;
                open.take_file(edits.ok_or(TOO_LARGE_FILE)?);
            }
            37 => match fields.byte()? {
                action @ (0 | 1) => open.doc.add_occurrence(action == 1),
                _ => return Err("no such action".to_owned()),
            },
            38 => {
                let (line, column) = (fields.number()?, fields.number()?);
                open.doc.go_to(line, column);
            }
            39 => return open.complete(request, fields.number()?),
            40 => {
                let text = fields.text()?;
                if text.contains('\0') {
                    return Err("text cannot hold a zero byte".to_owned());
                }
                open.read_to(open.doc.caret());
                let edits = open.doc.put_name(text, &open.highlighter, open.room(), now).ok_or(TOO_LARGE)?;
                open.follow_edits(edits);
            }
            41 => {
                let edits = PlaceChange::read(fields)?.make(&mut open.doc, &mut open.highlighter, open.most, now)?;
                open.follow_edits(edits);
            }
            43 => {
                let edits = open.doc.replace_lines(replaced, &taken, open.room(), now);
                let edits = edits.map_err(|error| match error {
                    LinesError::NotThere => NO_LINES,
                    LinesError::TooLarge => TOO_LARGE,
                })?;
                open.follow_edits(edits);
            }
            44 => {
                let options = fields.byte()?;
                let (blanks, end, room) = (options & 1 != 0, options & 2 != 0, open.room());
                let edits = open.doc.tidy(blanks, end, &mut open.highlighter, room, now).ok_or(TOO_LARGE)?;
                open.follow_edits(edits);
            }
            45 => {
                let style = read_style(fields)?;
                open.doc.configure(style);
                return Ok(style_frame(request, style));
            }
            51 => {
                let is_rescue = match fields.byte()? {
                    0 if open.broken => return Err(BROKEN.to_owned()),
                    what @ (0 | 1) => what == 1,
                    _ => return Err("no such way to save".to_owned()),
                };
                let encoder = Encoder::new(if is_rescue { UTF_8 } else { open.doc.encoding() });
                let mut save = NO_SAVE;
                if !is_rescue {
                    if let Err(at) = open.doc.check(&encoder) {
                        return Ok(lacks(request, &open.doc, open.doc.encoding(), at));
                    }
                    save = open.saves.len();
                    open.saves.push(open.doc.save_point());
                }
                self.saving = Some(Saving { request, document: number, save, encoder, next: 0 });
                return self.next_part().ok_or_else(|| BROKEN.to_owned());
            }
            52 => {
                let (name, has_mark) = (fields.text()?, fields.byte()? != 0);
                if !name.is_empty() {
                    let encoding = named(name)?;
                    if let Err(at) = open.doc.set_encoding(encoding, has_mark, now) {
                        return Ok(lacks(request, &open.doc, encoding, at));
                    }
                }
                let mut frame = Frame::new(request, 20);
                frame.text(open.doc.encoding().name());
                frame.byte(u8::from(open.doc.has_byte_order_mark()));
                frame.byte(u8::from(open.doc.is_modified()));
                return Ok(frame);
            }
            50 | 54 => {
                // One whose part is refused does not go on.
                let mut coming = std::mem::replace(&mut open.reload, Reload::None);
                if operation == 54 {
                    let length = fields.number()?;
                    if length > MAX_LARGE {
                        return Err(TOO_LARGE_FILE.to_owned());
                    }
                    coming = Reload::Coming(Box::new(open.doc.begin_reload()), length);
                }
                if !open.reload_part(coming, fields.bytes()?, now)? {
                    return Ok(Frame::new(request, 5));
                }
            }
            55 => {
                open.reload = Reload::None;
                return Ok(Frame::new(request, 5));
            }
            46 => open.lay_out(fields)?,
            47 => open.look(fields)?,
            // Tests see what a failure does.
            255 if std::env::var_os("INCANT_FAULT").is_some() => panic!("asked to fail"),
            _ => return Err("no such operation".to_owned()),
        }
        Ok(open.rows(request, number))
    }

    fn has_free(&self, number: usize) -> Result<(), String> {
        if self.documents.contains_key(&number) || self.coming.contains_key(&number) {
            return Err("this document number is in use".to_owned());
        }
        Ok(())
    }

    /// Adds a document. The reply of this kind says what it is.
    fn start(&mut self, request: usize, kind: u8, number: usize, name: &str, doc: Document, most: usize) -> Frame {
        let highlighter = Highlighter::new(language(name, doc.text()), doc.text());
        let mut frame = Frame::new(request, kind);
        frame.text(highlighter.language().name);
        frame.byte(u8::from(doc.line_break() == "\r\n"));
        let open = Open {
            doc,
            name: name.to_owned(),
            most,
            highlighter,
            open_name: open_name(name),
            changes_language: false,
            first: 0,
            count: 0,
            columns: Columns::START,
            guessed: false,
            laid_out: None,
            saves: Vec::new(),
            reload: Reload::None,
            jobs: Vec::new(),
            dropped: Vec::new(),
            broken: false,
        };
        self.documents.insert(number, open);
        frame
    }

    /// Reads on in one document: first to count a new layout, then where the rows on screen have guessed colors, then
    /// for the requests that wait. Colors go by all the text above them, so far down they take much longer than rows.
    /// Gives what can be sent now, and whether there is more to read.
    pub fn read_on(&mut self) -> (Vec<Frame>, bool) {
        // A document that failed while it was saved still has the requests that waited for it.
        if let Some(open) = self.documents.values_mut().find(|open| !open.dropped.is_empty()) {
            return (open.dropped.drain(..).map(|(request, why)| error(request, why)).collect(), true);
        }
        if let Some((&number, open)) = self.documents.iter_mut().find(|(_, o)| o.is_counting()) {
            let counted = catch_unwind(AssertUnwindSafe(|| open.count_part().then(|| open.rows(0, number))));
            let replies = counted.map(|rows| rows.into_iter().collect()).unwrap_or_else(|_| {
                open.fail();
                open.dropped.drain(..).map(|(request, why)| error(request, why)).collect()
            });
            return (replies, true);
        }
        let guessed = |o: &Open| !o.broken && o.guessed;
        if let Some((&number, open)) = self.documents.iter_mut().find(|(_, o)| guessed(o)) {
            let read = catch_unwind(AssertUnwindSafe(|| open.highlighter.advance(open.doc.text(), SLICE)));
            if read.is_err() {
                open.fail();
                return (open.dropped.drain(..).map(|(request, why)| error(request, why)).collect(), true);
            }
            let last = open.last_shown_line();
            let rows = open.highlighter.is_known(last).then(|| open.rows(0, number));
            // Those of many long lines take several rounds, and are sent once.
            return (rows.filter(|_| !open.guessed).into_iter().collect(), true);
        }
        let is_done = !self.types.is_busy() && self.documents.values().all(|open| open.jobs.is_empty());
        (if is_done { Vec::new() } else { self.go_on(false) }, !is_done)
    }

    /// Goes on with one of the requests that wait. What goes by the index does so in the order in which it came: a
    /// question waits for the files before it, and those behind it wait for the question. Others wait for no file.
    fn go_on(&mut self, at_once: bool) -> Vec<Frame> {
        let due = self.types.due();
        // Someone waits for a search, which is mostly shorter than what the others need, and that for a bracket is the
        // shortest.
        let rank = |o: &Open| match o.search().map(|at| &o.jobs[at].want) {
            Some(Want::Bracket(_)) => 0,
            Some(_) => 1,
            None => 2,
        };
        let first = |o: &Open| o.jobs.iter().map(|job| job.turn).find(|&turn| turn < due);
        let next = self.documents.iter().filter(|(_, o)| o.waits(due)).min_by_key(|(_, o)| (rank(o), first(o)));
        let Some(open) = next.map(|(&number, _)| number).and_then(|number| self.documents.get_mut(&number)) else {
            return self.go_on_with_types(at_once);
        };
        let types = &mut self.types;
        // All that waited before are answered, also the one that the step took out.
        let waiting: Vec<_> = open.jobs.iter().map(|job| job.request).collect();
        let done = catch_unwind(AssertUnwindSafe(|| open.step(types, due)));
        done.map(|reply| reply.into_iter().collect()).unwrap_or_else(|_| {
            open.fail();
            open.dropped.clear();
            let mut replies: Vec<_> = waiting.into_iter().map(|request| error(request, BROKEN)).collect();
            replies.extend(self.types.fail());
            replies
        })
    }
}

/// Reads what `.editorconfig` files say about a file.
fn read_style(fields: &mut Fields) -> Result<Style, String> {
    let mut files = Vec::new();
    for _ in 0..fields.number()? {
        let file = (fields.text()?, fields.bytes()?);
        // One more shows that there are too many.
        if files.len() <= MAX_FILES {
            files.push(file);
        }
    }
    Style::read(&files).map_err(|TooMuch| "the project's settings are too large".to_owned())
}

fn bracket_frame(request: usize, found: Option<(usize, Partner)>) -> Frame {
    let (what, at, partner) = match found {
        None => (0, 0, 0),
        Some((at, Partner::At(partner))) => (1, at, partner),
        Some((at, Partner::None)) => (2, at, 0),
        Some((at, Partner::Unknown)) => (3, at, 0),
    };
    let mut frame = Frame::new(request, 8);
    frame.byte(what);
    frame.number(at);
    frame.number(partner);
    frame
}

fn style_frame(request: usize, style: Style) -> Frame {
    let choice = |yes: Option<bool>| yes.map_or(0, |yes| if yes { 1 } else { 2 });
    let mut frame = Frame::new(request, 16);
    frame.byte(choice(style.tabs));
    frame.number(style.indent.unwrap_or(0));
    frame.number(style.tab_width.unwrap_or(0));
    frame.byte(match style.line_break {
        None => 0,
        Some(LineBreak::Lf) => 1,
        Some(LineBreak::CrLf) => 2,
        Some(LineBreak::Cr) => 3,
    });
    frame.byte(choice(style.trims));
    frame.byte(choice(style.ends));
    frame
}

/// The first line and the line count of a part of a text.
fn lines(fields: &mut Fields) -> Result<Range<usize>, String> {
    let (first, count) = (fields.number()?, fields.number()?);
    Ok(first..first.saturating_add(count))
}

fn error(request: usize, message: &str) -> Frame {
    let reason = match message {
        OTHER_VERSION | DAMAGED => NOT_OURS,
        MOVED => LOST,
        _ => REASONS.iter().position(|reason| *reason == message).map_or(0, |i| i as u8 + 1),
    };
    error_with(request, message, reason)
}

fn error_with(request: usize, message: &str, reason: u8) -> Frame {
    let mut frame = Frame::new(request, 0);
    frame.text(message);
    frame.byte(reason);
    frame
}

fn read(content: &[u8]) -> Result<Document, String> {
    if content.len() > MAX_FILE {
        return Err(TOO_LARGE_FILE.to_owned());
    }
    Document::open(content).map_err(not_text)
}

fn not_text(error: OpenError) -> String {
    match error {
        OpenError::NotUtf8(at) => format!("not UTF-8 text (byte {at})"),
        OpenError::Binary(at) => format!("not a text file (zero byte at {at})"),
        OpenError::NotIn(encoding, at) => format!("not {} text (byte {at})", encoding.name()),
        OpenError::NotExact(encoding) => format!("{} has other bytes for this text", encoding.name()),
        OpenError::NotText => "not a text file".to_owned(),
    }
}

fn named(encoding: &str) -> Result<Encoding, String> {
    Encoding::named(encoding).ok_or_else(|| "no such encoding".to_owned())
}

/// The encoding a host says a file is in; none when it leaves that to the engine.
fn chosen(encoding: &str) -> Result<Option<Encoding>, String> {
    if encoding.is_empty() { Ok(None) } else { named(encoding).map(Some) }
}

/// The same as a field that older hosts do not send.
fn given_encoding(fields: &mut Fields) -> Result<Option<Encoding>, String> {
    if fields.is_empty() { Ok(None) } else { chosen(fields.text()?) }
}

/// The error for a text with a character that the encoding does not have, and where that is.
fn lacks(request: usize, doc: &Document, encoding: Encoding, at: usize) -> Frame {
    let (line, start) = doc.text().line_at(at);
    let c = doc.text().slice(at..doc.text().clamp(at + 4)).chars().next().unwrap_or_default();
    let (name, code, line) = (encoding.name(), u32::from(c), line + 1);
    let message = format!("{name} has no character U+{code:04X} (line {line}, byte {})", at - start);
    let mut frame = error_with(request, &message, LACKS);
    frame.number(at);
    frame
}

/// The language of a document by its name and the start of its text.
fn language(name: &str, text: &Text) -> &'static Language {
    for_content(name, text.slice(0..text.clamp(JUDGED)).as_bytes())
}

/// What this engine can do, so that a host can work with older and newer ones.
fn hello(request: usize) -> Frame {
    let mut frame = Frame::new(request, 10);
    frame.text(env!("CARGO_PKG_VERSION"));
    frame.number(OPERATIONS.len());
    OPERATIONS.iter().for_each(|&operation| frame.byte(operation));
    // PHP with its tags and without is one to a host, and so is TypeScript with elements and without.
    let is_first = |&(i, language): &(usize, &Language)| languages()[..i].iter().all(|l| l.name != language.name);
    let languages: Vec<_> = languages().iter().enumerate().filter(is_first).map(|(_, language)| language).collect();
    frame.number(languages.len());
    for language in languages {
        let has_comments = !language.line_comments.is_empty() || language.block_comment.is_some();
        frame.text(language.name);
        frame.byte(
            u8::from(has_formatter(language.name)) | u8::from(has_comments) << 1 | u8::from(has_types(language)) << 2,
        );
    }
    frame
}

/// What a file is by its first bytes.
fn identity(request: usize, start: &[u8], is_whole: bool) -> Frame {
    let found = identify(start, is_whole);
    let mut frame = Frame::new(request, 21);
    frame.byte(match found.class {
        Class::Text => 0,
        Class::Picture => 1,
        Class::Pdf => 2,
        Class::Sound => 3,
        Class::Video => 4,
        Class::Archive => 5,
        Class::Font => 6,
        Class::Office => 7,
        Class::Binary => 8,
    });
    frame.text(found.media);
    frame.number(found.size.0 as usize);
    frame.number(found.size.1 as usize);
    write_encodings(&mut frame, found.encodings.into_iter());
    frame
}

fn write_encodings(frame: &mut Frame, encodings: impl Iterator<Item = Encoding>) {
    let encodings: Vec<_> = encodings.collect();
    frame.number(encodings.len());
    encodings.iter().for_each(|encoding| frame.text(encoding.name()));
}

/// Writes what every reply with rows starts with.
fn write_state(frame: &mut Frame, doc: &Document, number: usize) {
    frame.number(number);
    frame.number(doc.text().line_count());
    frame.byte(u8::from(doc.is_modified()));
    frame.number(doc.selections().len());
    for s in doc.selections() {
        frame.number(s.anchor);
        frame.number(s.head);
    }
}

fn write_marks<'a>(frame: &mut Frame, marks: impl Iterator<Item = &'a Mark>) {
    let marks: Vec<_> = marks.collect();
    frame.number(marks.len());
    for mark in marks {
        [mark.layer, mark.start, mark.end, mark.id].iter().for_each(|&value| frame.number(value as usize));
        frame.byte(u8::from(mark.changed));
    }
}

/// The last field of a request for places, which hosts may leave out.
fn from(fields: &mut Fields) -> Result<From, String> {
    if fields.is_empty() { Ok(None) } else { fields.number().map(Some) }
}

/// The uses of `name` in a file that is not open. A use that declares the name has the kind of what it declares.
fn scan(request: usize, name: &str, file: &str, content: Content, from: From) -> Result<Frame, String> {
    let mut frame = Frame::new(request, 3);
    frame.byte(1);
    frame.text(name);
    if content.0.len() > MAX_FILE {
        return Err(TOO_LARGE_FILE.to_owned());
    }
    let text = &readable(file, content, &[name])?[..];
    let language = for_content(file, text.as_bytes());
    // One more than fits shows that there are more.
    let mut found = navigation::scan(text, language, name, from.unwrap_or(0), MAX_PLACES + 1);
    let more = found.len() > MAX_PLACES;
    found.truncate(MAX_PLACES);
    frame.number(found.len());
    for place in found {
        write_found(&mut frame, text, &place);
    }
    if from.is_some() {
        frame.byte(u8::from(more));
    }
    Ok(frame)
}

/// The bytes of a file and the encoding that the host says they are in, if it does.
type Content<'a> = (&'a [u8], Option<Encoding>);

/// The text of a file that is not open, as [`text_of`] reads it.
fn readable<'a>(file: &str, content: Content<'a>, names: &[impl AsRef<str>]) -> Result<Cow<'a, str>, String> {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    text_of(file, content.0, content.1, &names, MAX_FILE)
        .map_err(|error| error.map_or_else(|| TOO_LARGE_FILE.to_owned(), not_text))
}

/// Texts to put in place of another one, at places given by their starts.
struct PlaceChange<'a> {
    old: &'a str,
    new: &'a str,
    starts: Vec<usize>,
}

impl<'a> PlaceChange<'a> {
    fn read(fields: &mut Fields<'a>) -> Result<Self, String> {
        let (old, new) = (fields.text()?, fields.text()?);
        let mut starts = Vec::new();
        for _ in 0..fields.number()? {
            starts.push(fields.number()?);
        }
        Ok(Self { old, new, starts })
    }

    /// Takes the places that `uses` and `scan` give.
    fn make(
        self,
        doc: &mut Document,
        colors: &mut Highlighter,
        most: usize,
        now: u64,
    ) -> Result<Vec<LineEdit>, String> {
        if self.new.contains('\0') {
            return Err("text cannot hold a zero byte".to_owned());
        }
        let any_case = |text: &Text, at: usize| {
            navigation::may_ignore_case(colors.language()) && {
                read_to_line(colors, text, text.line_of(at));
                navigation::is_same_at(text, colors, at, self.old)
            }
        };
        doc.change_places(self.old, self.new, self.starts, any_case, room(doc, most), now).map_err(refusal)
    }
}

/// Reads as far as it takes to know how a line starts.
fn read_to_line(colors: &mut Highlighter, text: &Text, line: usize) {
    while !colors.is_known(line) {
        colors.advance(text, SLICE);
    }
}

/// The most one change may add to a document.
fn room(doc: &Document, most: usize) -> usize {
    let mark = if doc.has_byte_order_mark() { '\u{FEFF}'.len_utf8() } else { 0 };
    most.saturating_sub(doc.text().len() + mark).min(MAX_PASTE)
}

/// Changes places in a file that is not open, and gives all of it.
fn rewrite(request: usize, fields: &mut Fields) -> Result<Frame, String> {
    let change = PlaceChange::read(fields)?;
    let bytes = fields.bytes()?;
    if bytes.len() > MAX_FILE {
        return Err(TOO_LARGE_FILE.to_owned());
    }
    let mut doc = match Document::open(bytes) {
        Err(error @ OpenError::NotUtf8(_)) => return Ok(error_with(request, &not_text(error), NOT_UTF_8)),
        doc => doc.map_err(not_text)?,
    };
    let file = if fields.is_empty() { "" } else { fields.text()? };
    let language = if file.is_empty() { for_file("") } else { language(file, doc.text()) };
    let mut colors = Highlighter::new(language, doc.text());
    change.make(&mut doc, &mut colors, MAX_FILE, 0)?;
    // ASCII is the same in the encoding that the file names, but what is written now is not.
    if bytes.is_ascii()
        && let Some((encoding, _)) = by_content(bytes, true).filter(|(encoding, _)| encoding.is_older())
        && !doc.text().chunks().all(str::is_ascii)
    {
        let message = format!("the file says that it is in {}: it has to be opened in parts", encoding.name());
        return Ok(error_with(request, &message, NOT_UTF_8));
    }
    content(request, 0, &doc, UTF_8)
}

/// All of a document as its file holds it in an encoding that has all of its characters.
fn content(request: usize, save: usize, doc: &Document, encoding: Encoding) -> Result<Frame, String> {
    let mut frame = Frame::new(request, 4);
    frame.number(save);
    let too_large = "the file has to be saved in parts";
    if encoding == UTF_8 {
        let length = doc.file_pieces().map(str::len).sum::<usize>();
        if length > MAX_FILE + '\u{FEFF}'.len_utf8() {
            return Err(too_large.to_owned());
        }
        frame.pieces(length, doc.file_pieces());
        return Ok(frame);
    }
    let mut bytes = Vec::new();
    let next = doc.write(&Encoder::new(encoding), 0, MAX_FILE, &mut bytes);
    if next != Ok(None) || bytes.len() > MAX_FILE {
        return Err(too_large.to_owned());
    }
    frame.bytes(&bytes);
    Ok(frame)
}

impl Open {
    /// The bytes that are selected, and those of the lines with a plain cursor.
    fn touched(&self) -> usize {
        let (text, mut last) = (self.doc.text(), None);
        let sizes = self.doc.selections().iter().map(|selection| {
            let line = selection.is_empty().then(|| text.line_of(selection.head));
            match line {
                None => selection.range().len(),
                Some(_) if line == last => 0,
                Some(own) => {
                    last = line;
                    text.line_end(own) - text.line_start(own)
                }
            }
        });
        sizes.sum()
    }

    /// The most one change may add.
    fn room(&self) -> usize {
        room(&self.doc, self.most)
    }

    /// Takes in a part of the file as it is now, and says whether that was the last one. Then the file takes the place
    /// of the text.
    fn reload_part(&mut self, coming: Reload, part: &[u8], now: u64) -> Result<bool, String> {
        let (mut coming, left) = match coming {
            Reload::Coming(coming, left) => (coming, left),
            Reload::Ended => return Err(CHANGED.to_owned()),
            Reload::None => return Err(NO_PARTS.to_owned()),
        };
        let left = left.checked_sub(part.len()).ok_or(TOO_LONG)?;
        self.doc.reload_part(&mut coming, part, left == 0).map_err(not_text)?;
        // Some texts take more bytes than their files.
        if coming.len() > MAX_LARGE {
            return Err(TOO_LARGE_FILE.to_owned());
        }
        if left > 0 {
            self.reload = Reload::Coming(coming, left);
            return Ok(false);
        }
        let edits = self.doc.finish_reload(*coming, MAX_LARGE, now).map_err(not_text)?;
        let edits = edits.ok_or(TOO_LARGE_FILE)?;
        // The host has shown that it knows how to handle a file in parts.
        self.most = MAX_LARGE;
        self.take_file(edits);
        Ok(true)
    }

    /// Follows a file that took the place of the text, however it came.
    fn take_file(&mut self, edits: Vec<LineEdit>) {
        self.follow_edits(edits);
        self.judge_again();
    }

    /// Lets go of a reload that began with another text.
    fn end_old_reload(&mut self) {
        if let Reload::Coming(coming, _) = &self.reload
            && !self.doc.is_as_before(coming)
        {
            self.reload = Reload::Ended;
        }
    }

    fn can_outline(&self) -> Result<(), String> {
        let small = self.doc.text().len() <= MAX_OUTLINE;
        small.then_some(()).ok_or_else(|| "the file is too large to look for declarations".to_owned())
    }

    fn follow_edits(&mut self, edits: Vec<LineEdit>) {
        if edits.is_empty() {
            return;
        }
        self.highlighter.edited(&edits);
        self.lay_out_edits(&edits);
        self.drop_jobs(CHANGED);
    }

    /// What only its content says of a file may have changed with the whole of its text.
    fn judge_again(&mut self) {
        let Some(name) = self.open_name else { return };
        let now = language(name, self.doc.text());
        if !std::ptr::eq(now, self.highlighter.language()) {
            self.highlighter = Highlighter::new(now, self.doc.text());
            self.changes_language = true;
            self.drop_jobs(CHANGED);
        }
    }

    fn judge_reloaded(&mut self) {
        if self.changes_language {
            self.judge_again();
        }
    }

    /// The line of the last row that replies hold.
    fn last_shown_line(&self) -> usize {
        let end = (self.first + self.count).min(self.doc.text().line_count());
        self.last_laid_out_line().unwrap_or(end.saturating_sub(1))
    }

    fn rows(&mut self, request: usize, number: usize) -> Frame {
        if let Some(rows) = self.laid_out_rows(request, number) {
            return rows;
        }
        let text = self.doc.text();
        let end = (self.first + self.count).min(text.line_count());
        if end > 0 && !self.highlighter.is_known(end - 1) {
            // Usually enough to know them all, so that they are sent and drawn once.
            self.highlighter.advance(text, SLICE);
        }
        let mut frame = Frame::new(request, 2);
        write_state(&mut frame, &self.doc, number);
        let caret = self.doc.caret();
        let line = text.line_of(caret);
        frame.number(line);
        frame.number(caret - text.line_start(line));
        let mut written = Written::new(FOR_ROWS);
        self.write_rows(&mut frame, self.first, self.count, self.columns, &mut written);
        self.guessed = written.guessed;
        if self.columns.are_told || !self.doc.marks().is_empty() {
            write_marks(&mut frame, self.marks_in(self.first, self.count));
        }
        if self.columns.are_told {
            written.write_columns(&mut frame);
        }
        frame
    }

    /// The rows of some parts of the text, with the marks in each.
    fn read(&mut self, request: usize, parts: &[(usize, usize)], columns: Columns) -> Result<Frame, String> {
        if parts.iter().fold(0usize, |all, part| all.saturating_add(part.1.max(1))) > MAX_ROWS {
            return Err("too many lines at once".to_owned());
        }
        let count = self.doc.text().line_count();
        let last = parts.iter().map(|part| part.0.saturating_add(part.1).min(count)).max().unwrap_or(0);
        while last > 0 && !self.highlighter.is_known(last - 1) {
            self.highlighter.advance(self.doc.text(), SLICE);
        }
        let mut frame = Frame::new(request, 12);
        frame.number(count);
        frame.number(parts.len());
        let mut written = Written::new(usize::MAX);
        for &(first, lines) in parts {
            self.write_rows(&mut frame, first, lines, columns, &mut written);
            write_marks(&mut frame, self.marks_in(first, lines));
        }
        if columns.are_told {
            written.write_columns(&mut frame);
        }
        Ok(frame)
    }

    /// Writes the first line and the rows from there.
    fn write_rows(&mut self, frame: &mut Frame, first: usize, count: usize, columns: Columns, written: &mut Written) {
        let text = self.doc.text();
        let first = first.min(text.line_count() - 1);
        let last = first.saturating_add(count).min(text.line_count());
        frame.number(first);
        frame.number(last - first);
        let (mut line, mut tokens) = (String::new(), Vec::new());
        let (mut lines, mut reads_on) = (text.lines_from(first), true);
        for at in first..last {
            let most = if written.text < MAX_TEXT { columns.count } else { columns.count.min(MAX_ROW) };
            let end = columns.first.saturating_add(most);
            let start = lines.offset();
            lines.next_start(&mut line, COLORED);
            let length = if line.len() > COLORED { text.line_end(at) - start } else { line.len() };
            line.truncate(floor_char_boundary(&line, COLORED));
            let place = |at: usize| {
                if at <= line.len() {
                    floor_char_boundary(&line, at)
                } else {
                    text.clamp(start + at.min(length)) - start
                }
            };
            // Nearly every row is one like that.
            let is_whole = columns.first == 0 && line.len() <= most.min(LONG_LINE);
            let row = if is_whole { 0..line.len() } else { place(columns.first)..place(end) };
            let mut known = self.highlighter.is_known(at);
            if !known && reads_on {
                reads_on = self.highlighter.finish_line(text, at, &mut written.left);
                known = self.highlighter.is_known(at);
            }
            if is_whole {
                self.highlighter.colors(at, &line, &mut tokens);
            } else {
                known = self.highlighter.read_in(at, &line, row.clone(), &mut written.left, &mut tokens);
            }
            written.guessed |= !known;
            written.text += row.len();
            if columns.are_told {
                written.columns.push((row.start, length));
            }
            frame.number(start + row.start);
            match line.get(row.clone()) {
                Some(held) => frame.text(held),
                None => frame.text(&text.slice(start + row.start..start + row.end)),
            }
            frame.byte(u8::from(known) | u8::from(row.end < length) << 1);
            write_tokens(frame, &tokens, &row);
        }
    }

    /// The marks that touch a row.
    fn marks_in(&self, first: usize, count: usize) -> impl Iterator<Item = &Mark> {
        let text = self.doc.text();
        let first = first.min(text.line_count() - 1);
        let last = first.saturating_add(count).min(text.line_count());
        let (start, end) = (text.line_start(first), text.line_end(last.saturating_sub(1).max(first)));
        let shown = last > first;
        self.doc.marks().iter().filter(move |m| shown && m.start as usize <= end && m.end as usize >= start)
    }

    fn drop_jobs(&mut self, why: &'static str) {
        self.dropped.extend(self.jobs.drain(..).map(|job| (job.request, why)));
    }

    fn fail(&mut self) {
        self.broken = true;
        self.laid_out = None;
        self.reload = Reload::None;
        self.drop_jobs(BROKEN);
    }

    /// Takes a request that is answered once the file was read, in place of an earlier one of its kind.
    fn begin(&mut self, request: usize, want: Want) -> Result<(), String> {
        if self.broken {
            return Err(BROKEN.to_owned());
        }
        if !matches!(want, Want::Uses(..)) {
            self.can_outline()?;
        }
        self.replace_job(&want);
        self.jobs.push(Job { request, want, reader: None, typed: None, turn: 0, references: None });
        Ok(())
    }

    /// Ends an earlier request of the kind of this one.
    fn replace_job(&mut self, want: &Want) {
        let same = |job: &Job| std::mem::discriminant(&job.want) == std::mem::discriminant(want);
        if let Some(at) = self.jobs.iter().position(same) {
            self.dropped.push((self.jobs.remove(at).request, REPLACED));
        }
    }

    /// Searches for as long as nobody notices, and leaves the rest to `step`.
    fn find(&mut self, request: usize, fields: &mut Fields) -> Result<Option<Frame>, String> {
        if self.broken {
            return Err(BROKEN.to_owned());
        }
        let (pattern, options) = (fields.text()?, fields.byte()?);
        let mut seek = Seek::new(pattern, options, self.doc.text().len())?;
        let done = seek.advance(self.doc.text(), FIRST_SEARCH)?;
        let want = Want::Find(Box::new(seek));
        self.replace_job(&want);
        match want {
            Want::Find(seek) if done => Ok(Some(seek.answer(request, self.doc.text()))),
            want => {
                self.jobs.push(Job { request, want, reader: None, typed: None, turn: 0, references: None });
                Ok(None)
            }
        }
    }

    /// Whether a request waits that comes before what is due for the index.
    fn waits(&self, due: u64) -> bool {
        self.jobs.iter().any(|job| job.turn < due)
    }

    /// The search to go on with: for a bracket, which is short, else for a pattern.
    fn search(&self) -> Option<usize> {
        let of = |is: fn(&Want) -> bool| self.jobs.iter().position(|job| is(&job.want));
        of(|want| matches!(want, Want::Bracket(_))).or_else(|| of(|want| matches!(want, Want::Find(_))))
    }

    /// Reads a slice for the first request that waits and is not behind what is due for the index, and answers it when
    /// that was the last one.
    fn step(&mut self, types: &mut Types, due: u64) -> Option<Frame> {
        let text = self.doc.text();
        if let Some(at) = self.search() {
            let request = self.jobs[at].request;
            let mut frame = None;
            let done = match &mut self.jobs[at].want {
                Want::Find(seek) => seek.advance(text, SEARCH_SLICE),
                Want::Bracket(pairing) => {
                    let found = pairing.advance(text, &mut self.highlighter);
                    frame = found.map(|found| bracket_frame(request, found));
                    Ok(frame.is_some())
                }
                _ => return None,
            };
            if done == Ok(false) {
                return None;
            }
            let want = self.jobs.remove(at).want;
            if let (Want::Find(seek), Ok(_)) = (want, &done) {
                frame = Some(seek.answer(request, text));
            }
            return frame.or_else(|| done.err().map(|message| error(request, &message)));
        }
        if !self.highlighter.advance(text, SLICE) {
            return None;
        }
        let next = self.jobs.iter().position(|job| job.turn < due)?;
        let job = &mut self.jobs[next];
        if job.typed.is_none() {
            let (name, colors) = (&self.name, &self.highlighter);
            job.typed = match job.want {
                Want::Follow(_, _, Some(own)) if types.answers(colors.language()) => {
                    Question::follow(own, name, colors, text)
                }
                Want::Uses(_, _, Some(of)) => Some(Question::uses(of, name, colors, text)),
                _ => None,
            };
        }
        if let (Some(question), Want::Follow(at, from, _) | Want::Uses(at, from, _)) = (&mut job.typed, &job.want) {
            let done = question.step(types, job.request, (*at, *from), text, &self.highlighter)?;
            let job = self.jobs.remove(next);
            return Some(done.unwrap_or_else(|message| error(job.request, &message)));
        }
        if let Want::References(..) = job.want {
            let reader = job.references.get_or_insert_with(|| ReferenceReader::new(&self.highlighter));
            if !reader.advance(text, &self.highlighter, SLICE) {
                return None;
            }
        } else if !matches!(job.want, Want::Uses(..)) {
            let reader = job.reader.get_or_insert_with(|| OutlineReader::new(text, &self.highlighter));
            if !reader.advance(text, &self.highlighter, SLICE) {
                return None;
            }
        }
        let job = self.jobs.remove(next);
        // It is not kept: it takes more memory than the text.
        let outline = job.reader.map(OutlineReader::finish);
        let reply = match job.want {
            Want::Outline(from) => Ok(self.whole_outline(job.request, from, outline.as_ref())),
            Want::Follow(at, from, _) | Want::Uses(at, from, _) => self.places(job.request, at, from, outline.as_ref()),
            Want::References(at, declares, from) => {
                self.references(job.request, at, declares, from, job.references.as_ref())
            }
            // Answered above.
            Want::Find(_) | Want::Bracket(_) => return None,
        };
        Some(reply.unwrap_or_else(|message| error(job.request, &message)))
    }

    fn places(&self, request: usize, at: usize, from: From, outline: Option<&Outline>) -> Result<Frame, String> {
        let text = self.doc.text();
        if at > text.len() {
            return Err("no such position".to_owned());
        }
        let name = name_at(text, &self.highlighter, text.clamp(at)).ok_or(NO_NAME)?;
        let mut found = Vec::new();
        if let Some(outline) = outline {
            found.extend(
                outline.definitions(text, &self.highlighter, &name).into_iter().map(|i| outline.symbols()[i].clone()),
            );
        }
        let mut frame = Frame::new(request, 3);
        let itself = found.iter().any(|s| s.start == name.start);
        if !found.is_empty() && !itself {
            frame.byte(0);
            frame.text(&text.slice(name));
            self.write_places(&mut frame, found.iter().map(symbol_place).collect(), from);
            return Ok(frame);
        }
        let found = uses(text, &self.highlighter, &name_to_ask(text, &self.highlighter, name.clone()));
        frame.byte(1);
        frame.text(&text.slice(name));
        self.write_places(&mut frame, found.into_iter().map(|u| (u.start, u.end, u.line, 0, 255)).collect(), from);
        Ok(frame)
    }

    /// The declarations of a name in the value of an attribute, or all places that name the same.
    fn references(
        &self,
        request: usize,
        at: usize,
        declares: bool,
        from: From,
        reader: Option<&ReferenceReader>,
    ) -> Result<Frame, String> {
        let text = self.doc.text();
        if at > text.len() {
            return Err("no such position".to_owned());
        }
        let at = text.clamp(at);
        let reader = reader.ok_or(NO_NAME)?;
        let found = reader.find(text, at, !declares).ok_or(NO_NAME)?;
        let mut frame = Frame::new(request, 3);
        frame.byte(u8::from(!declares));
        frame.text(&text.slice(reader.name_at(at).ok_or(NO_NAME)?));
        // Finding the line of each takes time, so only as many as a reply holds, and one that says there are more.
        let wanted = found.iter().filter(|place| place.start >= from.unwrap_or(0)).take(MAX_PLACES + 1);
        let place = |r: &Reference| (r.start, r.end, text.line_of(r.start), 0, r.declares.map_or(255, symbol_number));
        self.write_places(&mut frame, wanted.map(place).collect(), from);
        Ok(frame)
    }

    /// Reads a slice more when the colors at `at` are still a guess, or all of a long line.
    fn read_to(&mut self, at: usize) {
        let text = self.doc.text();
        let line = text.line_of(at);
        if !self.highlighter.is_known(line) {
            self.highlighter.advance(text, SLICE);
        }
        self.highlighter.finish_line(text, line, &mut COLORED.clone());
    }

    /// Reads up to the last selection where the comment to toggle depends on what is open there.
    fn read_touched(&mut self) {
        let language = self.highlighter.language();
        if language.line_comments.is_empty() && language.block_comment.is_some() {
            let last = self.doc.selections().iter().map(|s| s.range().end).max().unwrap_or(0);
            let last = self.doc.text().line_of(last);
            read_to_line(&mut self.highlighter, self.doc.text(), last);
        }
    }

    /// Looks nearby, and leaves the rest to `step` when the host wants the partner `far` away too.
    fn bracket(&mut self, request: usize, fields: &mut Fields) -> Result<Option<Frame>, String> {
        if self.broken {
            return Err(BROKEN.to_owned());
        }
        let at = fields.number()?;
        // An older host ends the request here.
        let far = !fields.is_empty() && fields.byte()? & 1 != 0;
        if at > self.doc.text().len() {
            return Err("no such position".to_owned());
        }
        self.read_to(at);
        let found = bracket_at(self.doc.text(), &self.highlighter, at);
        let want = Want::Bracket(Pairing::new(at));
        self.replace_job(&want);
        if far && matches!(found, Some((_, Partner::Unknown))) {
            self.jobs.push(Job { request, want, reader: None, typed: None, turn: 0, references: None });
            return Ok(None);
        }
        Ok(Some(bracket_frame(request, found)))
    }

    fn complete(&mut self, request: usize, at: usize) -> Result<Frame, String> {
        if at > self.doc.text().len() {
            return Err("no such position".to_owned());
        }
        self.read_to(at);
        let found = complete(self.doc.text(), &self.highlighter, at);
        let mut frame = Frame::new(request, 15);
        frame.number(found.part.start);
        frame.number(found.part.end);
        frame.number(found.names.len());
        for (name, kind) in &found.names {
            frame.text(name);
            frame.byte(token_number(*kind));
        }
        Ok(frame)
    }

    fn whole_outline(&self, request: usize, from: From, outline: Option<&Outline>) -> Frame {
        let mut frame = Frame::new(request, 3);
        frame.byte(2);
        frame.text("");
        let symbols = outline.map_or(&[][..], Outline::symbols);
        let shown = |kind| !matches!(kind, SymbolKind::Parameter | SymbolKind::Import);
        self.write_places(&mut frame, symbols.iter().filter(|s| shown(s.kind)).map(symbol_place).collect(), from);
        frame
    }

    fn write_places(&self, frame: &mut Frame, places: Vec<Place>, from: From) {
        write_places(frame, self.doc.text(), places, from);
    }
}

/// What some rows needed, and what is told of them after the last one.
struct Written {
    // Bytes of long lines that may still be read for their colors.
    left: usize,
    text: usize,
    guessed: bool,
    // Where the text of each row starts in its line, and how long that is.
    columns: Vec<(usize, usize)>,
}

impl Written {
    fn new(left: usize) -> Self {
        Self { left, text: 0, guessed: false, columns: Vec::new() }
    }

    fn write_columns(&self, frame: &mut Frame) {
        frame.number(self.columns.len());
        for &(first, length) in &self.columns {
            frame.number(first);
            frame.number(length);
        }
    }
}

/// Writes the tokens of a line that touch a row, cut to that.
fn write_tokens(frame: &mut Frame, tokens: &[Token], row: &Range<usize>) {
    frame.number(tokens.len());
    let (first, end) = (row.start as u32, row.end as u32);
    for token in tokens {
        frame.token(token.start.max(first) - first, token.end.min(end) - first, token_number(token.kind));
    }
}

/// Writes places in the order of their lines, each with the start of its line.
fn write_places(frame: &mut Frame, text: &Text, mut places: Vec<Place>, from: From) {
    places.retain(|place| place.0 >= from.unwrap_or(0));
    let more = places.len() > MAX_PLACES;
    places.truncate(MAX_PLACES);
    frame.number(places.len());
    let (mut lines, mut next, mut line) = (text.lines_from(0), 0, String::new());
    for (start, end, number, depth, kind) in places {
        if number >= next + FAR || number + 1 < next {
            lines = text.lines_from(number);
            next = number;
        }
        while next <= number {
            lines.next_start(&mut line, MAX_ROW);
            next += 1;
        }
        [start, end, number, depth].into_iter().for_each(|n| frame.number(n));
        frame.byte(kind);
        frame.text(&line[..floor_char_boundary(&line, MAX_EXCERPT)]);
    }
    if from.is_some() {
        frame.byte(u8::from(more));
    }
}

fn search(pattern: &str, options: u8) -> Search<'_> {
    Search { pattern, match_case: options & 1 != 0, whole_words: options & 2 != 0, regex: options & 4 != 0 }
}

fn refusal(error: ReplaceError) -> String {
    match error {
        ReplaceError::Pattern(e) => format!("the pattern is wrong at byte {}: {}", e.at, e.message),
        ReplaceError::TooLong => "this pattern takes too long on this text".to_owned(),
        ReplaceError::TooManyGroups => "the new text asks for more than nine groups".to_owned(),
        ReplaceError::TooLarge => "the new text would be too large".to_owned(),
        ReplaceError::TooFar => "there is too much text between the matches to replace all at once".to_owned(),
        ReplaceError::NothingSelected => "nothing is selected".to_owned(),
        ReplaceError::NoText => "there is no text to change".to_owned(),
        ReplaceError::OtherText(at) => format!("the text at byte {at} is not the one to change"),
        ReplaceError::Overlap(at) => format!("the place at byte {at} overlaps the one before it"),
    }
}

/// Start, end, line, depth and kind.
type Place = (usize, usize, usize, usize, u8);

fn symbol_place(s: &Symbol) -> Place {
    (s.start, s.end, s.line, s.depth, symbol_number(s.kind))
}

pub fn token_number(kind: Kind) -> u8 {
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
