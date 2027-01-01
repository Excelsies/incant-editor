use super::super::tests::{made, name_from, numbers, told};
use super::super::{CodeReader, FamilyReader, Kept};
use super::*;
use crate::navigation::types::names::MAX_NAME;
use crate::syntax::for_file;
use std::path::Path;

#[path = "../../../../build/sources.rs"]
mod sources;

/// An index with some files, of which a few were replaced and taken away, and the files.
fn some_index(random: &mut impl FnMut(usize) -> usize, count: usize) -> (TypeIndex, Vec<(u32, String, String)>) {
    let mut index = TypeIndex::new();
    let mut files: Vec<(u32, String, String)> = Vec::new();
    for _ in 0..count {
        let file = random(count) as u32 * 3;
        files.retain(|known| known.0 != file);
        if random(5) == 0 {
            index.forget(file);
            continue;
        }
        let (name, text) = made(random);
        assert!(index.give(file, &name, for_file(&name), &text));
        files.push((file, name, text));
    }
    (index, files)
}

/// The bytes of an index, written in parts of about `amount`.
fn written(index: &mut TypeIndex, amount: usize) -> Vec<u8> {
    let (mut writer, mut bytes) = (IndexWriter::new(index), Vec::new());
    loop {
        let mut part = Vec::new();
        let is_last = writer.write(index, amount, &mut part);
        bytes.extend(part);
        if is_last {
            return bytes;
        }
    }
}

/// Reads bytes in parts of `size`, of which each step looks at `amount`.
fn read(bytes: &[u8], size: usize, amount: usize) -> Result<TypeIndex, StoreError> {
    let mut reader = IndexReader::new(bytes.len());
    for part in bytes.chunks(size) {
        assert!(reader.push(part));
        while !reader.advance(amount)? {}
    }
    if bytes.is_empty() {
        reader.advance(1)?;
    }
    Ok(reader.finish().expect("a whole index"))
}

fn error(bytes: &[u8]) -> Option<StoreError> {
    read(bytes, usize::MAX, usize::MAX).err()
}

/// The answers to all that can be asked about some files.
fn answers(index: &mut TypeIndex, files: &[(u32, String, String)]) -> Vec<String> {
    let mut all = Vec::new();
    for (file, name, text) in files {
        let code = CodeReader::of(name, for_file(name), text).expect("a file");
        let starts =
            text.char_indices().filter(|&(at, c)| c.is_alphabetic() && !text[..at].ends_with(char::is_alphanumeric));
        let names: Vec<_> = starts.map(|(at, _)| name_from(text, at)).collect();
        for at in &names {
            all.push(format!("{:?}", index.ask(&code, *file, at.clone())));
        }
        for declared in names.iter().step_by(5) {
            let Some(mut reader) = FamilyReader::new(index, *file, declared.start) else { continue };
            while !reader.advance(index, 1000) {}
            let mut left = usize::MAX;
            let verdicts =
                index.judge(&code, *file, &reader.finish(), names.iter().cloned(), &mut left, &mut Kept::default());
            all.push(format!("{verdicts:?}"));
        }
        let mut places = Vec::new();
        index.named(&text[names[1].clone()], for_file(name), NO_FILE, 0, usize::MAX, &mut places);
        all.push(format!("{places:?}"));
    }
    all
}

#[test]
fn an_index_that_is_read_back_answers_as_before() {
    let mut random = numbers(5);
    for round in 0..60 {
        let (mut index, mut files) = some_index(&mut random, 1 + round);
        let bytes = written(&mut index, 1 + random(400));
        assert_eq!(bytes, written(&mut index, usize::MAX / 2));
        let mut back = read(&bytes, 1 + random(300), 1 + random(300)).expect("an index");
        assert_eq!(told(&mut index), told(&mut back));
        assert_eq!(answers(&mut index, &files), answers(&mut back, &files));
        assert_eq!(written(&mut back, 100), bytes);
        // Files that come later meet the names and types that are there.
        for _ in 0..5 {
            let (file, (name, text)) = (random(3 * round + 3) as u32, made(&mut random));
            assert!(index.give(file, &name, for_file(&name), &text) && back.give(file, &name, for_file(&name), &text));
            files.retain(|known| known.0 != file);
            files.push((file, name, text));
        }
        assert_eq!(told(&mut index), told(&mut back));
        assert_eq!(answers(&mut index, &files), answers(&mut back, &files));
        // Nothing holds a name that no file has.
        files.iter().for_each(|known| back.forget(known.0));
        assert_eq!((back.sizes().names, back.len()), (0, 0));
    }
}

#[test]
fn stamps_stay_with_their_files() {
    let mut index = TypeIndex::new();
    for (file, stamp) in [(7, *b"12345678"), (2, [0xFF; 8]), (4, [0; 8])] {
        let mut reader = super::super::TypeReader::new("A.java", for_file("A.java"), "class A { }").expect("a file");
        while !reader.advance("class A { }", 1) {}
        index.put(file, reader, stamp);
    }
    let back = read(&written(&mut index, 1), 1, 1).expect("an index");
    let wanted = vec![(7, *b"12345678"), (2, [0xFF; 8]), (4, [0; 8])];
    assert_eq!((index.stamps().collect::<Vec<_>>(), back.stamps().collect::<Vec<_>>()), (wanted.clone(), wanted));
}

#[test]
fn damaged_bytes_are_refused() {
    let (mut index, _) = some_index(&mut numbers(9), 12);
    let bytes = written(&mut index, usize::MAX / 2);
    assert_eq!(error(&bytes), None);
    for at in 0..bytes.len() {
        let mut other = bytes.clone();
        other[at] ^= 1 << (at % 8);
        let in_version = (MARK..LINE.len()).contains(&at);
        let wanted = if in_version { StoreError::OtherVersion } else { StoreError::Damaged };
        assert_eq!(error(&other), Some(wanted), "byte {at}");
        assert_eq!(error(&bytes[..at]), Some(StoreError::Damaged), "{at} bytes");
    }
    assert_eq!(error(&[&bytes[..], &[0]].concat()), Some(StoreError::Damaged));
    assert_eq!(error(&[&bytes[..], &bytes].concat()), Some(StoreError::Damaged));
    let mut reader = IndexReader::new(3);
    assert!(!reader.push(b"four"));
}

/// Bytes with a sum that fits, whatever they hold, or nothing when they are refused before that.
fn with_sum(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = IndexReader::new(bytes.len() + 1);
    reader.push(bytes);
    while !matches!(reader.stage, Stage::Sum) {
        let length = reader.piece().ok()??;
        reader.at += length;
    }
    Some([&bytes[..reader.at], &reader.sum.0.to_le_bytes()].concat())
}

#[test]
fn bytes_that_somebody_made_do_no_harm() {
    let mut random = numbers(3);
    let (mut refused, mut taken) = (0, 0);
    for round in 0..6000 {
        let (mut index, files) = some_index(&mut random, 1 + round % 7);
        let mut bytes = written(&mut index, usize::MAX / 2);
        for _ in 0..1 + random(3) {
            let at = LINE.len() + random(bytes.len() - LINE.len());
            // Numbers near those that are there lead to other things that are.
            bytes[at] = match random(4) {
                0 => random(256) as u8,
                1 => bytes[at].wrapping_add(1),
                2 => bytes[at].wrapping_sub(1),
                _ => bytes[LINE.len() + random(bytes.len() - LINE.len())],
            };
        }
        let made = with_sum(&bytes).and_then(|bytes| read(&bytes, 1000, 1000).ok());
        let Some(mut index) = made else {
            refused += 1;
            continue;
        };
        taken += 1;
        answers(&mut index, &files);
        for (file, name, text) in &files {
            index.give(*file, name, for_file(name), text);
        }
        answers(&mut index, &files);
        let bytes = written(&mut index, usize::MAX / 2);
        assert_eq!(read(&bytes, 1000, 1000).map(|mut back| told(&mut back)), Ok(told(&mut index)));
        index.clear();
    }
    assert!(refused > 500 && taken > 500, "{refused} refused, {taken} taken");
}

#[test]
fn counts_that_nothing_stands_behind_take_no_memory() {
    let huge = [LINE.as_bytes(), &[0xFF; 8]].concat();
    let mut reader = IndexReader::new(usize::MAX);
    reader.push(&huge);
    assert_eq!(reader.advance(usize::MAX), Ok(true));
    assert!(reader.bytes.capacity() < 1000 && reader.index.sizes().bytes < 1000);
    // A record whose length goes over the largest number, or that lacks its head.
    for count in [u32::MAX, 0, 1, 9] {
        let file = [&0u32.to_le_bytes()[..], &1u32.to_le_bytes(), &[0; 4], &count.to_le_bytes(), &[0; 36]].concat();
        assert!(error(&[LINE.as_bytes(), &file].concat()).is_some());
    }
}

/// Members and supertypes before those of the first type would belong to none.
#[test]
fn all_members_of_a_file_belong_to_a_type() {
    let mut index = TypeIndex::new();
    assert!(index.give(1, "A.java", for_file("A.java"), "class A extends B implements C { int a; int b; int c; }"));
    let words = index.files[0].1.words();
    let mut refused = 0;
    for at in 0..words.len() {
        let mut other: Box<[u32]> = words.into();
        other[at] = 1;
        match Record::from_words(other, 100) {
            Some(record) => {
                assert_eq!(
                    (record.members_of(0), record.supers(0).count()),
                    (0..record.member_count(), 2),
                    "word {at}"
                );
            }
            None => refused += 1,
        }
    }
    assert!(refused > 2);
    // Nor are there any without a type.
    let nothing = [0; 10];
    assert!(Record::from_words(nothing.into(), 100).is_some());
    assert!(Record::from_words([&nothing[..], &[0; 5]].concat().into(), 100).is_none());
}

#[test]
fn each_name_and_file_is_there_once() {
    let mut index = TypeIndex::new();
    for file in [0x1122_3344, 0x1122_3355] {
        assert!(index.give(file, "A.java", for_file("A.java"), "class Ab { int xy; int yz; }"));
    }
    let bytes = written(&mut index, usize::MAX / 2);
    let at = |name: &[u8]| bytes.windows(4).position(|w| w == [&[2, 0], name].concat()).expect("a name");
    let mut twice = bytes.clone();
    twice[at(b"yz") + 2..][..2].copy_from_slice(b"xy");
    assert_eq!(with_sum(&bytes), Some(bytes.clone()));
    assert_eq!(with_sum(&twice), None);
    // Also when no file has the number that is too much then.
    let files = bytes.windows(4).position(|w| w == 0x1122_3344u32.to_le_bytes()).expect("a file");
    let last = index.sizes().names as u32;
    twice[files..].as_chunks_mut().0.iter_mut().filter(|w| **w == last.to_le_bytes()).for_each(|w| w[0] -= 1);
    assert_eq!(with_sum(&twice), None);
    let second = bytes.windows(4).position(|w| w == 0x1122_3355u32.to_le_bytes()).expect("a file");
    for number in [0x1122_3344, NO_FILE] {
        let mut other = bytes.clone();
        other[second..][..4].copy_from_slice(&number.to_le_bytes());
        assert_eq!(with_sum(&other), None, "{number:x}");
    }
}

#[test]
fn a_name_has_a_limit() {
    let mut index = TypeIndex::new();
    let long = "n".repeat(MAX_NAME);
    assert!(index.give(1, "A.java", for_file("A.java"), &format!("class A {{ int {long}; }}")));
    let mut bytes = written(&mut index, usize::MAX / 2);
    assert_eq!(with_sum(&bytes), Some(bytes.clone()));
    let at = bytes.windows(4).position(|w| w[2..] == *b"nn").expect("a name");
    bytes[at..][..2].copy_from_slice(&(MAX_NAME as u16 + 1).to_le_bytes());
    bytes.insert(at + 2, b'n');
    assert_eq!(with_sum(&bytes), None);
}

/// Whoever changes how files are read does not have to think of it: any change of the sources is another version.
#[test]
fn the_version_changes_with_any_source() {
    let mut files = sources::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).expect("the sources");
    let own = sources::number(&files);
    assert_eq!(LINE, format!("incant-types {} {own:016x}\n", env!("CARGO_PKG_VERSION")));
    for name in ["navigation/types/read.rs", "navigation/words.rs", "syntax/lexer.rs", "lib.rs"] {
        assert!(files.iter().any(|file| file.0 == name), "{name}");
    }
    for at in 0..files.len() {
        if let Some(last) = files[at].1.pop() {
            assert_ne!(sources::number(&files), own, "{}", files[at].0);
            files[at].1.push(last);
        }
        files[at].0.push('x');
        assert_ne!(sources::number(&files), own, "{}", files[at].0);
        files[at].0.pop();
    }
    let last = files.pop();
    assert!(last.is_some() && sources::number(&files) != own);
}
