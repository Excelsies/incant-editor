//! The index of the types of a project, and what is asked by type: `follow`, `uses` and `scan`.

use super::{
    Content, From, MAX_EXCERPT, MAX_FILE, MAX_PLACES, NO_SAVE, PART, Place, SLICE, TOO_LARGE_FILE, TOO_LONG, chosen,
    error, readable, symbol_number, write_places,
};
use crate::wire::{Fields, Frame};
use incant_core::encoding::Encoding;
use incant_core::navigation::{
    self, CodeReader, Family, FamilyReader, Found, HAS_GAPS, IndexReader, IndexWriter, Kept, Knowledge, MAX_TYPED_FILE,
    NO_FILE, StoreError, TypeIndex, TypeReader, TypedAnswer, TypedPlace, Use, Verdict, has_types, name_at,
};
use incant_core::sort::by_key;
use incant_core::syntax::{Highlighter, Language, for_content};
use incant_core::text::{Text, floor_char_boundary};
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

/// Lines of a file that are read at once when nothing else waits, about 5 ms: most files are no longer.
const FIRST_LINES: usize = 5000;
/// Bytes of files that may wait to be read. With more, they are read before the next request.
const MAX_WAITING: usize = 32 * 1024 * 1024;
/// Declarations that are looked at in one slice, and steps to tell uses apart; both take some milliseconds.
const DECLARATIONS: usize = 50_000;
const STEPS: usize = 200_000;
/// Steps for all uses in one file, some two seconds. Those that are left then are not told apart.
const MAX_STEPS: usize = 120_000_000;
const NO_DECLARATION: &str = "the index knows of no declaration there";
pub(super) const MOVED: &str = "the file changed; its declarations have to be asked for again";
const NO_TYPES: &str = "the index does not read files of this language";
const NO_PARTS: &str = "no parts of an index are due";
pub(super) const OTHER_VERSION: &str = "another version of the engine wrote this index";
pub(super) const DAMAGED: &str = "the bytes of the index are damaged";
const NO_NUMBER: &str = "no file has this number";
/// Bytes of an index that are read in one slice, some milliseconds.
const BYTES: usize = 1024 * 1024;
pub(super) const FAILED: &str = "the engine failed on this; the index is empty now";

/// The declaration whose uses are asked for, and the number of the file that is looked through.
#[derive(Clone, Copy)]
pub(super) struct Declared {
    file: u32,
    /// What `follow` told of it.
    mark: u32,
    own: u32,
}

/// The last fields of a request for uses, which hosts may leave out.
pub(super) fn declared(fields: &mut Fields) -> Result<Option<Declared>, String> {
    if fields.is_empty() {
        return Ok(None);
    }
    Ok(Some(Declared { file: fields.number()? as u32, mark: fields.number()? as u32, own: fields.number()? as u32 }))
}

/// Tells the uses of a declaration from others, in steps.
struct Judging {
    of: Declared,
    /// The version of the index that knows where the declaration is.
    version: Option<u64>,
    reader: Option<FamilyReader>,
    family: Option<Rc<Family>>,
    verdicts: Vec<Verdict>,
    /// Whether some of them would be known if no file were missing.
    has_gaps: bool,
    left: usize,
    kept: Kept,
}

/// A request that is answered in its turn.
enum Task {
    Give {
        file: u32,
        name: String,
        text: String,
        reader: Option<Box<TypeReader>>,
        stamp: [u8; 8],
    },
    Forget(u32),
    ForgetAll,
    /// A file that is refused. What was known of it is not true any more.
    Refuse(u32, String),
    Scan(Box<Scan>),
    Write(Option<IndexWriter>),
    /// A part of the bytes of an index; with the first one comes how many there are in all.
    Read {
        length: Option<usize>,
        part: Option<Vec<u8>>,
        size: usize,
    },
}

/// Looks for the uses of a declaration in a file that is not open.
struct Scan {
    file: String,
    content: Option<Vec<u8>>,
    encoding: Option<Encoding>,
    text: String,
    /// Whether the index is known to have this text of the file, or none.
    is_same: bool,
    size: usize,
    judging: Judging,
    reader: Option<TypeReader>,
    code: Option<CodeReader>,
    from: usize,
    found: Option<Vec<Found>>,
}

/// What a document is asked.
pub(super) enum Question {
    Follow(Box<Follow>),
    Uses(Box<Uses>),
}

pub(super) struct Follow {
    own: u32,
    code: CodeReader,
    is_read: bool,
    /// Its places by name are looked for from a file on, in an index of this version, and nowhere when they are found.
    answer: Option<(TypedAnswer, Option<u32>, u64)>,
    /// The marks of the first places of the reply, and those of the file that came last.
    marks: Vec<u32>,
    file: Option<(u32, Vec<(u64, u32)>)>,
}

pub(super) struct Uses {
    code: Option<CodeReader>,
    is_read: bool,
    judging: Judging,
    found: Option<Vec<Use>>,
}

/// The types of a project, and what waits for them.
#[derive(Default)]
pub(super) struct Types {
    index: TypeIndex,
    // Each with its turn and its number.
    tasks: VecDeque<(u64, usize, Task)>,
    // Bytes of their files.
    waiting: usize,
    // How many requests came that go by the index.
    turns: u64,
    // That of the last declaration asked for, whose uses are looked for in many files.
    family: Option<(u32, u32, Rc<Family>)>,
    /// An index that comes in parts. There are no files while it does.
    coming: Option<IndexReader>,
    /// Whether the time for a file was over before all of its uses were looked at.
    #[cfg(test)]
    pub(super) has_run_out: bool,
}

impl Judging {
    fn new(of: Declared) -> Self {
        Self {
            of,
            version: None,
            reader: None,
            family: None,
            verdicts: Vec::new(),
            has_gaps: false,
            left: MAX_STEPS,
            kept: Kept::default(),
        }
    }

    /// Finds out what the declaration is. Nothing when that takes longer.
    fn family(&mut self, types: &mut Types, amount: usize) -> Result<Option<Rc<Family>>, String> {
        let (index, of) = (&mut types.index, self.of);
        let version = index.version();
        if self.version.is_some_and(|known| known != version) {
            // The index only changes meanwhile when it failed.
            return Err(MOVED.to_owned());
        }
        self.version = Some(version);
        if self.family.is_none()
            && let Some((file, mark, family)) = &types.family
            && (*file, *mark, family.version()) == (of.file, of.mark, version)
        {
            self.family = Some(Rc::clone(family));
        }
        if self.family.is_some() {
            return Ok(self.family.clone());
        }
        let mut reader = match self.reader.take() {
            Some(reader) => reader,
            None if of.mark == 0 || !index.holds(of.file) => return Err(NO_DECLARATION.to_owned()),
            None => {
                let start = index.marked(of.file, of.mark).ok_or(MOVED)?;
                FamilyReader::new(index, of.file, start).ok_or(NO_DECLARATION)?
            }
        };
        if !reader.advance(index, amount) {
            self.reader = Some(reader);
            return Ok(None);
        }
        let family = Rc::new(reader.finish());
        types.family = Some((of.file, of.mark, Rc::clone(&family)));
        self.family = Some(family);
        Ok(self.family.clone())
    }

    /// Looks at some more of the uses; true when that was the last one.
    fn judge(&mut self, types: &mut Types, code: Option<&CodeReader>, uses: &[Range<usize>]) -> bool {
        if let (Some(code), Some(family)) = (code, &self.family)
            && self.left > 0
            && self.verdicts.len() < uses.len()
        {
            let mut steps = STEPS.min(self.left);
            let next = uses[self.verdicts.len()..].iter().cloned();
            let (verdicts, has_gaps) = types.index.judge(code, self.of.own, family, next, &mut steps, &mut self.kept);
            self.verdicts.extend(verdicts);
            self.has_gaps |= has_gaps;
            self.left = self.left.saturating_sub(steps);
            return self.verdicts.len() == uses.len();
        }
        #[cfg(test)]
        if self.left == 0 && self.verdicts.len() < uses.len() {
            types.has_run_out = true;
        }
        self.verdicts.resize(uses.len(), Verdict::Possible);
        true
    }

    /// Ends a reply with what is known of each use in it and of the declaration.
    fn write_end(&self, frame: &mut Frame) {
        frame.number(self.verdicts.len());
        self.verdicts.iter().for_each(|&verdict| frame.byte(verdict as u8));
        let notes = self.family.as_ref().map_or(0, |family| family.notes());
        frame.byte(notes | if self.has_gaps { HAS_GAPS } else { 0 });
    }
}

impl Scan {
    /// Reads the code of the file; false when that takes longer.
    fn read(&mut self, lines: usize) -> bool {
        let language = for_content(&self.file, self.text.as_bytes());
        let reader = || TypeReader::new(&self.file, language, &self.text);
        let Some(mut own) = self.reader.take().or_else(reader) else { return true };
        if own.advance(&self.text, lines) {
            self.code = Some(own.into_code());
            return true;
        }
        self.reader = Some(own);
        false
    }

    /// Lets the index know the text of the file when it has another one; false when that takes longer.
    fn renew(&mut self, types: &mut Types, lines: usize) -> bool {
        let own = self.judging.of.own;
        if let Some(content) = self.content.as_ref().filter(|_| types.index.holds(own)) {
            // One that is no text is refused below.
            let Ok(text) = readable(&self.file, (content, self.encoding), &[""; 0]) else { return true };
            self.text = text.into_owned();
            self.content = None;
        }
        if self.content.is_none() && types.index.holds(own) && types.index.has_other_text(own, &self.text) {
            if self.code.is_none() && !self.read(lines) {
                return false;
            }
            if let Some(code) = &self.code {
                types.index.renew(code, own);
            } else {
                types.index.forget(own);
            }
        }
        true
    }

    fn step(&mut self, types: &mut Types, lines: usize) -> Result<bool, String> {
        if !self.is_same {
            self.is_same = self.renew(types, lines);
            if !self.is_same {
                return Ok(false);
            }
        }
        let Some(family) = self.judging.family(types, STEPS)? else { return Ok(false) };
        if let Some(content) = self.content.take() {
            let names = family.names(for_content(&self.file, &content));
            self.text = readable(&self.file, (&content, self.encoding), &names)?.into_owned();
        }
        let (text, from) = (&self.text, self.from);
        let language = for_content(&self.file, text.as_bytes());
        let found = self.found.get_or_insert_with(|| {
            let names = family.names(language);
            let found = names.iter().flat_map(|name| navigation::scan(text, language, name, from, MAX_PLACES + 1));
            let mut found: Vec<_> = found.collect();
            by_key(&mut found, |place| place.start as u64);
            found
        });
        // Most files do not hold the name.
        if self.code.is_none() && !found.is_empty() && !self.read(lines) {
            return Ok(false);
        }
        let shown = self.found.iter().flatten().take(MAX_PLACES);
        let uses: Vec<_> = shown.map(|place| place.start..place.end).collect();
        Ok(self.judging.judge(types, self.code.as_ref(), &uses))
    }
    fn answer(mut self, request: usize) -> Frame {
        let mut frame = Frame::new(request, 3);
        frame.byte(1);
        frame.text(self.judging.family.as_ref().map_or("", |family| family.name()));
        let mut found = self.found.take().unwrap_or_default();
        let has_more = found.len() > MAX_PLACES;
        found.truncate(MAX_PLACES);
        frame.number(found.len());
        found.iter().for_each(|place| write_found(&mut frame, &self.text, place));
        frame.byte(u8::from(has_more));
        self.judging.write_end(&mut frame);
        frame
    }
}

impl Types {
    pub(super) fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    #[cfg(test)]
    pub(super) fn index(&mut self) -> &mut TypeIndex {
        &mut self.index
    }

    pub(super) fn is_busy(&self) -> bool {
        !self.tasks.is_empty()
    }

    /// Whether the request that came last is the only one.
    pub(super) fn is_first(&self) -> bool {
        self.tasks.len() == 1
    }

    pub(super) fn has_too_much(&self) -> bool {
        self.waiting > MAX_WAITING
    }

    /// The turn of one more request, from 1.
    pub(super) fn turn(&mut self) -> u64 {
        self.turns += 1;
        self.turns
    }

    /// That of the first request that waits here.
    pub(super) fn due(&self) -> u64 {
        self.tasks.front().map_or(u64::MAX, |task| task.0)
    }

    /// Takes a request about a file.
    pub(super) fn take(&mut self, request: usize, operation: u8, file: u32, fields: &mut Fields) -> Result<(), String> {
        let task = match operation {
            56 => {
                let (name, content) = (fields.text()?, fields.bytes()?);
                let encoding = if fields.is_empty() { Ok(None) } else { chosen(fields.text()?) };
                let stamp = if fields.is_empty() { [0; 8] } else { fields.eight()? };
                let text = if content.len() < MAX_TYPED_FILE {
                    encoding.and_then(|encoding| readable(name, (content, encoding), &[""; 0]))
                } else {
                    Err(TOO_LARGE_FILE.to_owned())
                };
                let start = text.as_ref().map_or(content, |text| text.as_bytes());
                match text {
                    _ if file == NO_FILE => return Err(NO_NUMBER.to_owned()),
                    _ if !has_types(for_content(name, start)) => Task::Refuse(file, NO_TYPES.to_owned()),
                    Ok(text) => {
                        Task::Give { file, name: name.to_owned(), text: text.into_owned(), reader: None, stamp }
                    }
                    Err(message) => Task::Refuse(file, message),
                }
            }
            57 => Task::Forget(file),
            59 => Task::Write(None),
            60 | 61 => {
                let length = if operation == 60 { Some(fields.number()?) } else { None };
                let part = fields.bytes()?.to_vec();
                Task::Read { length, size: part.len(), part: Some(part) }
            }
            _ => Task::ForgetAll,
        };
        self.add(request, task);
        Ok(())
    }

    /// Takes a request for the uses of a declaration in a file that is not open.
    pub(super) fn scan(
        &mut self,
        request: usize,
        file: &str,
        (content, encoding): Content,
        from: usize,
        of: Declared,
    ) -> Result<(), String> {
        if content.len() > MAX_FILE {
            return Err(TOO_LARGE_FILE.to_owned());
        }
        let scan = Scan {
            file: file.to_owned(),
            content: Some(content.to_vec()),
            encoding,
            text: String::new(),
            is_same: false,
            size: content.len(),
            judging: Judging::new(of),
            reader: None,
            code: None,
            from,
            found: None,
        };
        self.add(request, Task::Scan(Box::new(scan)));
        Ok(())
    }

    fn add(&mut self, request: usize, task: Task) {
        self.waiting += task.size();
        let turn = self.turn();
        self.tasks.push_back((turn, request, task));
    }

    /// Goes on with the first request that waits, and answers it when that was all. `at_once` says that nothing else is
    /// to be done.
    pub(super) fn step(&mut self, at_once: bool) -> Option<Frame> {
        let lines = if at_once { FIRST_LINES } else { SLICE };
        let (turn, request, mut task) = self.tasks.pop_front()?;
        if !matches!(task, Task::Scan(_) | Task::Read { .. }) {
            self.coming = None;
        }
        let done = match &mut task {
            Task::Give { file, name, text, reader, stamp } => {
                let own = reader
                    .take()
                    .or_else(|| TypeReader::new(name, for_content(name, text.as_bytes()), text).map(Box::new));
                match own.map(|mut own| (own.advance(text, lines), own)) {
                    None => {
                        self.index.forget(*file);
                        Err(TOO_LARGE_FILE.to_owned())
                    }
                    Some((false, own)) => {
                        *reader = Some(own);
                        Ok(false)
                    }
                    Some((true, own)) => {
                        self.index.put(*file, *own, *stamp);
                        Ok(true)
                    }
                }
            }
            Task::Forget(file) => {
                self.index.forget(*file);
                Ok(true)
            }
            Task::ForgetAll => {
                self.index.clear();
                Ok(true)
            }
            Task::Refuse(file, message) => {
                self.index.forget(*file);
                Err(std::mem::take(message))
            }
            Task::Scan(scan) => scan.step(self, lines),
            Task::Write(writer) => {
                let writer = writer.get_or_insert_with(|| IndexWriter::new(&mut self.index));
                let mut bytes = Vec::with_capacity(PART + PART / 16);
                let is_last = writer.write(&self.index, PART, &mut bytes);
                if !is_last {
                    self.tasks.push_front((turn, request, task));
                }
                return Some(part_of_index(request, !is_last, &bytes));
            }
            Task::Read { length, part, .. } => {
                let done = self.read(*length, part.take());
                if done.is_err() {
                    self.coming = None;
                }
                done.map_err(str::to_owned)
            }
        };
        if done == Ok(false) {
            self.tasks.push_front((turn, request, task));
            return None;
        }
        self.waiting -= task.size();
        Some(match (done, task) {
            (Err(message), _) => error(request, &message),
            (_, Task::Scan(scan)) => scan.answer(request),
            (_, Task::Read { .. }) if self.coming.is_none() => stamps(request, &self.index),
            _ => Frame::new(request, 5),
        })
    }

    /// Takes a part of an index and reads some of the bytes that came; the first one comes with the length of all. True
    /// when it needs more of them, or when these were the last: then the index is the one that came.
    fn read(&mut self, length: Option<usize>, part: Option<Vec<u8>>) -> Result<bool, &'static str> {
        if let (Some(length), Some(_)) = (length, &part) {
            self.index.clear();
            self.family = None;
            self.coming = Some(IndexReader::new(length));
        }
        let coming = self.coming.as_mut().ok_or(NO_PARTS)?;
        if part.is_some_and(|part| !coming.push(&part)) {
            return Err(TOO_LONG);
        }
        let is_read = coming.advance(BYTES).map_err(|why| match why {
            StoreError::OtherVersion => OTHER_VERSION,
            StoreError::Damaged => DAMAGED,
        })?;
        if is_read && coming.is_whole() {
            let index = self.coming.take().and_then(IndexReader::finish).ok_or(DAMAGED)?;
            self.index.replace(index);
        }
        Ok(is_read)
    }

    /// Starts anew after a failure, which may have left the index in any state, and answers what waits for it.
    pub(super) fn fail(&mut self) -> Vec<Frame> {
        let new = Self { turns: self.turns, ..Self::default() };
        std::mem::replace(self, new).tasks.into_iter().map(|(_, request, _)| error(request, FAILED)).collect()
    }

    /// Whether a document of this language is answered by type.
    pub(super) fn answers(&self, language: &Language) -> bool {
        !self.is_empty() && has_types(language)
    }
}

impl Task {
    fn size(&self) -> usize {
        match self {
            Self::Give { text, .. } => text.len(),
            Self::Scan(scan) => scan.size,
            Self::Read { size, .. } => *size,
            _ => 0,
        }
    }
}

impl Question {
    /// Nothing when the document is too large for it.
    pub(super) fn follow(own: u32, name: &str, colors: &Highlighter, text: &Text) -> Option<Self> {
        let code = CodeReader::new(name, colors, text)?;
        Some(Self::Follow(Box::new(Follow { own, code, is_read: false, answer: None, marks: Vec::new(), file: None })))
    }

    pub(super) fn uses(of: Declared, name: &str, colors: &Highlighter, text: &Text) -> Self {
        let code = CodeReader::new(name, colors, text);
        Self::Uses(Box::new(Uses { is_read: code.is_none(), code, judging: Judging::new(of), found: None }))
    }

    /// Reads a slice of a document whose colors are known. Gives the reply when that was the last one.
    pub(super) fn step(
        &mut self,
        types: &mut Types,
        request: usize,
        (at, from): (usize, From),
        text: &Text,
        colors: &Highlighter,
    ) -> Option<Result<Frame, String>> {
        match self {
            Self::Follow(follow) => follow.step(types, request, (at, from.unwrap_or(0)), text, colors).transpose(),
            Self::Uses(uses) => uses.step(types, request, from, text, colors).transpose(),
        }
    }
}

impl Follow {
    fn step(
        &mut self,
        types: &mut Types,
        request: usize,
        (at, first): (usize, usize),
        text: &Text,
        colors: &Highlighter,
    ) -> Result<Option<Frame>, String> {
        if !self.is_read {
            self.is_read = self.code.advance(text, colors, SLICE);
            return Ok(None);
        }
        types.index.renew(&self.code, self.own);
        if at > text.len() {
            return Err("no such position".to_owned());
        }
        let name = name_at(text, colors, text.clamp(at)).ok_or("there is no name here")?;
        let (index, own) = (&mut types.index, self.own);
        let version = index.version();
        let answer = self.answer.take().filter(|answer| answer.2 == version);
        let (mut answer, from, _) = answer.unwrap_or_else(|| {
            (self.marks, self.file) = (Vec::new(), None);
            let answer = index.ask(&self.code, self.own, name.clone());
            let from = (answer.knowledge == Knowledge::Unknown).then_some(0);
            (answer, from, version)
        });
        let name = text.slice(name);
        if let Some(from) = from {
            let next = index.named(&name, colors.language(), self.own, from, DECLARATIONS, &mut answer.places);
            if next.is_none() {
                answer.drop_twice();
            }
            self.answer = Some((answer, next, version));
            return Ok(None);
        }
        let mut left = DECLARATIONS;
        for place in answer.places.iter().skip(first).take(MAX_PLACES).skip(self.marks.len()) {
            let file = if place.file == NO_FILE { own } else { place.file };
            if self.file.as_ref().is_none_or(|last| last.0 != file) {
                if left == 0 {
                    self.answer = Some((answer, None, version));
                    return Ok(None);
                }
                let marks = index.marks(file);
                left = left.saturating_sub(1 + marks.len());
                self.file = Some((file, marks));
            }
            let marks = self.file.as_ref().map_or(&[][..], |file| &file.1);
            let at = marks.binary_search_by_key(&(place.start as u64), |own| own.0);
            self.marks.push(at.map_or(0, |at| marks[at].1));
        }
        Ok(Some(followed(request, &name, &answer, first, &self.marks)))
    }
}

/// The reply to `follow` by type.
fn followed(request: usize, name: &str, answer: &TypedAnswer, first: usize, marks: &[u32]) -> Frame {
    let mut frame = Frame::new(request, 23);
    frame.text(name);
    frame.byte(match answer.knowledge {
        Knowledge::Unknown => 0,
        Knowledge::Known => 1,
        Knowledge::Outside => 2,
    });
    let places = answer.places.get(first..).unwrap_or_default();
    frame.number(marks.len());
    for (&TypedPlace { file, start, end, line, kind }, &mark) in places.iter().zip(marks) {
        [file as usize, start, end, line].into_iter().for_each(|value| frame.number(value));
        frame.byte(symbol_number(kind));
        frame.byte(u8::from(answer.knowledge == Knowledge::Known));
        frame.number(mark as usize);
    }
    frame.byte(u8::from(places.len() > marks.len()));
    frame.number(answer.others.len());
    answer.others.iter().for_each(|other| frame.text(other));
    frame
}

impl Uses {
    fn step(
        &mut self,
        types: &mut Types,
        request: usize,
        from: From,
        text: &Text,
        colors: &Highlighter,
    ) -> Result<Option<Frame>, String> {
        if let Some(code) = self.code.as_mut().filter(|_| !self.is_read) {
            self.is_read = code.advance(text, colors, SLICE);
            return Ok(None);
        }
        if let Some(code) = &self.code {
            types.index.renew(code, self.judging.of.own);
        }
        let Some(family) = self.judging.family(types, STEPS)? else { return Ok(None) };
        let found = self.found.get_or_insert_with(|| {
            let names = family.names(colors.language());
            let mut found: Vec<_> = names.iter().flat_map(|name| navigation::uses(text, colors, name)).collect();
            found.retain(|place| place.start >= from.unwrap_or(0));
            by_key(&mut found, |place| place.start as u64);
            found
        });
        let uses: Vec<_> = found.iter().take(MAX_PLACES).map(|place| place.start..place.end).collect();
        if !self.judging.judge(types, self.code.as_ref(), &uses) {
            return Ok(None);
        }
        let places: Vec<Place> = found.iter().map(|u| (u.start, u.end, u.line, 0, 255)).collect();
        let mut frame = Frame::new(request, 3);
        frame.byte(1);
        frame.text(family.name());
        write_places(&mut frame, text, places, Some(0));
        self.judging.write_end(&mut frame);
        Ok(Some(frame))
    }
}

fn part_of_index(request: usize, has_more: bool, bytes: &[u8]) -> Frame {
    let mut frame = Frame::new(request, 19);
    frame.number(NO_SAVE);
    frame.byte(u8::from(has_more));
    frame.bytes(bytes);
    frame
}

/// The files of an index that was read back.
fn stamps(request: usize, index: &TypeIndex) -> Frame {
    let mut frame = Frame::new(request, 24);
    frame.number(index.len());
    for (file, stamp) in index.stamps() {
        frame.number(file as usize);
        stamp.iter().for_each(|&byte| frame.byte(byte));
    }
    frame
}

/// Writes a place of a file that is not open.
pub(super) fn write_found(frame: &mut Frame, text: &str, place: &Found) {
    [place.start, place.end, place.line, 0].into_iter().for_each(|n| frame.number(n));
    frame.byte(place.declares.map_or(255, symbol_number));
    let line = &text[place.around.clone()];
    frame.text(&line[..floor_char_boundary(line, MAX_EXCERPT)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHELF: &str = "class Shelf { int size() { return 1; } }";

    fn types(files: &[(u32, &str)]) -> Types {
        let mut types = Types::default();
        files
            .iter()
            .for_each(|&(file, text)| assert!(types.index.give(file, "A.java", for_content("A.java", b""), text)));
        types
    }

    fn mark_of_size(types: &mut Types) -> u32 {
        let start = SHELF.find("size").expect("one") as u64;
        types.index.marks(0).into_iter().find(|place| place.0 == start).expect("a mark").1
    }

    fn judging(mark: u32) -> Judging {
        Judging::new(Declared { file: 0, mark, own: NO_FILE })
    }

    fn whole(judging: &mut Judging, types: &mut Types) -> Rc<Family> {
        loop {
            if let Some(family) = judging.family(types, 1).expect("one that is known") {
                return family;
            }
        }
    }

    /// Nothing of an index is used in the one that comes after it: neither where a declaration is, nor what was found
    /// out about it, nor places.
    #[test]
    fn an_answer_belongs_to_the_index_it_began_with() {
        let mut types = types(&[(0, SHELF)]);
        let size = mark_of_size(&mut types);
        let mut first = judging(size);
        assert!(matches!(first.family(&mut types, 1), Ok(None)));
        types.index.forget(5);
        types.index.give(5, "B.java", for_content("B.java", b""), "class B extends Shelf { int size() { return 2; } }");
        assert_eq!(first.family(&mut types, 1).err(), Some(MOVED.to_owned()));

        let mut next = judging(size);
        let first = whole(&mut next, &mut types);
        assert!(Rc::ptr_eq(&first, &whole(&mut judging(size), &mut types)));
        types.index.forget(5);
        let later = whole(&mut judging(size), &mut types);
        assert!(!Rc::ptr_eq(&first, &later) && later.version() == types.index.version());
    }

    #[test]
    fn places_by_name_are_those_of_one_index() {
        let member = "class Shelf { int size; }";
        // As many as are looked at in one step.
        let large = format!("class B {{ {} }}", "int a;".repeat(DECLARATIONS * 4));
        let mut types = types(&[(1, member), (2, &large), (3, &large), (4, member)]);
        let text = "class Use { int f(Object o) { return o.b().size; } }";
        let doc = Text::new(text);
        let mut colors = Highlighter::new(for_content("Use.java", b""), &doc);
        while !colors.advance(&doc, 100) {}
        let at = (text.find("size").expect("one"), None);
        let answer = |types: &mut Types, is_changed: bool| {
            let mut question = Question::follow(NO_FILE, "Use.java", &colors, &doc).expect("a question");
            let mut has_begun = false;
            loop {
                if let Some(frame) = question.step(types, 1, at, &doc, &colors) {
                    let mut bytes = Vec::new();
                    frame.expect("places").send(&mut bytes).expect("a place for them");
                    return (bytes, has_begun);
                }
                if matches!(&question, Question::Follow(follow) if follow.answer.is_some()) && is_changed && !has_begun
                {
                    types.index.forget(1);
                    has_begun = true;
                }
            }
        };
        let (before, _) = answer(&mut types, false);
        let (found, has_begun) = answer(&mut types, true);
        assert!(has_begun && found != before);
        assert_eq!(found, answer(&mut types, false).0);
    }
}
