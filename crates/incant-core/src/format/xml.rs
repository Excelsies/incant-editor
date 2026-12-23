//! XML. Every element, comment and instruction gets its own line where only elements stand; the content of an element
//! is left exactly as it is when blanks in it may mean something: it holds text, a CDATA section or no element, two
//! elements have a blank between them on one line, it says xml:space="preserve", or its name says so.

use super::{Asked, Fault, Last, Layout, Want, before_comment, comment_after, fault, line};

/// Names, without a prefix, of elements whose blanks are shown.
const SHOWN: [&str; 6] = ["pre", "textarea", "script", "style", "text", "tspan"];

struct Open {
    at: usize,
    // Where its name starts in the names of all open elements.
    name: usize,
    // What was asked for before its content; the content is left as it is by going back to this.
    asked: Asked,
    holds_element: bool,
}

struct Tags {
    open: Vec<Open>,
    names: String,
    // The number of open elements up to the one whose content is left as it is.
    kept: Option<usize>,
}

impl Tags {
    /// Leaves the content of the innermost element as it is.
    fn keep(&mut self, layout: &mut Layout) {
        if let (None, Some(open)) = (self.kept, self.open.last()) {
            layout.go_back(open.asked);
            self.kept = Some(self.open.len());
        }
    }
}

pub(super) fn format(layout: &mut Layout) -> Result<(), Fault> {
    let mut tags = Tags { open: Vec::new(), names: String::new(), kept: None };
    let (mut last, mut from, mut rooted) = (Last::Start, 0, false);
    // The blanks the line of the next tag starts with.
    let mut indent = (0, 0);
    loop {
        let (at, breaks) = layout.skip_blanks(from);
        let depth = tags.open.len();
        let byte = layout.source.byte(at);
        if byte == 0 {
            break;
        }
        if byte != b'<' {
            if depth == 0 {
                return fault(at, "there is text outside of the element");
            }
            tags.keep(layout);
            from = at;
            while !matches!(layout.source.byte(from), 0 | b'<') {
                from += 1;
            }
            last = Last::Token;
            continue;
        }
        if breaks > 0 || last == Last::Start {
            let mut start = at;
            while start > from && matches!(layout.source.byte(start - 1), b' ' | b'\t') {
                start -= 1;
            }
            indent = (start, at);
        }
        let next = layout.source.byte(at + 1);
        let comment = next == b'?' || layout.source.starts_with(at, "<!--");
        if comment {
            let end = layout.after(at + 2 + usize::from(next == b'!') * 2, if next == b'?' { "?>" } else { "-->" });
            let Some(end) = end else { return fault(at, "the comment or instruction is not closed") };
            if at > 0 && layout.source.starts_with(at, "<?xml") && layout.source.byte(at + 5) <= b' ' {
                return fault(at, "the XML declaration belongs at the start");
            }
            if tags.kept.is_none() {
                layout.gap(from, at, before_comment(last, breaks, depth))?;
            }
            last = comment_after(last, breaks, false);
            from = end;
        } else if layout.source.starts_with(at, "<![CDATA[") {
            if depth == 0 {
                return fault(at, "there is text outside of the element");
            }
            tags.keep(layout);
            let Some(end) = layout.after(at, "]]>") else { return fault(at, "the CDATA section is not closed") };
            last = Last::Token;
            from = end;
        } else if next == b'!' {
            if depth > 0 || rooted {
                return fault(at, "a declaration belongs before the element");
            }
            layout.gap(from, at, line(last, breaks, 0))?;
            from = declaration(layout, at)?;
            last = Last::Token;
        } else if next == b'/' {
            let Some(open) = tags.open.pop() else { return fault(at, "this closes nothing") };
            let name = &tags.names[open.name..];
            let name_end = at + 2 + name.len();
            let end = layout.skip_blanks(name_end).0;
            if !layout.source.starts_with(at + 2, name) || layout.source.byte(end) != b'>' {
                let name: String = name.chars().take(40).collect();
                return fault(at, &format!("this does not close <{name}>"));
            }
            tags.names.truncate(open.name);
            if tags.kept.is_none() && !open.holds_element {
                layout.go_back(open.asked);
            } else if tags.kept.is_none() {
                layout.gap(from, at, Want::Break(1, depth - 1))?;
                layout.gap(name_end, end, Want::Nothing)?;
            } else if tags.kept == Some(depth) {
                tags.kept = None;
            }
            last = Last::Token;
            from = end + 1;
        } else {
            if depth == 0 && rooted {
                return fault(at, "there is a second element after the first");
            }
            rooted = true;
            if let Some(parent) = tags.open.last_mut() {
                let beside = parent.holds_element && last == Last::Token && at > from && breaks == 0;
                parent.holds_element = true;
                if beside {
                    tags.keep(layout);
                }
            }
            if tags.kept.is_none() {
                layout.gap(from, at, line(last, breaks, depth))?;
            }
            let tag = tag(layout, at, indent, depth, tags.kept.is_none())?;
            from = tag.end;
            last = Last::Token;
            if !tag.empty {
                let name = tags.names.len();
                layout.source.copy(at + 1, tag.name_end, &mut tags.names);
                if depth == 0 && tags.names == "html" {
                    return fault(at, "HTML is not formatted");
                }
                tags.open.push(Open { at, name, asked: layout.asked, holds_element: false });
                let local = tags.names[name..].rsplit(':').next().unwrap_or_default();
                if tag.keeps || SHOWN.contains(&local) {
                    tags.keep(layout);
                }
                last = Last::Open;
            }
        }
    }
    if let Some(open) = tags.open.last() {
        return fault(open.at, "this element is not closed");
    }
    if !rooted {
        return fault(from, "there is no element");
    }
    layout.finish(from)
}

/// The end of a declaration such as <!DOCTYPE>, with the ones in its brackets.
fn declaration(layout: &mut Layout, at: usize) -> Result<usize, Fault> {
    let (mut p, mut depth) = (at + 2, 1);
    while depth > 0 {
        let byte = layout.source.byte(p);
        p += 1;
        match byte {
            0 => return fault(at, "the declaration is not closed"),
            b'<' if layout.source.starts_with(p, "!--") => {
                p = layout.after(p + 3, "-->").unwrap_or(layout.source.len())
            }
            b'<' => depth += 1,
            b'>' => depth -= 1,
            b'"' | b'\'' => {
                while !matches!(layout.source.byte(p), 0) && layout.source.byte(p) != byte {
                    p += 1;
                }
                p += 1;
            }
            _ => {}
        }
    }
    Ok(p)
}

struct Tag {
    name_end: usize,
    end: usize,
    /// It closes itself.
    empty: bool,
    /// It says that its blanks are to be kept.
    keeps: bool,
}

fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'-' | b'.') || byte >= 0x80
}

fn name_end_of(layout: &mut Layout, at: usize) -> usize {
    let mut end = at;
    let first = layout.source.byte(at);
    if first.is_ascii_digit() || matches!(first, b'-' | b'.') {
        return at;
    }
    while is_name(layout.source.byte(end)) {
        end += 1;
    }
    end
}

/// Reads a tag and lays out its attributes. Those on the tag's line get one blank before them; a new line inside the
/// tag moves along with the tag's own, whose blanks are at `indent`.
fn tag(layout: &mut Layout, at: usize, indent: (usize, usize), depth: usize, change: bool) -> Result<Tag, Fault> {
    let name_end = name_end_of(layout, at + 1);
    if name_end == at + 1 {
        return fault(at, "a name belongs after <");
    }
    let (mut from, mut keeps) = (name_end, false);
    loop {
        let (p, breaks) = layout.skip_blanks(from);
        let byte = layout.source.byte(p);
        let empty = byte == b'/' && layout.source.byte(p + 1) == b'>';
        if change && breaks > 0 {
            shift(layout, from, p, indent, depth)?;
        } else if change {
            let blank = if byte == b'>' || p == from { Want::Nothing } else { Want::Space };
            layout.gap(from, p, blank)?;
        }
        if empty || byte == b'>' {
            return Ok(Tag { name_end, end: p + 1 + usize::from(empty), empty, keeps });
        }
        let key_end = name_end_of(layout, p);
        if byte == 0 {
            return fault(at, "the tag is not closed");
        }
        if key_end == p || p == from {
            return fault(p, "an attribute after a blank or the end of the tag belongs here");
        }
        let equals = layout.skip_blanks(key_end).0;
        if layout.source.byte(equals) != b'=' {
            return fault(p, "the attribute has no value");
        }
        let value = layout.skip_blanks(equals + 1).0;
        let quote = layout.source.byte(value);
        if !matches!(quote, b'"' | b'\'') {
            return fault(p, "the attribute's value is not in quotes");
        }
        if change {
            layout.gap(key_end, equals, Want::Nothing)?;
            layout.gap(equals + 1, value, Want::Nothing)?;
        }
        let mut end = value + 1;
        while layout.source.byte(end) != quote {
            if matches!(layout.source.byte(end), 0 | b'<') {
                return fault(p, "the attribute's value is not closed");
            }
            end += 1;
        }
        keeps |= layout.source.starts_with(p, "xml:space")
            && key_end - p == "xml:space".len()
            && end - value == "'preserve".len()
            && layout.source.starts_with(value + 1, "preserve");
        from = end + 1;
    }
}

/// Moves the line that ends the blanks from `from` to `to` as far as the tag's own line moves.
fn shift(layout: &mut Layout, from: usize, to: usize, indent: (usize, usize), depth: usize) -> Result<(), Fault> {
    let mut start = to;
    while layout.source.byte(start - 1) != b'\n' {
        start -= 1;
    }
    let width = indent.1 - indent.0;
    let along =
        to - start >= width && (0..width).all(|i| layout.source.byte(start + i) == layout.source.byte(indent.0 + i));
    if along {
        layout.gap(from, start + width, Want::Break(1, depth))
    } else {
        layout.gap(from, start, Want::Break(1, 0))
    }
}
