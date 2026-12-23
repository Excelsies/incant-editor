# Architecture

`incant-core` does no I/O, starts no threads and draws nothing. `incant-engine` runs it as a process, which every host
application starts and talks to by the [engine protocol](protocol.md). The host reads and writes the files, passes
input in and paints the rows it gets back.

The process boundary is deliberate. A failure in the engine leaves the host running, a host never waits on the
engine to paint, and the engine can be replaced by any program that speaks the protocol.

## Text

`Text` keeps UTF-8 in chunks of at most 8 KiB with the byte and line-break count of each. An edit rewrites one chunk
in place, or the chunks it touches when they outgrow the limit. Positions are byte offsets. `Lines` reads lines in
order without searching for each.

## Document

`Document` is an open file. It refuses text that is not UTF-8 and files with zero bytes. A byte order mark and mixed
line breaks are kept, so saving writes back every byte that was not edited; new lines get the break most lines use.

Every edit is a transaction over all cursors. Typing and erasing join the previous undo step until a pause of one
second, a cursor move or a save, and are stored as one change per cursor. History takes at most 8 MiB, and always
keeps the last step. `save_point` names the state a save writes, and
`saved` marks it once written, so edits made during the save still count as unsaved.

Edits return `LineEdit`s, which the highlighter follows.

`motion.rs` moves cursors and picks words and lines, `lines.rs` edits whole lines and keeps the selections on their
text, and `search.rs` finds text. The step of an indent is read from the file's first 2,000 lines. The caret is the
head of the selection that moved last.

## Syntax

A `Language` is a table: comments, quotes, words and a few switches. One lexer reads all code. `documents.rs` reads
markup, Markdown, YAML, style details and diffs with the same states, and hands the code inside them to the lexer of
its language. The state at a line's start says which comments, strings and code inside strings are open, at most six deep.

`Highlighter` keeps that state for every line. After an edit it reads on from the changed line and stops at the first
line that starts as it did before. `advance` takes a number of lines, so a frontend spreads a large file over several
frames; until a line is reached its tokens are a guess. The engine reads only as far as the rows a host shows.

## Navigation

`Outline::read` finds the declarations of a file from its tokens and brackets, or its indentation in Python. A
language's `Shape` says whether the type or a keyword comes before a name. `definitions` looks outward through the
scopes around a name; after a dot it gives every member of that name, or only those of the class around it after
`this` or `self`. Imports count only when nothing else declares the name. `uses` finds a name in code, not in comments
and strings.

`scan` in the engine reads one file that is not open for the uses of a name. A project is searched by a second engine
process, which reads one file at a time and never holds up typing.

## Memory

An open file takes its own size plus about 1 MiB for the program and 13 bytes per line. Nothing that can be computed
again on request is kept: an outline is read anew each time, and takes about five times the file while it is read.
Opening takes twice the file for a moment, as the request holds it too.

## Conformance

`conformance/` holds the expected colors, declarations and results of edits as text, apart from the tests that read them. The tests of
`incant-engine` talk to the program named by `INCANT_ENGINE` when it is set. Together they are what another
implementation of the engine has to pass.

## Limits

- What a line opens after its first 100,000 bytes, such as a comment, is not seen by the lines below it.
- A link, emphasis or tag in Markdown is colored when it ends within 1,000 bytes, a regular expression within 2,000.

- Navigation goes by names, not types: members of the same name in different classes are all offered.
- Up and down keep the column in characters, so a tab or a wide character counts as one.
- Rows are cut at 20,000 bytes, so the rest of a longer line is not shown.
- HTML reads every script as JavaScript and every style as CSS. Jinja and other template marks are read as text.
- Emphasis, links and code in Markdown are found within one line, and blocks made by indentation are read as text.
- Shell here-documents are read as code, and `$'...'` ignores escaped quotes. Nix `''$` and `'''` are read as quotes.
- JSX text is read as code.
- Sigil words that are special in one place only, such as `send` and `body`, are colored as names.
- A character is a letter with its marks, a flag or a joined emoji; Indic conjuncts count as several.
