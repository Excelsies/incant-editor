# Languages

What the engine does not read, or reads differently, in each language. The colors, names and formatting themselves are
described in the [architecture](architecture.md#syntax).

## All languages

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
- Names declared by macros are not declared.
- Markup, style sheets, build files and formats for data have no outline.
- A regular expression is colored when it ends within 2,000 bytes.

## C and C++

- `.h` files are read as C++, so C names such as `new` and `class` are keywords in them.
- In C and C++, `a * b;` alone on a line reads as a pointer named `b`, as only the types could tell.

## Dart

- Closures in braces declare no parameters.

## Elixir

- Names bound by `case`, `with`, `for` and `receive` are not declared, nor are module attributes. `#{}` in a sigil is
  code only in those with a small letter, and brackets inside a sigil end it as they do in Elixir.

## Fish, Rust and Swift

- Names in strings as `\(name)` in Swift, `"$name"` in Fish and `{name}` in Rust have the color of the string, and
  `uses` does not see them.

## Haskell

- There is no outline: a function has no word before its name.
- `[name|` opens a quotation unless a `]` without a bar follows on its line. Template Haskell's quotes are marks.

## HTML

- HTML reads every script as JavaScript and every style as CSS. Jinja and other template marks are read as text.
- In the code blocks of Markdown and the scripts of HTML, quotes get partners by the rules of the document around them.

## JavaScript, Kotlin and Rust

- Raw names (`r#type` in Rust, names in backticks in Kotlin) and `#private` members in JavaScript are not declared: the
  lexer splits them.
- JSX text is read as code.

## Markdown

- A link, emphasis or tag is colored when it ends within 1,000 bytes. Brackets in a link count up to 32 deep, and a tag
  with a `<` in it is no tag.
- Emphasis, code and the text of a link go on over the lines of a paragraph, for up to eight lines below the first and
  in lines of up to 1,000 bytes. The marks have to be plain: only the first four of a line that nothing on it closes
  are looked at, a mark that ends emphasis does not stand before a letter, and emphasis with another one of its own
  kind or with code over a line end in it stays within its line. The target of a link stands on the line that its text
  ends on. Blocks made by indentation, and text inside HTML, are read as text of a paragraph.
- In front matter and in the rows of a table they end with the line. A table lasts up to a blank line, and a rule of
  columns that no table stands above counts as one. Front matter has the colors of text; when a file starts with `---`
  and a line of text, and no `---` or `...` ends that, all of it is read as front matter.
- Words of running text are no names, whatever color they have: `follow` and `uses` find those of code blocks only. For
  `complete`, `_` around a word with a color is no part of it, unless the part to complete starts with one.
- The rendered view of Markdown differs from CommonMark and GitHub in these ways: math and emoji names stay text, and
  Markdown inside HTML blocks is not read. Of the named characters, those of HTML 4 and some punctuation are known.
- In the rendered view, quotes and items are at most 32 deep, a paragraph over 4 MiB is plain text, and code has colors
  in the first 20,000 bytes of a line, or 4,000 for a host that does not ask for more.
- A heading underlined with `=` or `-` makes a section when neither its first line nor the one above that is indented,
  and has no color of its own. Below a line of text, one of dashes with a bar or a colon makes a table, however many
  columns it has. Where a link leads has to stand on the line of its name, or its next line may be taken for a heading.
  An indented `<pre>` or script ends with a blank line. A line that starts with `#` makes a section also between HTML
  tags. Folds do not follow brackets.

## Nix

- `''$` and `'''` are read as quotes.

## Perl

- A slash after a name divides, also after a function without brackets that is not known to take a pattern. Code in
  strings and texts, `@{[ ... ]}`, and names in patterns and `qq` have no colors. Formats are read as code. A second
  part of `s{...}` on a line of its own is read as code. Brackets in a string count up to seven deep.

## PHP

- `uses` of a PHP property finds `$name` or `->name`, not both.

## PowerShell

- Names are looked for with their letters as written, though the language ignores case. `10-5` is one number.

## Python

- Names in a comprehension belong to the function around it.
- A line break after `return` or `pass` does not go a step back, and a comment behind a colon hides it.

## R

- `assign`, `setClass` and functions written as `\(x)` declare nothing.

## Ruby

- `list <<item` opens a text, `list /2/` a pattern and `list %w[a]` words, as they do behind the name of a method, also
  when `list` is a variable. A pattern in slashes that goes over several lines is read as code behind a word such as
  `when`, and so is what follows `__END__`. `%|it's|` and `%!it's!` without a letter are not read as strings, and
  neither is the character `?\"`, so the quotes in them open one.

## Shells

- `$'...'` ignores escaped quotes, and a `<<` opens a text in a calculation that goes over several lines or started more
  than 200 bytes before it.
- `read name` declares nothing.

## Sigil

- Words that are special in one place only, such as `send` and `body`, are colored as names.

## SQL

- Columns are not declared.

## Terraform

- There is no outline: names are strings.

## YAML

- `tidy` leaves the blanks of an empty line alone that stands behind a text in YAML, as its color is that of the text.
- Folds go by indentation, not by brackets, so a list in brackets folds when its lines are indented.

## Zig

- In a function that returns `error{A}!T`, parameters are not found.

## Formatting

- Formatting checks brackets, quotes and tags, not all of a language: an unknown property or a repeated attribute
  passes. JSON5's own syntax and JSON Lines are refused, as are XML files with several outermost elements.
- Formatting does not join lines, wrap long ones or line up values, and leaves HTML alone.
- XML elements that hold only elements are laid out even if a document type declares their blanks to matter.
