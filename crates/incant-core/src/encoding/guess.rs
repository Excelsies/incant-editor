//! Which encoding some bytes are likely to be in. Most bytes are text in many of the older ones, and only some files name
//! their own.

use super::{Decoder, Encoding, Next, UTF_8, by_name};
use crate::files::before_end_signs;
use crate::sort::by_key;
use std::borrow::Cow;

/// How many a host is told of.
const MOST: usize = 6;
/// Bytes that are read as text to see how well they read.
const ENOUGH: usize = 8 * 1024;

/// How well a text reads, from 0 on. Text without any letter beyond ASCII is 0.
type Score = i64;

/// The letters beyond ASCII of a few languages, those that a text has most of first. Two encodings read the same bytes as
/// letters of one script, and only the right one gives those of one language.
const LANGUAGES: [&str; 29] = [
    // German, French, Spanish, Italian, Portuguese, Catalan, Dutch, Swedish and Finnish, Danish and Norwegian, Icelandic.
    "üäößéà",
    "éèàêçôûîùëïâœ",
    "óáíéñúü",
    "àèùòéì",
    "ãçáéíóõêâàúôü",
    "óàèéíçòúïü",
    "ëéïèöüê",
    "äöåéü",
    "åøæéóòô",
    "áðíóéúæöþý",
    // Polish, Czech, Slovak, Hungarian, Slovene and Croatian, Romanian, Turkish.
    "ąęłóżśćńź",
    "íáéěýřžščůúťóďň",
    "áíéýžčúšťôľóňďäĺŕ",
    "éáöóüíőúű",
    "čšžćđ",
    "ăîțșâţş",
    "ışğüöçâî",
    // Estonian, Lithuanian, Latvian, Vietnamese.
    "äõüöšž",
    "ėšųžįčąūę",
    "āīēšūņļžķģč",
    "đươăâêôàáãèéìíòóõùúý",
    // Russian, Ukrainian, Bulgarian, Serbian.
    "оеаинтсрвлкмдпуяыьгзбчйхжшюцщэёфъ",
    "оаиніврткесдлпмузьяйбгчхцжюєшїфщґ",
    "аеиотнрсвлпдкмзуъбщягчжхцшйфюь",
    "аиоенртсувкпмдјзлгбчшћцжњфљђхџ",
    "αοιετνσρηπκμλςυάέόήίδγχώωφθύβξζψ",
    "יוהלאתרבשמנדחפקםטכעןסגזצךףץ",
    "ايلنمرتبةعدسفقكهحجشصطخذضأىئءغثزظإآؤ",
    "านรอกเงมยลวดทส่้ตะบัิ็ีคปหึืุูแโใไพขจชฃซญฐณถธผฝฟภศษฬฮำ์ฯๆ",
];

/// What stands beside words, not in them.
const SIGNS: &str = "\u{A0}«»„“”‘’‚‹›–—…•·§©®™°€£¡¿±×²³½¼¾№µ";

fn is_east_asian(encoding: Encoding) -> bool {
    matches!(encoding.name(), "Shift_JIS" | "EUC-JP" | "GB18030" | "Big5" | "EUC-KR")
}

/// The score of a pair of bytes in an East Asian encoding: high for the characters in daily use, which stand together in
/// it, and higher for kana and Hangul, which no text in another language has. It counts for the two bytes, which would
/// be two letters elsewhere.
fn weight_of_pair(encoding: Encoding, c: char, bytes: &[u8]) -> Score {
    let &[first, second] = bytes else { return -3 * bytes.len() as Score };
    let is_daily = match encoding.name() {
        "Shift_JIS" => (0x88..=0x97).contains(&first),
        "EUC-JP" => (0xB0..=0xCF).contains(&first),
        "GB18030" => (0xB0..=0xD7).contains(&first) && second >= 0xA1 || first == 0xA3,
        "Big5" => (0xA4..=0xC6).contains(&first),
        _ => (0xB0..=0xC8).contains(&first) && second >= 0xA1,
    };
    match c {
        '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FF60}' => 12,
        '\u{3040}'..='\u{30FF}' if encoding.name().ends_with("JIS") || encoding.name() == "EUC-JP" => 16,
        '\u{AC00}'..='\u{D7A3}' if is_daily => 14,
        _ if is_daily => 12,
        _ => -6,
    }
}

/// How often an encoding is used, in hundredths that its score is changed by.
fn custom(encoding: Encoding) -> Score {
    match encoding.name() {
        "windows-1252" => 120,
        name if name.starts_with("windows") => 110,
        name if name.starts_with("IBM") => 90,
        _ => 100,
    }
}

/// Whether a sign stands where it does in a sentence. Such a one tells as much as a letter.
fn is_in_place(sign: char, before: char, after: char) -> bool {
    match sign {
        '“' | '„' | '«' | '‘' | '‹' | '¿' | '¡' => before.is_whitespace() && after.is_alphanumeric(),
        '”' | '»' | '›' | '®' | '™' => before.is_alphanumeric() && !after.is_alphanumeric(),
        _ => false,
    }
}

/// Scripts that do not stand together in a word.
fn script(c: char) -> u8 {
    match c {
        '×' | '÷' => 0,
        'a'..='z' | 'A'..='Z' | '\u{C0}'..='\u{24F}' | '\u{1E00}'..='\u{1EFF}' => 1,
        '\u{370}'..='\u{3FF}' => 2,
        '\u{400}'..='\u{52F}' => 3,
        '\u{590}'..='\u{5FF}' => 4,
        '\u{600}'..='\u{6FF}' => 5,
        '\u{E00}'..='\u{E7F}' => 6,
        '\u{300}'..='\u{36F}' => 1,
        _ => 0,
    }
}

/// How well the text reads: how it uses each character beyond ASCII beside the two around it, and how well its letters
/// go together as those of one language.
fn score_letters(text: &str) -> Score {
    let (mut before, mut sum) = (' ', 0);
    // The letters that stand in words, small, and how many of each.
    let mut letters: Vec<(char, Score)> = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let after = chars.peek().copied().unwrap_or(' ');
        if c.is_ascii() {
            before = c;
            continue;
        }
        let own = script(c);
        let is_alone = !before.is_alphabetic() && !after.is_alphabetic();
        if own != 0 {
            let is_mixed = [before, after].iter().any(|&other| script(other) != 0 && script(other) != own);
            sum -= if is_mixed { 9 } else { 0 };
            if c.is_uppercase() {
                sum -= match () {
                    // Behind a small letter, or between a capital and a small one, which is no word.
                    () if before.is_lowercase() || before.is_uppercase() && after.is_lowercase() => 7,
                    // Few texts are written in capitals.
                    () if before.is_uppercase() => 2,
                    () => 0,
                };
            }
            let small = c.to_lowercase().next().unwrap_or(c);
            match letters.iter_mut().find(|(known, _)| *known == small) {
                _ if is_alone => sum += 1,
                Some((_, count)) => *count += 1,
                None => letters.push((small, 1)),
            }
        } else {
            sum += match c {
                '\u{80}'..='\u{9F}' => -20,
                _ if is_in_place(c, before, after) => 6,
                // A sign in the middle of a word is a letter of another encoding; an apostrophe is not.
                '’' | '·' | '\u{A0}' => 2,
                _ if SIGNS.contains(c) => {
                    if before.is_alphabetic() && after.is_alphabetic() {
                        -6
                    } else {
                        2
                    }
                }
                // Frames are made of many.
                '\u{2500}'..='\u{259F}' if !before.is_alphabetic() && !after.is_alphabetic() => 2,
                _ => -4,
            };
        }
        before = c;
    }
    let in_language = |language: &&str| -> Score {
        let weight = |letter: char| match language.chars().position(|own| own == letter) {
            Some(0..=4) => 7,
            Some(5..=11) => 6,
            Some(_) => 5,
            None => -4,
        };
        letters.iter().map(|&(letter, count)| weight(letter) * count).sum()
    };
    sum + LANGUAGES.iter().map(in_language).max().unwrap_or(0)
}

/// The text of some bytes in an encoding, and how well it reads; nothing when they are no text in it.
fn read(encoding: Encoding, sample: &[u8], is_whole: bool) -> Option<(String, Score)> {
    let decoder = Decoder::reading(encoding);
    let (mut at, mut text, mut pairs) = (0, String::new(), 0);
    let is_east_asian = is_east_asian(encoding);
    while at < sample.len() {
        match decoder.next(&sample[at..]) {
            Next::Char(c, length) => {
                if is_east_asian && !c.is_ascii() {
                    pairs += weight_of_pair(encoding, c, &sample[at..at + length]);
                }
                text.push(c);
                at += length;
            }
            Next::More if !is_whole => break,
            Next::More | Next::Wrong => return None,
        }
    }
    let score = if is_east_asian { pairs } else { score_letters(&text) };
    Some((text, score * custom(encoding) / 100))
}

/// The words that are not all ASCII, each with what ends it, as many as are enough. No encoding here has one of the bytes
/// up to `/` inside of a character, so none is cut but the last. The second one says whether that is whole.
fn telling(sample: &[u8], is_whole: bool) -> (Cow<'_, [u8]>, bool) {
    if sample.len() <= ENOUGH {
        return (sample.into(), is_whole);
    }
    let mut words = Vec::with_capacity(ENOUGH);
    for word in sample.split_inclusive(|&byte| byte <= b'/').filter(|word| !word.is_ascii()) {
        let room = ENOUGH - words.len();
        if word.len() >= room {
            words.extend_from_slice(&word[..room]);
            return (words.into(), false);
        }
        words.extend_from_slice(word);
    }
    (words.into(), is_whole)
}

/// Whether the bytes are text in an encoding.
fn is_in(encoding: Encoding, sample: &[u8], is_whole: bool) -> bool {
    let decoder = Decoder::reading(encoding);
    let mut at = 0;
    while at < sample.len() {
        match decoder.next(&sample[at..]) {
            Next::Char(_, length) => at += length,
            Next::More => return !is_whole,
            Next::Wrong => return false,
        }
    }
    true
}

/// The older encodings that the first bytes of a file may be in, the likeliest first, at most `MOST`. The one that they
/// name goes before all others. Of those that read them as the same text, only the first in the order of
/// `Encoding::all`. The last character may be cut when that is not the whole.
pub fn likely(start: &[u8], is_whole: bool) -> Vec<Encoding> {
    likely_beside(by_name(start), start, is_whole)
}

/// The same for bytes from anywhere in a file, with the encoding that its start names.
fn likely_beside(named: Option<Encoding>, sample: &[u8], is_whole: bool) -> Vec<Encoding> {
    let mut found: Vec<(Encoding, String, Score)> = Vec::new();
    let (words, ends) = telling(sample, is_whole);
    for encoding in named.into_iter().chain(Encoding::all()).filter(|encoding| encoding.is_older()) {
        if let Some((text, score)) = read(encoding, &words, ends)
            && !found.iter().any(|(_, own, _)| *own == text)
            && (words.len() == sample.len() || is_in(encoding, sample, is_whole))
        {
            found.push((encoding, text, if named == Some(encoding) { Score::MAX } else { score }));
        }
    }
    // The highest score comes first.
    by_key(&mut found, |&(.., score)| !(score as u64 ^ 1 << 63));
    found.truncate(MOST);
    found.into_iter().map(|(encoding, ..)| encoding).collect()
}

/// Whether bytes are none of a text: control characters but those that some texts have, and those that end texts
/// of DOS.
fn has_controls(bytes: &[u8]) -> bool {
    before_end_signs(bytes).iter().any(|&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B) || b == 0x7F)
}

/// Which of UTF-16 and UTF-32 the bytes are in without saying so. In most such texts many characters, blanks and line
/// breaks at least, have zeros in the same places, and no other byte is zero.
fn wide(sample: &[u8], is_whole: bool) -> Option<Encoding> {
    let zeros = |every: usize, at: usize| {
        let units = sample.chunks_exact(every);
        let count = units.len();
        (units.filter(|unit| unit[at] == 0).count(), count)
    };
    let four = [0, 1, 2, 3].map(|at| zeros(4, at));
    let most = |(zeros, count): (usize, usize)| count > 0 && zeros * 10 >= count * 9;
    let name = if most(four[3]) && most(four[2]) && !most(four[0]) {
        "UTF-32LE"
    } else if most(four[0]) && most(four[1]) && !most(four[3]) {
        "UTF-32BE"
    } else {
        let (first, second) = (zeros(2, 0), zeros(2, 1));
        let is_ascii = |byte: u8| matches!(byte, b'\t' | b'\n' | b'\r' | b' '..=b'~');
        let (pairs, _) = sample.as_chunks::<2>();
        // Units that are ASCII, with the byte that is not 0 at this place. In a text of one byte for each character that
        // has a zero somewhere, most of the others would be two of them.
        let is_text = |at: usize| {
            let narrow = pairs.iter().filter(|unit| unit[1 - at] == 0 && is_ascii(unit[at])).count();
            let two = pairs.iter().filter(|unit| unit.iter().all(|&byte| is_ascii(byte))).count();
            narrow * 20 >= first.1.max(1) && two * 2 <= first.1 - narrow
        };
        // A few characters, such as the Chinese one, have a zero at the other place.
        let few = |zeros: usize| zeros <= 1 + first.1 / 10;
        match (first.0, second.0) {
            (wrong, right) if few(wrong) && wrong < right && is_text(0) => "UTF-16LE",
            (right, wrong) if few(wrong) && wrong < right && is_text(1) => "UTF-16BE",
            _ => return None,
        }
    };
    let encoding = Encoding::named(name)?;
    let (text, _) = read(encoding, sample, is_whole)?;
    (!has_controls(text.as_bytes())).then_some(encoding)
}

/// A form of Unicode that the first bytes of a text say themselves, by a byte order mark, whose length goes with it, or
/// by zeros where only UTF-16 and UTF-32 have them.
pub(crate) fn of_unicode(sample: &[u8], is_whole: bool) -> Option<(Encoding, usize)> {
    // UTF-32 goes first: the mark of UTF-16 is the start of its own, and a zero is no text.
    let marked = ["UTF-32LE", "UTF-32BE", "UTF-16LE", "UTF-16BE", "UTF-8"].into_iter().filter_map(Encoding::named);
    if let Some(encoding) = marked.into_iter().find(|encoding| sample.starts_with(encoding.mark())) {
        return Some((encoding, encoding.mark().len()));
    }
    if sample.contains(&0) { wide(sample, is_whole).map(|encoding| (encoding, 0)) } else { None }
}

/// What a text is in by its first bytes, and the length of the byte order mark it starts with. `is_whole` says that
/// these are all. Nothing when they are not text.
pub fn by_content(start: &[u8], is_whole: bool) -> Option<(Encoding, usize)> {
    let found = of_unicode(start, is_whole);
    if found.is_some() || start.contains(&0) {
        return found;
    }
    by_bytes(by_name(start), start, is_whole).map(|encoding| (encoding, 0))
}

/// What a text without a mark and zeros is in by bytes from anywhere in it, and by the encoding that its start names.
pub(crate) fn by_bytes(named: Option<Encoding>, sample: &[u8], is_whole: bool) -> Option<Encoding> {
    let is_utf8 = match std::str::from_utf8(sample) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && !is_whole,
    };
    if is_utf8 {
        // ASCII is the same in all of them, but what is typed in it is not.
        let older = named.filter(|encoding| encoding.is_older() && sample.is_ascii());
        return Some(older.unwrap_or(UTF_8));
    }
    if has_controls(sample) {
        return None;
    }
    likely_beside(named, sample, is_whole).first().copied()
}
