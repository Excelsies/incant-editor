# Architecture

`incant-core` does no I/O, starts no threads and draws nothing. `incant-engine` runs it as a process, which every host
application starts and talks to by the [engine protocol](protocol.md). The host reads and writes the files, passes input
in and paints the rows it gets back.

The process boundary is deliberate. A failure in the engine leaves the host running, a host never waits on the engine to
paint, and the engine can be replaced by any program that speaks the protocol.

## Text

`Text` keeps UTF-8 in chunks of at most 8 KiB with the byte and line-break count of each. An edit rewrites one chunk in
place, or the chunks it touches when they outgrow the limit. Positions are byte offsets, and the search for one starts
where the last one was found, so many edits in order take no longer each in a large text. `Lines` reads lines in order
without searching for each.

## Document

`Document` is an open file. Its text is UTF-8, whatever the file is in, and has no zero bytes. The encoding, a byte
order mark and mixed line breaks are kept, so saving writes back every byte that was not edited; new lines get the break
most lines use. How the file is written is part of an undo step where that step changes it. That includes whether the
encoding is only presumed: nobody chose it, and the file never held more than ASCII. A reload then finds it anew.

`opening.rs` takes a file in parts, so only the document is held and not the file beside it. It waits for 64 KiB before
it decides on an encoding, so how the file is cut makes no difference. `write` gives a file in parts in the same way. A
file that is read again is compared with the text while it comes: what both start with is only counted, and the parts
from the first difference on are kept until all are there. `version.rs` then reads the new text from the pieces of the
old one and those.

Every edit is a transaction over all cursors. Typing and erasing join the previous undo step until a pause of one
second, a cursor move or a save, and are stored as one change per cursor. History takes at most 8 MiB, and always keeps
the last step. `save_point` names the state a save writes, and `saved` marks it once written, so edits made during the
save still count as unsaved.

Edits return `LineEdit`s, which the highlighter and the layout follow.

`motion.rs` moves cursors and picks words and lines, `lines.rs` edits whole lines and keeps the selections on their
text, `search.rs` finds text, and `occurrence.rs` selects one place after another that holds the same. The step of an
indent is what the project says, else it is read from 2,000 lines of the file, of a longer one half at its start and
half in its middle. The caret is the head of the selection that moved last. For a step, 1 KiB on each side of a cursor
is read. A word or character that goes on beyond that is read once for all cursors in it, by `long_runs.rs`.

`comments.rs` toggles comments. Where a language has only comments with an end, these do not nest, so each line gets its
own, and lines that hold a mark of another one are refused. The state at the first line of a run of lines says which
language it is in and whether a comment may start there. The lines below need no look at theirs: a line that became a
comment leaves the next one to start as it did.

`typing.rs` does what one key does. To see whether a cursor is in a string it puts a mark there and colors the line. The
document remembers the partners typing added until the cursor leaves them. `replace.rs` finds and replaces by regular
expression; matches close to each other become one edit, which takes less memory than many. Changes at places a host
gives go the same way.

`complete.rs` goes from the cursor outward line by line, the nearer side first, and stops when no farther name could be
among the nearest 50. It keeps no list of words between requests. Reading tokens is what takes time, so it is done only
for lines that hold the letters at the start of a word that is new. All of a search is counted in steps, which end it
after about 10 ms.

`tidy.rs` cleans line ends. Whether a blank is in a string is told by the colors, which are read only as far as the last
line that depends on them. Where a string or a text up to a word may go on, the blanks stay.

`config.rs` reads `.editorconfig` files. A section's name is matched by moving all places in the path that it may have
come to at once, part by part. So the time is the length of the name times that of the path, also with many stars or
brackets in brackets, and a count of steps ends it when both are very long. `*`, `?` and sets are those of the
specification; as its tests ask, a set with a slash in it is plain text, `[a-z]` is a range, and `**/` also stands for
no folder.

`regex.rs` turns a pattern into a program of at most 4,000 instructions and follows all ways to match side by side, so
the time is at most the text times the program. Of the groups, it follows only those that the new text of a replacement
asks for, at most nine. A search that takes more than 50 million steps and 16 for each byte of the file ends with an
error.

`brackets.rs` finds partners line by line, and colors only lines that hold the bracket. Nearby this is done at once, and
further away in parts of 64 KiB: `Pairing` keeps the place and the depth between them. `folds.rs` reads the folds in
one pass with the colors, without keeping either.

## Encodings

`encoding.rs` reads and writes UTF-8, UTF-16, UTF-32, 35 encodings of one byte for each character, and Shift_JIS,
EUC-JP, GB18030, Big5 and EUC-KR. Their tables take about 230 KiB of the program. `tools/encoding_tables.py` makes them
from the mappings that come with Python; EUC-JP has the characters that Windows and web browsers read in it.
`tools/encoding_samples.py` makes the files in `conformance/` that hold them to it. Shift_JIS, EUC-JP and Big5 have
several rows of bytes for a few characters; a file that holds one that would be written as another is refused, as saving
it would change it.

Text that is not UTF-8, or is ASCII alone, is in the older encoding that it names itself in its first 1,024 bytes, as
long as it can be read in that. `named.rs` looks for the name in the first line of XML, in a `<meta>` of HTML, in the
`@charset` of a style sheet and in a comment of the first two lines with `coding:`, as Python, Ruby and Emacs know it.
As in browsers, ISO-8859-1 and ASCII are windows-1252 there.

`guess.rs` finds the encoding of text that does not say it. Of those in which the bytes are text at all, it takes the
one that reads best: letters that go together as those of one language, no capitals or signs inside of words, quotation
marks and signs such as `®` where a sentence has them, and in East Asian text the characters in daily use. It judges by
8 KiB of words that are not all ASCII. Texts of a few lines are mostly read in the right encoding. Single words, texts
in capitals and the frames that DOS programs draw often are not, and the right one may then be missing among the six
that a host is told of.

`files.rs` knows other kinds of files by the bytes they start with, and reads the size of a picture from its header.

## Syntax

A `Language` is a table: comments, quotes, words and a few switches. One lexer reads all code. `documents.rs` reads
markup, Markdown, YAML, style details and diffs with the same states, and hands the code inside them to the lexer of its
language. `literals.rs` reads what a table cannot say: sigils in Elixir, patterns in Perl and Ruby, texts up to a word
in shells, PHP and Ruby, apostrophes in Haskell and the like. `dollars.rs` reads dollar quotes in SQL: a line in such
code is first searched for the mark that ends it, and only what is in front of that is read as code. A long line keeps
how far it was searched, so that its next part does not do it again. `batch.rs` reads batch files command by command, as
only its place says what a word is there. `elements.rs` reads the tags and text of JSX. Where a mark may mean two things
it opens nothing, as a string that never ends costs more than one that is missed. The state at a line's start says which
comments, strings and code inside strings are open, at most six deep; most strings share a place with the code in them,
and so do two elements with code around another one.

`Highlighter` keeps that state for every line. After an edit it reads on from the changed line and stops at the first
line that starts as it did before. `advance` takes a number of lines, so a frontend spreads a large file over several
frames; until a line is reached its tokens are a guess. The engine reads only as far as the rows a host shows.

A line over 8 KiB is read in parts. `parts.rs` keeps all that the lexer goes by at a place about every 8 KiB of it, also
within long strings and comments. The tokens of a row in the middle are read on from the place before it, and are those
that reading from the start gives. What a mark is goes by no more than 2,000 bytes on each side of it. `Look` cuts a
line there, never within a character, and says so, as a word is not known to end where only the looking does. So the
places in front of an edit still hold, and those behind it do once reading on comes to one of them with everything as it
was. A key in a line of 1 MB takes 2 to 4 ms then, and most of that is for going through the text. One that opens a
string or the like is followed by reading up to all of the line: 15 to 60 ms for 1 MB, as the language goes, and up to
100 ms where names in strings follow each other closely, as in a shell's `"$a $a`. The reply to a key waits for half of
a mebibyte of that, in which a search for a mark counts too; rows that need more are sent again. A step of `advance`
ends within such a line.

Emphasis in Markdown may end on a later line, and is none when it does not. So `spans.rs` looks at the lines below, at
most eight, before the state of the next line says that one goes on, and an edit makes that many lines above it be read
again. The tokens of a line go by the start of the next one as well. Front matter and the rows of a table are a state
too, in which nothing goes on.

`scripts.rs` finds the language of a file whose name says nothing by the interpreter in its first 256 bytes, or by the
start of XML or HTML behind any blanks. `headers.rs` tells C from C++ in a `.h` file by its first 64 KiB, which takes up
to 2 ms. Neither looks again while the text is edited. The lexers of the languages in a Markdown or HTML file are made
when a line first needs them.

## Rows of a set width

A host may ask for lines broken into rows. `cells.rs` says how many cells a character takes, from three tables made of
Unicode 18.0.0: the characters that take none, those that take two, and those that a selector turns into emoji.
`examples/cells.rs` compares every character with Unicode's files, and a test notices when the tables change. `wrap.rs`
finds where a row ends, from nothing but its text and its indent. Text of plain bytes, as most is, needs no look at
single characters.

`Layout` counts the rows of every line and keeps the count alone, in a byte: 0 is a hidden line, and 255 stands for a
line in a short list. Where rows end is read again when they are asked for. A line over 64 KiB is counted in parts, each
of which starts a row, so a key costs one line or one part, however long the line is. The last row of a part is read
again with the text behind it when either changes, and ends as it would without parts, unless the next part would have
to be counted for that alone. It then ends early, and a new layout counts the line on from there. The rows above a line
are added up from the nearest place that is known: the start, the end, or what was looked for last on the screen or for
the caret. Edits are followed in the turn they are made in. What an edit does to places is in `LineEdit`, which says
where in its lines it starts and ends.

A layout of plain text takes 1 to 3 ms for 1 MB and 30 to 100 ms for 32 MB, the more the narrower its rows are. Text
with many other characters or tabs, such as Thai, Hindi or joined emoji, takes 0.2 to 1.6 s for 32 MB, and 32 million
empty lines take 0.6 to 0.8 s. A slice takes 5 to 12 ms of that, and up to 20 ms on a busy machine. `examples/layout.rs`
measures it. `rows.rs` moves cursors by rows. They ascend, so the rows of many are read once.

## Formatting

`format/` holds one formatter per language. Each reads the text once where it is stored and asks for blanks to be
changed; it has no way to change anything else. The step of an indent is the file's own. Line breaks inside a statement
and one empty line between items stay.

- JSON: every item gets a line. An array or object on one line that holds no filled one stays there up to 100 columns,
  except the outermost. Comments and commas before a closing bracket are kept.
- XML: every element gets a line. The content of an element is left as it is when it holds text, CDATA or no element,
  when a blank without a line break stands between two elements, under `xml:space="preserve"`, and in `pre`,
  `textarea`, `script`, `style`, `text` and `tspan`. Lines inside a tag move along with it.
- CSS, SCSS, Less: every statement gets a line. Blanks come or go only around commas, brackets, a property's colon,
  `{`, `;` and the marks between selectors. Custom properties, `url()` without quotes and `progid:` filters are left as
  they are.

A formatted text is formatted again without a change: when the step read from the file differs from the one its first
indented line shows, a text that is right by the latter is left alone.

`version.rs` turns the text into another version of it, for `replace all` and `reload`. It compares them line by line,
by Myers' method without a trace; past 2,000 lines removed or added, the lines that each text has once divide it into
parts. `pairing.rs` decides which lines are the same: those that are but for their blanks, so that a bracket is not
taken for one of another level when the indentation changes. Of the ways to pair as many lines, one that leaves more of
them equal is better, and brackets and blank lines alone do not part a change. Where only blanks differ, only those are
stored. `journey.rs` finds the cursors again. `packed.rs` holds the changes of both in one undo step, 12 bytes each
besides the text that the document does not have, and makes those near each other in one edit.

Formatting takes 6 to 40 ms for 1 MB and 0.6 to 1.2 s for 32 MB, and about three times as long for a style sheet that is
all short rules on one line. Replacing the whole text and reloading take 15 to 20 ms for 1 MB when one line changed and
60 to 110 ms when most did, up to 0.5 s with 20,000 cursors, and 0.3 to 1.8 s for 20 MB.

## Navigation

`OutlineReader` finds the declarations of a file from its tokens and brackets, or its indentation in Python. `words.rs`
reads the tokens and joins each bracket to its partner; `reader.rs` then goes over them once. `advance` takes a number
of lines, as the highlighter does, so a frontend spreads a large file over several frames; `Outline::read` does it all
at once. A language's `Shape` says whether the type or a keyword comes before a name. Words such as `type`, `match` and
`data` are names where the tokens around them show that they are not keywords, and so is the last label of a block in
Terraform. Rows have the same view of keywords, but not in lines over 8 KiB, where the tokens around may be missing. Of
a word at the end of its line, which may go on as either, rows show a keyword and `uses` finds a name.
`reader/unnamed.rs` declares what no word leads to: rules of style sheets, blocks of Terraform and equations of Haskell,
which are known in the whole file.
`quoted.rs` says for a file of SQL whether its texts in double quotes are names, and when two names are the same. It
reads the start of the file for that once one of them matters, and the highlighter keeps the answer until the next edit.

In XML and HTML, `markup.rs` has the attributes that name an element, which only the outline reads as names; to all else
in a value there is none. `reader/markup.rs` declares the elements that have one. Which elements are open is kept on a
list, with the innermost of each name, so that an end tag finds its start at once however many elements have none.

`ReferenceReader` in `values.rs` finds the names in values, apart from the declarations. Its tables say for each element
and attribute what kind of thing a value names, and in which namespace. Two places are the same name only when all of
that is equal, so what no table has is no name rather than one too many. A value that no table knows, or that does not
look as its table says, may still use one. Its text is kept, and a name that stands in it as a word has no places but
its declarations. The reader goes through the whole file in slices, with the elements that are open and the prefixes
they declare, and takes 16 bytes for each name and at most a few times the bytes of these values.

Functions, types and modules are scopes, and so are lambdas, up to where their expression ends, and objects written out
in JavaScript, which have members as types do. Names in `namespace {` and `extern "C" {` belong to what is around them.

`definitions` looks outward through the scopes around a name; after a dot it gives every member of that name, or only
those of the class around it after `this` or `self`. Imports count only when nothing else declares the name, and so do
members in languages that reach them through a dot only. In Kotlin a parameter of a class counts while an object is
made, so not in methods and accessors. `uses` finds a name in code, not in comments and strings,
except for code inside strings such as `"$name"`. A token in the text of Markdown may cover a sentence, so none there
counts as a name. An annotation such as `@Name` keeps its color, and counts as the name behind the mark.
Words that only look like names, such as `null` and, where types are keywords, `int`, are kept in one place
(`navigation/reserved.rs`), with what a language takes all the same: a function `null` in PHP, `def nil?` in Ruby or a
member `true` in JavaScript. In any other place the outline does not declare them. `complete` offers one only behind a
dot, `->` or `::`, when it stands somewhere as a member may, as in `{ true: 1 }`; it goes by the marks around the word.

`scan` finds the uses of a name in a file that is not open. Most files of a project do not hold the name, so the text is
searched for it before anything else is done; for a name in ASCII and a file without zero bytes, even before it is known
what encoding a file that is not UTF-8 is in. The rest is one pass: the tokens of each line say how the next one starts,
are looked through for the name, and become the words that the declarations are read from. Those take several times the
memory of the text, so after 1 MiB without a use they are not kept, and are read again if one comes after all. A project
is searched by a second engine process, which reads one file at a time and never holds up typing.

### By type

`types/` finds declarations by the types of a project. `read.rs` goes over the words of a file once and notes its
package, imports, types with what they inherit from, and members with their kind, their type as it is written, the
number of their parameters and where they stand. A member without a written type keeps what its value begins with, as
`Shelf` of `val a = Shelf(1)`. `record.rs` packs this into one array of 32-bit numbers for a file, and `names.rs` holds
each name once and counts how many files use it. So a file is replaced or taken away without looking at others, and
nothing is looked up when it is put in: what a name means is found when somebody asks. `tops.rs` tells which files
declare a name for all of a package. Another language needs a way to read its files into the same records.

A question reads the file it is about, puts what that declares into the index for as long as it takes, and goes from the
name backward. `scope.rs` finds locals and parameters by walking out of the brackets around a name. `code.rs` tells the
type of an expression: a local by its type or its value, a call by what the method gives back, a chain from its first
name on. `find.rs` finds a type by its written name the way the languages do, through the types around it, imports, the
package and what each language imports by itself, and members through the types above.

`memory.rs` keeps what was found for one place for the places behind it, together with how many questions it led to,
each asked for the one before. As these have a limit, an answer is taken again only where it would be found again
without the memory: one that is whole where it is not too deep, and one that was cut short at the same depth only. A
place for which the time may not have been enough without what was kept is asked about once more by itself. So what a
place means does not go by the places before it. A request keeps it from one slice to the next, and lets it go when the
index had to do with another file in between, as names may have other numbers then.

A type that several files of a package declare is one type for a place in any other file, and has the members of all of
them. What these files lead to stays one for all in the same way. Where they do not say the same of it, as when they let
it inherit from different types, or only one of them has a member that another one may inherit, it is not known which is
meant. So it makes no difference in which order files came, except in the rare cases that the limits name.

A name starts as not known. It is known only when each step to it is one of the forms that the reader has a rule for,
and the text and the index prove it; a form without a rule, or with two readings, leaves it so, and what is not known
makes the rest of a chain so. A name is said to be another's only when it is known to be. A type that no file declares
is one of a library only when an import, a list of names in `outside.rs` or its package says so; else its file may be
missing, and what hangs on it is not known. In Groovy a member is never known, as the code that runs decides.
`tests/forms.txt` has the forms of the three languages with what each name in them means, and both the declarations and
the uses are held to it: whoever adds a rule adds its form.

`outside.rs` has the members of the runtime's types that most code uses, such as those of `Object`, and the names of the
fields that its classes hand down, as a type above may be one that nobody gave.

A file in the index has a number for its text. A question about a file whose text has another number puts that text into
the index first, for good. A declaration goes by a mark, a number made of its name, what it is in, its parameters and
the name of the type that it extends in Kotlin, so a host can ask about it after its file changed. Two that are alike in
one file have marks that hold for that text only.

`store.rs` writes the index as bytes and reads it back, a file at a time, for a host that keeps them between two starts.
A line in front has the version and a number that `build.rs` makes of all sources of `incant-core`, where files are
decoded and read, so any change of either makes older bytes unfit, without anybody having to think of it. A sum shows
damage. Bytes with a sum that fits are not trusted either: each number in them is held to what is there, and memory is
taken for what came, not for what is said to come.

For the uses of a declaration, `family.rs` collects the types above its own, and all below those of them that declare
the same member, once, and then tells for each place with the name what it means: the declaration itself, another one,
or that it is not known, as for one that may stand in for it when the code runs. `names_in` in `find.rs` tells by which
names the files of a language call a declaration, and the places are those of these names. A name is only known to mean
a declaration that goes by it there. So whatever is known to lead to a declaration is among its places, and a rule that
finds one by any other name leaves it not known. No place is left out for its verdict: the reader knows the forms it was
given, and one it misreads must show as a wrong word in a full list, not as a place that is not there. The tests hold
the places by type to those by name.

Questions and changes of the index have turns, by which they are worked on one after another. So the index is the same
until a question is answered, and a question sees what came before it.

### How often a verdict is right

What the engine says of the uses of a declaration was compared with what the compilers make of it, in seven libraries of
Java, five of Kotlin and the parts of Groovy that are written in it. In Java and Groovy, no place that the compiler
takes for a use was missing. In Kotlin 12 of 184,000 were, which finding by name misses too: a `value` alone on its
line, or a `catch` that starts one. These are the places of which it was right:

| | Means this one | Means another one | Not known |
|---|---|---|---|
| Java | 99.9 of 100 (62,000 places) | 100 of 100 (529,000) | 29 of 100 (13) |
| Kotlin | 99.9 of 100 (27,000 places) | 100 of 100 (99,000) | 32 of 100 (37) |
| Types in Groovy | 100 of 100 (4,200 places) | 99.9 of 100 (930) | 3 of 100 (75) |

The last column has their share of all places and, in brackets, how many of 100 of them do mean the declaration or the
same method in a type above or below. All this holds for that code: a form that the engine misreads may be common in
yours. Members in Groovy are never known. The `expect` and the `actual` of a declaration count as one here.

## Memory

An open file takes its own size plus about 1 MiB for the program and 13 bytes per line, and in lines over 8 KiB about 2%
of their size once their colors were read. Nothing else that can be computed again on request is kept: an outline is
read anew each time, and takes four to five times the file while it is read. A layout takes 1 byte more per line, and as
much again while the next one is counted. A text in an older encoding is held as UTF-8, where most letters beyond ASCII
take 2 or 3 bytes. Opening at once takes twice the file for a moment, as the request holds it too; opening and saving in
parts takes a few MiB more than the document. A reload in parts takes the rest of the file from the first difference on,
and the lines that differ about five times while they change, of which the text before stays as the undo step. The
blocks of a screen of Markdown take about 100 KiB while they are read, and those of a whole document three to six times
the file for prose and 10 to 30 times for code, short items and tables, the reply included.

A reload or `replace all` with very many selections takes much more for a moment: up to about 160 MiB for a file of 7
MiB with 100,000 of them when all of its lines change. A third to almost half of that is for keeping text from elsewhere
out of what is selected.

The index of types takes 20 bytes for each member, 24 for a type, 8 for an import, about 100 for a file, and for each
different name its own length and about 16. For a project of 20,600 files with 112 MiB of code, which declare 27,000
types and 352,000 members with 177,000 names, that is 19 MiB, and 1 MiB more after all files were given again. A file is
read from its text without a copy of it as a document. Of ordinary code that takes 8 times its size meanwhile, and of
nothing but marks and names of one letter up to 30 times, which is 60 MiB for the largest file that the index takes.
Files that wait to be read take up to 32 MiB; with more, the engine reads some before it takes the next request. The
index of that project is stored in 15 MB. An engine without an index keeps nothing for it.

Compiled patterns, matches and folds are not kept either. A regular expression takes a few KiB while it runs and about 1
MiB at its limits, plus a copy of the file when it matches line breaks. A replacement keeps the text from its first
match to its last in undo when matches are close to each other.

Formatting needs no copy of the file. It takes 12 bytes and the blanks for each place that changes, which stay as the
undo step: nothing for a formatted file, a third of its size to all of it when most lines change. `replace all` holds
the request and 16 bytes per line while it compares, and keeps the blanks or lines that differ. An undo step of such an
edit, or of any over 1 MiB, holds only the text that the document has not: the one before the edit, and once it is
undone the one after it. As the last step is always kept, replacing a large file by an unrelated one, or pasting over
all of it, takes twice its size until the next edit, and a deleted text stays as long. A paste of 256 MiB over 256 MiB
takes up to 1.9 GiB for a moment.

A plain text needs no state for its lines, so a log of 1 GB takes little more than its size. Texts are in pieces of a
few KiB, which the allocator keeps when they are freed. So when nothing was asked for a second, the engine once has it
give back every page that nothing is on, whatever was freed: a closed document, a replaced text, undo steps, what a
search needed. This is one call of glibc and the only one that the compiler cannot check; `incant-core` has none.

## Comparing and marks

`changes.rs` compares two texts by lines with the method of `version.rs`, which finds the fewest changes. When more than
2,000 lines differ, the texts are first matched at the lines each of them holds once. Lines are compared by a number for
each and then read, so a line said to be the same is the same. Lines only added or removed are shown where they read
best: starting with the line indented least, after a blank one if there is one.

Lines taken from another document are exchanged as whole lines.

`marks.rs` moves the ranges of hosts along with each edit. The places that `replace` and `change places` put text in are
kept one by one, so ranges follow each of them exactly. When an edit puts in much of what it takes away, as moving lines
or a formatter does, and a range starts or ends in that, `journey.rs` finds out what became of it: it matches lines as
`pairing.rs` does. A small block that is left is compared by words across its lines, which finds lines that were split,
joined or edited beside new ones; what has too little in common for that is matched by letters and digits in any case,
and the rest is paired in order. Words are compared only where a range needs it. A range whose text is gone is looked
for on lines that went away in one place and came in another. Cursors go the same way when the whole text is replaced, a
file is reloaded or lines are taken, tied to the character beside them, and the ends of what is selected to its first
and last one. Any line may have a blank or a break like that one, so for these the letters around them tell which it is.
Words are compared without the blanks between them and in any case for these, and as many words that took the place of
others are paired one by one, so that a cursor whose character is gone keeps its place in its word. The time for all of
this is limited; past it lines are paired in order. In changes over 8 MiB, lines are matched without their blanks only,
and in one that takes away and puts in more than 512 MiB together, what starts or ends in it goes by its place there.
When many lines are in another order, the search between those that each text holds once has a limit for all of them
together; past it they count as changed.

The ends of a selection that went to different places would have everything between them selected. `held.rs` goes over
what is between them and keeps the part that was selected. Text that the edit left alone is known by its place, but that
does not hold for the words that lines have in common: of `import a` and `import b`, changed one for the other, it left
`import` alone. So a line that text was put in is first looked up among those of the text before. When it is there once
and is no longer in its place, it is that line, and the ends of a selection in it go with it. Only then do letters that
are still in their place count, and else a word that each of the two texts has once. Nothing is looked up in changes
over 8 MiB, and no line over 4,096 bytes, on either side. In a text over 256 MiB, which would have to be copied for
this, a selection keeps all that is between its ends.

Many selections may have their ends on one long line or around the same lines. So where a long line ends and how far
blank and new lines go is only looked for once, by `Runs` in `reader.rs`.

What cannot always be told after such an edit:

- An edit that brings a `\r` and a `\n` together moves a mark that starts or ends between them to before the `\r`, and
  undo leaves it there.
- When a block gets another one around it, a cursor on a bracket alone on its line may go to one beside it: which of
  several such lines is new cannot be told.
- When lines are indented anew and joined in one edit, a cursor on a line that is repeated often, such as `></script>`
  in HTML, may go to another one like it. When much is deleted around a line that stayed, that line is in rare cases not
  found, and a cursor on it goes beside what is left.
- When lines are split, joined or emptied and most of their words replaced, all in one edit, a cursor may end up beside
  another word near its place.
- `take` compares lines with those in their place first. When a word at the end of a selection goes on to the next line
  and the one behind it was blank, the selection may end before that word.
- A line from outside that comes into a selection and is changed in the same edit counts as new text, and is selected
  then, unless it has a word that the text had once and has once now, and no letters in common with the line it takes
  the place of. So does one of signs only, and one that was there several times. A copy of a line that was there once
  does not, but it does when it is changed as well, or starts or ends as the line it takes the place of.
- A selected line is followed to its new place when only its blanks changed, and it was there once and is there once.
  One that is changed in the same edit is only found by the words that stayed together, so the selection may become a
  cursor. Selected lines that change their order among themselves keep only a part selected. So may one that a formatter
  splits, when one of the new lines, such as `);` or `} else {`, is like a line that was there once elsewhere: that one
  counts as not selected.
- When a word on a changed line starts as one that comes in front of it does, `replace all` cannot tell which of the two
  has the letters they share: in `one three` that becomes `one two three`, a selected `three` has `two` in it as well.
- When `replace` puts text in at more than 500,000 places, those near each other count as one change, and marks between
  them are looked for by their text.

## Slow requests

An outline and what needs one are read in slices of about 500 lines between other requests, after the colors of what is
on the screen. A search that is not done within 2 million steps, about 10 ms, goes on in slices too, before any outline.
A `Finding` keeps where it is: the line, the place in it and the ways to match that are open there. A layout that is not
counted within about 10 ms goes on in slices as well, before the colors and the searches; edits made meanwhile
send it back to the lines they touch. Everything else is answered at once, `replace` included, as the requests after an
edit build on its result.

## Markdown

`markdown/` reads a Markdown document into a flat list of blocks for a rendered view, on request only. `blocks.rs` goes
through all lines once and finds which quotes and items each goes on, and what starts or ends on it. A block outside the
lines asked for is dropped as soon as it ends; only link definitions and the names of footnotes are kept from it.
`inline.rs` and `content.rs` then read what is in the blocks that stayed, one at a time, straight into the reply. A
block of code gets the lexer of its language, made for the first block that needs one. Nothing is kept afterward.

Marks and brackets are matched on stacks, and what was looked for in vain is noted, so the time stays in proportion to
the text. Link targets are given once and referred to by number, and the empty cells of a table are left out, so the
answer does too.

## Conformance

`conformance/` holds the expected colors, declarations, Markdown blocks and results of edits as text, apart from the
tests that read them. The tests of `incant-engine` talk to the program named by `INCANT_ENGINE` when it is set. Together
they are what another implementation of the engine has to pass. `frames.txt`, `files.txt` and `types.txt` hold whole
frames, byte by byte with what each means, for the tests of hosts as well; `answers.txt` holds those of a host that lays
nothing out. `layout.txt` shows where rows end. `encodings.txt` holds texts and their bytes in many encodings,
`codepages.txt` the characters of those with one byte for each, and `pairs.txt` sums of those of the others.

## Limits

The [protocol](protocol.md#failures-order-and-limits) has the largest sizes of files and requests, and
[Languages](languages.md) what is not read in each language.

### Size and time

- Colors end 1 MiB into a line. What it opens after that, such as a comment, is not seen by the lines below it.
- Names to complete with may be missing where a search is cut short: far away in a file with many long lines, past the
  first 100,000 bytes of another line, and more than 50,000 bytes away in the same one. Names over 1,000 bytes are not
  offered.
- `tidy` on a large file that was just opened and `take` of many thousand lines in a document with many marks hold up
  other requests in proportion to their size.
- Outline steps are short except on one very long line: its tokens are read at once, 20 to 65 ms for 1 MB. Those of
  `references` take 15 to 100 ms there.
- `read` reads all colors up to its last row in one go, and `blocks` those of the code in it: 50 to 60 ms for 1 MB, in
  long lines and short ones. Thirty lines of 1 MB in one block of code take 1.6 s and 550 MB.
- Each reply reads a long line on from the place before its rows, 1 to 2 ms for a line of 1 MB. Where that is one word
  or operator, or strings and code hold each other deeper than is read, it takes up to 30 ms. A key among many marks of
  dollar quotes in SQL takes 10 to 20 ms where one or two of the quotes are open, and 70 to 160 ms with three to five.
- An edit that touches most of a large laid out text counts it again in its own turn, about as long as a layout takes.
- What goes by every cursor, hidden range or line is done in one go, and other documents wait for it: 100,000 cursors
  that move by rows, as many hidden ranges, or an edit that adds lines to millions of others.
- A change anywhere in a Markdown document means going through its lines again from the start, and a long table or block
  of code is sent whole when any line of it is asked for.
- A key gets no partner past the first 1 MiB of a line, and none at cursors after the first 32 KiB of lines read, of
  which a long line counts as 9 KiB and a bit more for each cursor. Behind a colon in Python and YAML, a new line is
  indented when the line before it is no longer than what is left of that. Over 20,000 blanks in front of a line are not
  taken over to the next one.

### Encodings

- A file of ASCII alone that names an older encoding is in that only when it is opened in parts. `open` takes it as
  UTF-8, and what is typed in it is saved so.
- Where bytes far into a file show that the encoding that it names is wrong, what was read is written back in that and
  read again, with the same memory once more and while other documents wait: up to 0.5 s for 4 MiB. Behind more text, or
  behind a pair of bytes that would be written as another one, the file is refused.
- `set encoding` leaves the name that a file gives itself as it is. Characters of windows-1252 that ISO-8859-1 has not,
  such as `€`, are written into a file that names ISO-8859-1 as well: browsers read them, strict readers of XML do not.

### Names and search

- Without an index, navigation goes by names, not types: members of the same name in different classes are all offered.
- A pattern has no lookaround and no references back. `\d` is 0 to 9.
- `find` with whole words, and `occurrence` after a plain cursor, end a word before a mark that is a character of its
  own: `cafe` is also found in `cafe` followed by a combining accent, and a Thai letter before a mark of its tone.
- To `complete`, words in a script without blanks between them, such as Chinese and Japanese, are one name up to the
  next mark. Emoji end a name, also where a language allows them in one. `complete` and `put name` may take different
  parts for a name while colors are a guess. A name with a mark in front or a blank in it that goes on behind the first
  MiB of its line, or behind byte 100,000 of another line, may be offered cut there.

### Types

- Only Java, Kotlin and Groovy have an index. What libraries declare is not in it, and neither is what a compiler or a
  plugin adds, except for the getters and setters of Lombok. So a name is not known where a library's type may have it:
  in a class that extends one, a name without a dot that nothing in the project declares nearer.
- A type that no file declares is taken for one of a library when an import names it in a package without a file in the
  index, when every file of the language knows it, as `String`, or when it is one of the common packages of Java and the
  file imports a package of Java with `.*`. When a file with a type by such a name is missing, nothing tells. Any other
  type may be in a file that is not there, and its members are not known; neither are those of a type that comes by
  `import lib.*`.
- Members in Groovy are never known.
- What a library or the Java runtime calls by its name shows nowhere: `main`, `writeObject` and others for
  serialization, and what is found by reflection or by a text with its name, as in `Color.valueOf("RED")`.
- Not in the index are methods of Java called `var`, functions of Kotlin called `by`, `catch`, `finally` or `suspend`,
  methods of Groovy called `trait`, and what is declared with an annotation between its type and `[]`, as in
  `char[] @Nullable [] a`. `follow` does not lead to them, and their uses get an error.
- Of several methods with one name, those with as many parameters as the call has arguments are given, whatever types
  these have. When more than one is left, all of them are places of a name that is known.
- Not known are parameters of lambdas without a type, `it`, what a type parameter stands for, the receivers of `apply`,
  `with` and `run`, what a check with `is` or `!= null` tells, the names of arguments in `f(size = 1)`, and values
  without a type in Groovy, unless they are assigned something plain where they are declared and nothing later. What a
  call of such a value gives is not known either.
- Of what Lombok makes from fields only getters and setters are known, and those for each field of a file that uses it,
  also for one that gets none. Of the rest, such as builders and constructors, the reply about a field only warns.
- What a form means that the reader has no rule for is not known, but one that looks like another form can be misread,
  and a verdict be wrong then. So uses by type are a list to look through, and nothing is renamed by them alone.
- In Kotlin, nothing that a function or a class with `context(Foo)` before it does not declare itself is known.
- `expect` and `actual` of Kotlin are not joined to one declaration.
- A name that only an import or a compiler gives is not known, and is no place of what it means: `B` in
  `import a.A as B`, `INSTANCE` of an `object`, and what `@get:JvmName` says.
- Types declared in a function are known in their own file only.
- Where files of one package declare the same type in different ways, two rare cases are left. With a `typealias` for the
  type, or a type that inherits from itself, the order in which files came can decide whether a use is not known or
  counts as one of another declaration. In Kotlin, a name in a class below that type can count as the one in the
  `companion object` of one of these files, though the others have none.
- The index takes no file of 2 MiB or more.
- A question does at most 2 million steps for a name, and 120 million for all uses in one file; each takes up to 20 ns.
  In a project of 20,000 files no name took more than 120,000, and no file more than 18 million. What is not told by
  then is not known, and its place is in the list all the same; how many places are looked at before the time for a file
  is over goes by the place that a request starts from. One name is asked about in one go: ordinary ones take well below
  a millisecond, and the worst made-up code up to 0.05 s. So does what a file near 2 MiB declares, when a question puts
  it into the index: up to 0.25 s. All uses in the worst file take about 2 s, in turn with other requests, and so does
  looking for the types above and below that a declaration has to do with; when these are more, uses are not told apart.
  A chain has at most 100,000 names, and a name at most 1,000 bytes. Nothing is known of a type that more than 100 files
  declare alike, of a name behind more than 40 others that stand for each other or are found through what a type
  inherits, as in `class A extends B.C`, of a member or function that is named in more than about 10 to 15 lambdas of
  Kotlin in each other, of a name in more than 8 loops, `try (...)` or `catch (...)` that stand in the parentheses of
  each other, and of a parameter behind the first 100 words of a list. In Kotlin, `T` counts as the parameter of
  `fun <T> a() = ...` up to the end of what is around it when more than 200 words and groups in brackets follow the `=`.
- A name that is declared very often is looked for by going through all files, up to 10,000 places for each reply.

### Text and caret

- A character is a letter with its marks, a flag or a joined emoji; Indic conjuncts count as several.
- Whatever stands behind a zero width joiner belongs to the character before it, also a blank or a comma: the caret
  passes over both at once, and erasing backward takes them together, but for a letter, which goes alone.
- Without a layout, up and down keep the column in characters, so a tab or a wide character counts as one, and a row
  holds a part of its line, the first 20,000 bytes for a host that asks for no other and never more than 1 MiB.
- Rows end after blanks and beside wide characters, not after hyphens or slashes, and not by the rules of Thai or other
  languages without blanks. The rows of a list's item hang by its blanks only.
- Behind the last character of a row that breaks inside a word or beside a wide character, the caret is shown at the
  start of the next row, unless the host asks for carets at the ends of rows.
- A character's cells are those of Unicode. Those whose width it calls ambiguous take one, and a font may draw others
  wider or narrower; the host draws each in its cells.
- With tabs whose width does not divide the step of an indent, every step is tabs and blanks of its own: two steps are
  not made one run of tabs. Of `.editorconfig`, `charset` and `spelling_language` are not used.
