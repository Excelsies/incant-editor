//! Languages that are not made of words and marks: markup, Markdown, YAML, style sheets and diffs. They share the
//! code lexer's states, and read the code inside them with its own lexer.

use super::Kind;
use super::languages::{Grammar, Language, for_fence};
use super::lexer::{Class, Inner, JOINED_QUOTES, Lexer, Sink, State};
use super::parts::{Items, LOOK, Look, ahead, back, before, gap_end, up_to};
use super::spans::{self, End};
use crate::text::find_byte;

// Frame tags, below those of the code lexer.
const TAG: u8 = 252; // inside `<...>`; value: what follows it
const EMBED: u8 = 251; // code of another language; value: an index into the lexer's inner ones
const FENCE: u8 = 250; // a Markdown code block; value: length of its mark, with bits for `~` and the quotes around it
const BLOCK: u8 = 249; // YAML text; value: the indent its lines go beyond
// Behind a line of YAML that ends in a text without quotes, which may go on; value: the least indent of its lines. The
// tag stands with those of quotes, of which no language has so many.
pub(super) const GOES_ON: u8 = JOINED_QUOTES;
// In an element of HTML that holds text and no tags; value: what followed its tag. The tag stands there as well.
pub(super) const RAW_TEXT: u8 = GOES_ON + 2;

const SCRIPT: u8 = 0;
const STYLE: u8 = 1;
const NO_CODE: u8 = 255;
/// Elements that hold text and no tags, in the order of the numbers behind [`STYLE`]. Those from [`PLAIN`] on hold no
/// character references, and nothing ends the last one.
const TEXTS: [&[u8]; 5] = [b"title", b"textarea", b"xmp", b"noembed", b"plaintext"];
const PLAIN: usize = 2;
/// What ends a script and a style sheet, whatever it stands in.
const CLOSES: [&[u8]; 2] = [b"</script", b"</style"];

/// Bytes searched for the mark that ends a link, emphasis or a tag. Without a limit, a line of opening marks would be
/// searched once for each.
const NEAR: usize = 1000;
/// The same in Markdown, where a paragraph is often one line. A longer line neither opens emphasis for the lines below
/// nor goes on with it.
pub(super) const NEAR_IN_TEXT: usize = 2 * LOOK;
/// Quotes and lists inside each other in front of a line.
const MAX_MARKS: usize = 32;
/// Brackets inside each other in a link.
const MAX_BRACKETS: usize = 32;

const TILDE: u8 = 0x80;
const QUOTE: u8 = 0x20;
const QUOTES: u8 = 3 * QUOTE; // that many or more
const LENGTH: u8 = 0x1F;

pub(super) fn blanks(line: &[u8]) -> usize {
    line.iter().take_while(|b| is_blank_byte(**b)).count()
}

pub(super) fn is_blank_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r')
}

pub(super) fn is_blank(line: &[u8], at: usize) -> bool {
    line.get(at).is_none_or(|b| is_blank_byte(*b))
}

/// The end of the character at `at`.
pub(super) fn after_character(line: &[u8], at: usize) -> usize {
    at + 1 + line[at + 1..].iter().take_while(|&&b| b & 0xC0 == 0x80).count()
}

/// Where `mark`, which starts with no letter, is first behind `from`, in any case.
fn find(line: &[u8], from: usize, mark: &[u8]) -> Option<usize> {
    let mut at = from;
    while let Some(length) = find_byte(&line[at..], mark[0]) {
        at += length;
        if line[at..].get(..mark.len()).is_some_and(|word| word.eq_ignore_ascii_case(mark)) {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// `&amp;` or `&#160;` at `at`: where it ends.
pub(super) fn entity(line: &[u8], at: usize) -> Option<usize> {
    let name = ahead(line, at + 1).run(|b| b.is_ascii_alphanumeric() || b == b'#')?;
    (name > 0 && line.get(at + 1 + name) == Some(&b';')).then_some(at + name + 2)
}

impl Lexer {
    pub(super) fn read_document(&self, text: &str, state: State, sink: &mut Sink) -> State {
        match self.language.grammar {
            Grammar::Markup => self.markup(text, 0, state, sink),
            Grammar::Markdown => self.markdown(text, state, sink),
            Grammar::Yaml => self.yaml(text, state, sink),
            Grammar::Diff => diff(text.as_bytes(), state, sink),
            Grammar::Code | Grammar::Style => self.read_code(text, 0, self.at_start(text, state), sink),
        }
    }

    /// Reads on at `at`, where a part of the line ended. `state` is that of the code there, when the line holds some of
    /// another language, which `around` is the state of the document for.
    pub(super) fn resume(&self, text: &str, at: usize, state: State, around: Option<State>, sink: &mut Sink) -> State {
        if around.is_some() {
            sink.parts.inner = Some(state);
        }
        let state = around.unwrap_or(state);
        match self.language.grammar {
            Grammar::Markup => self.markup(text, at, state, sink),
            Grammar::Markdown if around.is_some() => self.embedded(text, at, 2, state, sink),
            Grammar::Markdown => self.markdown_text(text.as_bytes(), at, state, sink),
            Grammar::Yaml => self.yaml_items(text, at, state, sink),
            // A line of a diff has one color.
            Grammar::Diff => state,
            Grammar::Code | Grammar::Style => self.read_code(text, at, state, sink),
        }
    }

    /// Reads `text` from `at` with the lexer the frame below `depth` names, and keeps its state above that depth.
    fn embedded(&self, text: &str, at: usize, depth: usize, state: State, sink: &mut Sink) -> State {
        let Some(lexer) = self.inner.get(state.frame(depth - 1).1 as usize).map(Inner::lexer) else {
            sink.add(text.as_bytes(), at, text.len(), Kind::String);
            return state;
        };
        sink.outer = depth;
        let mut at = at;
        let inner = sink.parts.inner.take().unwrap_or_else(|| {
            sink.parts.start = at;
            let inner = lexer.at_start(&text[at..], state.above(depth));
            if state.frame(0).0 == EMBED && inner.depth() == 0 {
                at = html_comment(text.as_bytes(), at, state.frame(0).1, sink);
            }
            inner
        });
        sink.parts.around = Some(state);
        let inner = lexer.read_code(text, at, inner, sink);
        sink.parts.around = None;
        if sink.parts.is_paused() { state } else { state.with_above(depth, inner) }
    }

    /// The language of the code a line that starts as `state` is in, and the state in that code.
    pub(super) fn code_at(&self, state: State) -> Option<(&'static Language, State)> {
        let depth = match (state.depth() > 0).then(|| state.frame(0)) {
            Some((EMBED, _)) => 1,
            // Each line starts with the quote's mark, so nothing can be put before it.
            Some((FENCE, mark)) if mark & QUOTES != 0 => return None,
            Some((FENCE, _)) => 2,
            _ => return Some((self.language, state)),
        };
        let inner = self.inner.get(state.frame(depth - 1).1 as usize)?;
        Some((inner.language, state.above(depth)))
    }

    /// The language of what stands on `line`, which starts as `state`: that of the code there, or of the document.
    pub(crate) fn language_of(&self, line: &str, state: State) -> &'static Language {
        let code = match (state.depth() > 0).then(|| state.frame(0)) {
            Some((EMBED, code)) => code,
            Some((FENCE, _)) if !self.is_text(line, state) => state.frame(1).1,
            _ => return self.language,
        };
        self.inner.get(code as usize).map_or(self.language, |inner| inner.language)
    }

    /// Whether `line` is text of a Markdown document, and not code in it or a line of another language.
    pub(crate) fn is_text(&self, line: &str, state: State) -> bool {
        let Some((FENCE, mark)) = (state.depth() > 0).then(|| state.frame(0)) else {
            return self.language.grammar == Grammar::Markdown;
        };
        // A code block in a quote ends with it, and its lines start with the quote's mark.
        mark & QUOTES != 0 && !line.trim_ascii_start().starts_with('>')
    }

    /// How many `>` in front of a line that starts as `state` are marks of the quotes around its code, at most.
    pub(crate) fn quotes(&self, state: State) -> usize {
        match (state.depth() > 0).then(|| state.frame(0)) {
            Some((FENCE, mark)) if mark & QUOTES == QUOTES => usize::MAX,
            Some((FENCE, mark)) => ((mark & QUOTES) / QUOTE) as usize,
            _ => 0,
        }
    }

    /// Whether the code that a line starts in, inside a document, ends on that line.
    pub(super) fn ends_code(&self, text: &str, state: State) -> bool {
        match (state.depth() > 0).then(|| state.frame(0)) {
            // Another script may start on the same line, so the state after it does not tell.
            Some((EMBED, code)) => find(text.as_bytes(), 0, CLOSES[code as usize]).is_some(),
            Some((FENCE, _)) => self.skim(text, state).depth() == 0,
            _ => false,
        }
    }

    fn markup(&self, text: &str, mut at: usize, mut state: State, sink: &mut Sink) -> State {
        let line = text.as_bytes();
        if line.is_empty() && state.depth() > 0 && state.frame(0).0 == EMBED {
            return self.embedded(text, 0, 1, state, sink);
        }
        while sink.goes_on(line, at, &state) {
            if state.depth() > 0 && state.frame(0).0 == EMBED {
                let (frame, close) = (state.frame(0), CLOSES[state.frame(0).1 as usize]);
                let found =
                    sink.search(line, at, (0, frame), || find(line, at, close).map(|end| end..end + close.len()));
                let end = found.map(|found| found.start);
                state = self.embedded(&text[..end.unwrap_or(line.len())], at, 1, state, sink);
                let Some(end) = end.filter(|_| !sink.parts.is_paused()) else { return state };
                (state, at) = (State::default(), end);
            }
            at = match state.top() {
                None => self.markup_text(line, at, &mut state, sink),
                Some((TAG, follows)) => self.markup_tag(line, at, follows, &mut state, sink),
                Some((RAW_TEXT, element)) => raw_text(line, at, usize::from(element - STYLE - 1), &mut state, sink),
                Some((tag, value)) => self.in_open(line, at, tag, value, &mut state, sink),
            };
        }
        state
    }

    fn markup_text(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> usize {
        let Some(at) = line[at..].iter().position(|b| matches!(b, b'<' | b'&')).map(|i| at + i) else {
            return line.len();
        };
        if line[at] == b'&' {
            let end = entity(line, at);
            sink.add(line, at, end.unwrap_or(at), Kind::Escape);
            return end.unwrap_or(at + 1);
        }
        if let Some(end) = self.opening(line, at, state, sink) {
            return end;
        }
        let name = at + 1 + usize::from(matches!(line.get(at + 1), Some(b'/' | b'!' | b'?')));
        let end = self.name_end(line, name);
        if end == name || line[name].is_ascii_digit() {
            return at + 1;
        }
        let is = |tag: &[u8]| self.language.embeds && name == at + 1 && line[name..end].eq_ignore_ascii_case(tag);
        let follows = if is(b"script") {
            SCRIPT
        } else if is(b"style") {
            STYLE
        } else {
            let text = TEXTS.iter().position(|tag| self.language.raw_text && is(tag));
            text.map_or(NO_CODE, |element| STYLE + 1 + element as u8)
        };
        sink.add(line, at, name, Kind::Punctuation);
        sink.add(line, name, end, Kind::Keyword);
        state.push(TAG, follows);
        end
    }

    fn markup_tag(&self, line: &[u8], at: usize, follows: u8, state: &mut State, sink: &mut Sink) -> usize {
        let byte = line[at];
        match byte {
            b' ' | b'\t' | b'\r' | 0x0B | 0x0C => at + 1,
            b'>' => {
                state.pop();
                if follows != NO_CODE && at.checked_sub(1).is_none_or(|i| line[i] != b'/') {
                    state.push(if follows > STYLE { RAW_TEXT } else { EMBED }, follows);
                }
                sink.add(line, at, at + 1, Kind::Punctuation);
                at + 1
            }
            b'"' | b'\'' => self.opening(line, at, state, sink).unwrap_or(at + 1),
            _ => {
                let value = sink.previous == Some((Kind::Operator, b'='));
                let end = if value {
                    at + line[at..].iter().take_while(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'>')).count()
                } else {
                    self.name_end(line, at)
                };
                let kind = if value { Kind::String } else { Kind::Property };
                if end > at {
                    sink.add(line, at, end, kind);
                    return end;
                }
                let mark = if matches!(byte, b'/' | b'?') { Kind::Punctuation } else { Kind::Operator };
                let end = after_character(line, at);
                sink.add(line, at, end, mark);
                end
            }
        }
    }

    fn markdown(&self, text: &str, mut state: State, sink: &mut Sink) -> State {
        let line = text.as_bytes();
        let mut at = blanks(line);
        if !self.is_text(text, state) {
            let mark = state.frame(0).1;
            let mut quotes = self.quotes(state);
            let sign = if mark & TILDE != 0 { b'~' } else { b'`' };
            let mut code = 0;
            while quotes > 0 && line.get(at) == Some(&b'>') {
                quotes -= 1;
                sink.add(line, at, at + 1, Kind::Punctuation);
                code = at + 1;
                at = code + blanks(&line[code..]);
            }
            let run = line[at..].iter().take_while(|&&b| b == sign).count();
            if run >= (mark & LENGTH) as usize && ahead(line, at + run).all(is_blank_byte) {
                sink.add(line, at, at + run, Kind::Directive);
                return State::default();
            }
            return self.embedded(text, code, 2, state, sink);
        }
        if state.depth() > 0 && state.frame(0).0 == FENCE {
            state = State::default();
        }
        if let Some(value) = state.span() {
            while line.get(at) == Some(&b'>') {
                sink.spans.quotes += 1;
                sink.add(line, at, at + 1, Kind::Punctuation);
                at += 1 + blanks(&line[at + 1..]);
            }
            match spans::end(line, at, value) {
                End::Here(text, end) => {
                    sink.add(line, at, text, spans::kind(value));
                    sink.add(line, text, end, Kind::String);
                    at = end;
                }
                End::Below => {
                    sink.add(line, at, line.trim_ascii_end().len(), spans::kind(value));
                    return state;
                }
                End::Never => {}
            }
            state = State::default();
        } else if state.top().is_none() {
            // Quotes and list marks may stand before anything else.
            let mut quotes = 0;
            let mut marks = 0;
            while marks < MAX_MARKS
                && let Some(end) = list_mark(line, at)
            {
                marks += 1;
                sink.add(line, at, end, Kind::Punctuation);
                if line[at] == b'>' {
                    quotes = QUOTES.min(quotes + QUOTE);
                    sink.spans.quotes += 1;
                }
                at = end + blanks(&line[end..]);
                if matches!(line.get(at..at + 3), Some(b"[ ]" | b"[x]" | b"[X]")) && is_blank(line, at + 3) {
                    sink.add(line, at, at + 3, Kind::Constant);
                    at += 3;
                }
            }
            if let Some(next) = fence(line, at) {
                sink.add(line, at, at + next.0, Kind::Directive);
                let info = at + next.0 + blanks(&line[at + next.0..]);
                sink.add(line, info, info + line[info..].trim_ascii_end().len(), Kind::Annotation);
                let word = text[info..].trim_start_matches('{').split([' ', ',', '}', '\r']).next().unwrap_or("");
                state.push(FENCE, next.1 | quotes);
                state.push(EMBED, for_fence(word).map_or(NO_CODE, |i| i as u8));
                return state;
            }
            let level = line[at..].iter().take_while(|&&b| b == b'#').count();
            if (1..=6).contains(&level) && is_blank(line, at + level) {
                sink.add(line, at, at + line[at..].trim_ascii_end().len(), Kind::Keyword);
                return state;
            }
            if is_rule(&line[at..]) {
                sink.add(line, at, at + line[at..].trim_ascii_end().len(), Kind::Directive);
                return state;
            }
        }
        self.markdown_text(line, at, state, sink)
    }

    /// Reads the text of a line behind the marks of quotes and lists.
    fn markdown_text(&self, line: &[u8], mut at: usize, mut state: State, sink: &mut Sink) -> State {
        while sink.goes_on(line, at, &state) {
            at = match state.top() {
                Some((tag, value)) => self.in_open(line, at, tag, value, &mut state, sink),
                None => self.inline(line, at, &mut state, sink),
            };
        }
        state
    }

    /// Reads one piece of Markdown text: emphasis, code, a link or a run of plain characters.
    fn inline(&self, line: &[u8], at: usize, state: &mut State, sink: &mut Sink) -> usize {
        let byte = line[at];
        let look = || up_to(line, at + NEAR_IN_TEXT);
        let run = match byte {
            b'`' | b'*' | b'_' | b'~' => line[at..].iter().take_while(|&&b| b == byte).count(),
            _ => 1,
        };
        let mut add = |start: usize, end: usize, kind: Kind| {
            sink.add(line, start, end, kind);
            end
        };
        match byte {
            b'\\' if line.get(at + 1).is_some_and(u8::is_ascii_punctuation) => return add(at, at + 2, Kind::Escape),
            b'&' => {
                if let Some(end) = entity(line, at) {
                    return add(at, end, Kind::Escape);
                }
            }
            b'`' => {
                let Look { bytes: near, is_cut } = look();
                let mut from = at + run;
                while let Some(next) =
                    near.get(from..).unwrap_or_default().iter().position(|&b| b == b'`').map(|i| from + i)
                {
                    let close = near[next..].iter().take_while(|&&b| b == b'`').count();
                    if close == run && (next + close < near.len() || !is_cut) {
                        return add(at, next + close, Kind::String);
                    }
                    from = next + close;
                }
                return self.open_span(line, at, run, sink);
            }
            b'*' | b'_' | b'~' => {
                let inside = byte == b'_' && at > 0 && self.classes[line[at - 1] as usize] == Class::Name;
                let mark = &line[at..at + run];
                let opens = !inside && run <= 3 && !is_blank(line, at + run);
                let close = opens.then(|| find(look().bytes, at + run, mark)).flatten();
                if let Some(end) = close.filter(|&end| !is_blank(line, end - 1) && end > at + run) {
                    let kind = match (byte, run) {
                        (b'~', 1) => return at + run,
                        (b'~', _) => Kind::Comment,
                        (_, 1) => Kind::Annotation,
                        _ => Kind::Constant,
                    };
                    return add(at, end + run, kind);
                }
                return self.open_span(line, at, run, sink);
            }
            b'|' => return add(at, at + 1, Kind::Punctuation),
            b'<' => {
                if let Some(end) = self.opening(line, at, state, sink) {
                    return end;
                }
                let tag = line.get(at + 1).is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/');
                let near = look().bytes;
                // At the next `<` another tag starts.
                let end = || (1..near.len() - at).find(|&i| matches!(near[at + i], b'<' | b'>'));
                if tag && let Some(end) = end().filter(|end| near[at + end] == b'>') {
                    let link = line[at..at + end].windows(3).any(|w| w == b"://") || line[at..at + end].contains(&b'@');
                    let kind = if link { Kind::String } else { Kind::Keyword };
                    sink.add(line, at, at + end + 1, kind);
                    return at + end + 1;
                }
            }
            b'[' => {
                let near = look().bytes;
                if let Some(close) = closing(near, at, b'[', b']') {
                    let target = match line.get(close + 1) {
                        Some(b'(') => closing(near, close + 1, b'(', b')'),
                        Some(b'[') => closing(near, close + 1, b'[', b']'),
                        Some(b':') if *sink.parts.first.get_or_insert_with(|| blanks(line)) == at => {
                            Some(line.trim_ascii_end().len() - 1)
                        }
                        _ => None,
                    };
                    if let Some(target) = target {
                        sink.add(line, at, close + 1, Kind::Function);
                        sink.add(line, close + 1, target + 1, Kind::String);
                        return target + 1;
                    }
                }
                return self.open_span(line, at, 1, sink);
            }
            b'h' if line[at..].starts_with(b"http://") || line[at..].starts_with(b"https://") => {
                let ends = |b: &u8| matches!(b, b' ' | b'\t' | b'\r' | b')' | b'>' | b'"');
                let end = at + line[at..].iter().position(ends).unwrap_or(line.len() - at);
                return add(at, end, Kind::String);
            }
            _ => {}
        }
        // On to the next character that may start something; a word is passed as a whole, with the blanks behind it.
        let end = self.name_end(line, at);
        let end = if end > at { end } else { after_character(line, at) };
        sink.next_mark(line, end, |b| !is_blank_byte(b))
    }

    /// Passes a mark that nothing on its line closes, or all of the line when a line below does.
    fn open_span(&self, line: &[u8], at: usize, length: usize, sink: &mut Sink) -> usize {
        let Some(value) = sink.spans.opens(line, at, length) else { return at + length };
        sink.add(line, at, line.trim_ascii_end().len(), spans::kind(value));
        line.len()
    }

    fn yaml(&self, text: &str, mut state: State, sink: &mut Sink) -> State {
        let line = text.as_bytes();
        let at = blanks(line);
        let mut goes_on = None;
        if let Some((GOES_ON, indent)) = state.top() {
            if at == line.len() {
                return state;
            }
            state.pop();
            goes_on = (at >= indent as usize).then_some(indent);
        }
        if let Some((BLOCK, indent)) = state.top() {
            if at == line.len() || at > indent as usize {
                // The blanks of a line without anything else are text too.
                sink.add(line, if at == line.len() { 0 } else { at }, line.len(), Kind::String);
                return state;
            }
            state.pop();
        }
        let may_part = state.top().is_none() && line.len() <= LOOK && matches!(line, [b'-' | b'.', ..]);
        if may_part && matches!(line.trim_ascii_end(), b"---" | b"...") {
            sink.add(line, 0, 3, Kind::Directive);
            return state;
        }
        if goes_on.is_some() {
            (sink.parts.items.value, sink.parts.items.goes_on) = (false, goes_on);
        }
        self.yaml_items(text, at, state, sink)
    }

    fn yaml_items(&self, text: &str, mut at: usize, mut state: State, sink: &mut Sink) -> State {
        let line = text.as_bytes();
        let Items { mut indent, mut depth, mut value, mut goes_on } = sink.parts.items;
        while sink.goes_on(line, at, &state) {
            if let Some((tag, frame)) = state.top() {
                at = self.in_open(line, at, tag, frame, &mut state, sink);
                (value, goes_on) = (false, None);
                (sink.parts.items.value, sink.parts.items.goes_on) = (value, goes_on);
                continue;
            }
            let byte = line[at];
            if is_blank_byte(byte) {
                at = sink.next_mark(line, at + 1, |b| !is_blank_byte(b));
                continue;
            }
            let text_above = goes_on.take().filter(|_| sink.previous.is_none());
            let end = match byte {
                b'#' if at == 0 || is_blank(line, at - 1) => {
                    sink.add(line, at, line.len(), Kind::Comment);
                    line.len()
                }
                b'-' | b'?' if value && is_blank(line, at + 1) => {
                    indent = at.min(255) as u8;
                    sink.add(line, at, at + 1, Kind::Punctuation);
                    at + 1
                }
                b'[' | b'{' if value => {
                    depth += 1;
                    sink.add(line, at, at + 1, Kind::Punctuation);
                    at + 1
                }
                b']' | b'}' | b',' if depth > 0 => {
                    depth -= u32::from(byte != b',');
                    value = byte == b',';
                    sink.add(line, at, at + 1, Kind::Punctuation);
                    at + 1
                }
                b':' if !value => {
                    value = true;
                    sink.add(line, at, at + 1, Kind::Punctuation);
                    at + 1
                }
                b'"' | b'\'' if value => {
                    value = false;
                    self.opening(line, at, &mut state, sink).unwrap_or(at + 1)
                }
                b'&' | b'*' | b'!' if value => {
                    let end = at + line[at..].iter().take_while(|b| !matches!(b, b' ' | b'\t' | b'\r' | b',')).count();
                    sink.add(line, at, end, Kind::Annotation);
                    end
                }
                b'|' | b'>' if value && depth == 0 => {
                    let end = at + line[at..].iter().take_while(|b| !b.is_ascii_whitespace()).count();
                    sink.add(line, at, end, Kind::Operator);
                    // At the top of the file, text may start at the line's start.
                    state.push(BLOCK, indent);
                    let comment = gap_end(line, end).unwrap_or(end);
                    sink.add(line, comment, line.len(), Kind::Comment);
                    return state;
                }
                _ => {
                    let end = plain_end(line, at, depth > 0);
                    let word = &text[at..end];
                    let is_key = line.get(end) == Some(&b':');
                    // Brackets that go over lines are not counted, so this may be a part of a list in them.
                    let in_list = matches!(byte, b']' | b'}') || word.ends_with(',');
                    if !is_key && depth == 0 && !in_list {
                        // Alone on its line, it has the indent of the others.
                        let least = if sink.previous.is_none() { at } else { usize::from(indent) + 1 };
                        goes_on = text_above.or(u8::try_from(least).ok());
                    }
                    let kind = if is_key {
                        indent = at.min(255) as u8;
                        Kind::Property
                    } else if text_above.is_some() {
                        Kind::String
                    } else if self.word(word).is_some() {
                        Kind::Constant
                    } else if word.bytes().any(|b| b.is_ascii_digit()) && word.parse::<f64>().is_ok() {
                        Kind::Number
                    } else {
                        Kind::String
                    };
                    value = false;
                    sink.add(line, at, end, kind);
                    end
                }
            };
            at = end;
            sink.parts.items = Items { indent, depth, value, goes_on };
        }
        if let Some(indent) = goes_on.filter(|_| state.top().is_none()) {
            state.push(GOES_ON, indent);
        }
        state
    }

    /// Reads what style sheets write in their own way; nothing for the rest.
    pub(super) fn style(&self, line: &[u8], at: usize, sink: &mut Sink) -> Option<usize> {
        let byte = line[at];
        let next = line.get(at + 1).copied().unwrap_or(b' ');
        let add = |end: usize, kind: Kind, sink: &mut Sink| {
            sink.add(line, at, end, kind);
            Some(end)
        };
        if matches!(byte, b'-' | b'+') && (next.is_ascii_digit() || next == b'.') {
            return add(at + 1, Kind::Operator, sink);
        }
        let class = self.classes[byte as usize];
        if matches!(byte, b'#' | b'.') && matches!(self.classes[next as usize], Class::Name | Class::Digit) {
            let end = self.name_end(line, at + 1);
            let hex = matches!(end - at, 4 | 5 | 7 | 9) && line[at + 1..end].iter().all(u8::is_ascii_hexdigit);
            if byte == b'#' && hex && back(line, at, NEAR).bytes.contains(&b':') {
                return add(end, Kind::Number, sink);
            }
            return if next.is_ascii_digit() { None } else { add(end, Kind::Type, sink) };
        }
        if class != Class::Name {
            return None;
        }
        let end = self.name_end(line, at);
        let colon = gap_end(line, end).filter(|&colon| line.get(colon) == Some(&b':'))?;
        let before = before(line, at).trimmed()?.bytes.last();
        if !before.is_none_or(|b| matches!(b, b'{' | b';' | b'(' | b'/')) {
            return None;
        }
        // `a:hover {` chooses elements; `color: red;` sets a property.
        let look = up_to(line, colon + 1 + NEAR);
        let near = colon + 1..sink.near.semicolon.find(colon + 1..look.bytes.len(), |at| line[at] == b';');
        let is_whole = near.end < look.bytes.len() || !look.is_cut;
        let selects = sink.near.brace.find(near.clone(), |at| line[at] == b'{') < near.end
            || (is_whole && !is_blank(line, colon + 1) && line[near].trim_ascii_end().ends_with(b","));
        if selects && before != Some(&b'(') { None } else { add(end, Kind::Property, sink) }
    }
}

/// Reads `<!--` and `-->` at the start of a line of a script or style sheet. In a script they open a comment, and in a
/// style sheet they mean nothing. Gives where the code goes on.
#[inline(never)]
fn html_comment(line: &[u8], at: usize, code: u8, sink: &mut Sink) -> usize {
    let start = at + blanks(&line[at..]);
    let Some(mark) = [&b"<!--"[..], b"-->"].into_iter().find(|mark| line[start..].starts_with(mark)) else {
        return at;
    };
    let end = if code == STYLE { start + mark.len() } else { line.len() };
    sink.add(line, start, end, Kind::Comment);
    end
}

/// Reads the text of an element up to its end tag, or up to the character reference that comes first.
#[inline(never)]
fn raw_text(line: &[u8], mut at: usize, element: usize, state: &mut State, sink: &mut Sink) -> usize {
    let name = TEXTS[element];
    if element == TEXTS.len() - 1 {
        return line.len();
    }
    loop {
        at = sink.next_mark(line, at, |b| matches!(b, b'&' | b'<'));
        if at == line.len() || sink.leaves(at, at, Kind::Name) {
            return at;
        }
        if line[at] == b'&'
            && element < PLAIN
            && let Some(end) = entity(line, at)
        {
            sink.add(line, at, end, Kind::Escape);
            return end;
        }
        let end = at + 2 + name.len();
        let ends = line[at..].starts_with(b"</")
            && line.get(at + 2..end).is_some_and(|word| word.eq_ignore_ascii_case(name))
            && line.get(end).is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'));
        if ends {
            state.pop();
            return at;
        }
        at += 1;
    }
}

/// Where a plain YAML word ends: before `: `, before ` #`, and in brackets before a comma or bracket.
fn plain_end(line: &[u8], at: usize, inside: bool) -> usize {
    // Where the last character ends that is no blank.
    let (mut end, mut last) = (at, at);
    while end - last < LOOK
        && let Some(&byte) = line.get(end)
    {
        let stops = match byte {
            b' ' | b'\t' | b'\r' | b'\n' | 0x0C => {
                end += 1;
                continue;
            }
            b':' => is_blank(line, end + 1) && end > at,
            b'#' => end > at && is_blank(line, end - 1),
            b',' | b'[' | b']' | b'{' | b'}' => inside && end > at,
            _ => false,
        };
        if stops {
            break;
        }
        end += 1;
        last = end;
    }
    last.max(at + 1)
}

/// `>`, `-`, `*`, `+` or `1.` in front of a Markdown line: where it ends.
pub(super) fn list_mark(line: &[u8], at: usize) -> Option<usize> {
    match line.get(at)? {
        b'>' => Some(at + 1),
        b'-' | b'*' | b'+' if is_blank(line, at + 1) && at + 1 < line.len() && !is_rule(&line[at..]) => Some(at + 1),
        b'0'..=b'9' => {
            let end = at + line[at..].iter().take_while(|b| b.is_ascii_digit()).count();
            (end - at < 10 && matches!(line.get(end), Some(b'.' | b')')) && is_blank(line, end + 1)).then_some(end + 1)
        }
        _ => None,
    }
}

/// Three or more of one mark and nothing else.
pub(super) fn is_rule(line: &[u8]) -> bool {
    let mark = line.first().copied().unwrap_or(0);
    if line.len() > LOOK || !matches!(mark, b'-' | b'*' | b'_') {
        return false;
    }
    let marks = line.iter().filter(|&&b| b == mark).count();
    marks >= 3 && line.iter().all(|&b| b == mark || b.is_ascii_whitespace())
}

/// The length of a mark that opens a code block, and its value for the frame.
pub(super) fn fence(line: &[u8], at: usize) -> Option<(usize, u8)> {
    let mark = *line.get(at)?;
    let run = line[at..].iter().take_while(|&&b| b == mark).count();
    let opens = run >= 3 && (mark == b'~' || (mark == b'`' && ahead(line, at + run).all(|b| b != b'`')));
    opens.then(|| (run, run.min(LENGTH as usize) as u8 | if mark == b'~' { TILDE } else { 0 }))
}

/// The bracket that closes the one at `at`, on the same line.
pub(super) fn closing(line: &[u8], at: usize, open: u8, close: u8) -> Option<usize> {
    let (mut depth, mut i) = (0usize, at);
    while i < line.len() {
        if line[i] == b'\\' {
            i += 1;
        } else if line[i] == open {
            if depth == MAX_BRACKETS {
                return None;
            }
            depth += 1;
        } else if line[i] == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn diff(line: &[u8], state: State, sink: &mut Sink) -> State {
    let headers: [&[u8]; 6] = [b"+++", b"---", b"diff ", b"index ", b"new file", b"deleted file"];
    let kind = match line.first() {
        _ if headers.iter().any(|h| line.starts_with(h)) => Kind::Directive,
        Some(b'+') => Kind::String,
        Some(b'-') => Kind::Constant,
        Some(b'@') => Kind::Annotation,
        _ => return state,
    };
    sink.add(line, 0, line.len(), kind);
    state
}
