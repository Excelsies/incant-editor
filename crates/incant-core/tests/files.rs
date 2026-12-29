//! What files are by their first bytes.

use incant_core::files::{Class, Identity, identify};

/// Whether the first bytes are all there are makes no difference to these.
fn is(start: &[u8]) -> (Class, &'static str, (u32, u32)) {
    let Identity { class, media, size, .. } = identify(start, false);
    (class, media, size)
}

fn bytes(parts: &[&[u8]]) -> Vec<u8> {
    let mut all = parts.concat();
    // A real file goes on.
    all.resize(all.len().max(300), 0);
    all
}

#[test]
fn pictures_are_known_with_their_sizes() {
    use Class::Picture;
    let png = bytes(&[b"\x89PNG\r\n\x1A\n\0\0\0\x0DIHDR", &640u32.to_be_bytes(), &480u32.to_be_bytes()]);
    assert_eq!(is(&png), (Picture, "image/png", (640, 480)));
    assert_eq!(is(&png[..20]), (Picture, "image/png", (0, 0)), "cut before the size ends");
    assert_eq!(is(&bytes(&[b"GIF89a\x40\x01\xC8\0"])), (Picture, "image/gif", (320, 200)));
    // An EXIF block, a table and then the frame. A table of another kind is none.
    let frame =
        [&b"\xFF\xE1\0\x08Exif\0\0\xFF\xFF\xC4\0\x04\0\0"[..], b"\xFF\xC2\0\x11\x08\x04\x38\x07\x80\x03"].concat();
    assert_eq!(is(&bytes(&[b"\xFF\xD8", &frame])), (Picture, "image/jpeg", (1920, 1080)));
    assert_eq!(is(&bytes(&[b"\xFF\xD8\xFF\xDA\0\x08", &frame])), (Picture, "image/jpeg", (0, 0)));
    assert_eq!(is(&[b"\xFF\xD8", &frame[..12]].concat()), (Picture, "image/jpeg", (0, 0)));
    let webp = |rest: &[u8]| bytes(&[b"RIFF\x99\0\0\0WEBP", rest]);
    let lossy = webp(b"VP8 \x99\0\0\0\0\0\0\x9D\x01\x2A\x20\x03\x58\x42");
    assert_eq!(is(&lossy), (Picture, "image/webp", (800, 600)));
    let lossless = 799u32 | 599 << 14;
    assert_eq!(is(&webp(&[b"VP8L\x99\0\0\0\x2F", &lossless.to_le_bytes()[..]].concat())).2, (800, 600));
    assert_eq!(is(&webp(b"VP8X\x0A\0\0\0\0\0\0\0\x1F\x03\0\x57\x02\0")).2, (800, 600));
    let bmp = |header: &[u8]| bytes(&[b"BM\x99\0\0\0\0\0\0\0\x36\0\0\0", header]);
    assert_eq!(is(&bmp(b"\x28\0\0\0\x20\0\0\0\xF0\xFF\xFF\xFF")), (Picture, "image/bmp", (32, 16)));
    assert_eq!(is(&bmp(b"\x0C\0\0\0\x20\0\x10\0")).2, (32, 16));
    let icon = bytes(&[b"\0\0\x01\0\x02\0", &[16, 16], &[0; 14], &[0, 0], &[0; 14]]);
    assert_eq!(is(&icon), (Picture, "image/x-icon", (256, 256)));
    let entry = |tag: u16, kind: u16, value: u32| {
        [&tag.to_le_bytes()[..], &kind.to_le_bytes(), &1u32.to_le_bytes(), &value.to_le_bytes()].concat()
    };
    let tiff = [&b"II*\0\x08\0\0\0\x03\0"[..], &entry(254, 4, 0), &entry(256, 3, 1024), &entry(257, 4, 768)].concat();
    assert_eq!(is(&bytes(&[&tiff])), (Picture, "image/tiff", (1024, 768)));
    let turned = b"MM\0*\0\0\0\x08\0\x02\x01\0\0\x03\0\0\0\x01\x04\0\0\0\x01\x01\0\x04\0\0\0\x01\0\0\x03\0";
    assert_eq!(is(&bytes(&[turned])).2, (1024, 768));
    assert_eq!(is(b"II*\0\xFF\xFF\xFF\xFF").2, (0, 0), "a list past the end");
    let avif = bytes(&[
        b"\0\0\0\x20ftypavif\0\0\0\0",
        b"ispe\0\0\0\0\0\0\0\x40\0\0\0\x40",
        b"ispe\0\0\0\0\0\0\x04\0\0\0\x02\0",
    ]);
    assert_eq!(is(&avif), (Picture, "image/avif", (1024, 512)));
    assert_eq!(is(&bytes(&[b"8BPS\0\x01\0\0\0\0\0\0\0\x03\0\0\x01\0\0\0\x02\0"])).2, (512, 256));
}

#[test]
fn other_files_are_known() {
    let cases: [(&[u8], Class, &str); 34] = [
        (b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n", Class::Pdf, "application/pdf"),
        (b"\0\x01\x02 %PDF-1.4\n", Class::Pdf, "application/pdf"),
        (b"PK\x03\x04\x14\0a.pdf%PDF-1.4\n", Class::Archive, "application/zip"),
        (b"\xEF\xBB\xBF\r\n%PDF-1.4\n1 0 obj\n", Class::Pdf, "application/pdf"),
        (b"GIF87a\x40\x01\xC8\0\0", Class::Picture, "image/gif"),
        (b"\n%PDF-1.4\n", Class::Pdf, "application/pdf"),
        (b"ID3\x04\0", Class::Sound, "audio/mpeg"),
        (b"\xFF\xFB\x90\x64\0", Class::Sound, "audio/mpeg"),
        (b"RIFF\x99\0\0\0WAVEfmt ", Class::Sound, "audio/wav"),
        (b"FORM\0\0\0\x99AIFF", Class::Sound, "audio/aiff"),
        (b"OggS\0\x02\0\0", Class::Sound, "audio/ogg"),
        (b"\0\0\0\x20ftypM4A \0", Class::Sound, "audio/mp4"),
        (b"fLaC\0", Class::Sound, "audio/flac"),
        (b"\0\0\0\x20ftypisom\0", Class::Video, "video/mp4"),
        (b"\0\0\0\x14ftypqt  \0", Class::Video, "video/quicktime"),
        (b"\x1A\x45\xDF\xA3\x9F\x42\x82\x84webm", Class::Video, "video/webm"),
        (b"\x1A\x45\xDF\xA3\xA3\x42\x82\x88matroska", Class::Video, "video/x-matroska"),
        (b"RIFF\x99\0\0\0AVI LIST", Class::Video, "video/x-msvideo"),
        (b"PK\x03\x04\x14\0", Class::Archive, "application/zip"),
        (b"\x1F\x8B\x08\0", Class::Archive, "application/gzip"),
        (b"BZh91AY&SY\0", Class::Archive, "application/x-bzip2"),
        (b"\xFD7zXZ\0\0", Class::Archive, "application/x-xz"),
        (b"\x28\xB5\x2F\xFD\0", Class::Archive, "application/zstd"),
        (b"7z\xBC\xAF\x27\x1C\0", Class::Archive, "application/x-7z-compressed"),
        (b"wOF2\0\x01", Class::Font, "font/woff2"),
        (b"\0\x01\0\0\0\x0F", Class::Font, "font/ttf"),
        (b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1", Class::Office, "application/x-ole-storage"),
        (
            b"PK\x03\x04\x14\0[Content_Types].xml\0PK\x03\x04word/document.xml",
            Class::Office,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (
            b"PK\x03\x04\x14\0mimetypeapplication/vnd.oasis.opendocument.textPK",
            Class::Office,
            "application/vnd.oasis.opendocument.text",
        ),
        (b"\x7FELF\x02\x01", Class::Binary, "application/x-elf"),
        (b"MZ\x90\0\x03\0", Class::Binary, "application/vnd.microsoft.portable-executable"),
        (b"SQLite format 3\0\x10", Class::Binary, "application/vnd.sqlite3"),
        (b"\x01\x02\0\xFF", Class::Binary, "application/octet-stream"),
        (b"\x01\x02\x03\0\xFF\xC0", Class::Binary, "application/octet-stream"),
    ];
    for (start, class, media) in cases {
        let found = identify(&bytes(&[start]), true);
        assert_eq!((found.class, found.media), (class, media), "{}", start.escape_ascii());
        assert!(found.encodings.is_empty(), "{}", start.escape_ascii());
    }
    let mut tar = vec![0; 600];
    tar[..100].fill(b'n');
    tar[540..545].copy_from_slice(b"%PDF-");
    tar[257..262].copy_from_slice(b"ustar");
    assert_eq!(is(&tar), (Class::Archive, "application/x-tar", (0, 0)));
    // A PDF starts within 1024 bytes.
    let far = |before: usize| is(&[&vec![0; before][..], b"%PDF-1.7\n"].concat()).0;
    assert_eq!((far(1019), far(1020)), (Class::Pdf, Class::Binary));
    // What bzip2 packs may have no byte here that a text has not.
    assert_eq!(is(b"BZh91AY&SYabcdefgh").1, "application/x-bzip2");
}

#[test]
fn a_text_is_one_whatever_it_begins_with() {
    let encodings = |start: &[u8]| identify(start, true).encodings.iter().map(|e| e.name()).collect::<Vec<_>>();
    let texts = [
        "",
        "BMW and MZ",
        "MZ is short",
        "The first line is %PDF-1.7 in such a file",
        "// © 2024\nif (s.startsWith('%PDF-')) {}",
        "```\n%PDF-1.7\n```",
        "ID3 tags are read here",
        "GIF87a is old",
        "wOFF is a font",
        "The ftyp box",
        "fLaC is a sound",
        "MZ\tRT\tIntensity\n101.5\t3.2\t9000\n",
        "MZ\u{E9} text",
        "ID3\nID3v2\n",
        "ID3 tags\r\n\u{1A}",
        "MZ is a word\r\n\u{1A}\u{1A}",
        "BM\u{1B}\u{1B}\u{1B}\u{1B}",
        "GIF89",
        "RIFF is a word",
        "ID",
        "<html>",
        "PK",
        "a\u{1B}[0m",
    ];
    for text in texts {
        assert_eq!(is(text.as_bytes()), (Class::Text, "text/plain", (0, 0)), "{text:?}");
        assert_eq!(encodings(text.as_bytes()), ["UTF-8"], "{text:?}");
    }
    assert_eq!(encodings(b"\xFF\xFEa\0"), ["UTF-16LE"]);
    let german = encodings(b"Der M\xFCller k\xE4me gern fr\xFCher, aber die Stra\xDFe ist gesperrt.");
    assert!(german[0] == "windows-1252" && german.len() > 1, "{german:?}");
    let drawings = [
        "<svg>",
        "<?xml version=\"1.0\"?>\n<!-- <a> -->\n<!DOCTYPE svg>\n<svg xmlns=\"\">",
        "\u{FEFF} <svg\n",
        "<?a [?>\n<svg>",
        "<!DOCTYPE svg>\n<svg x=\"[\">",
        "<!DOCTYPE svg [\n<!ENTITY a \"[b>\">\n]>\n<svg >",
    ];
    for text in drawings {
        assert_eq!(is(text.as_bytes()), (Class::Text, "image/svg+xml", (0, 0)), "{text:?}");
        let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(is(&wide), (Class::Text, "image/svg+xml", (0, 0)), "{text:?} in UTF-16");
    }
    for text in ["<svgs>", "<html><svg>", "<!-- <svg>"] {
        assert_eq!(is(text.as_bytes()).1, "text/plain", "{text:?}");
    }
}

#[test]
fn no_bytes_make_it_fail() {
    let mut state = 7u64;
    let mut next = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    let starts: [&[u8]; 12] = [
        b"\x89PNG\r\n\x1A\n",
        b"\xFF\xD8\xFF",
        b"GIF89a",
        b"II*\0",
        b"MM\0*",
        b"\0\0\x01\0",
        b"RIFF\0\0\0\0WEBPVP8 ",
        b"RIFF\0\0\0\0WEBPVP8X",
        b"BM\0\0\0\0\0\0\0\0",
        b"\0\0\0\0ftypavifispe",
        b"8BPS\0",
        b"",
    ];
    for _ in 0..200_000 {
        let mut start = starts[next(starts.len())].to_vec();
        let few = next(3) == 0;
        (0..next(60)).for_each(|_| start.push(if few { [0, 0xFF, 1][next(3)] } else { next(256) as u8 }));
        start.truncate(next(start.len() + 1).max(next(start.len() + 1)));
        identify(&start, next(2) == 0);
    }
}
