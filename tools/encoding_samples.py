#!/usr/bin/env python3
"""Writes conformance/encodings.txt, sentences with the bytes that Python gives them in an encoding,
conformance/codepages.txt, the characters of each encoding with one byte for each, and conformance/pairs.txt, sums of
those of the others. Run it from the root of the
repository; it changes nothing when the files are up to date."""

import pathlib

from encoding_tables import DOUBLE, SINGLE, one, pair_of, upper_half

TEXTS = [
    ("windows-1252", "cp1252", "Der Müller käme gern früher, aber die Straße ist gesperrt – „schön“ ist das nicht."),
    ("windows-1252", "cp1252", "L’élève a déjà reçu la réponse à sa question, et ça ira très bien où il est."),
    ("windows-1252", "cp1252", "El niño comió piñas en la montaña. ¿Dónde está el camión? ¡Mañana será otro día!"),
    ("windows-1252", "cp1252", "# größe in µm\nbreite = 12  # über alles\n"),
    ("windows-1252", "cp1252", "Smørrebrød på en ø, og så går vi hjem. Räksmörgås är gott."),
    ("windows-1252", "cp1252", "© 2004 Example. All rights reserved. Price: 5 €"),
    ("windows-1250", "cp1250", "Zażółć gęślą jaźń. Wszystkie ceny są podane w złotych, żeby było łatwiej."),
    ("windows-1250", "cp1250", "Příliš žluťoučký kůň úpěl ďábelské ódy, když přišel večer."),
    ("ISO-8859-2", "iso8859-2", "Książka leży na półce, a ściana jest biała. Proszę wziąć następną."),
    ("windows-1251", "cp1251", "Съешь ещё этих мягких французских булок, да выпей чаю. Привет, мир!"),
    ("windows-1251", "cp1251", "// Проверка длины строки\nint length = 0; // счётчик\n"),
    ("KOI8-R", "koi8-r", "Съешь ещё этих мягких французских булок, да выпей чаю. Привет, мир!"),
    ("IBM866", "cp866", "Файл не найден. Повторите попытку или нажмите любую клавишу."),
    ("windows-1253", "cp1253", "Καλημέρα κόσμε, αυτό είναι ένα παλιό αρχείο κειμένου με ελληνικά."),
    ("windows-1254", "cp1254", "Bu dosya eski bir Türkçe metindir; ışık, ağaç, şeker ve çiğdem."),
    ("windows-1255", "cp1255", "שלום עולם, זהו קובץ ישן עם טקסט בעברית."),
    ("windows-1256", "cp1256", "مرحبا بالعالم، هذا ملف قديم فيه نص باللغة العربية."),
    ("windows-874", "cp874", "สวัสดีชาวโลก นี่คือไฟล์ข้อความเก่าในภาษาไทย"),
    ("Shift_JIS", "cp932", "これは古いテキストファイルです。日本語の文字が入っています。"),
    ("Shift_JIS", "cp932", "// 設定ファイルを読み込む\nint value = 0;\n"),
    ("EUC-JP", "euc_jp", "これは古いテキストファイルです。日本語の文字が入っています。"),
    ("GB18030", "gb18030", "这是一个旧的文本文件，里面有简体中文的内容。"),
    ("GB18030", "gb18030", "// 读取配置文件\nint value = 0;\n"),
    ("Big5", "cp950", "這是一個舊的文字檔案，裡面有繁體中文的內容。"),
    ("EUC-KR", "cp949", "이것은 오래된 텍스트 파일입니다. 한국어 글자가 들어 있습니다."),
    ("UTF-16LE", "utf-16-le", "A plain text, größer and with 日本語.\r\n"),
    ("UTF-16BE", "utf-16-be", "A plain text, größer and with 日本語.\r\n"),
    ("UTF-32LE", "utf-32-le", "A plain text, größer and with 👍.\r\n"),
    ("UTF-32BE", "utf-32-be", "A plain text, größer and with 👍.\r\n"),
]
HEAD = """What older texts are likely to be in, and their bytes as Python's codecs write them; tools/encoding_samples.py writes
this file. A case is the encoding, the text with its line breaks as \\r and \\n, and the bytes in hexadecimal.
"""
PAGES = """The characters of the encodings that have one byte for each, by Python's codecs; tools/encoding_samples.py writes
this file. A line holds those of 16 bytes, the first line from 0x80 on, by their numbers in hexadecimal; - is none. The
bytes below are ASCII.
"""
PAIRS = """The characters of the encodings with several bytes for one, by Python's codecs; tools/encoding_samples.py writes this
file. A line is an encoding, how many bytes, how many of all such rows of bytes are one character, and the FNV-1a sum of
the characters' numbers, 4 bytes each with the lowest first and 0 for no character. The first byte goes from 0x80 on; of
the others in rows of 3 and 4 only those count that may follow, 0xA1 on behind 0x8F, and digits and 0x81 on in turn.
"""


def pairs():
    tables = {name: (codec, before, leads, trails) for name, codec, before, leads, trails in DOUBLE}

    def pair(name, lead, trail):
        codec, before, leads, trails = tables[name]
        inside = leads[0] <= lead <= leads[1] and trails[0] <= trail <= trails[1]
        return pair_of(name, codec, before, lead, trail) if inside else None

    def two(name):
        for lead in range(0x80, 0x100):
            for trail in range(0x100):
                if name == "jis_0208" and lead == 0x8E:
                    yield one(bytes([trail]), "cp932") if 0xA1 <= trail <= 0xDF else None
                else:
                    yield pair(name, lead, trail)

    digits, letters = range(0x30, 0x3A), range(0x81, 0xFF)
    names = [("Shift_JIS", "shift_jis"), ("EUC-JP", "jis_0208"), ("GB18030", "gbk"), ("Big5", "big5"), ("EUC-KR", "euc_kr")]
    rows = [(shown, 2, two(name)) for shown, name in names]
    rows.append(("EUC-JP", 3, (pair("jis_0212", b, c) for b in range(0xA1, 0xFF) for c in range(0xA1, 0xFF))))
    four = (bytes([a, b, c, d]) for a in letters for b in digits for c in letters for d in digits)
    rows.append(("GB18030", 4, (one(row, "gb18030") for row in four)))
    for shown, length, chars in rows:
        count, total = 0, 0x811C9DC5
        for char in chars:
            count += char is not None
            for byte in ord(char or "\0").to_bytes(4, "little"):
                total = (total ^ byte) * 0x01000193 & 0xFFFFFFFF
        yield f"{shown} {length} {count} {total:08X}\n"


def main():
    out = [HEAD]
    for name, codec, text in TEXTS:
        shown = text.replace("\r", "\\r").replace("\n", "\\n")
        out.append(f"=== {name}\n{shown}\n{text.encode(codec).hex(' ')}\n")
    pathlib.Path("conformance/encodings.txt").write_text("\n".join(out))
    out = [PAGES]
    for name, codec in SINGLE:
        numbers = [f"{ord(char):04X}" if char else "-" for char in upper_half(name, codec)]
        out.append(f"=== {name}\n" + "".join(" ".join(numbers[i : i + 16]) + "\n" for i in range(0, 128, 16)))
    pathlib.Path("conformance/codepages.txt").write_text("\n".join(out))
    pathlib.Path("conformance/pairs.txt").write_text(PAIRS + "\n" + "".join(pairs()))


main()
