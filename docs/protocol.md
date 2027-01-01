# Engine protocol

A host starts `incant-engine` and talks to it over standard input and output. The engine opens no files, so what it may
read stays the host's decision. It has no command line options. When its input closes, it sends the answers that are
still due and ends.

To keep memory low, a host starts the engine when the first document opens, ends it when the last one closes, and sets
this in its environment, so that large pieces of memory go back to the system as soon as a request is done with them:

    GLIBC_TUNABLES=glibc.malloc.mmap_threshold=131072:glibc.malloc.trim_threshold=131072:glibc.malloc.arena_max=1

What the engine no longer needs, such as a closed document, goes back when nothing was asked for a second, so a host
does not ask for anything at short intervals. On other systems than Linux with glibc, some of it may stay with the
engine for later documents.

A frame is its length, then that many bytes. Numbers are 32-bit little-endian unless marked `u8`. A string is its length
in bytes, then UTF-8. A list is its count, then its items. Positions are byte offsets in the text after any byte order
mark; lines count from 0.

The [README](../README.md#how-it-fits-into-an-application) has a small host in Python, and
[conformance/frames.txt](../conformance/frames.txt), [conformance/files.txt](../conformance/files.txt) and
[conformance/types.txt](../conformance/types.txt) spell out conversations byte by byte.

## Requests

Each is a number the reply repeats (not 0), an operation (`u8`), a document number the host chose, then the fields.

| Operation | Fields | Reply |
|---|---|---|
| 1 open | file name, content as a string | opened |
| 2 close | | done |
| 3 view | first line, line count, optionally first byte and byte count | rows |
| 4 select | list of anchor and head, list of selections at the end of a row | rows |
| 5 insert | text | rows |
| 6 line break | | rows |
| 7 erase | direction `u8` (0 backward, 1 forward), unit `u8` (0 character, 1 word, 2 line) | rows |
| 8 undo | | rows |
| 9 redo | | rows |
| 10 follow | position, first place or nothing, number of the file in the index or nothing | places, or places by type |
| 11 uses | position, first place or nothing, a declaration in the index or nothing | places |
| 12 outline | first place or nothing | places |
| 13 save | | content |
| 14 saved | save number | done |
| 15 move | direction `u8` (0 backward or up, 1 forward or down), unit `u8` (0 character, 1 word, 2 line edge, 3 line, 4 document), count, extend `u8` | rows |
| 16 pick | position, unit `u8` (0 cursor, 1 word, 2 line, 4 document), add `u8`, at the end of a row `u8` | rows |
| 17 copy | | copied |
| 18 find | text, options `u8` (bit 0: match case, bit 1: whole words, bit 2: regular expression, bit 3: say whether there are more) | places |
| 19 lines | action `u8` (0 indent, 1 outdent, 2 toggle comment, 3 move up, 4 move down, 5 duplicate, 6 delete) | rows |
| 20 scan | name, file name, content as a string, first place or nothing, encoding or nothing, a declaration in the index or nothing | places |
| 21 rescue | | content |
| 22 format | | rows |
| 23 replace all | text | rows |
| 24 blocks | first line, line count, options `u8` (bit 0: footnotes, alerts, titles and more colors in code) | blocks |
| 25 bracket | position; optional: options `u8` (1: look far) | bracket |
| 26 folds | | folds |
| 27 type | text of one keystroke | rows |
| 28 replace | text, options `u8` as in find, new text, scope `u8` (0 everywhere, 1 the selections) | rows |
| 30 hello | | hello |
| 31 mark | layer, list of start, end and id | rows |
| 32 marks | layer | marks |
| 33 read | list of first line and line count, optionally first byte and byte count | lines |
| 34 compare | the older document, options `u8` (bit 0: ignore blanks) | changes |
| 35 changed words | the older document, first line and line count in it, first line and line count in the newer one, options `u8` as in compare | words |
| 36 reload | content as a string | rows |
| 37 occurrence | action `u8` (0 add the next, 1 leave the last one and add the next) | rows |
| 38 go | line, column in characters | rows |
| 39 complete | position | names |
| 40 put name | text | rows |
| 41 change places | old text, new text, list of starts | rows |
| 42 rewrite | old text, new text, list of starts, content as a string, optionally file name | content |
| 43 take | the other document, first line and line count in it, first line and line count in this one | rows |
| 44 tidy | options `u8` (bit 0: blanks at line ends, bit 1: one line break at the end of the text) | rows |
| 45 configure | list of: the file's path below the folder of that `.editorconfig`, its content as a string; the nearest first | style |
| 46 lay out | layout number, width in cells (0 none, else 10 to 1,000), cells of a tab (1 to 16), position, rows above it, row count, list of first and last hidden line, list of lines, options `u8` (bit 0: carets at the ends of rows) | laid out rows, or rows |
| 47 look | from `u8` (0 a row, 1 the row of a position, 2 the first row of a line), which one, rows above it, row count | laid out rows |
| 48 identify | the first bytes of a file, whether these are all of it `u8` | identity |
| 49 open in parts | file name, encoding or an empty string, length of the file in bytes, its first part | done, or opened in parts |
| 50 part | the next part | done, or opened in parts, or rows when it was a reload |
| 51 save in parts | what for `u8` (0 a save, 1 a rescue) | parts of a file |
| 52 set encoding | encoding or an empty string, whether the file starts with a byte order mark `u8` | encoding |
| 53 encodings | | encodings |
| 54 reload in parts | length of the file in bytes, its first part | done, or rows |
| 55 end reload | | done |
| 56 give file | file name, content as a string, encoding or nothing, a stamp of 8 bytes or nothing | done |
| 57 take file back | | done |
| 58 empty the index | | done |
| 59 save index | | parts of a file |
| 60 load index in parts | length in bytes, its first part | done, or files of the index |
| 61 index part | the next part | done, or files of the index |
| 62 references | position, what `u8` (0 the declaration, 1 all places), first place or nothing | places |

### Opening, viewing and saving

`open` takes a document number that is not in use, and chooses the language by the file's name or extension. When those
say nothing, the first line does, if it names an interpreter, as `#!/usr/bin/env python3`, and so does a text that
starts with `<?xml`, `<!doctype html` or `<html`, and in a `.config` file with `<configuration`. A `.h` file is C or C++
by what is in it. `scan` and `rewrite` go by the same rules. The language stays as chosen until the document is closed,
but `reload` looks again at a file whose name leaves it open, and so do `undo` and `redo` once a reload changed the
language: a host that wants another one, as after a rename, opens the text again. Only UTF-8 opens this way, and no text
with a zero byte in it.

`view` sets the lines that every later reply of rows holds, at most 2,000; before the first one, replies hold none. A
row is the first 20,000 bytes of its line. A host that shows longer ones asks for the part of every line that is in
view, or a bit more, by its first byte and how many, at most 1,048,576; replies then say how long the lines are. That
holds until the next `view`. In a reply with 8 MiB of text, further rows have 20,000 bytes at most. After `save`, the
host writes the content and sends `saved`; edits made meanwhile stay unsaved.

`follow` answers with the declarations of the name at the position, or with its uses when it is a declaration itself or
is declared elsewhere. Uses are places in code: a name in a comment or in the text of a string is none, and neither is a
value or the name of an attribute in HTML and XML, a word in the text of Markdown, or one in code that has no colors, or
those of a string, by the [limits](languages.md#all-languages). Where code in strings is nested too deep to be read,
words in quotes are among them as well, so a host that renames shows the list before it changes anything. `find` gives
the other places of the name. `outline` gives every declaration but parameters and imports. In HTML and XML these are
the elements that have a name, and headings: a heading has the kind of a module, an element that of a variable unless
its own name says more.

`references` is for the names that `follow` leaves out: those in the values of attributes in HTML and XML, such as an
`id` and what refers to it. It answers with the places in the document that name the same thing as the value at the
position, and with 0 with those only that declare it: none when it is declared in another file, and several when the
file declares it several times. The error `there is no name here` also comes where the engine cannot tell what a value
names. With 1 it comes besides when the text of the name stands where something may use it in a way the engine does not
know, such as an attribute it has no rule for. So where 0 answers and 1 does not, there may be other uses, and a host
can say this to the user; pages of Vue, Angular's reactive forms, Thymeleaf and htmx are often of that kind. These names
hold within one file: a host does not `scan` a project for them, and to rename one it gives the places of 1 to
`change places`. A new name of letters, digits, `-` and `_` that does not start with a digit then has exactly the places
of the old one, unless its text stood in the file already, for which a host looks with `find`. Some uses are not among
the places and stay as they are, in the file and in others: `$("#total")`, `querySelector("#total")`, `page.html#total`
and the rest of what [HTML and XML](languages.md#names-in-values) lists. So a host that renames warns of them, and
offers to `find` the old name.

In SQL, places come without the marks around a name, as in `"total"`, `` `total` `` and `[total]`, and the same name may
stand with them here and without them there. A new name needs marks when it has a blank or a dash, when it is a word of
the language, and in many databases when it has a capital letter. So a host that renames looks at the byte in front of
each place, and puts marks around the new name where it needs them and has none. In a file whose texts in double quotes
[may be strings](languages.md#sql), none of them is among the places, but the name without them still is, so a host
warns before a rename when the file has the name in double quotes and they are left out. `scan` takes a name with its
double quotes too: `"Total"` finds only what is the same with them.

### Files of any kind, size and encoding

`identify` needs no document and tells what a file is before it is opened, so that a host knows how to show it: as text
in the editor, or as a picture, a PDF or something else with means of its own, as the engine draws none of these. The
first 64 KiB are enough for that. The encoding of a text shows in its first letters beyond ASCII, so a host that asks
for it gives more; no more than 1 MiB is looked at. As long as there are none, the first one listed is the one that the
file names, or UTF-8. That is provisional when these are not all of the bytes, as a letter that comes later may show
another one. A drawing in SVG is a text with a media type of its own.

`open in parts` and `part` open a file of up to 1 GiB, one part after another, each at most 256 MiB; parts of 1 to 4 MiB
let other requests in between. The file may be cut anywhere. The last part is the one that completes the length, and its
reply says what was opened. Until then the number is taken, and `close` gives it up, as when the file turns out to be
shorter. When a part is refused, so is the file, and its number is free again. An empty file has one empty part.

With an encoding given, the file is read in it. Without one it is told by a byte order mark, by the zeros of UTF-16 and
UTF-32, or, when the first 64 KiB from the first letter beyond ASCII on are not UTF-8 or there is no such letter at all,
by the name that the file gives itself, as in `<?xml version="1.0" encoding="ISO-8859-2"?>`, `<meta charset="koi8-r">`,
`@charset "koi8-r";` or `# coding: koi8-r`. The name counts when it is within the first 1,024 bytes and is that of an
older encoding in which those 64 KiB are text. Where bytes behind them are not, the file is read again as if it had no
name, up to 4 MiB of text; one with more is refused. `iso-8859-1` and `us-ascii` are then `windows-1252`, as in
browsers. Without a name that counts, it goes by how well the text reads. A file of ASCII alone that names UTF-8, UTF-16
or nothing is UTF-8. In one that names another encoding, what is typed is saved in that, as other programs read it so;
it is known only with the last part. `open` takes such a file as UTF-8. How a text reads is a guess, right for most
texts of a sentence or more: a host shows the encoding, and to read the file in another one, such as those that
`identify` lists, it closes the document and opens the file again. `encodings` lists all there are. Their names count in
any case.

`save` and `save in parts` write a document in its encoding, and `rescue` gives UTF-8 always. `reload` and `reload in
parts` read the file in that encoding, too, once it is settled. It is when the host gave it, with `open in parts` or
with `set encoding`, where it may be the one that is set already; when the bytes of the file showed it, by a byte order
mark or by more than ASCII; and when `saved` says that more than ASCII was written in it. A text from `open` is settled
as UTF-8. Any other encoding is only presumed, and a reload finds it anew as `open in parts` does.

A person who sees wrong letters chooses another encoding. A host shows the one of the document, and offers those that
`identify` lists for the file first and the others of `encodings` after them. With the choice it opens the file again,
remembers it for that file, and gives it wherever the engine takes the bytes of the file again: to `open in parts`,
`scan` and `give file`. An empty one, as none at all, leaves it to the engine. One that is unknown, or that the bytes
cannot be, gets the same error from each. The others have no such field: `open` and `rewrite` read UTF-8 only,
`identify` tells what a file may be, and `reload` and `reload in parts` go by the document. So a file with a choice is
opened in parts, also when its bytes are UTF-8, and is changed as a document and not with `rewrite`, whose places would
be others.

Another program may have written the file anew in UTF-8, which UTF-16 and most of the older encodings can read as other
characters without an error. So before a host reloads a document that is not in UTF-8, it asks `identify`, and opens the
file again when that says another one of UTF-8, UTF-16 and UTF-32. A file whose bytes would not all be written back as
they were does not open. When the text has a character that the encoding lacks, a save gets an error with reason 5 and
the place of the first one, and nothing is saved. `set encoding` then chooses another, for the text as it is; with an
empty name it changes nothing and says what is set. This is an undo step, and so is a `reload` that changes the
encoding, so a host that shows the encoding or the byte order mark asks again after `undo`, `redo` and `reload`. The
byte order mark counts only in UTF-8, UTF-16 and UTF-32. A text near the limits may make a file in UTF-16 or UTF-32 that
is too large to be opened again, so a host may refuse to save one over 1 GiB.

The parts of a save come one right after another, with the number of the request and at most about 1 MiB in each, and no
other request is taken before the last one, for up to about 10 seconds at 1 GiB. The host writes them to a new file, and
puts it in place of the old one when the last part is there. An error in between ends the save. `saved` then works as
after `save`.

A document over 256 MiB, which only `open in parts` or edits after it make, gets an error for what needs all of the text
at once: `rescue` and `reload`, which have to go in parts, `replace all`, `format`, `tidy`, `compare`, `changed words`
and `folds`. So do `copy` and `lines` with more than 256 MiB selected, and `save` when the file is that large, which may
be more or less than the text.

`reload in parts` does what `reload` does with a file of up to 1 GiB, whose other parts follow as `part`. Until the last
one is there the document stays as it is, and any request for it may come in between. One that changes it ends the
reload, also when it is undone, and so does one that settles its encoding, as `saved` or `set encoding` may: the next
part gets an error with reason 2, and the host begins again. A part that is refused ends it too, and so does `end
reload`, which is no error when there is none. Another `reload in parts` takes the place of one that is not complete.
The last part is answered once the file is compared and the text changed, and every other request waits for that: 5 to
20 seconds for 250 MiB with 2 million lines that all changed, and longer with a selection than without. A document that
was reloaded in parts may grow like one that was opened in parts.

What the file has in common with the text up to the first difference is not held, so a log that grew takes a few times
as much as it grew by. From there on the rest of the file is held beside the document until it is compared. When more
than 4 million lines, those of both texts together, lie between the first difference and the last one, they are not
compared, and all of them count as changed.

### Cursors and lines

`select` puts the caret at the head of the last selection given. Selections that meet become one, and an empty list
leaves a cursor at the start.

`move` moves every head by `count` units, or to the edge of the line or the document whatever the count, and the anchors
with them unless it extends. By characters and without extending, a selection only becomes a cursor at the side it moves
to. Backward to the line edge goes to the first character that is not a blank, then to the line's start. Up and down
keep the column, counted in characters, across shorter lines. `pick` selects the word or line at the position, or all of
the text, or puts a plain cursor there; with `add` it keeps the other selections. A line break in the text to find
matches both kinds. `find` marks nothing: a host selects the places it wants, and an insert then replaces them all in
one undo step. `lines` acts on every line a selection touches; with plain cursors only, indent goes in at the cursors,
up to the next stop. By characters and words, `move` goes at most 1,000 at once, and fewer with more than 100 cursors.

`occurrence` selects one place more that holds the same text. A plain cursor first becomes the word it touches. After
that, the next place behind the selection made last, and around the end of the text, is added and becomes the caret;
action 1 takes it in place of the last one. Case matters, and only whole words count when the first was a word at a
plain cursor, until something else changes the text or sets the selections, even to the same ones. Places that share
characters with a selection are passed over. When none is left, nothing changes. `go` leaves one cursor at a character
of a line; what is past the end of the line or the text goes to its end.

Toggling comments puts the mark for the rest of a line before every line, or takes it away when all of them have it. In
a language without such a mark, such as CSS, HTML, XML and Markdown, every line becomes a comment of its own, as in
`<!-- text -->`. Lines that are one already stay as they are, and when all of them are, the marks go. Lines in a script,
a style sheet or a code block of Markdown get the comments of its language; the first line of each run of lines decides,
so a script that is touched together with its opening tag is commented as HTML. Where a comment would break the code, or
the marks of another one are in the way, the request gets an error that says so.

### Failures, order and limits

When the engine fails on a document, every request for it gets an error but `close` and `rescue`; other documents are
not affected. `rescue` answers with the text as it stands, which may miss part of the last edit: a host offers it as a
copy and never writes it over the file. Its save number, 4294967295, names no save. It also works on a document in good
order: unlike `save` it does not end the undo step of the typing at hand, so it is what a host uses for copies kept in
case of a crash.

The engine may write a few lines about failures to its error output. They hold no text of a document, and nobody has to
read them.

A host reads replies while it sends: the engine takes no more requests while an answer waits to be read.

Answers come in the order of the requests, except those of `follow`, `uses`, `outline`, `references`, `find` and a
`bracket` that looks far: the first four need the whole file read, and a search may take long. All are done in slices
while other requests are answered, so a host tells answers apart by their numbers. An edit of the document ends them
with the error `the text changed`, and a later request of the same kind with `a later request took its place`. A `find`
that is done within about 10 ms, as most are, is answered in its turn, and so is a `bracket` whose partner is near.

What fills the [index](#going-by-type) and what asks it is done in slices too, and in the order in which it came: a
question by type knows the files given before it and none given after it, also when it is about another document. All
else waits for none of it.

A position inside a code point or a line break counts as the one before it. One between the code points of a character,
such as a letter and its accent, is taken as it is; from there, a step leads to the edge of that character. One past the
end of the text counts as the end, but `follow`, `uses`, `references`, `bracket` and `complete` refuse it.

A reply holds at most 10,000 places, in order. `follow`, `uses`, `outline`, `references` and `scan` may end with the
first place that a host wants: then the reply holds only places that start there or behind it, and says whether there
are more. A host that has to have all of them, as for renaming, sends 0, and while there are more asks again from one
past the start of the last place, before anything else changes the document.

`open` takes a file of up to 256 MiB and `open in parts` one of up to 1 GiB, also counted as UTF-8, and no edit makes a
document larger than what the way it was opened allows. One request adds at most 64 MiB, over all cursors, less what it
takes away; what does not fit is refused, and so is text with a zero byte. `replace` with very many matches is also
refused when there is more than 512 MiB of text between them. `reload` takes files of the same size as `open` and
`reload in parts` as `open in parts`, and `undo` and `redo` bring back every text in the history whatever its size; the
history takes 8 MiB, and besides that only its last step. What was undone keeps the text it had put in until the next
edit, so it and the document take no more than the document and the history did before. `follow`, `outline` and
`references` refuse a file over 32 MiB.

### Searching a project

`scan` finds the uses of a name in a file that is not open; its document number means nothing. A use that declares the
name has the kind of what it declares. A file that is not UTF-8 is read as `open in parts` reads it, in the encoding
that is given or the one that its bytes tell, and its places are those of its text in UTF-8. One that is no text gets
an error, unless it has no zero byte and does not hold the bytes of a name in ASCII: then it has no uses, as every file
has none of an empty name. With an encoding given, a file that cannot be in it always gets an error. To find all uses
in a project, a host starts a second engine, so that typing does not wait, and sends it the files, a few at a time. The
host ends that engine to cancel. It may leave out a file that does not hold the bytes of the name when that file is
UTF-8, or when the name is ASCII and the file has no zero byte. In others, such as one in UTF-16, the name has other
bytes, and so it has in a file that a person chose an encoding for: a host sends all of those. The double quotes of a
name do not count. In a file of Batch, PowerShell and SQL, or a code block of them in Markdown, ASCII letters count in
any case: `scan` for `Get-Size` finds `get-size` too. A host that cannot tell the language compares so in every file,
and sends a few more.

### Going by type

By name, `follow` on `shelf.size()` gives every `size` in the file. For Java, Kotlin and Groovy the engine can tell the
type of what stands before the dot, once it has an index of the project. The index is empty and costs nothing until a
host fills it, and nothing goes by type unless a host asks for it. `hello` says for which languages it can.

`give file` puts a file into the index. The host chooses its number, which stands in the place of the document number
and is not one, and may be any but 4294967295: files in the index are not open. A number given again replaces what was
known, which a host does after a save or when a file changed on the disk. `take file back` forgets one and
`empty the index` all of them. A file that cannot be read gets an error, others stay, and nothing is known of it any
more: one in another language, one that is no text, one of 2 MiB or more. The index holds names and where things are
declared, but no text and no paths, so a host keeps the list of its numbers and paths. A host gives files a few at a
time, and before others those that the open documents are in. What is asked while files are missing is answered from
those that are there: a place that may have to do with a type in a missing file is not known.

The index is in the engine that was given the files. An open document need not be in it. A host that has one engine for
typing and one for searching gives the files to the second, opens the text there to ask about it, and closes it again.

A question brings the text of its own file along: a document as it is typed, or the content in `scan`. When the index
knows that file by another text, it takes in the new one first, without a stamp. A host need not give a file before it
asks about it, only the others that changed. In a text of 2 MiB or more `follow` goes by name, and no use is told
apart.

**A declaration.** `follow` goes by type when its last field is there, the number that the document has in the index or
4294967295 when it has none. The reply is `places by type`, of a kind of its own:

- **Known.** The declarations in the type of what stands before the dot, or in the nearest type above that has them. Of
  several methods with the same name, those that take as many arguments as the call has. What makes an object, as in
  `new Shelf(1)`, leads to the constructors that take the arguments, or to the type when none is written. As a verdict
  below, this is what the engine reads from the code, seldom wrong but no proof.
- **Outside.** What is declared in no file of the index, but in the Java runtime or a library. There are no places. A
  type that an import names in a package without files in the index is one of a library. One that is in no package that
  the engine knows is not known, as its file may be missing.
- **Not known.** All declarations by that name in the index, none of them sure: first those that the types lead to when
  the code does not prove them, as for all members in Groovy, then those of the document. Those that the language of the
  document calls so count as well, as `size` of Kotlin for `getSize` in Java, and only those: a declaration is there when
  the name asked for is one by which its uses are looked for in that language, as below. A name that it does not
  have for what the types lead to is not known either: `B` in `import a.A as B`, or `getSize` for a field `size` of Java
  without Lombok. The first place then says how many to leave out, as places in many files have no order of their own.

A place has the number of its file, or 4294967295 for the document itself, and no line of text, as the engine has none.
Last in it comes its mark, by which a host asks for the uses of what is declared there. It is 0 for a place without any:
a variable, a parameter, a type parameter, what is declared in a function, in an anonymous class, in `object : Foo` or
in the body of a constant of an enum, and all in a document that is not in the index. A constructor has a mark of its
own; for all uses of its type, the host asks `follow` at the name of the type. The reply gives the other names that the
declaration goes by as well: Kotlin calls `getSize` of Java `size`, and an import may give a type a name of its own.
When it is not known, they are those of what the types lead to. When the index is empty or does not read the document's
language, `follow` goes by name, with the reply `places` (kind 3), also when the last field is there.

A last field is only found when those before it are there: a host that has nothing to say in one of them sends 0 for a
number and an empty string for a name, as for the first place and the encoding.

**Its uses.** `uses` and `scan` go by type when a declaration comes last: the number of its file in the index and its
mark, then the number of the file that is looked through, or 4294967295 when the index does not have that. For a
declaration in the document itself, where `follow` gives 4294967295 as the file of its place, the first is the number
that the document has in the index. The name or position in the request does not count then.

The reply leaves nothing out: it has every place that the same request gives by the names that the language of the file
has for the declaration. Its own name is always one, in every language, and in Kotlin also in backticks. The others are
looked for only where they can mean it: `size` for `getSize` of Java in files of Kotlin and Groovy, `getSize` and
`setSize` for `size` of Kotlin in those of Java and Groovy, and `size` for `getSize` of Kotlin in those of Groovy, and
in those of Kotlin when it overrides another one. For `size` of Groovy, and for a field of Java whose file uses Lombok,
they are `getSize`, `setSize` and `isSize` in all three. What `follow` gives as known has the place that it was asked
about among these. After the `u8` for more places it has a list with a verdict for each place, a `u8`: 1 when the place
means this declaration, 2 when it means another one, 0 when that is not known, as it is for the name that an import
gives (`B` in `import a.A as B`). A verdict is what the engine reads from the code. It is no proof as a compiler gives
one, though it is seldom wrong ([how often](architecture.md#how-often-a-verdict-is-right)). So this is for looking
through uses, not for renaming by type: a host that offers to rename shows the list first, with the verdicts, and the
person decides which places to change. One that wants a short list takes out the places with a 2, and says so. As by
name, 10,000 places fill a reply, whatever their verdicts are, and the first place asks for those behind them.

A verdict goes by the files and the place alone, not by the first place or by what was asked before. Only the time for a
request is limited, to about 2 s: behind the place at which it is over, which only made-up code reaches, all verdicts
are 0. A request whose first place comes later gets that time anew, and may know more of these.

Last comes a `u8` with what the places do not show. It is 0, or the sum of these, which are warnings to show with the
list:

| Value | What it says | What it warns of |
|---|---|---|
| 1 | The declaration overrides one that is in no file, such as `close` of `AutoCloseable`, or may do so, or a language calls it without its name: operators, `component1`, `iterator`, `invoke` and delegates of Kotlin, operators of Groovy, `value` of an annotation. Or it is a field in a file of Java that uses Lombok, which makes more from it than getters and setters. | There may be uses that no place shows. |
| 2 | A type that has to do with the declaration or with a place in this file is in no file of the index. The file may be missing, refused or too large. | What hangs on it is not known until the host gives the file. |
| 4 | It has no name of its own: a constructor, or a `companion object` without one, whose place is the word `object`. | Its places have the name of its type, or a word of the language. |

- The constructors of a type and what they make are uses of the type. The uses of a constructor are only what calls it;
  the name of the type elsewhere means another declaration.
- A call through a type above or below the one that declares a method is not known when that type has the method as
  well, as the object decides which of them runs. Neither is the same method in the types above, below and beside it,
  below one that has it too: they belong together, from whichever the uses are asked for.
- What stands before the dot is often not known. Then the use is not known either.
- Groovy finds members while the code runs: a closure may ask another object, a list reads the member of each entry, and
  a class may answer to any name. So a member in a file of Groovy always has a 0, but where it is declared. Types and
  variables are told apart there as elsewhere.
- Of `expect` and `actual` in Kotlin, and of types and functions that several files of a package declare alike, each has
  uses of its own where the file says which, and those of the others are not known.
- In files of other languages no place is known.
- A name that an import gives, as `B` in `import a.A as B`, is no place of `A`: a host looks for `B` there. For `follow`
  it is not known, with `A` as the first place.
- A host leaves out a file only when it holds neither the name nor one of the other names that `follow` gives.

A mark holds as long as its declaration does: when the file changes elsewhere, the same mark finds it in the new text.
It goes by the name, what it is in, the parameters, and the name of the type that an extension of Kotlin is for. The
type of what it gives is no part of it, and neither is what that name has in angle brackets or a `?` behind it:
`int size()` that becomes `long size()` keeps its mark, and so does `List<Int>.size()` that becomes
`List<String>?.size()`.
When it is gone, one of these changed, or it stands next to another one just like it in a text that changed, the request
gets an error with reason 8, and the host asks for the declaration again. A mark of 0, and a file that is not in the
index, get an error with reason 0. Marks are for the same engine only, like a stored index, and a host does not keep
them between two starts of different ones.

**Between two starts.** A host may store the index, so that it gives only those files anew that changed since. With each
file it gives a stamp, 8 bytes that mean nothing to the engine, such as the time and size of the file on the disk.
`save index` answers with the bytes of the index in parts, with save number 4294967295. Unlike those of a document,
other replies may come between them. `load index in parts` and `index part` take these bytes back, cut anywhere; parts
of 1 to 4 MiB let other requests in between. They replace what was in the index, which is empty until the last part is
there. The answer to that part names each file by its number, with its stamp, which is 8 zero bytes for a file that was
given without one. The host then compares the stamps with the files on the disk, gives those that changed or are new,
and takes back those that are gone.

- The engine keeps no paths. The host stores its list of numbers and paths together with the index in one file, and
  writes that anew as a whole before it takes the place of the old one, so that the two always belong together.
- A text that is not saved yet is given without a stamp, or its file would seem to be known at the next start. What a
  question brings along has none either, so the host gives such a file again.
- The bytes are for the same engine only. Those of another version, also of one that merely reads files in another way,
  and those that are damaged get an error with reason 7. The index is empty then, and the host gives all files.
- A request that changes or saves the index before the last part is there gives up the loading, and what came is
  forgotten. `empty the index` does it on purpose.

If the engine fails on a file or a question, the index is empty afterwards, and the error says so.

### Typing and changing text

`type` does what a key does, and `insert` puts in text as it is, for pasting. In both, line breaks become the
document's. The text of the Enter key is a line break. An opening bracket or quote brings its partner, except in
comments and strings and before a word, another opening mark or a quote; an apostrophe after a letter stays single.
Around a selection the two marks are put. Typing the closing mark steps over a partner that typing added, as long as the
cursor has not left the pair, and `erase` of one character takes both marks of such a pair when it is empty. A line
break after an opening bracket indents one step and puts the closing one on a line of its own, and one after a colon at
the end of a line of Python or YAML indents as well, in Python also with a comment behind the colon. Behind `return`,
`pass`, `break`, `continue` or `raise` in Python the next line goes a step back. A closing bracket on a blank line takes
the indentation of the line of its opening one. All of it is undone like other typing.

Backward, `erase` of one character takes a letter with its accents, a kana with its voice mark and an emoji of any parts
at once. Of a letter with marks that are typed by themselves, as in Thai, Hindi, Hebrew or Arabic, it takes the last
mark alone. Forward, and in `move`, a character is always whole. By line, `erase` goes to the line's edge, or takes the
line break when the cursor is there.

`replace` is one undo step, and the selections stay on their text; a place inside a match is as far from the start of
the new text, at most at its end. What a match of no text, as of `^` or `$`, puts in at either end of a selection is in
the selection. In the new text of a regular expression, `$1` to `$9` are its groups, `${name}` is the group of that
name, `$0` the match and `$$` a dollar. What names no group stays as it is, such as `$4` after three groups or `${home}`
where none is called so. One new text may ask for nine different groups.

`change places` puts the new text in place of the old one at every start given, as for renaming. The starts may come in
any order, such as from `uses` and `scan`. Unless each of them holds the old text, byte for byte, and no two places
share text, the request gets an error and nothing changes. In Batch, PowerShell and SQL, whose names ignore case, also
in a code block of Markdown, ASCII letters may have another one than in the old text where the name is the same. An
empty old text is refused. It is one undo step, and the selections and marks stay on their text, as a mark around the
old text is around the new one. A cursor inside of it goes as with `replace`. `rewrite` does the same to a file that is
not open and answers with all of it, with save number 0; its document number means nothing, and without a file name case
matters in every file. Every byte beside the places stays, and starts count from behind a byte order mark, as those of
`scan` do. New line breaks are those most lines of the file have. It takes UTF-8 only: a file that is not gets an error
with reason 6, and so does one of ASCII alone that names an older encoding when the new text is not ASCII. The host
opens that one in parts, changes it with `change places` and saves it.

A mark that belongs to a name, as in `#size` of JavaScript, `@limit` of Elixir, `r#type` of Rust or in backticks, is in
the places of `follow`, `uses` and `scan`, so it is part of the old text, and a host puts it in the new one. In PHP,
`$size` holds its dollar unless it is a property: `$this->size`, `A::$size` and its declaration all give `size`. The
mark of an annotation such as `@Name` is not part of the name, but `follow` and `uses` take a position in front of it.

`complete` answers with the part of a name before the position and with the names of the document that start with it,
nearest first and 50 at most, each with what it is at its nearest place. The name at the position itself does not count,
but one that is the same elsewhere does. With nothing before the position all names fit, and in a number or behind a
name of more than 1,000 bytes none do. A name is made of letters, marks, digits and `_`, and of what else the language
has in one, such as `$` or `-`; a dash or a quotation mark ends it. Words of comments, strings and running text, in
Markdown also those of headings, links and emphasis, are given only when the position is in one, and attributes of HTML
and XML only in a tag. Case matters, but not in Batch, PowerShell and SQL, where a name comes once, as it is written at
its nearest place. The search looks at most 1 MiB each way and ends sooner when about 10 ms are up, so far names may be
missing. Keywords are not names, and neither are words such as `null` and Java's `int`, which the language keeps for
itself. Behind a dot, `->` or `::` such a word is given when a member may be called by it and stands in the document, as
`true` in `{ true: 1 }`. An application that offers the others has a list of its own. `put name` takes the chosen one:
at every cursor it replaces the part of a name before it, if `complete` would give one, and what is selected, as one
undo step. What stands behind a cursor stays.

`bracket` is meant for every move of the caret: it finds the bracket at the position, else the one just before it, and
its partner, looking no further than about 32 KiB of colored lines; what is further away is not within reach. With
option 1 the search goes on from there through the whole text, and the answer comes late. Then a partner is out of reach
only where one of the two stands behind the first 1 MiB of a line, which have the colors, or a line that is longer lies
between them. `folds` reads the whole text, so a host asks some time after typing stops.

### Formatting and project settings

`format` lays out JSON, XML, CSS, SCSS and Less by the engine's own rules; other languages get an error, and so does a
text that does not follow its language, with the line where it stops doing so. For a project's own formatter, a host
saves the content, runs the formatter and sends the result as `replace all`. Both change only what differs, as one undo
step, and leave the cursors on their text. New lines get the document's line break, or the one from `configure`, and a
text that did not end in one still does not.

Where `format`, `replace all`, `tidy`, `take` or `reload` change the text around a cursor, it stays with the letter
beside it, also when only the blanks there change, as when lines are indented anew or a block gets another one around
it. A selection stays with the characters in it, whichever of its ends is the head: its start with the one behind it and
its end with the one before it, be that a letter, a blank or a line break. Text that comes beside a selection is not in
it then, such as a line that comes right behind the selected ones.

When that character is replaced too, a place before the replaced text stays before it, one at its end is at the end of
the new text, and one inside is as far from the start as it was, at most at the end, unless the text behind it is as it
was: `sel|ect` becomes `SEL|ECT`. A cursor right between an operator, a comma or an opening bracket and what follows
stays in front of that when blanks come between them: `x=|1` becomes `x = |1`. After these operations, `replace` and
`change places`, none is inside of a character joined of several, such as a letter and its accent, unless that goes on
for more than 1,000 bytes. Undo puts the cursors back to where they were, and redo to where they went.

When lines move, a selection does not take in lines that were there and not selected, as far as these are still the
same. One selected line that is still there once, with nothing but its blanks changed, is followed to its new place,
also among others that look like it. When what was selected is in several places then, the part at the start of the
selection stays selected, up to the first text that was not. When nothing of it is there, it is the part at the end,
else the first one that is left, and with nothing left the selection becomes a cursor. So of lines that change their
order among themselves, some may not be selected any more. New text between two characters that were selected is
selected, too. Selections do not come to overlap, and two that touch stay two while each has something. The
[architecture](architecture.md#comparing-and-marks) tells what counts as new and which lines are not followed.

`tidy` is for a host that cleans a text before it saves, as one undo step. With bit 0 it takes away the blanks and tabs
at line ends, but not those of a string or a text such as that behind `<<EOF` that goes on to the next line. With bit 1
the text ends in one line break: more of them go, unless they are in a string, and one that is missing is added, but not
to an empty text. A `\r` alone is part of its line: blanks before and behind it stay, and no break is added behind one
at the end of the text, as the two would be one break. The cursors stay at their text. In Markdown, two blanks at the
end of a line break it, so a host may want to leave them there.

`configure` reads the `.editorconfig` files of a project, by the specification at
[spec.editorconfig.org](https://spec.editorconfig.org), and says what they mean for this document. The engine opens no
files: a host looks for one in the folder of the document's file and in each above it and sends all it finds; those
above one that calls itself the root are passed over. Paths have `/` between folders. From then on the step of an indent
and the break of new lines are what the files say, also after `reload`; what they do not say goes by the text. No text
changes, and an empty list goes back to the text alone. CR is only reported: the engine does not take it for a line
break, so new lines keep the one the text has. Blanks at line ends and the break at the end are for the host, which asks
for `tidy` before it saves. Steps and tabs of 0 or more than 64 columns count as not said. More than 1,000 files, files
of more than 256 KiB together, a path over 4,096 characters and names of sections that take more than about 10 ms get an
error, and the settings stay as they were.

### Building on the engine

A host adds what is its own through these; the engine knows no host by name and runs no code of one.

`hello` needs no document and says which operations and languages this engine has. A host that may meet engines of
several versions asks before it uses an operation that some of them lack. An engine that lists operation 56 knows all
fields described here; one that does not ignores some that are optional, without an error, so that uses then come
without verdicts.

A mark ties something of the host's, such as a note, a finding or what changed since a commit, to a range of text. The
layer keeps the marks of one purpose apart, and the id means what the host wants. `mark` replaces all marks of a layer,
and an empty list removes them. Marks follow every edit, undo and redo, also when lines move or a whole text is
replaced: text put in at an edge stays outside, unless it takes the place of marked text. A mark whose text was taken
away stays as an empty one, also when that is undone. When all the lines a mark is on came back elsewhere in the same
edit, it goes there, as long as one of them is on each side only once. They are not saved. A document has at most
100,000.

`read` gives rows without changing the view, for anything a host shows beside an editor, and reads colors as far as it
needs. More than 2,000 lines, with every part counted as one at least, are refused. Of each line it gives the same part
as `view` does.

`compare` tells how the text of an older document became that of this one. Both are open documents, so both have colors,
and either may be edited. Lines are compared with their breaks. `changed words` gives the ranges that differ in the
lines of one change; a line that has little in common with its partner is one range. With no range on either side, a
change of kind text is one of whole lines: they have too little in common, or are too large to compare. For the other
kinds it means that only line breaks differ, or only blanks when those are ignored. When two texts differ in nothing but
breaks, each line is compared with the one in its place, so every change is of that kind. A host asks for the changes in
view only. A comparison takes about as long as opening both texts, so while someone types a host waits for a pause.

When a file changed on disk and its document has no changes of its own, a host sends what the file holds now as
`reload`. The document is then that file to the byte, line breaks and byte order mark with it, and counts as saved.
Marks and selections stay on their text, and it can be undone. `replace all` is for the output of a formatter: it keeps
the document's own line breaks, so the text may differ from what was sent. A line in which only blanks change keeps its
own break where the document has both kinds.

`take` puts lines of the other document in place of lines of this one, as one undo step. Given the lines of a change
from `compare`, it undoes that change; asked of the older document, with the sides the other way round, it accepts it.
Either side may have no lines: its first line is then where they would be. The lines get this document's line break, so
a change of line breaks only stays. A line taken from the end of a text gets a break when another line follows it, and
so does a last line without one when lines come behind it. When such a line ends in a lone `\r`, an added `\n` makes one
break of the two. Selections and marks stay on their text. Lines that a document does not have are refused, and so is a
document that takes from itself. A host goes through several changes from the last to the first, as each moves the lines
below it.

### Soft wrap

`lay out` breaks lines that are wider than the view into rows. While a document is laid out, every reply that otherwise
holds rows holds laid out rows, those the host did not ask for included. They are the rows asked for last, by number, at
most 2,000: `lay out` asks for some, `look` for others, and `view` for those from the first row of a line. A row, a
position or a line past the end counts as the last. A width of 0 ends the layout, whatever the fields after it say, and
the lines that `view` set last are what replies hold again.

The layout number is the host's own and not 0. It comes back in every reply, so that a host tells the rows of one layout
from those of another. The width is what fits beside the line numbers less one cell, which takes a blank past the width
and the caret at the end of a full row.

**Counting.** Every row is counted, so the row count is exact. A layout that takes longer than about 10 ms is counted
between other requests. Its reply then comes at once and in the layout before it, or as rows when there was none. The
new layout follows as a reply with number 0. It begins as many rows above the position as was asked, or, when `look` or
`view` asked for something else since, at the first row of that. The position follows edits. A later `lay out` takes its
place, and the host hears nothing more of it. `look` gets an error while no layout is in force.

**Hidden lines and list of rows.** Hidden lines have no rows. Their ranges may come in any order, touch and overlap;
what lies past the last line is ignored, and line 0 is never hidden. For each line of the list of lines, a reply gives
the number of the first row below it, in the order the host gave them, for whatever it shows between two lines; a line
past the last counts as the last. The engine moves these lines and the hidden ones along with edits. An edit inside a
run of hidden lines, or one that joins a line to it, shows that whole run; a host that wants it hidden lays out again.
What `format`, `tidy`, `replace all` and a reload change near each other counts as one edit with the lines between, and
so does a replacement of more than 100,000 places. At most 1,000 lines and 100,000 hidden ranges are taken.

**Where a row ends.** At the last of these places that fits: after a blank, and beside a character of two cells, but not
before a closing mark or after an opening one. Without such a place, after the last character that fits. A blank is a
space or a tab. Closing marks are `),.:;!?]}`, `’”»›` and the closing brackets, commas and stops of Chinese and
Japanese; opening ones are `([{`, `‘“«‹` and the opening brackets of these; `"` and `'` are both. The blanks a row
starts with are no place to end it unless there is nothing else in it.

One blank may stand past the width, and the row ends after it. A row has at most 4,096 bytes. Rows that go on are
indented like their line, at most half the width. Tab stops count from the row's left edge, its indent included; a tab
that reaches past the width ends there, and one that starts there takes one cell. A tab has the cells that `lay out`
gave, whatever `configure` says. In a line over 64 KiB, some rows may end earlier after edits, until the text is laid
out again.

**Cells.** The engine says how wide each character is, and a host draws it that wide, so that both agree on where a row
ends. A character is what the caret steps over; one of more than 255 bytes comes in several parts. One of 0 cells is
drawn over the character before it.

**Caret.** A position where a row ends belongs to the row below. A place in hidden lines counts as in the last row above
them.

A row that goes on and does not end with a blank breaks inside a word or beside a wide character, and a caret may stand
behind its last character. That is the same position as the start of the row below, so a host that can draw both sets
bit 0 of the options of `lay out`. In that layout the last field of a reply lists the selections, by their number in the
reply from 0, whose heads are at the end of a row and not at the start of the next one, when either row is among those
of the reply. The caret row is then the row above as well. A host puts a head there, as for a click behind the last
character, with the last field of `select`, which lists selections by their number in the request, or with that of
`pick`, which is 1 for a plain cursor there. `move` puts heads there too. Whatever else sets the selections or edits the
text, `undo` included, leaves them at the start of the next row. `pick` with `add` leaves the others as they are, except
one at the same position: heads at one position are all at the end or all at the start. The caret decides when it is one
of them, else they are at the end when any of them was put there. Where a row does not end like that, being at the end
of one means nothing.

The options and the last fields of `select` and `pick` may be left out. Without bit 0, replies end with the marks and
every position belongs to one row only. An engine that does not know these fields ignores them, and its replies end
with the marks.

Only motion by rows passes over hidden lines. `move` by characters or words or to an end of the document, `go`,
`occurrence`, `select`, `pick`, `undo` and whatever else places a cursor may lead into them. The engine leaves them
hidden, as the folds are the host's: a host that finds the caret line in one of its folds has to open that fold and lay
out again without it. Until then, replies give the caret's own position and line, and as its row the last one above the
hidden lines.

**Motion.** `move` by lines goes by rows, passes over hidden lines and keeps the column in cells. The line edge is the
row's edge first, then the line's. Forward, the edge of a row that goes on is before its last character, which is the
blank after a word. In a layout with carets at the ends of rows, a row that ends inside a word has its edge behind the
last character, and up and down get there too when they aim at or past it. `pick` of a line, `copy`, `lines` and `erase`
go by lines, as without a layout.

### Regular expressions

`.`, `[a-z]`, `[^a-z]`, `\d`, `\w`, `\s` and their capitals; `(...)`, `(?<name>...)`, `(?:...)` and `|`; `*`, `+`, `?`,
`{2}`, `{2,}` and `{2,5}`, each with `?` behind it for as few as possible; `^` and `$` for the edges of a line; `\b` and
`\B`; `\n`, `\r`, `\t`, `\f`, `\v`, `\xHH`, `\uHHHH` and `\x{H}`. A backslash makes any mark plain. Only `\n` matches a
line break, of either kind. The first alternative that matches wins. A name has letters, digits and `_`, does not start
with a digit and stands for one group; case matters. A pattern has at most 10,000 bytes, a repetition counts to 1,000 at
most, and a pattern with its repetitions written out has at most about 4,000 characters. A search that takes too long
ends with an error. A pattern that is wrong gets the error `the pattern is wrong at byte N: ` and the reason.

## Replies

Each is the request's number and a kind (`u8`). A reply the host did not ask for has number 0: rows whose colors were a
guess are sent again once they are known, and a layout that takes long to count comes when it is done.

| Kind | Fields |
|---|---|
| 0 error | message, reason `u8` (0: refused, 1: the engine failed on this document, 2: the text changed, 3: a later request took its place, 4: the document was closed, 5: the encoding lacks a character, 6: the file to `rewrite` has to be opened in parts, 7: the stored index does not fit, 8: the file of the declaration changed, `follow` has to be asked again); with reason 5, its position |
| 1 opened | language name, line break `u8` (0 LF, 1 CRLF) |
| 2 rows | document, line count, modified `u8`, list of anchor and head, caret line, caret column, first line, list of rows |
| 3 places | what `u8` (0 declarations, 1 uses, 2 outline, 3 matches), name, list of places |
| 4 content | save number, content |
| 5 done | |
| 6 copied | whole lines `u8`, text |
| 7 blocks | list of blocks, list of targets, and with bit 0 of the options a list of titles: number of the target, title |
| 8 bracket | what `u8` (0 no bracket, 1 a pair, 2 no partner, 3 partner not within reach), position, partner |
| 9 folds | list of folds |
| 10 hello | version, list of operations, each `u8`, list of languages: name, abilities `u8` (bit 0: `format`, bit 1: comments to toggle, of either kind, bit 2: goes by type) |
| 11 marks | list of marks |
| 12 lines | line count, list of parts: first line, list of rows, list of marks |
| 13 changes | list of changes, byte order marks `u8` (bit 0: the older file starts with one, bit 1: the newer one does) |
| 14 words | list of start and end in the older document, the same in the newer one |
| 15 names | start and end of the part of a name before the position, list of text and kind `u8` as in a row |
| 16 style | indentation `u8` (0 not said, 1 tabs, 2 spaces), its size, tab width (each 0 not said), line break `u8` (0 not said, 1 LF, 2 CRLF, 3 CR), blanks at line ends `u8` (0 not said, 1 take away, 2 leave), line break at the end `u8` (0 not said, 1 yes, 2 no) |
| 17 laid out rows | document, line count, modified `u8`, list of anchor and head, caret position, caret line, caret column, layout number, row count, caret row, list of rows, first row, list of laid out rows, list of marks, list of selections at the end of a row |
| 18 opened in parts | language name, line break `u8` as in opened, encoding, byte order mark `u8` |
| 19 part of a file | save number, whether more follow `u8`, the part |
| 20 encoding | its name, byte order mark `u8`, modified `u8` |
| 21 identity | what `u8` (0 text, 1 picture, 2 PDF, 3 sound, 4 video, 5 archive, 6 font, 7 office document, 8 anything else), media type, width and height of a picture in pixels (0 not known), list of the encodings a text is likely to be in, the one it names itself or else the likeliest first |
| 22 encodings | list of names |
| 23 places by type | name, what `u8` (0 not known, 1 known, 2 declared outside of the files), list of: file number, start, end, line, kind `u8`, `u8` (1 when what is 1, else 0), mark; whether there are more `u8`, list of other names |
| 24 files of the index | list of file number and stamp of 8 bytes |

When the engine failed on the other document that a request names, the message says so and the reason is 0, as 1 always
means the document the request is for.

The caret is the head of the selection that moved last; its line and its column in bytes let a host scroll to it when it
is outside the rows. When bit 3 of the options of `find` is set, or another request names the first place, a `u8`
follows the places: 1 when there are more behind them, else 0. An engine that knows no such option sends no such byte,
and then 10,000 places may not be all. `copied` holds the selected texts joined by line breaks, or the whole lines of
plain cursors when nothing is selected.

A fold is its first line, its last line and a kind `u8` (0 block, 1 comment, 2 imports, 3 section). To fold it, a host
hides the lines after the first through the last. A closing bracket or tag stays in view below. Folds ascend, no two
start on one line, and one that starts inside another ends in it.

A row is its position, its text, a `u8` (bit 0: colors are known, bit 1: the line goes on behind the text), and a list
of tokens: start, end, kind `u8`, in bytes from the row's start. What no token covers is plain text. A place is start,
end, line, depth, kind `u8`, and the line's text up to 400 bytes. The depth of a declaration counts the types,
functions, objects and modules around it; that of a use or a match is 0.

A laid out row is its line, its position, its indent in cells, its text, a `u8` (bit 0: colors are known, bit 1: the
line goes on in the next row, bit 2: the row goes on from the one before), a list of tokens as in a row, and a list of
characters, each its bytes `u8` and its cells `u8`. That list is empty when every character is one byte and one cell. A
token that goes over a row's end is cut there. Only the first 1 MiB of a line has tokens. The list of marks holds those
that touch one of the rows, and is there without any as well.

When `view` or `read` asked for a part of every line, a row's position is that of its text, which starts and ends at the
edge of a code point, and tokens are cut to it. The list of marks is there without any as well, and the reply ends with
a list with the number of rows as its count and two numbers for each, in the order of all rows: the byte of the line
where its text starts, and how many the line has. An engine that does not know these fields gives rows from the first
byte on, without that list. In a document that is laid out, `view` does not go by these fields until the layout ends.

After the rows of a document that has marks comes the list of the marks that touch them. A mark is its layer, start, end
and id, and a `u8` that is 1 when text inside it changed since `mark`.

A change is its first line and line count in the older document, the same in the newer one, and a kind `u8` (0 text, 1
only blanks, 2 only line breaks). Changes ascend, with an unchanged line between any two. Lines between changes are the
same in both. A text that ends in a line break has no line after it here, and a last line without a break differs from
the same line with one. At most 20,000 changes are given, the last of which then covers the rest.

Token kinds: 0 comment, 1 string, 2 escape, 3 number, 4 keyword, 5 type, 6 function, 7 constant, 8 name, 9 property, 10
annotation, 11 directive, 12 operator, 13 punctuation. Place kinds: 0 module, 1 type, 2 function, 3 variable, 4
parameter, 5 member, 6 import, 254 match, 255 use.

## Blocks

`blocks` describes a Markdown document for a host that draws a rendered view of it. It gives every block that has a line
among those asked for, each one whole, together with the quotes, list items, alerts and footnotes around it. A host asks
for the lines it shows and asks again when they or the text change; a count of 4294967295 asks for all of them. Other
documents, and text over 32 MiB, get an error.

A block is its kind `u8`, its depth `u8`, its first and its last source line, then the fields of its kind. Quotes,
alerts, footnotes and list items come before the blocks they hold, which are one deeper; the next block that is not
deeper ends them. The lines let a host scroll the source and the view together: blocks come in the order of their first
lines.

| Kind | Fields |
|---|---|
| 0 paragraph | text |
| 1 heading | level `u8` (1 to 6), text |
| 2 quote | |
| 3 list item | numbered `u8`, number (0 without one), task `u8` (0 none, 1 open, 2 done) |
| 4 code | language name, source line of the first line of code, list of lines of code |
| 5 table | list of alignments, each `u8` (0 none, 1 left, 2 center, 3 right), list of rows; the first is the head |
| 6 rule | |
| 7 image | text, which is one run that is an image |
| 8 front matter | as code |
| 9 footnote | number, name |
| 10 alert | what `u8` (0 note, 1 tip, 2 important, 3 warning, 4 caution) |

A text is a list of runs. A run is its style `u8`, its string, the number of its link's target when the style has bit 4,
and the number of its image's target when it has bit 5. Numbers count from 0 in the list of targets, which follows the
blocks. The bits of a style are 0 strong, 1 emphasis, 2 strikethrough, 3 code, 4 link, 5 image and 6 HTML. The string of
an image is its description and may be empty. A line break in a string is a break to draw; other breaks of the source
are blanks.

A line of code is its string and a list of tokens as in a row. The language is the engine's name for it, or the word in
the source when the engine does not know it. A host that looks for one, such as `mermaid` for a drawing, compares it
without regard to capitals, as a word that one version does not know can be a name in the next. A row of a table is a
list of texts, one for each cell; it may have fewer cells than there are columns, and the rest are empty.

Nothing in the reply is HTML. Tags and comments of the source are strings with bit 6, and a block of HTML is a paragraph
of one such string. A host shows them as text or leaves them out, and never hands them to anything that interprets them;
only `<br>` becomes a line break. Targets are data from the document, as it writes them once Markdown's own escapes are
read, with `mailto:` or `http://` before a plain mail or `www.` address. They may name any scheme, such as `javascript:`
or `file:`, or any path. The host decides what may be opened, and it loads nothing, images included, unless its user or
its settings allow that.

**Options.** They may be left out. Kinds 9 and 10, bit 7 of a style and the list of titles are there only with bit 0,
as footnotes and alerts are text for a host that does not ask for them. Markdown in a block of code has colors only with
it, and other code has them further into a long line. An engine that does not know the options
ignores them, and its reply ends with the targets.

A footnote is a block that starts with `[^name]:` and holds what follows on that line, the rest of its paragraph and all
that is indented by four columns, also behind blank lines. It comes at its place in the source, and the host decides
where to show it. Footnotes are counted from 1 in the order of the document. A run with bit 7 names one: its string is
the name as it is written there, and behind the numbers of targets come the footnote's number and its first source line,
which a host needs when the footnote is not among the lines it asked for. Of several with one name, the first is meant,
and `[^name]` without a footnote is text. An alert is an outermost quote whose first line is `[!NOTE]` or one of the
others and nothing else; that line is not among its blocks. The title of a link or an image is what stands in quotes
behind its target, with a line break where the source has one. Titles come in the order of their targets, for those that
have one.

## Failure

A request that cannot be done, or that ends before its last field, gets an error and changes nothing, but that a file
whose part is refused is not opened; bytes after the last field are ignored. A host sends none, as a later engine may
read them. A host takes a reason that it does not know for 0. A frame too short for its number, operation and document,
or larger than 257 MiB, ends the engine with an exit status other than 0.

To test what a host does when the engine fails on a document, start the engine with `INCANT_FAULT` set to anything:
operation 255 then makes it fail on the document of the request.