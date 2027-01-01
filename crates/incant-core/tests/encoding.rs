//! Reading and writing older encodings, held against what Python's codecs give.

use incant_core::document::{Document, LineEdit, OpenError, Selection};
use incant_core::encoding::{Decoder, Encoder, Encoding, by_content, likely};
use incant_core::files::identify;
use incant_core::marks::Mark;
use incant_core::opening::Opening;

/// The encoding, text and bytes of each case.
fn cases() -> Vec<(&'static str, String, Vec<u8>)> {
    let cases = include_str!("../../../conformance/encodings.txt").split("\n=== ").skip(1);
    let cases = cases.map(|case| {
        let mut lines = case.lines();
        let (name, text, bytes) = (lines.next().unwrap(), lines.next().unwrap(), lines.next().unwrap());
        let bytes = bytes.split(' ').map(|byte| u8::from_str_radix(byte, 16).unwrap()).collect();
        (name, text.replace("\\r", "\r").replace("\\n", "\n"), bytes)
    });
    cases.collect()
}

fn read(encoding: Encoding, bytes: &[u8]) -> Result<(String, bool), usize> {
    let (mut decoder, mut text) = (Decoder::new(encoding), String::new());
    decoder.push(bytes, &mut text)?;
    decoder.finish()?;
    Ok((text, decoder.is_exact()))
}

fn write(encoding: Encoding, text: &str) -> Result<Vec<u8>, usize> {
    let mut bytes = Vec::new();
    Encoder::new(encoding).push(text, &mut bytes).map(|()| bytes)
}

#[test]
fn older_texts_are_known_by_their_bytes() {
    let mut wrong = Vec::new();
    for (name, text, bytes) in cases() {
        let encoding = Encoding::named(name).unwrap();
        assert_eq!(read(encoding, &bytes), Ok((text.clone(), true)), "{name}");
        assert_eq!(write(encoding, &text), Ok(bytes.clone()), "{name}");
        // Another one may have been taken when it gives the same text.
        let found = by_content(&bytes, true).map(|(found, _)| found);
        if found.is_none_or(|found| read(found, &bytes) != Ok((text.clone(), true))) {
            let all: Vec<_> = likely(&bytes, true).iter().map(|e| e.name()).collect();
            wrong.push(format!("{name}, but {all:?}: {text}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_byte_of_the_small_encodings_is_its_character() {
    let mut count = 0;
    for page in include_str!("../../../conformance/codepages.txt").split("\n=== ").skip(1) {
        let (name, numbers) = page.split_once('\n').unwrap();
        let encoding = Encoding::named(name).unwrap();
        let high =
            numbers.split_whitespace().map(|number| u32::from_str_radix(number, 16).ok().and_then(char::from_u32));
        let all: Vec<_> = (1..0x80).map(|byte| Some(char::from(byte))).chain(high).collect();
        assert_eq!(all.len(), 0xFF);
        for (byte, c) in (1..=0xFF).zip(all) {
            let text = c.map(String::from);
            assert_eq!(read(encoding, &[byte]).ok(), text.clone().map(|text| (text, true)), "{name}, {byte:#X}");
            if let Some(text) = text {
                assert_eq!(write(encoding, &text), Ok(vec![byte]), "{name}, {byte:#X}");
            }
        }
        count += 1;
    }
    assert_eq!(
        count,
        Encoding::all().filter(|encoding| encoding.is_older()).count() - 5,
        "all but the East Asian ones"
    );
}

/// All the rows of 2 to 4 bytes that may be a character, as `conformance/pairs.txt` counts them.
fn rows(name: &str, length: usize) -> Vec<Vec<u8>> {
    let (digits, letters) = (0x30..0x3A, 0x81..0xFF);
    match (name, length) {
        (_, 2) => (0x80..=0xFF).flat_map(|a| (0..=0xFF).map(move |b| vec![a, b])).collect(),
        (_, 3) => (0xA1..0xFF).flat_map(|b| (0xA1..0xFF).map(move |c| vec![0x8F, b, c])).collect(),
        _ => {
            let halves: Vec<_> = letters.flat_map(|a| digits.clone().map(move |b| [a, b])).collect();
            halves.iter().flat_map(|one| halves.iter().map(move |two| [*one, *two].concat())).collect()
        }
    }
}

#[test]
fn every_character_of_several_bytes_is_read_and_written() {
    for line in include_str!("../../../conformance/pairs.txt").split_once("\n\n").unwrap().1.lines() {
        let [name, length, count, sum] = line.split(' ').collect::<Vec<_>>()[..] else { panic!("{line}") };
        let encoding = Encoding::named(name).unwrap();
        let (fresh, encoder) = (Decoder::new(encoding), Encoder::new(encoding));
        let (mut found, mut all, mut others) = (0, 0x811C_9DC5u32, 0);
        for row in rows(name, length.parse().unwrap()) {
            let (mut decoder, mut text) = (fresh.clone(), String::new());
            let read = decoder.push(&row, &mut text).is_ok() && decoder.finish().is_ok();
            let c = text.chars().next().filter(|c| read && text.len() == c.len_utf8());
            (c.map_or(0, u32::from))
                .to_le_bytes()
                .iter()
                .for_each(|&b| all = (all ^ u32::from(b)).wrapping_mul(0x0100_0193));
            if c.is_none() {
                continue;
            }
            found += 1;
            let mut written = Vec::new();
            encoder.push(&text, &mut written).unwrap();
            assert_eq!(decoder.is_exact(), written == row, "{name}: {row:X?} is {text}, written as {written:X?}");
            if written != row {
                others += 1;
                // It is the same character all the same, and noticed wherever the bytes are cut.
                let (mut again, mut cut, mut same) = (fresh.clone(), fresh.clone(), String::new());
                again.push(&written, &mut same).unwrap();
                row.iter().for_each(|&byte| cut.push(&[byte], &mut String::new()).unwrap());
                assert!(same == text && again.is_exact() && !cut.is_exact(), "{name}: {row:X?}");
            }
        }
        assert_eq!((found.to_string().as_str(), format!("{all:08X}").as_str()), (count, sum), "{name}, {length} bytes");
        assert!(others < 500, "{name}: {others}");
    }
}

#[test]
fn of_several_pairs_the_usual_one_is_written() {
    let write = |name, text| write(Encoding::named(name).unwrap(), text);
    // Those of IBM and not the copies that NEC has, and ordinary characters rather than numerals.
    assert_eq!(write("Shift_JIS", "纊￢"), Ok(b"\xFA\x5C\x81\xCA".to_vec()));
    assert_eq!(write("Big5", "十卅"), Ok(b"\xA4\x51\xA4\xCA".to_vec()));
    // What Windows writes, which older tables of EUC-JP do not have.
    assert_eq!(write("EUC-JP", "①㈱－∥"), Ok(b"\xAD\xA1\xAD\xEA\xA1\xDD\xA1\xC2".to_vec()));
    let text = "これは日本語の文章です。①設定を開く。";
    let bytes = write("EUC-JP", text).unwrap();
    assert_eq!(likely(&bytes, true)[0].name(), "EUC-JP");
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

/// Opens bytes in parts of up to `most`.
fn open(encoding: Option<&str>, bytes: &[u8], most: usize, random: &mut Random) -> Result<Document, OpenError> {
    let mut opening = Opening::new(encoding.map(|name| Encoding::named(name).unwrap()));
    let mut rest = bytes;
    while !rest.is_empty() {
        let (part, next) = rest.split_at((1 + random.below(most)).min(rest.len()));
        opening.push(part, next.is_empty())?;
        rest = next;
    }
    opening.finish()
}

/// The bytes that a save writes, a few at a time.
fn saved(doc: &Document, most: usize) -> Result<Vec<u8>, usize> {
    let encoder = Encoder::new(doc.encoding());
    doc.check(&encoder)?;
    let (mut all, mut next) = (Vec::new(), Some(0));
    while let Some(piece) = next {
        let mut out = Vec::new();
        next = doc.write(&encoder, piece, most, &mut out)?;
        // One piece of the text may go over it, with four bytes for each of its own.
        assert!(out.len() < most + 4 * 8192, "{} bytes and not {most}", out.len());
        all.extend(out);
    }
    Ok(all)
}

#[test]
fn a_file_is_read_in_parts_and_written_as_it_was() {
    let mut random = Random(5);
    for encoding in Encoding::all() {
        let name = encoding.name();
        // Every character it has is in one text, between breaks of both kinds.
        let encoder = Encoder::new(encoding);
        let has = |c: &char| encoder.check(c.encode_utf8(&mut [0; 4])).is_ok();
        let all: Vec<char> = ('\u{80}'..='\u{FFFF}').chain("👍🏽𠀀".chars()).filter(has).collect();
        let mut text = String::new();
        for c in &all {
            text.push(*c);
            if random.below(9) == 0 {
                text.push_str(["a", "\n", "\r\n", "\r", " word\r\n"][random.below(5)]);
            }
        }
        let mut bytes = encoding.mark().to_vec();
        encoder.push(&text, &mut bytes).unwrap();
        let plain = Document::open(text.as_bytes()).unwrap();
        for most in [1, 7, 5000, 1 << 17] {
            let bytes = if most < 5000 { &bytes[..bytes.len().min(3000) / 4 * 4] } else { &bytes[..] };
            let doc = match open(Some(name), bytes, most, &mut random) {
                Ok(doc) => doc,
                // The end of a short one is within a character.
                Err(OpenError::NotIn(own, at)) if most < 5000 && own == encoding && at + 4 > bytes.len() => continue,
                Err(OpenError::NotUtf8(at)) if most < 5000 && name == "UTF-8" && at + 4 > bytes.len() => continue,
                Err(e) => panic!("{name}: {e:?}"),
            };
            assert_eq!(saved(&doc, 1 + random.below(20_000)).as_deref(), Ok(bytes), "{name}");
            if most >= 5000 {
                assert!(doc.text().to_string() == text, "{name}");
                assert_eq!(doc.line_break(), plain.line_break(), "{name}");
                assert_eq!(doc.text().line_count(), plain.text().line_count(), "{name}");
                assert_eq!(doc.has_byte_order_mark(), !encoding.mark().is_empty(), "{name}");
            }
        }
        // Unicode's own forms say when the end is missing. The older ones may end in a character of one byte.
        if name.starts_with("UTF") {
            let whole = write(encoding, "é").unwrap();
            let cut = open(Some(name), &whole[..whole.len() - 1], 9, &mut random).err();
            let refused = if name == "UTF-8" { OpenError::NotUtf8(0) } else { OpenError::NotIn(encoding, 0) };
            assert_eq!(cut, Some(refused), "{name} without its last byte");
        }
    }
}

#[test]
fn an_encoding_is_found_where_the_first_letters_beyond_ascii_are() {
    let mut random = Random(9);
    let mut wrong = Vec::new();
    for (name, text, bytes) in cases() {
        let encoding = Encoding::named(name).unwrap();
        // Behind as much ASCII as may come in one part, or nearly.
        for before in [0, 3000, 5000, 70_000, 200_000] {
            let ascii = "plain text\n".repeat(before / 11);
            let mut file = write(encoding, &ascii).unwrap();
            file.extend(&bytes);
            let doc = open(None, &file, 80_000, &mut random).unwrap();
            assert_eq!(saved(&doc, 4000), Ok(file), "{name} behind {before}");
            if doc.text().to_string() != ascii + &text {
                wrong.push((name, before, doc.encoding().name()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The name of the encoding that a file is opened in, which `identify` has to give first.
fn found(file: &[u8]) -> &'static str {
    let doc = open(None, file, 700, &mut Random(3)).unwrap();
    assert_eq!(saved(&doc, 100).as_deref(), Ok(file));
    let name = doc.encoding().name();
    assert_eq!(identify(file, true).encodings[0].name(), name, "{}", file.escape_ascii());
    assert_eq!(by_content(file, true).unwrap().0.name(), name);
    name
}

#[test]
fn a_few_signs_of_a_sentence_are_enough() {
    let western = [
        "say “Press ” now",
        "“Press ”",
        "// aHelp® Copyright© aHelp® BoardHELP®",
        "the customer’s “name” – or none…",
        "Name™ is a mark",
        "«name» 5 £",
    ];
    for text in western {
        assert_eq!(found(&write(Encoding::named("windows-1252").unwrap(), text).unwrap()), "windows-1252", "{text}");
    }
    let text = "a “Contributor” or “Larger Work” or “Covered Software”";
    assert_eq!(found(&write(Encoding::named("macintosh").unwrap(), text).unwrap()), "macintosh");
    // A byte of such a sign that stands inside a word is a letter of another encoding.
    for (name, text) in [("IBM437", "die Männer hätten Käse"), ("IBM850", "købt smør og brød på Østerbro")] {
        assert_eq!(found(&write(Encoding::named(name).unwrap(), text).unwrap()), name, "{text}");
    }
}

#[test]
fn a_file_says_what_it_is_in() {
    // Text that is guessed as another one than any here.
    let text = b"\xE4\xF6 \xE4\xDF";
    let guess = found(text);
    assert_eq!(guess, "windows-1252");
    let greek = "ISO-8859-7";
    for (start, name) in [
        ("<?xml version='1.0' encoding='ISO-8859-7'?>", greek),
        ("<?xml version = \"1.0\"\n  ENCODING = \"iso_8859-7\" standalone='yes' ?><a>", greek),
        ("<?xml version='1.0' encoding='KOI8-R'?><meta charset='ISO-8859-7'>", "KOI8-R"),
        ("<?xml version='1.0'?><html><meta charset='ISO-8859-7'>", greek),
        ("<meta charset=iso-8859-7>", greek),
        ("<meta charset=ISO-8859-7 charset=KOI8-R>", greek),
        (" \n<!doctype html><html lang=el><META\n CharSet = \"ISO-8859-7\" />", greek),
        ("<html><meta http-equiv=\"Content-Type\" content=\"text/html; charset=ISO-8859-7\">", greek),
        ("<html><meta content='text/html;charset = \"ISO-8859-7\"; a=b' http-equiv=content-type>", greek),
        ("<a title='a > <meta charset=KOI8-R>'><!-- <meta charset=KOI8-R> --><meta charset=ISO-8859-7>", greek),
        ("<meta name=charset content='KOI8-R'><meta charset=nothing><meta charset=ISO-8859-7>", greek),
        ("@charset \"ISO-8859-7\";\na {}", greek),
        ("# -*- coding: iso-8859-7 -*-\n", greek),
        ("#!/usr/bin/python\n# vim: set fileencoding=iso-8859-7 :\n", greek),
        ("\t# This is the coding of it, encoding: iso-8859-7\n", greek),
        (";; -*- mode: lisp; coding: iso-8859-7-unix; -*-\n", greek),
        ("<?php /* -*- coding: iso-8859-7 -*- */\n", greek),
        // Other names, which are those of browsers.
        ("# coding: latin-1\n", "windows-1252"),
        ("# coding: us-ascii\n", "windows-1252"),
        ("<?xml version='1.0' encoding='ISO-8859-1'?>", "windows-1252"),
        ("# coding: cp1251\n", "windows-1251"),
        ("# coding: cp437\n", "IBM437"),
        ("# coding: x-mac-roman\n", "macintosh"),
        ("# coding: gb2312\n", "GB18030"),
        // Those that say nothing, nothing that is known, or what is not true.
        ("<?xml version='1.0'?>", guess),
        ("<?xml version='1.0' encoding='ISO-8859-7", guess),
        ("<?xmlish encoding='ISO-8859-7'?>", guess),
        ("<!-- encoding='ISO-8859-7' --> <?xml encoding='ISO-8859-7'?>", guess),
        ("<?xml version='1.0' encoding='UTF-8'?>", guess),
        ("<?xml version='1.0' encoding='UTF-16'?>", guess),
        ("<?xml version='1.0' encoding=''?>", guess),
        ("<?xml version='1.0' encoding='x-user-defined'?>", guess),
        ("# coding: shift_jis\n\u{A0}", guess),
        ("<meta name=a content='text/html; charset=ISO-8859-7'>", guess),
        ("<metal charset=ISO-8859-7>", guess),
        ("a <meta charset=ISO-8859-7>", guess),
        (" @charset \"ISO-8859-7\";", guess),
        ("coding: iso-8859-7\n", guess),
        ("\n\n# coding: iso-8859-7\n", guess),
        ("# the coding is iso-8859-7\n", guess),
    ] {
        let start: Vec<u8> = start.chars().map(|c| c as u8).collect();
        assert_eq!(found(&[&start[..], text].concat()), name, "{}", start.escape_ascii());
    }
    for (name, text, bytes) in cases() {
        let head = format!("<meta charset='{name}'>");
        let file = [head.as_bytes(), &bytes].concat();
        // UTF-16 and UTF-32 do not start with one byte for each letter.
        if Encoding::named(name).unwrap().is_older() {
            let doc = open(None, &file, 100, &mut Random(3)).unwrap();
            assert_eq!(doc.text().to_string(), head + &text, "{name}");
            assert_eq!(doc.encoding().name(), if name == "ISO-8859-1" { "windows-1252" } else { name });
        }
    }
}

#[test]
fn a_name_counts_wherever_the_letters_are() {
    let head = b"<meta charset=KOI8-R>\n";
    for before in [0, 5000, 70_000, 200_000] {
        assert_eq!(found(&[&head[..], &b"plain text\n".repeat(before / 11), b"\xE4\xF6"].concat()), "KOI8-R");
    }
    // It has to be in the first 1,024 bytes with all of it.
    let at = |before: usize| found(&[&b" ".repeat(before), &b"<meta charset=KOI8-R>\xE4\xF6"[..]].concat());
    assert_eq!([at(1003), at(1004)], ["KOI8-R", "windows-1252"]);
    let at = |before: usize| found(&[&b"#"[..], &b" ".repeat(before), &b"coding:iso-8859-15\n\xE4\xF6"[..]].concat());
    assert_eq!([at(1004), at(1005)], ["ISO-8859-15", "windows-1252"]);
    // What is UTF-8, or has a mark, is that whatever it says.
    let ascii = Document::open(b"<meta charset=KOI8-R>a").unwrap();
    assert_eq!(ascii.encoding().name(), "UTF-8", "a host that opens text says so");
    assert_eq!(found("<meta charset=KOI8-R>\u{E4}".as_bytes()), "UTF-8");
    assert_eq!(found(b"\xFF\xFE<\0a\0"), "UTF-16LE");
    // A host may say another one.
    let doc = open(Some("ISO-8859-5"), b"<meta charset=KOI8-R>\xE4", 9, &mut Random(3)).unwrap();
    assert_eq!(doc.encoding().name(), "ISO-8859-5");
}

#[test]
fn a_file_of_ascii_alone_is_in_what_it_names() {
    let mut random = Random(5);
    for encoding in Encoding::all().filter(|encoding| encoding.is_older()) {
        let ascii: String = (0..=127u8).filter(|b| *b != 0).map(char::from).collect();
        assert_eq!(write(encoding, &ascii).as_deref(), Ok(ascii.as_bytes()), "{}", encoding.name());
        assert_eq!(open(Some(encoding.name()), ascii.as_bytes(), 9, &mut random).unwrap().text().to_string(), ascii);
    }
    for (start, name) in [
        ("<meta charset=KOI8-R>", "KOI8-R"),
        ("# coding: latin-1\n", "windows-1252"),
        ("<?xml version='1.0' encoding='Shift_JIS'?>", "Shift_JIS"),
        ("<?xml version='1.0' encoding='UTF-8'?>", "UTF-8"),
        ("<?xml version='1.0' encoding='UTF-16'?>", "UTF-8"),
        ("<?xml version='1.0' encoding='UTF-16LE'?>", "UTF-8"),
        ("# coding: nothing\n", "UTF-8"),
        ("a", "UTF-8"),
    ] {
        for behind in [0, 200, 70_000, 200_000] {
            let file = [start, &"b\n".repeat(behind / 2)].concat();
            assert_eq!(found(file.as_bytes()), name, "{start} and {behind}");
            // The first of what may still come is the likeliest.
            let found = identify(file.as_bytes(), false).encodings;
            assert_eq!((found[0].name(), found[found.len() - 1].name()), (name, "UTF-8"));
            // A letter of UTF-8 at the end shows that the name is wrong.
            assert_eq!(self::found((file + "\u{E9}\u{65E5}").as_bytes()), "UTF-8");
        }
    }
    // What is typed is saved in it, or refused.
    let mut doc = open(None, b"<meta charset=KOI8-R>", 5, &mut random).unwrap();
    doc.insert("\u{44F}", 0);
    assert_eq!(saved(&doc, 100).unwrap(), b"\xD1<meta charset=KOI8-R>");
    let point = doc.save_point();
    doc.saved(point);
    doc.reload(b"\xD1b", 0).unwrap();
    assert_eq!((doc.text().to_string(), doc.encoding().name()), ("\u{44F}b".to_owned(), "KOI8-R"));
    doc.insert("\u{E9}", 0);
    assert!(saved(&doc, 100).is_err());
}

#[test]
fn a_name_that_later_bytes_show_to_be_wrong_does_not_count() {
    let mut random = Random(6);
    let head = b"<?xml version='1.0' encoding='windows-1253'?>";
    // 0xAA is nothing in windows-1253.
    for between in [0, 70_000, 200_000, 1_000_000] {
        let file = [head, &b" \xE4\xF6 \xDF"[..], &b"a \xE4\r\n".repeat(between / 5), b"\xAA"].concat();
        assert_ne!(found(&file), "windows-1253", "{between}");
    }
    // Half a character at the end.
    let file = [&b"# coding: euc-kr\n"[..], &b"f\xE4\xF6 ".repeat(40_000), b"\xE4"].concat();
    let doc = open(None, &file, 100_000, &mut random).unwrap();
    assert_ne!(doc.encoding().name(), "EUC-KR");
    assert_eq!(saved(&doc, 4000), Ok(file));
    // The host is told where the one that it asks for is wrong.
    let file = [head, &b"\xE4 ".repeat(50_000)[..], b"\xAA"].concat();
    let error = open(Some("windows-1253"), &file, 100_000, &mut random).err();
    assert_eq!(error, Some(OpenError::NotIn(Encoding::named("windows-1253").unwrap(), file.len() - 1)));
}

#[test]
fn no_start_of_a_file_makes_it_fail() {
    let mut random = Random(11);
    let pieces = [
        "<?xml ",
        "encoding",
        "=",
        "\"",
        "'",
        "?>",
        "<meta",
        " charset",
        "content",
        "http-equiv",
        "content-type",
        ">",
        "/",
        "<!--",
        "-->",
        "<",
        "#",
        "coding",
        ":",
        "-*-",
        "\n",
        "koi8-r",
        "latin1",
        "@charset \"",
        ";",
        " ",
        "\u{E4}",
    ];
    for _ in 0..200_000 {
        let text: String = (0..random.below(16)).map(|_| pieces[random.below(pieces.len())]).collect();
        let bytes: Vec<u8> = text.chars().map(|c| c as u8).chain([0xE4]).collect();
        assert!(by_content(&bytes, true).is_some(), "{text}");
    }
}

#[test]
fn what_is_no_text_is_not_opened() {
    let mut random = Random(1);
    let mut fails = |encoding: Option<&str>, bytes: &[u8]| {
        let wrong = open(encoding, bytes, 9000, &mut random).err();
        // As when it comes at once.
        assert_eq!(wrong, open(encoding, bytes, 1, &mut random).err());
        wrong
    };
    let named = |name| Encoding::named(name).unwrap();
    let far = "a".repeat(10_000);
    let with = |bytes: &[u8]| [far.as_bytes(), bytes, far.as_bytes()].concat();
    assert_eq!(fails(None, b"plain"), None);
    assert_eq!(fails(None, b""), None);
    assert_eq!(fails(None, &with(b"\0")), Some(OpenError::Binary(10_000)));
    assert_eq!(fails(None, &with("é\0".as_bytes())), Some(OpenError::Binary(10_002)));
    assert_eq!(fails(None, &with(b"\x01\x02\xFF\xFE")), Some(OpenError::NotText));
    // What is UTF-8 for long and then is not may be anything, so a host has to say which.
    let mixed = with(&["é".repeat(40_000).as_bytes(), b"\xFF"].concat());
    assert_eq!(fails(None, &mixed), Some(OpenError::NotUtf8(90_000)));
    assert_eq!(fails(Some("windows-1252"), &mixed), None);
    assert_eq!(fails(Some("UTF-8"), b"\xEF\xBB\xBFa\xFF"), Some(OpenError::NotUtf8(4)));
    assert_eq!(fails(Some("UTF-8"), b"a\xC3"), Some(OpenError::NotUtf8(1)));
    assert_eq!(fails(Some("Shift_JIS"), b"ab\x82"), Some(OpenError::NotIn(named("Shift_JIS"), 2)));
    assert_eq!(fails(Some("Shift_JIS"), &with(b"\x82\x20")), Some(OpenError::NotIn(named("Shift_JIS"), 10_000)));
    assert_eq!(fails(Some("ISO-8859-7"), b"a\xFF"), Some(OpenError::NotIn(named("ISO-8859-7"), 1)));
    assert_eq!(fails(Some("UTF-16LE"), b"a\0\0\0"), Some(OpenError::NotText));
    // What comes first is told, wherever the file is cut.
    let long = "a".repeat(70_000);
    let behind = |bytes: &[u8]| [long.as_bytes(), bytes].concat();
    assert_eq!(fails(Some("UTF-8"), &behind(b"\xFF\0")), Some(OpenError::NotUtf8(70_000)));
    assert_eq!(fails(Some("UTF-8"), &behind(b"\0\xFF")), Some(OpenError::Binary(70_000)));
    assert_eq!(fails(None, &behind("é\0".as_bytes())), Some(OpenError::Binary(70_002)));
    let wide = |rest: &[u8]| [&b"a\0".repeat(70_000)[..], rest].concat();
    assert_eq!(fails(Some("UTF-16LE"), &wide(b"\0\0\0\xDC")), Some(OpenError::NotText));
    assert_eq!(fails(Some("UTF-16LE"), &wide(b"\0\xDC\0\0")), Some(OpenError::NotIn(named("UTF-16LE"), 140_000)));
    // Two pairs of bytes for one character, of which a save would write the other.
    assert_eq!(fails(Some("Shift_JIS"), b"\x81\xBE"), None);
    assert_eq!(fails(Some("Shift_JIS"), b"\x87\x9C"), Some(OpenError::NotExact(named("Shift_JIS"))));
    assert_eq!(fails(Some("Shift_JIS"), &behind(b"\x87\x9C")), Some(OpenError::NotExact(named("Shift_JIS"))));
    // Texts of DOS end in a control character.
    assert_eq!(fails(None, b"R\x81ckgabe f\x81r alle\r\n\x1A"), None);
    assert_eq!(fails(None, b"R\x81ckgabe f\x81r alle\r\n\x1A\x1A\x1A"), None);
    assert_eq!(fails(None, b"R\x81ckgabe\x7F f\x81r alle\r\n"), Some(OpenError::NotText));
    assert_eq!(fails(None, b"R\x81ckgabe\x1A f\x81r alle\r\n"), Some(OpenError::NotText));
}

#[test]
fn a_change_of_encoding_is_a_step() {
    let mut doc = Document::open("naïve €\n".as_bytes()).unwrap();
    let [latin, windows, utf8] = ["ISO-8859-1", "windows-1252", "UTF-8"].map(|name| Encoding::named(name).unwrap());
    assert_eq!(doc.set_encoding(latin, false, 0), Err("naïve ".len()));
    assert!(!doc.is_modified() && doc.encoding() == utf8);
    doc.set_encoding(utf8, false, 0).unwrap();
    assert!(!doc.is_modified(), "it is that already");
    // Only Unicode has such a mark.
    doc.set_encoding(windows, true, 0).unwrap();
    assert!(doc.is_modified() && !doc.has_byte_order_mark());
    assert_eq!(saved(&doc, 10).unwrap(), b"na\xEFve \x80\n");
    // Copies in case of a crash are UTF-8 all the same.
    assert_eq!(doc.file_pieces().collect::<String>(), "naïve €\n");
    doc.insert("日", 0);
    assert_eq!(saved(&doc, 10), Err(0));
    doc.undo();
    doc.undo();
    assert!(!doc.is_modified() && doc.encoding() == utf8);
    doc.redo();
    assert_eq!(doc.encoding(), windows);
    let point = doc.save_point();
    doc.saved(point);
    // The file is read as it was written.
    doc.reload(b"\x80 na\xEFve\n", 0).unwrap();
    assert_eq!((doc.text().to_string().as_str(), doc.encoding(), doc.is_modified()), ("€ naïve\n", windows, false));
    doc.set_encoding(utf8, true, 0).unwrap();
    assert_eq!(saved(&doc, 10).unwrap(), "\u{FEFF}€ naïve\n".as_bytes());
}

#[test]
fn utf_16_without_a_mark_is_known() {
    let known = |text: &str, big: bool| {
        let bytes = text.encode_utf16().flat_map(|unit| if big { unit.to_be_bytes() } else { unit.to_le_bytes() });
        by_content(&bytes.collect::<Vec<_>>(), true).map(|(encoding, _)| encoding.name())
    };
    // The Chinese one and the wide blank have a zero where other characters have none.
    for text in ["第一章\n　春天来了, 他们走在路上。\n", "a", "Größe\r\n"] {
        assert_eq!((known(text, false), known(text, true)), (Some("UTF-16LE"), Some("UTF-16BE")), "{text}");
    }
    let half = [&b"a\0".repeat(10)[..], &b"\0b".repeat(4), &b"\xE5\x65".repeat(6)].concat();
    for bytes in [
        &half[..],
        b"a\0\0b",
        b"a = 1\0",
        b"\0a = 1",
        b"ab\0cd",
        b"\x01\0\x02\0",
        b"a\0\0\0b\0",
        b"a\0b\0c\0\0d\0e",
        b"\0\0a\0b\0",
    ] {
        assert_eq!(by_content(bytes, true), None, "{}", bytes.escape_ascii());
    }
}

#[test]
fn a_place_counts_from_the_start_of_a_long_text() {
    let mut doc = Document::open(("a".repeat(100_000) + "日").as_bytes()).unwrap();
    let latin = Encoding::named("windows-1252").unwrap();
    assert_eq!(doc.set_encoding(latin, false, 0), Err(100_000));
    doc.erase_backward(incant_core::document::Unit::Character, 0);
    // One piece at least is written each time, also behind a mark that is longer than what was asked for.
    let wide = Document::open("\u{FEFF}a".as_bytes()).unwrap();
    assert_eq!(saved(&wide, 1).unwrap(), "\u{FEFF}a".as_bytes());
}

#[test]
fn a_file_is_read_again_in_the_encoding_of_the_document() {
    // These bytes alone would rather be in another one.
    let koi = open(Some("KOI8-R"), b"\xC1", 9, &mut Random(1)).unwrap();
    assert_ne!(likely(b"\xC1\xC2", true)[0], koi.encoding());
    let mut koi = koi;
    koi.reload(b"\xC1\xC2", 0).unwrap();
    assert_eq!((koi.text().to_string().as_str(), koi.encoding().name()), ("аб", "KOI8-R"));
    // A mark goes with its own encoding only.
    let wide = open(None, b"\xFF\xFEa\0", 9, &mut Random(1)).unwrap();
    assert!(wide.has_byte_order_mark());
    assert_eq!(wide.file_pieces().collect::<String>(), "a");
}

/// How a file is written, and what is in it.
fn state(doc: &Document) -> (&'static str, bool, &'static str, String) {
    (doc.encoding().name(), doc.has_byte_order_mark(), doc.line_break(), doc.text().to_string())
}

/// Nothing but ASCII shows no encoding, so what comes back is read as a file that is opened.
#[test]
fn an_encoding_that_is_only_presumed_is_found_again() {
    let mut random = Random(11);
    let latin = "<?xml version='1.0' encoding='ISO-8859-1'?>\n";
    let koi = latin.replace("ISO-8859-1", "KOI8-R");
    let write = |name: &str, text: &str| write(Encoding::named(name).unwrap(), text).unwrap();
    for (start, presumed) in [(latin, "windows-1252"), (&koi, "KOI8-R"), ("", "UTF-8")] {
        for before in [0, 70_000, 200_000] {
            let old = [start, &"a b\n".repeat(before / 4)].concat();
            let german = "Der M\u{FC}ller k\u{E4}me gern fr\u{FC}her\r\n";
            let wide = ("\u{FEFF}".to_owned() + &old).encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
            for (new, name) in [
                ((old.clone() + "\u{E9}\n").into_bytes(), "UTF-8"),
                (("\u{FEFF}".to_owned() + &old).into_bytes(), "UTF-8"),
                ([koi.as_bytes(), old.as_bytes(), &write("KOI8-R", "Привет, мир: старый текст")].concat(), "KOI8-R"),
                ([latin.as_bytes(), old.as_bytes(), &write("windows-1252", german)].concat(), "windows-1252"),
                // Named, and found wrong late.
                ([koi.as_bytes(), old.as_bytes(), "\u{65E5}".as_bytes()].concat(), "UTF-8"),
                (wide, "UTF-16LE"),
                (old.replace("1.0", "1.1").into_bytes(), presumed),
                ((koi.clone() + &old).into_bytes(), "KOI8-R"),
                (b"a".to_vec(), "UTF-8"),
                (Vec::new(), "UTF-8"),
            ] {
                let mut doc = open(None, old.as_bytes(), 50_000, &mut random).unwrap();
                doc.select(&[Selection::cursor(doc.text().len())]);
                // Letters that are in no file.
                doc.insert("\u{E9}", 0);
                let first = state(&doc);
                assert_eq!(first.0, presumed);
                let anew = open(None, &new, 50_000, &mut random).map(|doc| state(&doc));
                if let Ok(anew) = &anew
                    && before == 0
                {
                    assert_eq!(anew.0, name);
                }
                for whole in [true, false, true] {
                    let read = if whole { doc.reload(&new, 0) } else { reload_in_parts(&mut doc, &new, &mut random) };
                    let Ok(anew) = &anew else {
                        assert_eq!(read.err(), open(None, &new, 50_000, &mut random).err());
                        break;
                    };
                    read.unwrap();
                    assert_eq!((&state(&doc), doc.is_modified()), (anew, false), "{presumed}, {before}, {name}");
                    assert!(saved(&doc, 1 << 20).as_ref() == Ok(&new));
                    doc.undo();
                    assert_eq!(state(&doc), first);
                    doc.redo();
                    assert_eq!(&state(&doc), anew);
                    // What is read again after `undo` is in what it was before.
                    doc.undo();
                }
            }
        }
    }
}

/// What the text at hand starts with, too, is not held, and yet is read once more.
#[test]
fn a_file_read_again_may_be_found_to_have_a_wrong_name() {
    let old = [&b"# coding: windows-1253\n"[..], &b"a b\n".repeat(50_000)].concat();
    let new = [&old[..], b" \xE4\xF6 \xDF", &b"a \xE4\r\n".repeat(20_000), b"\xAA"].concat();
    let anew = state(&open(None, &new, 50_000, &mut Random(3)).unwrap());
    assert_ne!(anew.0, "windows-1253");
    for seed in 1..9 {
        let mut doc = open(None, &old, 50_000, &mut Random(seed)).unwrap();
        assert_eq!(doc.encoding().name(), "windows-1253");
        reload_in_parts(&mut doc, &new, &mut Random(seed)).unwrap();
        assert!(state(&doc) == anew && saved(&doc, 1 << 20).as_ref() == Ok(&new));
    }
}

#[test]
fn an_encoding_that_was_shown_or_chosen_stays() {
    let mut random = Random(12);
    let ascii = b"# coding: latin-1\n";
    let new = "# coding: latin-1\n\u{E9}".as_bytes();
    let reloaded = |doc: &mut Document| {
        doc.reload(new, 0).unwrap();
        let read = doc.encoding().name();
        doc.undo();
        read
    };
    // Given with the file, or shown by its bytes.
    let mut doc = open(Some("windows-1252"), ascii, 5, &mut random).unwrap();
    assert_eq!(reloaded(&mut doc), "windows-1252");
    let mut doc = open(None, b"# coding: latin-1\n\xE9 \xE8", 5, &mut random).unwrap();
    assert_eq!(reloaded(&mut doc), "windows-1252");
    let mut doc = open(None, b"\xEF\xBB\xBFa", 5, &mut random).unwrap();
    assert_eq!(doc.reload(b"\xE9", 0), Err(OpenError::NotUtf8(0)));
    // Text is UTF-8, as the host says.
    let mut doc = Document::open(ascii).unwrap();
    assert_eq!(doc.reload(b"\xE9", 0), Err(OpenError::NotUtf8(0)));
    doc.reload(b"# coding: koi8-r\n", 0).unwrap();
    assert_eq!(doc.encoding().name(), "UTF-8");
    assert_eq!(doc.reload(b"\xE9", 0), Err(OpenError::NotUtf8(0)));
    // The file has what is typed in the document already.
    let mut doc = open(None, b"a", 5, &mut random).unwrap();
    doc.insert("\u{E9}", 0);
    assert_eq!(doc.reload("\u{E9}a".as_bytes(), 0), Ok(vec![]));
    assert_eq!(doc.reload(b"\xE9", 0), Err(OpenError::NotUtf8(0)));

    // A save shows it once it is written, when more than ASCII is in it.
    let mut doc = open(None, ascii, 5, &mut random).unwrap();
    let point = doc.save_point();
    doc.saved(point);
    doc.insert("\u{E9}", 0);
    let state = doc.save_point();
    assert_eq!(reloaded(&mut doc), "UTF-8", "the save may have failed");
    doc.insert("a", 0);
    doc.saved(state);
    assert_eq!(reloaded(&mut doc), "windows-1252");
    // Not when the text is in another one by now.
    let mut doc = open(None, ascii, 5, &mut random).unwrap();
    doc.insert("\u{E9}", 0);
    let state = doc.save_point();
    doc.reload(b"a", 0).unwrap();
    doc.saved(state);
    doc.reload(b"\xE9 \xE8", 0).unwrap();
    assert_ne!(doc.encoding().name(), "UTF-8");

    // The one that it is in may be chosen, too, which is no step and holds wherever `undo` and `redo` bring it back.
    let mut doc = open(None, ascii, 5, &mut random).unwrap();
    doc.reload(b"# coding: koi8-r\n", 0).unwrap();
    let coming = doc.begin_reload();
    doc.set_encoding(doc.encoding(), false, 0).unwrap();
    assert!(!doc.is_modified() && !doc.is_as_before(&coming), "what comes is read in another way");
    assert_eq!(reloaded(&mut doc), "KOI8-R");
    doc.undo();
    assert_eq!((doc.encoding().name(), reloaded(&mut doc)), ("windows-1252", "UTF-8"));
    doc.undo();
    let mut doc = open(None, ascii, 5, &mut random).unwrap();
    doc.reload(b"# coding: koi8-r\n", 0).unwrap();
    doc.set_encoding(doc.encoding(), false, 0).unwrap();
    doc.undo();
    doc.redo();
    assert_eq!(reloaded(&mut doc), "KOI8-R");
    // Another one is a step, and before it nothing was chosen.
    let mut doc = open(None, ascii, 5, &mut random).unwrap();
    doc.set_encoding(Encoding::named("KOI8-R").unwrap(), false, 0).unwrap();
    assert_eq!(reloaded(&mut doc), "KOI8-R");
    doc.undo();
    assert_eq!(reloaded(&mut doc), "UTF-8");
}

/// Written back, some pairs of bytes would be others, and very much text is not read twice.
#[test]
fn a_wrong_name_is_refused_where_the_text_cannot_be_read_again() {
    let mut random = Random(13);
    let file = |pair: &[u8]| {
        let words = b"\xE4\xE5 na\xE4\x76e x ".repeat(20);
        [&b"# coding: shift_jis\n"[..], &words, pair, &b" \xE4\xE5 abc".repeat(15_000), b" \xFF x"].concat()
    };
    for most in [5000, 70_000, 200_000] {
        let doc = open(None, &file(b""), most, &mut random).unwrap();
        assert_ne!(doc.encoding().name(), "Shift_JIS");
        assert_eq!(saved(&doc, 4000), Ok(file(b"")));
        let twice = file(b"\xED\x40");
        let wrong = OpenError::NotIn(Encoding::named("Shift_JIS").unwrap(), twice.len() - 3);
        assert_eq!(open(None, &twice, most, &mut random).err(), Some(wrong));
    }
    for (length, is_read) in [((1 << 22) - 1000, true), ((1 << 22) + 70_000, false)] {
        let start = b"# coding: windows-1253\n\xE4\xF6 \xDF ";
        let file = [&start[..], &b"a b\n".repeat(length / 4), b"\xAA"].concat();
        assert_eq!(open(None, &file, 1 << 20, &mut random).is_ok(), is_read, "{length}");
    }
}

#[test]
fn the_same_encoding_again_is_no_step() {
    let mut doc = Document::open(b"a").unwrap();
    doc.insert("x", 0);
    // A byte order mark is none where the encoding has none.
    let older = Encoding::named("KOI8-R").unwrap();
    doc.set_encoding(older, false, 0).unwrap();
    doc.set_encoding(older, true, 0).unwrap();
    assert!(!doc.has_byte_order_mark());
    doc.undo();
    assert_eq!((doc.encoding().name(), doc.text().to_string().as_str()), ("UTF-8", "xa"));
    doc.set_encoding(doc.encoding(), false, 0).unwrap();
    doc.undo();
    assert_eq!(doc.text().to_string(), "a");
}

/// Reads a file again in parts of random sizes.
fn reload_in_parts(doc: &mut Document, mut file: &[u8], random: &mut Random) -> Result<Vec<LineEdit>, OpenError> {
    let mut coming = doc.begin_reload();
    loop {
        let most = [9, 40_000, file.len() + 1][random.below(3)];
        let (part, rest) = file.split_at(random.below(most.min(file.len() + 1)));
        doc.reload_part(&mut coming, part, rest.is_empty())?;
        if rest.is_empty() {
            return Ok(doc.finish_reload(coming, usize::MAX, 0)?.unwrap());
        }
        file = rest;
    }
}

/// However a file is cut, it becomes what it does when it is read again at once, with what is on it and with undo.
#[test]
fn a_file_is_read_again_in_parts() {
    let mut random = Random(77);
    let lines = ["one\n", "one\n", "\n", "\r\n", "Größe\r\n", "Größe\n", "  two é\n", "é", "\r", "è"];
    let names = ["UTF-8", "UTF-8", "UTF-16LE", "windows-1252", "UTF-32BE"];
    let mut equal = [0; 2];
    for round in 0..3000 {
        let encoding = Encoding::named(names[random.below(names.len())]).unwrap();
        let count = [6, 60, 30_000][usize::from(round % 3 > 0) + usize::from(round % 60 == 0)];
        let mut old: Vec<&str> = (0..random.below(count)).map(|_| lines[random.below(lines.len())]).collect();
        let first = old.concat();
        for _ in 0..random.below(4) {
            let at = [random.below(old.len() + 1), old.len()][random.below(2)];
            match random.below(3) {
                0 => _ = old.drain(at..(at + random.below(4)).min(old.len())),
                1 => old.insert(at, lines[random.below(lines.len())]),
                _ => old.extend((0..random.below(count)).map(|_| "more\n")),
            }
        }
        let mark = |random: &mut Random| if random.below(4) == 0 { encoding.mark() } else { b"" };
        let file = |mark: &[u8], text: &str| [mark, &write(encoding, text).unwrap()].concat();
        let (first, last) = (file(mark(&mut random), &first), file(mark(&mut random), &old.concat()));
        let mut whole = open(Some(encoding.name()), &first, first.len() + 1, &mut random).unwrap();
        let places = [0; 6].map(|_| whole.text().clamp(random.below(whole.text().len() + 1)));
        let selections = [0, 2].map(|i| Selection { anchor: places[i], head: places[i + 1] });
        let (start, end) = (places[4].min(places[5]) as u32, places[4].max(places[5]) as u32);
        whole.select(&selections);
        whole.set_marks(1, &[Mark { start, end, id: 1, layer: 1, changed: false }]);
        let mut parts = open(Some(encoding.name()), &first, 50_000, &mut random).unwrap();
        parts.select(&selections);
        parts.set_marks(1, whole.marks());
        let edits = whole.reload(&last, 0).unwrap();
        assert_eq!(reload_in_parts(&mut parts, &last, &mut random).unwrap(), edits, "round {round}");
        equal[usize::from(first == last)] += 1;
        for step in ["reload", "undo", "redo"] {
            match step {
                "undo" => assert_eq!(whole.undo(), parts.undo(), "round {round}"),
                "redo" => assert_eq!(whole.redo(), parts.redo(), "round {round}"),
                _ => {}
            }
            let state = |doc: &Document| (doc.selections().to_vec(), doc.marks().to_vec(), doc.line_break());
            assert_eq!(state(&whole), state(&parts), "round {round}, {step}");
            let wanted = if step == "undo" { &first } else { &last };
            assert_eq!(saved(&parts, 1 << 20).as_ref(), Ok(wanted), "round {round}, {step}");
            assert!(saved(&whole, 1 << 20).as_ref() == Ok(wanted) && whole.is_modified() == parts.is_modified());
            let anew = open(Some(encoding.name()), wanted, 50_000, &mut random).unwrap();
            assert_eq!(parts.line_break(), anew.line_break(), "round {round}, {step}");
        }
    }
    assert!(equal[0] > 1000 && equal[1] > 100, "{equal:?}");
}

/// What comes behind the first difference may be what the text goes on with there, too.
#[test]
fn a_file_with_more_at_its_start_is_read_again_in_parts() {
    let old = "a".repeat(200_000);
    for new in ["b".to_owned() + &old, "a\n".to_owned() + &old, old.replacen('a', "é", 1)] {
        let mut doc = Document::open(old.as_bytes()).unwrap();
        reload_in_parts(&mut doc, new.as_bytes(), &mut Random(9)).unwrap();
        assert!(doc.text().to_string() == new, "{:?}", &new[..4]);
    }
}

#[test]
fn a_part_that_is_refused_leaves_the_document() {
    let mut doc = Document::open("é one\n".as_bytes()).unwrap();
    for (file, wanted) in [
        (&b"\xC3\xA9 on\xFF"[..], OpenError::NotUtf8(5)),
        (b"\xC3\xA9 one\n\0", OpenError::Binary(7)),
        (b"\xC3\xA9 one\n\xC3", OpenError::NotUtf8(7)),
    ] {
        for seed in 1..20 {
            let refused = reload_in_parts(&mut doc, file, &mut Random(seed));
            assert_eq!(refused.unwrap_err(), wanted, "{}", file.escape_ascii());
        }
        assert_eq!((doc.text().to_string().as_str(), doc.is_modified()), ("é one\n", false));
    }
    // What is too large is not taken either, and nothing is once the text is another one.
    let mut coming = doc.begin_reload();
    doc.reload_part(&mut coming, "é one\ntwo".as_bytes(), true).unwrap();
    assert_eq!(coming.len(), 10);
    assert_eq!(doc.finish_reload(coming, 9, 0), Ok(None));
    let coming = doc.begin_reload();
    doc.move_heads(true, incant_core::motion::Motion::Character, 1, false);
    assert!(doc.is_as_before(&coming));
    doc.insert("x", 0);
    assert!(!doc.is_as_before(&coming));
    let coming = doc.begin_reload();
    doc.set_encoding(Encoding::named("UTF-16LE").unwrap(), true, 0).unwrap();
    assert!(!doc.is_as_before(&coming), "the bytes would be read in another one");
}

/// What a file has in common with the text is not held, and yet is part of its length.
#[test]
fn the_length_of_a_file_that_comes_in_parts_is_known() {
    let old = "some words\n".repeat(50_000);
    let mut doc = Document::open(old.as_bytes()).unwrap();
    let file = old.clone() + "more\n";
    let mut coming = doc.begin_reload();
    assert!(coming.is_empty());
    for (number, part) in file.as_bytes().chunks(100_000).enumerate() {
        let so_far = number * 100_000 + part.len();
        doc.reload_part(&mut coming, part, so_far == file.len()).unwrap();
        assert_eq!(coming.len(), so_far);
    }
    assert_eq!(doc.finish_reload(coming, file.len() - 1, 0), Ok(None));
}

/// One byte beyond ASCII may be anything, so what comes next is waited for.
#[test]
fn the_encoding_does_not_go_by_the_first_part_alone() {
    // The first word is one letter, and that byte alone would rather be a French word.
    let encoding = Encoding::named("windows-1251").unwrap();
    let file = write(encoding, &"а также старый текст.\n".repeat(20)).unwrap();
    assert_eq!(likely(&file[..2], true)[0].name(), "windows-1252");
    for before in [0, 100_000] {
        let file = [&b"plain\n".repeat(before / 6)[..], &file].concat();
        for most in [2, 100, file.len()] {
            let doc = open(None, &file, most, &mut Random(1)).unwrap();
            assert_eq!(doc.encoding(), encoding, "parts of {most} behind {before} bytes");
        }
    }
}

#[test]
fn a_line_break_counts_wherever_the_file_is_cut() {
    for length in (1 << 16) - 3..(1 << 16) + 3 {
        for start in ["", "é"] {
            let file = start.to_owned() + &"x".repeat(length - start.len()) + "\r\n";
            for most in [1 << 15, 1 << 20] {
                let doc = open(None, file.as_bytes(), most, &mut Random(3)).unwrap();
                assert_eq!(doc.line_break(), "\r\n", "{length} bytes in front, parts of {most}");
            }
        }
    }
}

/// What tells one encoding from another may stand anywhere in a long text.
#[test]
fn a_long_text_is_known_by_few_words() {
    let first = |bytes: &[u8]| likely(bytes, true).first().map(|encoding| encoding.name());
    let plain = "a line of a program that is all ASCII;\n".repeat(1500);
    let german = [plain.as_bytes(), b"// Der M\xFCller k\xE4me gern fr\xFCher\n"].concat();
    assert_eq!(first(&german), Some("windows-1252"));
    // Without a blank, a word is cut where enough is read, here inside of a character.
    let japanese = [b"x".to_vec(), b"\x82\xB1\x82\xEA\x82\xCD".repeat(5000)].concat();
    assert_eq!(first(&japanese), Some("Shift_JIS"));
    // One byte far behind that is no text in an encoding rules it out.
    let ruled_out = likely(&[&japanese[..], b" \xFF"].concat(), true);
    assert!(!ruled_out.is_empty() && !ruled_out.contains(&Encoding::named("Shift_JIS").unwrap()));
    let russian = b"\xFD\xF2\xEE \xF1\xF2\xE0\xF0\xFB\xE9 \xF2\xE5\xEA\xF1\xF2 ".repeat(2000);
    assert_eq!(first(&russian), Some("windows-1251"));
}
