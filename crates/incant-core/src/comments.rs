//! Toggles comments, also in languages that have no mark for the rest of a line. There every touched line becomes a
//! comment of its own, as comments of these languages do not nest and may not stand everywhere.

use crate::document::{Document, LineEdit};
use crate::lines::{LineAction, blanks};
use crate::syntax::{BlockComment, Grammar, Highlighter, Language};
use std::ops::Range;

const NONE: &str = "this language has no line comments";
const UNKNOWN: &str = "the comments of this code are not known";
const MIXED: &str = "these lines need comments of different languages";
const ENDS: &str = "a script, style sheet or code block ends in these lines";
const INSIDE: &str = "these lines are inside a comment";
const OPEN: &str = "a comment cannot stand inside a tag or a string";
const MARKED: &str = "a comment in these lines is in the way";
const DASHES: &str = "a comment in XML cannot hold `--`";
const TOO_LARGE: &str = "the document would grow too large";

/// The code that the touched lines are in.
struct Place {
    language: &'static Language,
    /// Why its comments may not be put around these lines.
    refused: Option<&'static str>,
}

/// Whether `text` holds what opens or closes a comment.
fn has_mark(text: &str, comment: &BlockComment) -> bool {
    // HTML ends a comment at `--!>` too.
    text.contains(comment.open) || text.contains(comment.close) || (comment.open == "<!--" && text.contains("--!>"))
}

/// Where the text of a line starts and ends, without the blanks around it; nothing for a blank line.
fn text_of(line: &str) -> Option<Range<usize>> {
    let start = blanks(line);
    (start < line.len()).then(|| start..line.trim_end_matches([' ', '\t']).len())
}

/// The marks of a line that is one comment and nothing else, each with a space inside it.
fn marks_of(line: &str, comment: &BlockComment) -> Option<[Range<usize>; 2]> {
    let all = text_of(line)?;
    let inner = line[all.clone()].strip_prefix(comment.open)?.strip_suffix(comment.close)?;
    if has_mark(inner, comment) {
        return None;
    }
    let start = all.start + comment.open.len() + usize::from(inner.starts_with(' '));
    let end = all.end - comment.close.len();
    // The only space of an empty comment goes with the first mark.
    let space = usize::from(start < end && line[start..end].ends_with(' '));
    Some([all.start..start, end - space..all.end])
}

impl Document {
    /// Takes the comments of the touched lines away, or puts them there when one lacks it. The error says why that
    /// would break the code. `colors` must be known up to the last touched line, unless the language has line comments.
    pub fn toggle_comments(&mut self, colors: &Highlighter, room: usize, now_ms: u64) -> Result<Vec<LineEdit>, String> {
        let language = colors.language();
        let large = || TOO_LARGE.to_owned();
        if let Some(mark) = language.line_comments.first() {
            return self.edit_touched_lines(LineAction::Comment(mark), room, now_ms).ok_or_else(large);
        }
        if language.block_comment.is_none() {
            return Err(NONE.to_owned());
        }
        let Some(place) = self.place_of_comments(colors)? else { return Ok(Vec::new()) };
        match (place.language.line_comments.first(), place.language.block_comment, place.refused) {
            (Some(_), _, Some(why)) => Err(why.to_owned()),
            (Some(mark), _, None) => self.edit_touched_lines(LineAction::Comment(mark), room, now_ms).ok_or_else(large),
            (None, Some(comment), _) => self.toggle_wrapped(&place, comment, room, now_ms),
            (None, None, _) => Err(UNKNOWN.to_owned()),
        }
    }

    /// Finds out what language the touched lines are in; nothing when all of them are blank.
    ///
    /// Only the first line of each run counts: once it is a comment, the next one starts as it does. So a script that
    /// is touched together with its tag is markup, as commenting the tag makes it that.
    fn place_of_comments(&self, colors: &Highlighter) -> Result<Option<Place>, String> {
        let mut place: Option<Place> = None;
        for (first, last) in self.touched() {
            let mut embedded = None;
            for line in first..=last {
                let text = self.text().line(line);
                if blanks(&text) == text.len() {
                    continue;
                }
                if embedded.is_none() {
                    let code = colors.code_at(line);
                    // What the first line is in decides. Other runs may be somewhere else since a mark was put there,
                    // so that alone does not keep comments from being taken away.
                    if place.is_none() {
                        place = Some(Place { language: code.ok_or(UNKNOWN)?.0, refused: None });
                    }
                    let Some(place) = &mut place else { continue };
                    let blocks = place.language.line_comments.is_empty();
                    let why = match code {
                        Some((_, open)) if blocks && open.in_comment() => return Err(INSIDE.to_owned()),
                        Some((language, _)) if language.name != place.language.name => Some(MIXED),
                        None => Some(MIXED),
                        Some((_, open)) => (blocks && open.is_open()).then_some(OPEN),
                    };
                    place.refused = place.refused.or(why);
                    embedded = Some(code.is_none_or(|(language, _)| language.name != colors.language().name));
                }
                if embedded == Some(false) {
                    break;
                }
                // The end of a script or a code block counts even in a comment of its language.
                if let Some(place) = &mut place
                    && colors.ends_code(line, &text)
                {
                    place.refused = place.refused.or(Some(ENDS));
                }
            }
        }
        Ok(place)
    }

    fn toggle_wrapped(
        &mut self,
        place: &Place,
        comment: &BlockComment,
        room: usize,
        now_ms: u64,
    ) -> Result<Vec<LineEdit>, String> {
        let large = || TOO_LARGE.to_owned();
        let is_xml = place.language.grammar == Grammar::Markup && !place.language.embeds;
        let (mut indent, mut bare, mut refused) = (usize::MAX, 0usize, place.refused);
        for (first, last) in self.touched() {
            for line in first..=last {
                let text = self.text().line(line);
                let Some(range) = text_of(&text) else { continue };
                indent = indent.min(range.start);
                if marks_of(&text, comment).is_some() {
                    continue;
                }
                bare += 1;
                if has_mark(&text, comment) {
                    refused = refused.or(Some(MARKED));
                } else if is_xml && text.contains("--") {
                    refused = refused.or(Some(DASHES));
                }
            }
        }
        if bare == 0 {
            let edits = self.edit_touched(room, now_ms, |line| {
                marks_of(line, comment).map_or([None, None], |marks| marks.map(|range| Some((range, String::new()))))
            });
            return edits.ok_or_else(large);
        }
        if let Some(why) = refused {
            return Err(why.to_owned());
        }
        let edits = self.edit_touched(room, now_ms, |line| match text_of(line) {
            // A line that is a comment already stays one: these do not nest.
            Some(range) if marks_of(line, comment).is_none() => [
                Some((indent..indent, format!("{} ", comment.open))),
                // Blanks at the end stay outside, where they may mean a break in Markdown.
                Some((range.end..range.end, format!(" {}", comment.close))),
            ],
            _ => [None, None],
        });
        edits.ok_or_else(large)
    }
}
