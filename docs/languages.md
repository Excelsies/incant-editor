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
- Markup, build files, Nix and formats for data have no outline.
- A regular expression is colored when it ends within 2,000 bytes.

## C and C++

- A `.h` file is C when it holds code and nothing in its first 64 KiB is C++ alone, such as a `namespace`, a class,
  `std::string` or `#include <vector>`, also behind `#ifdef __cplusplus`. A C++ header that shows none of this is read
  as C.
- In C and C++, `a * b;` alone on a line reads as a pointer named `b`, as only the types could tell.

## CSS, SCSS and Less

- A rule is declared by its whole selector, so `.a` finds `.a {` and `.a, .b {`, but not `.a:hover {`. Custom
  properties and variables declare nothing.

## Dart

- Closures in braces declare no parameters.

## Elixir

- Names bound by `case`, `with`, `for` and `receive` are not declared, nor are module attributes. `#{}` in a sigil is
  code only in those with a small letter, and brackets inside a sigil end it as they do in Elixir.

## Haskell

- Only the start of a line declares: signatures, equations and types. Operators, functions in backticks, constructors,
  methods, parameters and what stands behind `where` or `let` are not declared.
- `[name|` opens a quotation unless a `]` without a bar follows on its line. Template Haskell's quotes are marks.

## HTML

- HTML reads every script as JavaScript and every style as CSS. Jinja and other template marks are read as text.
- In the code blocks of Markdown and the scripts of HTML, quotes get partners by the rules of the document around them.

## JavaScript and TypeScript

- Elements (JSX) are read in `.js`, `.jsx`, `.mjs`, `.cjs` and `.tsx` files, but not in other TypeScript, where
  `<A>b` turns a value into another type. Elements in the code of others are read five deep, and those deeper as code.
  `<A>(b)` is an element when an end tag follows within 1,000 bytes on its line.
- `//` toggles comments in the text of an element too, where it is no comment.

## Kotlin

- A name in backticks is found where it stands in them, not where it is written without.

## Markdown

- A link, emphasis or tag is colored when it ends within 1,000 bytes. Brackets in a link count up to 32 deep, and a tag
  with a `<` in it is no tag.
- Emphasis, links and code are found within one line, and blocks made by indentation are read as text.
- The rendered view of Markdown differs from CommonMark and GitHub in these ways: footnotes, alerts, math and emoji
  names stay text, titles of links are left out, and Markdown inside HTML blocks is not read. Of the named characters,
  those of HTML 4 and some punctuation are known.
- In the rendered view, quotes and items are at most 32 deep, a paragraph over 4 MiB is plain text, code in Markdown has
  no colors, and other code has them in the first 4,000 bytes of a line.
- Headings underlined with `=` or `-` make no section, and folds do not follow brackets.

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

## Rust

- Names in strings, as in `"{name}"`, are read in the macros of the standard library that format, and in those of `log`,
  `tracing` and `anyhow`, there also in a string that is only an argument. In the strings of others they have the
  color of the string, and `uses` does not see them. `r#name` is found where it is written so, not as `name`.

## Sigil

- Words that are special in one place only, such as `send` and `body`, are colored as names.

## SQL

- Columns are not declared.

## Swift

- Code in strings between `#` marks, as in `#"\#(name)"#`, has the color of the string. Patterns in slashes are read as
  code.

## Terraform

- The last label of a block is its name, which `var.name`, `module.name` and `type.name` mean; `local.name` means what
  stands in `locals`. Values in a `.tfvars` file declare nothing, and `type.name` finds a resource and a `data` block of
  the same name.

## YAML

- `tidy` leaves the blanks of an empty line alone that stands behind a text in YAML, as its color is that of the text.
- Folds do not follow brackets.

## Zig

- In a function that returns `error{A}!T`, parameters are not found.

## Formatting

- Formatting checks brackets, quotes and tags, not all of a language: an unknown property or a repeated attribute
  passes. JSON5's own syntax and JSON Lines are refused, as are XML files with several outermost elements.
- Formatting does not join lines, wrap long ones or line up values, and leaves HTML alone.
- XML elements that hold only elements are laid out even if a document type declares their blanks to matter.
