#!/usr/bin/env python3
"""Writes the tables of crates/incant-core/src/encoding/ from Python's own codecs, which follow the mappings that the
Unicode Consortium publishes. EUC-JP has the characters that Windows and web browsers read in it, which are those of
Shift_JIS in another order, with the ones that NEC added. Run it from the root of the repository; it changes nothing when they are up to date."""

import pathlib

OUT = pathlib.Path("crates/incant-core/src/encoding")
# The name a host sees, and Python's name.
SINGLE = [
    ("windows-1252", "cp1252"),
    ("ISO-8859-1", "latin-1"),
    ("ISO-8859-15", "iso8859-15"),
    ("windows-1250", "cp1250"),
    ("ISO-8859-2", "iso8859-2"),
    ("windows-1251", "cp1251"),
    ("KOI8-R", "koi8-r"),
    ("KOI8-U", "koi8-u"),
    ("ISO-8859-5", "iso8859-5"),
    ("windows-1253", "cp1253"),
    ("ISO-8859-7", "iso8859-7"),
    ("windows-1254", "cp1254"),
    ("ISO-8859-9", "iso8859-9"),
    ("windows-1255", "cp1255"),
    ("ISO-8859-8", "iso8859-8"),
    ("windows-1256", "cp1256"),
    ("ISO-8859-6", "iso8859-6"),
    ("windows-1257", "cp1257"),
    ("ISO-8859-13", "iso8859-13"),
    ("windows-1258", "cp1258"),
    ("windows-874", "cp874"),
    ("ISO-8859-3", "iso8859-3"),
    ("ISO-8859-4", "iso8859-4"),
    ("ISO-8859-10", "iso8859-10"),
    ("ISO-8859-14", "iso8859-14"),
    ("ISO-8859-16", "iso8859-16"),
    ("macintosh", "mac-roman"),
    ("IBM437", "cp437"),
    ("IBM850", "cp850"),
    ("IBM852", "cp852"),
    ("IBM855", "cp855"),
    ("IBM857", "cp857"),
    ("IBM858", "cp858"),
    ("IBM862", "cp862"),
    ("IBM866", "cp866"),
]
# The file, Python's name, the bytes before the pair, and the first and last of its first and second bytes.
DOUBLE = [
    ("shift_jis", "cp932", b"", (0x81, 0xFC), (0x40, 0xFC)),
    ("jis_0208", "euc_jp", b"", (0xA1, 0xFE), (0xA1, 0xFE)),
    ("jis_0212", "euc_jp", b"\x8f", (0xA1, 0xFE), (0xA1, 0xFE)),
    ("gbk", "gb18030", b"", (0x81, 0xFE), (0x40, 0xFE)),
    ("big5", "cp950", b"", (0x81, 0xFE), (0x40, 0xFE)),
    ("euc_kr", "cp949", b"", (0x81, 0xFE), (0x41, 0xFE)),
]


def one(raw, codec):
    try:
        text = raw.decode(codec)
    except UnicodeDecodeError:
        return None
    return text if len(text) == 1 else None


def pair_of(name, codec, before, lead, trail):
    """The character of a pair in one of the tables, None where there is none."""
    if name == "jis_0208":
        # The same rows of 94 characters, two of them to a first byte.
        row, cell = lead - 0xA1, trail - 0xA1
        first = row // 2 + (0x81 if row < 62 else 0xC1)
        second = cell + 0x9F if row % 2 else cell + 0x40 + (cell >= 63)
        return one(bytes([first, second]), "cp932")
    char = one(before + bytes([lead, trail]), codec)
    # The wide tilde, which Python takes for the one of ASCII.
    return "\uff5e" if name == "jis_0212" and char == "~" else char


def upper_half(name, codec):
    """The characters of the bytes from 0x80 on, None where there is none."""
    chars = []
    for byte in range(0x80, 0x100):
        char = one(bytes([byte]), codec)
        # Windows leaves some bytes without a character. As on the web, they are the control characters of that number.
        if char is None and name.startswith("windows-"):
            char = chr(byte) if byte < 0xA0 else None
        chars.append(char)
    return chars


def single(name, codec):
    chars = [char or "\ufffd" for char in upper_half(name, codec)]
    return "".join(c if c.isprintable() and c != "\ufffd" and not is_mark(c) else f"\\u{{{ord(c):X}}}" for c in chars)


def is_mark(char):
    import unicodedata

    # Marks and what is written from right to left would mix up the source.
    return unicodedata.category(char)[0] == "M" or unicodedata.bidirectional(char) in ("R", "AL", "RLE", "LRE")


def main():
    lines = [
        "//! The upper halves of encodings with one byte for each character; `tools/encoding_tables.py` writes this file.",
        "",
        "#[rustfmt::skip]",
        "pub(super) const SINGLE: &[(&str, &str)] = &[",
    ]
    lines += [f'    ("{name}", "{single(name, codec)}"),' for name, codec in SINGLE]
    (OUT / "single.rs").write_text("\n".join(lines) + "\n];\n")
    for name, codec, before, (first, last), (from_, to) in DOUBLE:
        table = bytearray()
        for lead in range(first, last + 1):
            for trail in range(from_, to + 1):
                char = pair_of(name, codec, before, lead, trail)
                code = ord(char) if char and ord(char) < 0x10000 else 0
                table += code.to_bytes(2, "little")
        (OUT / f"{name}.bin").write_bytes(table)
    # GB18030 writes what is in none of its pairs with four bytes, in order; each run is where one starts.
    runs, expected = [], None
    for number in range(39420):
        a, rest = divmod(number, 12600)
        b, rest = divmod(rest, 1260)
        c, d = divmod(rest, 10)
        char = one(bytes([0x81 + a, 0x30 + b, 0x81 + c, 0x30 + d]), "gb18030")
        code = ord(char) if char else None
        if code != expected:
            runs.append((number, code or 0))
        expected = code + 1 if code is not None else None
    (OUT / "gb18030.rs").write_text(
        "//! Where runs of characters with four bytes start; `tools/encoding_tables.py` writes this file.\n\n"
        "/// The number of the first four bytes of a run, and its character; 0 where there is none.\n"
        "#[rustfmt::skip]\n"
        "pub(super) const RUNS: &[(u16, u16)] = &[\n"
        + "".join(
            "    " + ", ".join(f"({n}, 0x{c:X})" for n, c in runs[i : i + 8]) + ",\n" for i in range(0, len(runs), 8)
        )
        + "];\n"
    )


if __name__ == "__main__":
    main()
