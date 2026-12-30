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
most lines use. How the file is written is part of an undo step where that step changes it.

`opening.rs` takes a file in parts, so only the document is held and not the file beside it. It waits for 64 KiB before
it decides on an encoding, so how the file is cut makes no difference. `write` gives a file in parts in the same way.

Every edit is a transaction over all cursors. Typing and erasing join the previous undo step until a pause of one
second, a cursor move or a save, and are stored as one change per cursor. History takes at most 8 MiB, and always keeps
the last step. `save_point` names the state a save writes, and `saved` marks it once written, so edits made during the
save still count as unsaved.

Edits return `LineEdit`s, which the highlighter and the layout follow.

`motion.rs` moves cursors and picks words and lines, `lines.rs` edits whole lines and keeps the selections on their
text, `search.rs` finds text, and `occurrence.rs` selects one place after another that holds the same. The step of an
indent is what the project says, else it is read from the file's first 2,000 lines. The caret is the head of the
selection that moved last.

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
the time is at most the text times the program. A search that takes more than 50 million steps and 16 for each byte of
the file ends with an error.

`brackets.rs` finds partners line by line, and colors only lines that hold the bracket. `folds.rs` reads the folds in
one pass with the colors, without keeping either.

## Encodings

`encoding.rs` reads and writes UTF-8, UTF-16, UTF-32, 35 encodings of one byte for each character, and Shift_JIS,
EUC-JP, GB18030, Big5 and EUC-KR. Their tables take about 230 KiB of the program. `tools/encoding_tables.py` makes them
from the mappings that come with Python; EUC-JP has the characters that Windows and web browsers read in it.
`tools/encoding_samples.py` makes the files in `conformance/` that hold them to it. Shift_JIS, EUC-JP and Big5 have
several rows of bytes for a few characters; a file that holds one that would be written as another is refused, as saving
it would change it.

`guess.rs` finds the encoding of text that does not say it. Of those in which the bytes are text at all, it takes the
one that reads best: letters that go together as those of one language, no capitals or signs inside of words, and in
East Asian text the characters in daily use. It judges by 8 KiB of words that are not all ASCII. Texts of a few lines are
mostly read in the right encoding. Single words, texts in capitals and the frames that DOS programs draw often are not,
and the right one may then be missing among the six that a host is told of.

`files.rs` knows other kinds of files by the bytes they start with, and reads the size of a picture from its header.

## Syntax

A `Language` is a table: comments, quotes, words and a few switches. One lexer reads all code. `documents.rs` reads
markup, Markdown, YAML, style details and diffs with the same states, and hands the code inside them to the lexer of its
language. `literals.rs` reads what a table cannot say: sigils in Elixir, patterns in Perl and Ruby, texts up to a word
in shells, PHP and Ruby, apostrophes in Haskell and the like. Where a mark may mean two things it opens nothing, as a
string that never ends costs more than one that is missed. The state at a line's start says which comments, strings and
code inside strings are open, at most six deep; most strings share a place with the code in them.

`Highlighter` keeps that state for every line. After an edit it reads on from the changed line and stops at the first
line that starts as it did before. `advance` takes a number of lines, so a frontend spreads a large file over several
frames; until a line is reached its tokens are a guess. The engine reads only as far as the rows a host shows.

`scripts.rs` finds the language of a file whose name says nothing by the interpreter in its first 256 bytes. The lexers
of the languages in a Markdown or HTML file are made when a line first needs them.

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
besides their text, and makes those near each other in one edit.

Formatting takes 6 to 40 ms for 1 MB and 0.6 to 1.2 s for 32 MB, and about three times as long for a style sheet that is
all short rules on one line. Replacing the whole text and reloading take 15 to 20 ms for 1 MB when one line changed and
60 to 110 ms when most did, up to 0.5 s with 20,000 cursors, and 0.3 to 1.8 s for 20 MB.

## Navigation

`OutlineReader` finds the declarations of a file from its tokens and brackets, or its indentation in Python. `words.rs`
reads the tokens and joins each bracket to its partner; `reader.rs` then goes over them once. `advance` takes a number
of lines, as the highlighter does, so a frontend spreads a large file over several frames; `Outline::read` does it all
at once. A language's `Shape` says whether the type or a keyword comes before a name. Words such as `type`, `match` and
`data` are names where the tokens around them show that they are not keywords.

Functions, types and modules are scopes, and so are lambdas, up to where their expression ends, and objects written out
in JavaScript, which have members as types do. Names in `namespace {` and `extern "C" {` belong to what is around them.

`definitions` looks outward through the scopes around a name; after a dot it gives every member of that name, or only
those of the class around it after `this` or `self`. Imports count only when nothing else declares the name, and so do
members in languages that reach them through a dot only. `uses` finds a name in code, not in comments and strings,
except for code inside strings such as `"$name"`.

`scan` finds the uses of a name in a file that is not open. Most files of a project do not hold the name, so the text is
searched for it before anything else is done; for a name in ASCII and a file without zero bytes, even before it is known
what encoding a file that is not UTF-8 is in. The rest is one pass: the tokens of each line say how the next one starts,
are looked through for the name, and become the words that the declarations are read from. Those take several times the
memory of the text, so after 1 MiB without a use they are not kept, and are read again if one comes after all. A
project is searched by a second engine process, which reads one file at a
time and never holds up typing.

## Memory

An open file takes its own size plus about 1 MiB for the program and 13 bytes per line. Nothing that can be computed
again on request is kept: an outline is read anew each time, and takes four to five times the file while it is read. A
layout takes 1 byte more per line, and as much again while the next one is counted. A text in an older encoding is held
as UTF-8, where most letters beyond ASCII take 2 or 3 bytes. Opening at once takes twice the file for a moment, as the
request holds it too; opening and saving in parts takes a few MiB more than the document. The blocks of a screen of
Markdown take about 100 KiB while they are read, and those of a whole document two to seven times the file, the reply
included.

A reload or `replace all` with very many selections takes much more for a moment: up to about 160 MiB for a file of 7
MiB with 100,000 of them when all of its lines change. A third to almost half of that is for keeping text from elsewhere
out of what is selected.

Compiled patterns, matches and folds are not kept either. A regular expression takes a few KiB while it runs and about 1
MiB at its limits, plus a copy of the file when it matches line breaks. A replacement keeps the text from its first
match to its last twice in undo when matches are close to each other.

Formatting needs no copy of the file. It takes 12 bytes and the blanks for each place that changes, which stay as the
undo step: nothing for a formatted file, a third of its size to all of it when most lines change. `replace all` holds
the request and 16 bytes per line while it compares, and keeps the blanks or lines that differ. As the last undo step is
always kept, and holds the text before and after, replacing a large file by an unrelated one takes three times its size
until the next edit. So does pasting over all of it, and a deleted text stays as long. A paste of 256 MiB over 256 MiB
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
this is limited; past it lines are paired in order. In changes over 8 MiB, lines are matched without their blanks only.
When many lines are in another order, the search between those that each text holds once has a limit for all of them
together; past it they count as changed.

The ends of a selection that went to different places would have everything between them selected. `held.rs` goes over
what is between them and keeps the part that was selected. Text that the edit left alone is known by its place, but that
does not hold for the words that lines have in common: of `import a` and `import b`, changed one for the other, it left
`import` alone. So a line that text was put in is first looked up among those of the text before. When it is there once
and is no longer in its place, it is that line, and the ends of a selection in it go with it. Only then do letters that
are still in their place count, and else a word that each of the two texts has once. Nothing is looked up in changes
over 8 MiB, and no line over 4,096 bytes, on either side.

Many selections may have their ends on one long line or around the same lines. So where a long line ends and how far
blank and new lines go is only looked for once, by `Runs` in `reader.rs`.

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
lines asked for is dropped as soon as it ends; only link definitions are kept from it. `inline.rs` and `content.rs` then
read what is in the blocks that stayed, one at a time, straight into the reply. A block of code gets the lexer of its
language, made for the first block that needs one. Nothing is kept afterward.

Marks and brackets are matched on stacks, and what was looked for in vain is noted, so the time stays in proportion to
the text. Link targets are given once and referred to by number, and the empty cells of a table are left out, so the
answer does too.

## Conformance

`conformance/` holds the expected colors, declarations, Markdown blocks and results of edits as text, apart from the
tests that read them. The tests of `incant-engine` talk to the program named by `INCANT_ENGINE` when it is set. Together
they are what another implementation of the engine has to pass. `frames.txt` and `files.txt` hold whole frames, byte by
byte with what each means, for the tests of hosts as well; `answers.txt` holds those of a host that lays nothing out.
`layout.txt` shows where rows end. `encodings.txt` holds texts and their bytes in many encodings, `codepages.txt`
the characters of those with one byte for each, and `pairs.txt` sums of those of the others.

## Limits

- What a line opens after its first 100,000 bytes, such as a comment, is not seen by the lines below it.
- A link, emphasis or tag in Markdown is colored when it ends within 1,000 bytes, a regular expression within 2,000.
  Brackets in a link count up to 32 deep, and a tag with a `<` in it is no tag.
- Navigation goes by names, not types: members of the same name in different classes are all offered.
- `.h` files are read as C++, so C names such as `new` and `class` are keywords in them. Raw names (`r#type` in Rust,
  names in backticks in Kotlin) and `#private` members in JavaScript are not declared: the lexer splits them.
- Columns in SQL, `read name` in shells and names declared by macros are not declared. Names in a Python comprehension
  belong to the function around it.
- In C and C++, `a * b;` alone on a line reads as a pointer named `b`, as only the types could tell.
- `find` with whole words, and `occurrence` after a plain cursor, end a word before a mark that is a character of its
  own: `cafe` is also found in `cafe` followed by a combining accent, and a Thai letter before its vowel.
- Whatever stands behind a zero width joiner belongs to the character before it, also a blank or a comma: the caret
  passes over both at once, and erasing backward takes them together.
- `uses` of a PHP property finds `$name` or `->name`, not both.
- With tabs whose width does not divide the step of an indent, every step is tabs and blanks of its own: two steps are
  not made one run of tabs. Of `.editorconfig`, `charset` and `spelling_language` are not used.
- Names to complete with may be missing where a search is cut short: far away in a file with many long lines, and past
  the first 100,000 bytes of a line. Names over 1,000 bytes are not offered.
- To `complete`, words in a script without blanks between them, such as Chinese and Japanese, are one name up to the
  next mark. Emoji end a name, also where a language allows them in one. `complete` and `put name` may take different
  parts for a name while colors are a guess.
- An edit that brings a `\r` and a `\n` together moves a mark that starts or ends between them to before the `\r`, and
  undo leaves it there.
- When a block gets another one around it, a cursor on a bracket alone on its line may go to one beside it: which of
  several such lines is new cannot be told.
- When lines are indented anew and joined in one edit, a cursor on a line that is repeated often, such as `></script>`
  in HTML, may go to another one like it. When much is deleted around a line that stayed, that line is in rare cases
  not found, and a cursor on it goes beside what is left.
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
- `tidy` on a large file that was just opened and `take` of many thousand lines in a document with many marks hold up
  other requests in proportion to their size.
- Outline steps are short except on one very long line: its tokens are read at once, 15 to 30 ms for 1 MB.
- Without a layout, up and down keep the column in characters, so a tab or a wide character counts as one, and rows are
  cut at 20,000 bytes, so the rest of a longer line is not shown. With one, only the colors end there.
- Rows end after blanks and beside wide characters, not after hyphens or slashes, and not by the rules of Thai or other
  languages without blanks. The rows of a list's item hang by its blanks only.
- Behind the last character of a row that breaks inside a word or beside a wide character, the caret is shown at the
  start of the next row, unless the host asks for carets at the ends of rows.
- A character's cells are those of Unicode. Those whose width it calls ambiguous take one, and a font may draw others
  wider or narrower; the host draws each in its cells.
- An edit that touches most of a large laid out text counts it again in its own turn, about as long as a layout takes.
- What goes by every cursor, hidden range or line is done in one go, and other documents wait for it: 100,000 cursors
  that move by rows, as many hidden ranges, or an edit that adds lines to millions of others. Cursors inside of one
  character of very many marks each read all of it: 1,000 cursors in 1 MB of marks take 5 to 20 s for a step. In the same
  way, a step by words reads the whole word for each cursor: 1,000 cursors in one word of 18 KB take about 1 s, and
  16,000 in one of 280 KB up to 40 s.
- HTML reads every script as JavaScript and every style as CSS. Jinja and other template marks are read as text.
- Emphasis, links and code in Markdown are found within one line, and blocks made by indentation are read as text.
- The rendered view of Markdown differs from CommonMark and GitHub in these ways: footnotes, alerts, math and emoji
  names stay text, titles of links are left out, and Markdown inside HTML blocks is not read. Of the named characters,
  those of HTML 4 and some punctuation are known.
- In the rendered view, quotes and items are at most 32 deep, a paragraph over 4 MiB is plain text, code in Markdown has
  no colors, and other code has them in the first 4,000 bytes of a line.
- A change anywhere in a Markdown document means going through its lines again from the start, and a long table or block
  of code is sent whole when any line of it is asked for.
- In shells, `$'...'` ignores escaped quotes, and a `<<` opens a text in a calculation that goes over several lines or
  started more than 200 bytes before it. Nix `''$` and `'''` are read as quotes.
- In Ruby, `list <<item` opens a text, `list /2/` a pattern and `list %w[a]` words, as they do behind the name of a
  method, also when `list` is a variable. A pattern in slashes that goes over several lines is read as code behind a
  word such as `when`, and so is what follows `__END__`. `%|it's|` and `%!it's!` without a letter are not read as
  strings, and neither is the character `?\"`, so the quotes in them open one.
- JSX text is read as code.
- Haskell and Terraform have no outline: a function has no word before its name in one, and names are strings in the
  other. Markup, style sheets, build files and formats for data have none either.
- A text up to a word, as `<<EOF` opens one, is known by 13 bits of the word's hash, so one in 8,000 other words alone
  on a line ends it early. Code in it, as `$(...)`, ends with its line, but not in Terraform. A text whose end is
  missing goes on to the end of the file.
- Code in strings is read in five strings around each other, in four in the script of a page and in three in a code
  block of Markdown. Kinds that have more to remember, such as raw strings and texts up to a word, are read in two, and
  in one in a code block of Markdown. From where deeper code starts, every word of the line counts as a name, also in
  quotes and comments, so that `uses` and `scan` miss none of them. The rest of that code, and the lines after the first
  that it goes over, have the color of the string.
- On one line, regular expressions in slashes are looked for until 32,000 bytes were searched in vain. Behind that, a
  slash divides.
- Names in strings as `\(name)` in Swift, `"$name"` in Fish and `{name}` in Rust have the color of the string, and
  `uses` does not see them.
- `tidy` leaves the blanks of an empty line alone that stands behind a text in YAML, as its color is that of the text.
- Dart: closures in braces declare no parameters. Zig: in a function that returns `error{A}!T`, parameters are not
  found.
- Elixir: names bound by `case`, `with`, `for` and `receive` are not declared, nor are module attributes. `#{}` in a
  sigil is code only in those with a small letter, and brackets inside a sigil end it as they do in Elixir.
- Haskell: `[name|` opens a quotation unless a `]` without a bar follows on its line. Template Haskell's quotes are
  marks.
- Perl: a slash after a name divides, also after a function without brackets that is not known to take a pattern. Code
  in strings and texts, `@{[ ... ]}`, and names in patterns and `qq` have no colors. Formats are read as code. A second
  part of `s{...}` on a line of its own is read as code. Brackets in a string count up to seven deep.
- PowerShell: names are looked for with their letters as written, though the language ignores case. `10-5` is one
  number.
- R: `assign`, `setClass` and functions written as `\(x)` declare nothing.
- Formatting checks brackets, quotes and tags, not all of a language: an unknown property or a repeated attribute
  passes. JSON5's own syntax and JSON Lines are refused, as are XML files with several outermost elements.
- Formatting does not join lines, wrap long ones or line up values, and leaves HTML alone.
- XML elements that hold only elements are laid out even if a document type declares their blanks to matter.
- Sigil words that are special in one place only, such as `send` and `body`, are colored as names.
- A pattern has no lookaround, no references back and no names for groups. `\d` is 0 to 9.
- Folds of YAML and Markdown do not follow brackets. Markdown headings underlined with `=` or `-` make no section.
- In the code blocks of Markdown and the scripts of HTML, quotes get partners by the rules of the document around them.
- A key gets no partner past the first 20,000 bytes of a line, and none at cursors after the first 32 KiB of lines read.
- In Python, a line break after `return` or `pass` does not go a step back, and a comment behind a colon hides it.
- A character is a letter with its marks, a flag or a joined emoji; Indic conjuncts count as several.
