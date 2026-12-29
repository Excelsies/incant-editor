//! Taking away blanks at line ends and line breaks at the end of the text.

use crate::document::{Document, LineEdit};
use crate::packed::Packed;
use crate::syntax::{Highlighter, Kind, Token};
use crate::text::Text;

/// Lines colored at a time.
const SLICE: usize = 1000;

const BLANKS: [char; 2] = [' ', '\t'];

/// Whether a string goes on behind `line`, whose text is `body`, so that the blanks at its end belong to it. The line
/// that announces a text, as `key: |` does in YAML and `<<EOF` in shells, is not a part of that.
fn is_in_string(text: &Text, highlighter: &mut Highlighter, line: usize, body: &str) -> bool {
    while !highlighter.is_known(line) {
        highlighter.advance(text, SLICE);
    }
    let mut tokens = Vec::new();
    let start = highlighter.start(line);
    let next = highlighter.read(body, start, &mut tokens);
    let is_text = |t: &Token| t.end as usize == body.len() && matches!(t.kind, Kind::String | Kind::Escape);
    start.in_text() && next.in_text() || next.is_open() && tokens.last().is_some_and(is_text)
}

impl Document {
    /// Takes away the `blanks` at line ends and leaves one line break at the `end` of the text, as one undo step. What
    /// is in a string stays. The colors are read as far as that depends on them. Nothing when the text would grow by more
    /// than `room`.
    pub fn tidy(
        &mut self,
        blanks: bool,
        end: bool,
        highlighter: &mut Highlighter,
        room: usize,
        now_ms: u64,
    ) -> Option<Vec<LineEdit>> {
        let text = self.text();
        let mut packed = Packed::default();
        // The last line with more than blanks and where that ends, and what is taken away before that.
        let (mut last, mut before) = (None, packed.size());
        let mut lines = text.lines_from(0);
        let mut line = String::new();
        for number in 0..text.line_count() {
            let start = lines.offset();
            lines.next_into(&mut line);
            let mut kept = line.trim_end_matches(BLANKS).len();
            // Without the blanks, a `\r` alone would become part of the line break.
            if !blanks
                || line[..kept].ends_with('\r')
                || kept < line.len() && is_in_string(text, highlighter, number, &line)
            {
                kept = line.len();
            }
            if kept > 0 {
                (last, before) = (Some((number, start + kept)), packed.size());
            }
            if kept < line.len() {
                packed.push(start + kept, &line[kept..], "");
            }
        }
        // All that is left behind the last line is the first of its breaks, or a new one.
        let from = last.map_or(0, |(_, at)| at);
        let tail = text.slice(from..text.len());
        let is_one = matches!(tail.as_str(), "" | "\n" | "\r\n");
        let is_text = |(number, _)| is_in_string(text, highlighter, number, &text.line(number));
        if end && (is_one || !last.is_some_and(is_text)) {
            let first = tail.find('\n').map(|at| if tail[..at].ends_with('\r') { "\r\n" } else { "\n" });
            let new = if from == 0 || line.ends_with('\r') { "" } else { self.line_break() };
            // The blanks on these lines go with them.
            packed.cut(before);
            packed.push(from, &tail, first.unwrap_or(new));
        }
        packed.finish();
        (!packed.outgrows(room)).then(|| self.change(packed, false, now_ms))
    }
}
