# Architecture

`incant-core` does no I/O, starts no threads and draws nothing. A frontend reads files, passes input in and paints.

## Text

`Text` keeps UTF-8 in chunks of at most 8 KiB with the byte and line-break count of each. An edit rewrites one chunk
in place, or the chunks it touches when they outgrow the limit. Positions are byte offsets. `Lines` reads lines in
order without searching for each.

## Document

`Document` is an open file. It refuses text that is not UTF-8 and files with zero bytes. A byte order mark and mixed
line breaks are kept, so saving writes back every byte that was not edited; new lines get the break most lines use.

Every edit is a transaction over all cursors. Typing and erasing join the previous undo step until a pause of one
second, a cursor move or a save. History keeps 64 MiB of text. `save_point` names the state a save writes, and
`saved` marks it once written, so edits made during the save still count as unsaved.

Edits return `LineEdit`s, which the highlighter follows.

## Syntax

A `Language` is a table: comments, quotes, words and a few switches. One lexer reads all of them. The state at a
line's start says which comments, strings and code inside strings are open, at most six deep.

`Highlighter` keeps that state for every line. After an edit it reads on from the changed line and stops at the first
line that starts as it did before. `advance` takes a number of lines, so a frontend spreads a large file over several
frames; until a line is reached its tokens are a guess.

## Limits

- HTML, XML, CSS, Markdown and YAML have no lexer.
- Shell here-documents are read as code, and `$'...'` ignores escaped quotes. Nix `''$` and `'''` are read as quotes.
- JSX text is read as code.
- A character is a letter with its marks, a flag or a joined emoji; Indic conjuncts count as several.
