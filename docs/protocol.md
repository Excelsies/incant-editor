# Engine protocol

A host starts `incant-engine` and talks to it over standard input and output. The engine opens no files, so what it
may read stays the host's decision. It ends when its input closes.

To keep memory low, a host starts the engine when the first document opens, ends it when the last one closes, and sets
this in its environment, so that memory goes back to the system as soon as a request is done with it:

    GLIBC_TUNABLES=glibc.malloc.mmap_threshold=131072:glibc.malloc.trim_threshold=131072:glibc.malloc.arena_max=1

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
| 15 move | direction `u8` (0 backward or up, 1 forward or down), unit `u8` (0 character, 1 word, 2 line edge, 3 line, 4 document), count, extend `u8` | rows |
| 16 pick | position, unit `u8` (0 cursor, 1 word, 2 line, 4 document), add `u8` | rows |
| 17 copy | | copied |
| 18 find | text, options `u8` (bit 0: match case, bit 1: whole words, bit 2: regular expression) | places |
| 19 lines | action `u8` (0 indent, 1 outdent, 2 toggle comment, 3 move up, 4 move down, 5 duplicate, 6 delete) | rows |
| 20 scan | name, file name, content as a string | places |
| 21 rescue | | content |
| 25 bracket | position | bracket |
| 26 folds | | folds |
| 27 type | text of one keystroke | rows |
| 28 replace | text, options `u8` as in find, new text, scope `u8` (0 everywhere, 1 the selections) | rows |

`view` sets the lines that every later reply of rows holds, at most 2,000. `follow` answers with the declarations of the name at the
position, or with its uses when it is a declaration itself or is declared elsewhere. After `save`, the host writes the
content and sends `saved`; edits made meanwhile stay unsaved.

`move` moves every head by `count` units, and the anchors with them unless it extends. By characters and without
extending, a selection only becomes a cursor at the side it moves to. Backward to the line edge goes
to the first character that is not a blank, then to the line's start. Up and down keep the column, counted in
characters, across shorter lines. `pick` selects the word or line at the position, or all of the text, or puts a
plain cursor there; with `add` it keeps the other selections. A line break in the text to find matches both
kinds. `find` marks nothing: a host selects the
places it wants, and an insert then replaces them all in one undo step. `lines` acts on every line a selection
touches; with plain cursors only, indent goes in at the cursors, up to the next stop. By characters and words, `move`
goes at most 1,000 at once.

When the engine fails on a document, every request for it gets an error but `close` and `rescue`; other documents are
not affected. `rescue` answers with
the text as it stands, which may miss part of the last edit: a host offers it as a copy and never writes it over the
file. Its save number names no save.

A host reads replies while it sends: the engine takes no more requests while an answer waits to be read.

A position inside a character or a line break counts as the one before it. A reply holds at most 10,000 places. A file
over 256 MiB does not open, one paste adds at most 64 MiB over all cursors, and `follow` and `outline` refuse a file
over 32 MiB.

`scan` finds the uses of a name in a file that is not open; its document number means nothing. A use that declares the
name has the kind of what it declares. To find all uses in a project, a host starts a second engine, so that typing
does not wait, and sends it the files whose bytes hold the name, a few at a time. The host ends that engine to cancel.

`type` does what a key does, and `insert` puts in text as it is, for pasting. The text of the Enter key is a line break.
An opening bracket or quote brings its partner, except in comments and strings and before a word, another opening mark
or a quote; an apostrophe after a letter stays single. Around a selection the two marks are put. Typing the closing
mark steps over a partner that typing added, as long as the cursor has not left the pair, and `erase` of one character
takes both marks of such a pair when it is empty. A line break after an opening bracket indents one step and puts the
closing one on a line of its own; a closing bracket on a blank line takes the indentation of the line of its opening
one. All of it is undone like other typing.

`replace` is one undo step, and the selections stay on their text. In the new text of a regular expression, `$1` to
`$9` are its groups, `$0` is the match and `$$` a dollar.

`bracket` is meant for every move of the caret: it finds the bracket at the position, else the one just before it, and
its partner, looking no further than about 32 KiB of colored lines. `folds` reads the whole text, so a host asks some
time after typing stops.

### Regular expressions

`.`, `[a-z]`, `[^a-z]`, `\d`, `\w`, `\s` and their capitals; `(...)`, `(?:...)` and `|`; `*`, `+`, `?`, `{2}`, `{2,}` and
`{2,5}`, each with `?` behind it for as few as possible; `^` and `$` for the edges of a line; `\b` and `\B`; `\n`, `\r`,
`\t`, `\f`, `\v`, `\xHH`, `\uHHHH` and `\x{H}`. A backslash makes any mark plain. Only `\n` matches a line break, of either
kind. The first alternative that matches wins. A pattern that is wrong gets the error
`the pattern is wrong at byte N: ` and the reason.

## Replies

Each is the request's number and a kind (`u8`). A reply the host did not ask for has number 0: rows whose colors were
a guess are sent again once they are known.

| Kind | Fields |
|---|---|
| 0 error | message |
| 1 opened | language name, line break `u8` (0 LF, 1 CRLF) |
| 2 rows | document, line count, modified `u8`, list of anchor and head, caret line, caret column, first line, list of rows |
| 3 places | what `u8` (0 declarations, 1 uses, 2 outline, 3 matches), name, list of places |
| 4 content | save number, content |
| 5 done | |
| 6 copied | whole lines `u8`, text |
| 8 bracket | what `u8` (0 no bracket, 1 a pair, 2 no partner, 3 partner not within reach), position, partner |
| 9 folds | list of folds |

The caret is the head of the selection that moved last; its line and its column in bytes let a host scroll to it when
it is outside the rows. `find` gives at most 10,000 places. `copied` holds the selected texts joined by line breaks, or
the whole lines of plain cursors when nothing is selected.

A fold is its first line, its last line and a kind `u8` (0 block, 1 comment, 2 imports, 3 section). To fold it, a host
hides the lines after the first through the last. A closing bracket or tag stays in view below. Folds ascend, no two
start on one line, and one that starts inside another ends in it.

A row is its position, its text, a `u8` (bit 0: colors are known, bit 1: the text was cut at 20,000 bytes), and a list
of tokens: start, end, kind `u8`, in bytes from the row's start. What no token covers is plain text. A place is start, end, line, depth, kind `u8`, and the
line's text.

Token kinds: 0 comment, 1 string, 2 escape, 3 number, 4 keyword, 5 type, 6 function, 7 constant, 8 name, 9 property,
10 annotation, 11 directive, 12 operator, 13 punctuation. Place kinds: 0 module, 1 type, 2 function, 3 variable,
4 parameter, 5 member, 6 import, 254 match, 255 use.

## Failure

A request that cannot be done, or that ends before its last field, gets an error and changes nothing; bytes after the
last field are ignored. A frame too short for its number, operation and document, or larger than 257 MiB, ends the
engine.
