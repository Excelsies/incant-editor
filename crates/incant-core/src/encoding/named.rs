//! The encoding that a file names in its own first bytes, as XML, HTML, CSS and scripts do.

use super::Encoding;

/// Bytes that a name is looked for in, as many as browsers take.
const NEAR: usize = 1024;

/// Names in use beside those of `Encoding::name`, small and without signs. Latin 1 and ASCII are windows-1252, as in
/// browsers: that has the same letters, and most files that say one of them hold its quotes and dashes too.
const OTHERS: &[(&str, &[&str])] = &[
    ("windows-1252", &["iso88591", "latin1", "l1", "ascii", "usascii", "ansix341968"]),
    ("ISO-8859-2", &["latin2", "l2"]),
    ("ISO-8859-15", &["latin9", "l9"]),
    ("ISO-8859-8", &["iso88598i"]),
    ("windows-874", &["tis620", "iso885911"]),
    ("KOI8-R", &["koi8"]),
    ("macintosh", &["mac", "macroman", "xmacroman"]),
    ("Shift_JIS", &["sjis", "xsjis", "mskanji", "windows31j", "ms932", "cp932"]),
    ("EUC-JP", &["xeucjp", "ujis"]),
    ("GB18030", &["gb2312", "gbk", "xgbk", "cp936"]),
    ("Big5", &["big5hkscs", "cp950"]),
    ("EUC-KR", &["ksc56011987", "ksc5601", "uhc", "cp949"]),
];

fn by_label(label: &[u8]) -> Option<Encoding> {
    let plain = |name: &[u8]| -> String {
        name.iter().filter(|b| b.is_ascii_alphanumeric()).map(|b| char::from(b.to_ascii_lowercase())).collect()
    };
    // Emacs puts the kind of line break behind it.
    let label = [&b"-unix"[..], b"-dos", b"-mac"].iter().find_map(|end| label.strip_suffix(*end)).unwrap_or(label);
    let label = plain(label);
    if let Some((name, _)) = OTHERS.iter().find(|(_, others)| others.contains(&&label[..])) {
        return Encoding::named(name);
    }
    let page = label.strip_prefix("xcp").or(label.strip_prefix("cp"));
    let labels = [Some(label.clone()), page.map(|n| format!("windows{n}")), page.map(|n| format!("ibm{n}"))];
    Encoding::all().find(|encoding| labels.iter().flatten().any(|label| *label == plain(encoding.name().as_bytes())))
}

fn find(bytes: &[u8], what: &[u8]) -> Option<usize> {
    bytes.windows(what.len()).position(|own| own.eq_ignore_ascii_case(what))
}

/// What stands between the quotes that the bytes start with.
fn quoted(bytes: &[u8]) -> Option<&[u8]> {
    let (quote, rest) = bytes.split_first().filter(|(quote, _)| matches!(quote, b'"' | b'\''))?;
    rest.iter().position(|b| b == quote).map(|end| &rest[..end])
}

/// What stands behind a word and an equals sign, in quotes or up to a blank or semicolon that ends it.
fn value<'a>(bytes: &'a [u8], word: &[u8]) -> Option<&'a [u8]> {
    let mut rest = bytes;
    loop {
        rest = &rest[find(rest, word)? + word.len()..];
        if let Some(value) = rest.trim_ascii_start().strip_prefix(b"=") {
            let value = value.trim_ascii_start();
            let end = value.iter().position(|b| b.is_ascii_whitespace() || *b == b';');
            return quoted(value).or(Some(&value[..end.unwrap_or(value.len())]));
        }
    }
}

/// The next attribute of a tag, its value, and what is behind them. Nothing at the end of the tag or the bytes.
fn attribute(tag: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let start = tag.iter().position(|b| !b.is_ascii_whitespace() && *b != b'/')?;
    let tag = &tag[start..];
    let end = tag.iter().position(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b'>' | b'='))?;
    if end == 0 && tag[0] == b'>' {
        return None;
    }
    let (name, rest) = tag.split_at(end);
    let Some(value) = rest.trim_ascii_start().strip_prefix(b"=") else { return Some((name, b"", rest)) };
    let value = value.trim_ascii_start();
    if matches!(value.first()?, b'"' | b'\'') {
        let text = quoted(value)?;
        return Some((name, text, &value[text.len() + 2..]));
    }
    let end = value.iter().position(|b| b.is_ascii_whitespace() || *b == b'>')?;
    Some((name, &value[..end], &value[end..]))
}

/// The first encoding that a `<meta>` names, outside of comments and the values of other tags.
fn in_meta(mut rest: &[u8]) -> Option<Encoding> {
    loop {
        rest = &rest[rest.iter().position(|&b| b == b'<')? + 1..];
        if let Some(comment) = rest.strip_prefix(b"!--") {
            rest = &comment[find(comment, b"-->")?..];
            continue;
        }
        let name = rest.iter().position(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b'>'))?;
        if !rest[0].is_ascii_alphabetic() {
            continue;
        }
        let is_meta = rest[..name].eq_ignore_ascii_case(b"meta");
        rest = &rest[name..];
        let (mut own, mut content, mut is_type) = (None, None, false);
        while let Some((name, value, behind)) = attribute(rest) {
            rest = behind;
            match () {
                () if name.eq_ignore_ascii_case(b"charset") => own = own.or(by_label(value)),
                () if name.eq_ignore_ascii_case(b"http-equiv") => is_type = value.eq_ignore_ascii_case(b"content-type"),
                () if name.eq_ignore_ascii_case(b"content") => {
                    content = self::value(value, b"charset").and_then(by_label);
                }
                () => {}
            }
        }
        let found = own.or(content.filter(|_| is_type)).filter(|_| is_meta);
        if found.is_some() {
            return found;
        }
    }
}

/// The name in a comment such as `# -*- coding: latin-1 -*-`, as Python, Ruby and Emacs read it.
fn in_comment(line: &[u8]) -> Option<Encoding> {
    if !line.trim_ascii_start().starts_with(b"#") && find(line, b"-*-").is_none() {
        return None;
    }
    let mut rest = line;
    loop {
        rest = &rest[find(rest, b"coding")? + b"coding".len()..];
        if let Some(name) = rest.strip_prefix(b":").or(rest.strip_prefix(b"=")) {
            let name = name.trim_ascii_start();
            let end = name.iter().position(|b| !b.is_ascii_alphanumeric() && !matches!(b, b'-' | b'_' | b'.'));
            return by_label(&name[..end.unwrap_or(name.len())]);
        }
    }
}

/// The encoding that the first bytes of a file name. Whether they are text in it is for the caller to see: those that say
/// another one than they are in are many.
pub(crate) fn by_name(start: &[u8]) -> Option<Encoding> {
    let near = &start[..start.len().min(NEAR)];
    let is_xml = near.starts_with(b"<?xml") && near.get(5).is_some_and(u8::is_ascii_whitespace);
    let declared = if is_xml { find(near, b"?>").and_then(|end| value(&near[..end], b"encoding")) } else { None };
    match near.strip_prefix(b"@charset ") {
        _ if declared.is_some() => declared.and_then(by_label),
        Some(rest) => quoted(rest).and_then(by_label),
        None => {
            let meta = if near.trim_ascii_start().starts_with(b"<") { in_meta(near) } else { None };
            // A line that is cut there may end in half a name.
            let is_whole = |line: &&[u8]| near.len() < NEAR || line.ends_with(b"\n");
            meta.or_else(|| near.split_inclusive(|&b| b == b'\n').take(2).filter(is_whole).find_map(in_comment))
        }
    }
}
