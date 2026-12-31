//! What a file is by its first bytes, so that a host knows how to show it before it opens it.

use crate::encoding::{Encoding, UTF_8, by_content, likely};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Text,
    Picture,
    Pdf,
    Sound,
    Video,
    Archive,
    Font,
    /// Text with a layout, tables or slides, in a format of an office program.
    Office,
    /// Anything else that is not text.
    Binary,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Identity {
    pub class: Class,
    /// Its media type.
    pub media: &'static str,
    /// The width and height of a picture in pixels, as they are stored; 0 when the bytes at hand do not say.
    pub size: (u32, u32),
    /// The encodings that a text is likely to be in, the likeliest first.
    pub encodings: Vec<Encoding>,
}

use Class::*;

/// Bytes at a place in the file, and what they show. The first line that fits counts.
const SIGNS: &[(usize, &[u8], Class, &str)] = &[
    (0, b"\x89PNG\r\n\x1A\n", Picture, "image/png"),
    (0, b"\xFF\xD8\xFF", Picture, "image/jpeg"),
    (0, b"GIF87a", Picture, "image/gif"),
    (0, b"GIF89a", Picture, "image/gif"),
    (0, b"II*\0", Picture, "image/tiff"),
    (0, b"MM\0*", Picture, "image/tiff"),
    (0, b"\0\0\x01\0", Picture, "image/x-icon"),
    (0, b"8BPS\0", Picture, "image/vnd.adobe.photoshop"),
    (0, b"\xFF\x0A", Picture, "image/jxl"),
    (0, b"\0\0\0\x0CJXL \r\n\x87\n", Picture, "image/jxl"),
    (0, b"\0\0\0\x0CjP  \r\n\x87\n", Picture, "image/jp2"),
    (0, b"ID3", Sound, "audio/mpeg"),
    (0, b"fLaC", Sound, "audio/flac"),
    (0, b"MThd\0", Sound, "audio/midi"),
    (28, b"\x80theora", Video, "video/ogg"),
    (0, b"OggS\0", Sound, "audio/ogg"),
    (0, b"\x1F\x8B", Archive, "application/gzip"),
    (0, b"7z\xBC\xAF\x27\x1C", Archive, "application/x-7z-compressed"),
    (0, b"Rar!\x1A\x07", Archive, "application/vnd.rar"),
    (0, b"\xFD7zXZ\0", Archive, "application/x-xz"),
    (0, b"\x28\xB5\x2F\xFD", Archive, "application/zstd"),
    (4, b"\x31\x41\x59\x26\x53\x59", Archive, "application/x-bzip2"),
    (0, b"wOFF", Font, "font/woff"),
    (0, b"wOF2", Font, "font/woff2"),
    (0, b"OTTO\0", Font, "font/otf"),
    (0, b"\0\x01\0\0\0", Font, "font/ttf"),
    (0, b"ttcf\0", Font, "font/collection"),
    (0, b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1", Office, "application/x-ole-storage"),
    (0, b"\x7FELF", Binary, "application/x-elf"),
    (0, b"\0asm", Binary, "application/wasm"),
    (0, b"SQLite format 3\0", Binary, "application/vnd.sqlite3"),
];

/// What a zip archive is by the name of its first files.
const ZIPPED: &[(&[u8], Class, &str)] = &[
    (b"mimetypeapplication/epub+zip", Office, "application/epub+zip"),
    (b"mimetypeapplication/vnd.oasis.opendocument.text", Office, "application/vnd.oasis.opendocument.text"),
    (
        b"mimetypeapplication/vnd.oasis.opendocument.spreadsheet",
        Office,
        "application/vnd.oasis.opendocument.spreadsheet",
    ),
    (
        b"mimetypeapplication/vnd.oasis.opendocument.presentation",
        Office,
        "application/vnd.oasis.opendocument.presentation",
    ),
    (b"word/", Office, "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    (b"xl/", Office, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    (b"ppt/", Office, "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
];

const PDF: (Class, &str) = (Pdf, "application/pdf");
/// A PDF may have other bytes before its first line, as many as programs look past.
const BEFORE_PDF: usize = 1024;
/// Bytes that the names of the first files of an archive, or the kind of a video, are looked for in.
const NEAR: usize = 4096;

fn holds(bytes: &[u8], what: &[u8]) -> bool {
    find(bytes, what).is_some()
}

fn find(bytes: &[u8], what: &[u8]) -> Option<usize> {
    bytes.windows(what.len()).position(|own| own == what)
}

/// What the file is by its first bytes, of which there should be some thousands. `is_whole` says that these are all.
pub fn identify(start: &[u8], is_whole: bool) -> Identity {
    if let Some((class, media)) = by_signs(start) {
        let size = if class == Picture { size(start, media).unwrap_or_default() } else { (0, 0) };
        return Identity { class, media, size, encodings: Vec::new() };
    }
    let Some((encoding, _)) = by_content(start, is_whole) else {
        let is_pdf = holds(&start[..start.len().min(BEFORE_PDF)], b"%PDF-");
        let (class, media) = if is_pdf { PDF } else { (Binary, "application/octet-stream") };
        return Identity { class, media, size: (0, 0), encodings: Vec::new() };
    };
    let encodings = match () {
        () if !encoding.is_older() => vec![encoding],
        () if start.is_ascii() => vec![encoding, UTF_8],
        () => likely(start, is_whole),
    };
    let media = if is_svg(start, encoding) { "image/svg+xml" } else { "text/plain" };
    Identity { class: Text, media, size: (0, 0), encodings }
}

/// Whether the first tag of a text is that of a drawing.
fn is_svg(start: &[u8], encoding: Encoding) -> bool {
    let near = &start[..start.len().min(NEAR)];
    let near = near.strip_prefix(encoding.mark()).unwrap_or(near);
    // Tags are ASCII, which is the same in UTF-16 but for the zeros.
    let near: Vec<u8> = near.iter().copied().filter(|&byte| byte != 0).collect();
    let mut rest = near.trim_ascii_start();
    while rest.starts_with(b"<?") || rest.starts_with(b"<!") {
        let entities = find(rest, b"[").filter(|&at| find(rest, b">").is_some_and(|end| at < end));
        let end: &[u8] = match () {
            () if rest.starts_with(b"<!--") => b"-->",
            () if rest.starts_with(b"<!DOCTYPE") && entities.is_some() => b"]>",
            () => b">",
        };
        let Some(at) = find(rest, end) else { return false };
        rest = rest[at + end.len()..].trim_ascii_start();
    }
    rest.strip_prefix(b"<svg").is_some_and(|rest| rest.first().is_some_and(|b| b.is_ascii_whitespace() || *b == b'>'))
}

fn by_signs(start: &[u8]) -> Option<(Class, &'static str)> {
    let at = |place: usize, sign: &[u8]| start.get(place..).is_some_and(|rest| rest.starts_with(sign));
    let near = &start[..start.len().min(NEAR)];
    let first = start.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(start).trim_ascii_start();
    if first.starts_with(b"%PDF-") {
        return Some(PDF);
    }
    if at(257, b"ustar") {
        return Some((Archive, "application/x-tar"));
    }
    // A few letters may also be the start of a text, but no text goes on as these files do. Those of bzip2 are many.
    let letters = start.iter().take(2).all(|b| matches!(b, b' '..=b'~'));
    if letters && !at(4, b"1AY&SY") && !is_no_text(start) {
        return None;
    }
    if at(0, b"RIFF") {
        return match start.get(8..12)? {
            b"WEBP" => Some((Picture, "image/webp")),
            b"WAVE" => Some((Sound, "audio/wav")),
            b"AVI " => Some((Video, "video/x-msvideo")),
            _ => None,
        };
    }
    if at(0, b"FORM") && (at(8, b"AIFF") || at(8, b"AIFC")) {
        return Some((Sound, "audio/aiff"));
    }
    if at(4, b"ftyp") {
        return Some(match start.get(8..12)? {
            b"avif" | b"avis" => (Picture, "image/avif"),
            b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" | b"msf1" => (Picture, "image/heic"),
            b"M4A " | b"M4B " => (Sound, "audio/mp4"),
            b"qt  " => (Video, "video/quicktime"),
            _ => (Video, "video/mp4"),
        });
    }
    if at(0, b"\x1A\x45\xDF\xA3") {
        return Some((Video, if holds(near, b"webm") { "video/webm" } else { "video/x-matroska" }));
    }
    if at(0, b"PK\x03\x04") || at(0, b"PK\x05\x06") {
        let found = ZIPPED.iter().find(|(name, ..)| holds(near, name));
        return Some(found.map_or((Archive, "application/zip"), |&(_, class, media)| (class, media)));
    }
    if let Some(&(.., class, media)) = SIGNS.iter().find(|(place, sign, ..)| at(*place, sign)) {
        return Some((class, media));
    }
    if at(0, b"BM") && start.get(6..10) == Some(&[0; 4]) {
        return Some((Picture, "image/bmp"));
    }
    if at(0, b"MZ") {
        return Some((Binary, "application/vnd.microsoft.portable-executable"));
    }
    // A frame of sound: its sync, a layer and rates that there are.
    let is_frame = matches!(*start, [0xFF, 0xFA | 0xFB | 0xF2 | 0xF3 | 0xE2 | 0xE3, rates, _, ..]
        if rates >> 4 != 0 && rates >> 4 != 15 && rates >> 2 & 3 != 3);
    (is_frame && start.contains(&0)).then_some((Sound, "audio/mpeg"))
}

/// The bytes before those that end texts of DOS.
pub(crate) fn before_end_signs(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.iter().rposition(|&b| b != 0x1A).map_or(0, |last| last + 1)]
}

/// Whether there are bytes near the start that no text has.
fn is_no_text(start: &[u8]) -> bool {
    let start = before_end_signs(start);
    start[..start.len().min(64)].iter().any(|&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B))
}

/// The width and height of a picture.
fn size(start: &[u8], media: &str) -> Option<(u32, u32)> {
    let byte = |at: usize| start.get(at).map(|&b| u32::from(b));
    let big = |at: usize, count: usize| (0..count).try_fold(0, |sum, i| Some(sum << 8 | byte(at + i)?));
    let little = |at: usize, count: usize| (0..count).rev().try_fold(0, |sum, i| Some(sum << 8 | byte(at + i)?));
    match media {
        "image/png" => Some((big(16, 4)?, big(20, 4)?)),
        "image/gif" => Some((little(6, 2)?, little(8, 2)?)),
        "image/vnd.adobe.photoshop" => Some((big(18, 4)?, big(14, 4)?)),
        "image/bmp" if little(14, 4)? == 12 => Some((little(18, 2)?, little(20, 2)?)),
        // Rows from the top down have a height below 0.
        "image/bmp" => Some((little(18, 4)?, (little(22, 4)? as i32).unsigned_abs())),
        "image/x-icon" => {
            // The largest of several; a 0 is 256.
            let side = |at: usize| byte(at).map(|side| if side == 0 { 256 } else { side });
            (0..little(4, 2)? as usize).map_while(|i| Some((side(6 + i * 16)?, side(7 + i * 16)?))).max()
        }
        "image/webp" => match start.get(12..16)? {
            b"VP8X" => Some((little(24, 3)? + 1, little(27, 3)? + 1)),
            b"VP8L" => {
                let bits = little(21, 4)?;
                Some(((bits & 0x3FFF) + 1, (bits >> 14 & 0x3FFF) + 1))
            }
            b"VP8 " => Some((little(26, 2)? & 0x3FFF, little(28, 2)? & 0x3FFF)),
            _ => None,
        },
        "image/avif" | "image/heic" => {
            // The picture and what goes with it, such as a smaller one; it is the largest.
            let places = start.windows(4).enumerate().filter(|(_, own)| *own == b"ispe").map(|(at, _)| at);
            places
                .filter_map(|at| Some((big(at + 8, 4)?, big(at + 12, 4)?)))
                .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
        }
        "image/jpeg" => {
            let mut at = 2;
            loop {
                // Any number of FF may stand before a marker.
                while byte(at)? == 0xFF && byte(at + 1)? == 0xFF {
                    at += 1;
                }
                if byte(at)? != 0xFF {
                    return None;
                }
                match byte(at + 1)? {
                    0xC4 | 0xC8 | 0xCC => {}
                    0xC0..=0xCF => return Some((big(at + 7, 2)?, big(at + 5, 2)?)),
                    // The data starts, and no size came before it.
                    0xD9 | 0xDA => return None,
                    _ => {}
                }
                at += 2 + big(at + 2, 2)?.max(2) as usize;
            }
        }
        "image/tiff" => {
            let number = |at: usize, count: usize| if start[0] == b'I' { little(at, count) } else { big(at, count) };
            let first = number(4, 4)? as usize;
            let (mut width, mut height) = (0, 0);
            for i in 0..number(first, 2)? as usize {
                let entry = first.checked_add(2 + i * 12)?;
                let value = || number(entry + 8, if number(entry + 2, 2)? == 3 { 2 } else { 4 });
                match number(entry, 2) {
                    Some(256) => width = value()?,
                    Some(257) => height = value()?,
                    Some(_) => {}
                    None => break,
                }
            }
            Some((width, height)).filter(|&(width, height)| width > 0 && height > 0)
        }
        _ => None,
    }
}
