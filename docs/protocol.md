# Engine protocol

A host starts `incant-engine` and talks to it over standard input and output. The engine opens no files, so what it
may read stays the host's decision. It ends when its input closes.

A frame is its length, then that many bytes. Numbers are 32-bit little-endian unless marked `u8`. A string is its
length in bytes, then UTF-8. A list is its count, then its items. Positions are byte offsets in the text after any
byte order mark; lines count from 0.

## Requests

Each is a number the reply repeats (not 0), an operation (`u8`), a document number the host chose, then the fields.

| Operation | Fields | Reply |
|---|---|---|
| 1 open | file name, content as a string | opened |
| 2 close | | done |
| 3 view | first line, line count | rows |
| 4 select | list of anchor and head | rows |
| 5 insert | text | rows |
| 6 line break | | rows |
| 7 erase | direction `u8` (0 backward, 1 forward), unit `u8` (0 character, 1 word, 2 line) | rows |
| 8 undo | | rows |
| 9 redo | | rows |
| 10 follow | position | places |
| 11 uses | position | places |
| 12 outline | | places |
| 13 save | | content |
| 14 saved | save number | done |

`view` sets the lines that every later reply of rows holds. `follow` answers with the declarations of the name at the
position, or with its uses when it is a declaration itself or is declared elsewhere. After `save`, the host writes the
content and sends `saved`; edits made meanwhile stay unsaved.

## Replies

Each is the request's number and a kind (`u8`). A reply the host did not ask for has number 0: rows whose colors were
a guess are sent again once they are known.

| Kind | Fields |
|---|---|
| 0 error | message |
| 1 opened | language name, line break `u8` (0 LF, 1 CRLF) |
| 2 rows | document, line count, modified `u8`, list of anchor and head, first line, list of rows |
| 3 places | what `u8` (0 declarations, 1 uses, 2 outline), name, list of places |
| 4 content | save number, content |
| 5 done | |

A row is its position, its text, a `u8` (bit 0: colors are known, bit 1: the text was cut at 20,000 bytes), and a list
of tokens: start, end, kind `u8`, in bytes from the row's start. A place is start, end, line, depth, kind `u8`, and the
line's text.

Token kinds: 0 comment, 1 string, 2 escape, 3 number, 4 keyword, 5 type, 6 function, 7 constant, 8 name, 9 property,
10 annotation, 11 directive, 12 operator, 13 punctuation. Place kinds: 0 module, 1 type, 2 function, 3 variable,
4 parameter, 5 member, 6 import, 255 use.

## Failure

A request that cannot be done gets an error and changes nothing. If the engine itself fails on a document, that
document accepts only `save` and `close` from then on; others are not affected. A frame that is malformed or larger
than 512 MiB ends the engine.
