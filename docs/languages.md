# Languages

What the engine does not read, or reads differently, in each language. The colors, names and formatting themselves are
described in the [architecture](architecture.md#syntax).

## All languages

- A text up to a word, as `<<EOF` opens one, is known by 13 bits of the word's hash, so one in 8,000 other words alone
  on a line ends it early. Code in it, as `$(...)`, ends with its line, but not in Terraform. A text whose end is
  missing goes on to the end of the file.
- A mark that is part of a name belongs to it wherever it is used: `#size` in JavaScript, `@limit` in Elixir, `r#type`
  in Rust, `-Path` in PowerShell, `.card` in CSS and names in backticks. `follow` and `uses` find it on both sides of
  the mark, `complete` and `put name` count a mark that is typed as the start of the name, and a new name for it has to
  hold the mark. `occurrence` goes by words and leaves the mark out.
- `@Name` in Java, Kotlin, Groovy, Swift, Dart, JavaScript, TypeScript and Python is the name without the mark, also as
  a part of `@a.b.Name` and `@get:Name`, and so are names in `[Name]` of C#, `#[Name]` of PHP and `#[derive(Name)]` of
  Rust. `NameAttribute` in C# is not found from `[Name]`.
- Code in strings is read in five strings around each other, in four in the script of a page and in three in a code
  block of Markdown. Kinds that have more to remember, such as texts up to a word in Terraform and strings of C# with
  `$$` or four quotes, are read in two, and in one in a code block of Markdown. From where deeper code starts, every
  word of the line counts as a name, also in quotes and comments, so that `uses` and `scan` miss none of them. The rest
  of that code, and the lines after the first that it goes over, have the color of the string.
- On one line, regular expressions in slashes are looked for until 32,000 bytes were searched in vain. Behind that, a
  slash divides. Each byte of the line after the first 20,000 takes 4 off that number again.
- What a mark is goes by the 2,000 bytes on each side of it. Longer names in backticks are none, and neither is a key
  with more blanks than that before its colon. A longer word names no text that starts behind it, and no label in a
  batch file.
- Names declared by macros are not declared.
- The accessors `get` and `set` of a property are no uses of a function with that name. Each line is read by itself, so
  what looks like one counts as one: `get() { ... }` and `set(value) { ... }` at the start of a line in Kotlin,
  `get { ... }` in Swift and PHP, and `get` at the end of a line in both. The other way round, `get()` and `set(value)`
  in Kotlin count as uses when the `=` or the brace behind them is in the next line. In C#, a method that is itself
  called `get` or `set` is not declared.
- Makefiles, Dockerfiles, CMake, Meson, Nix, JSON, JSON Lines, YAML, TOML, INI and Properties files, CODEOWNERS, lists
  such as `.gitignore`, Gherkin, Mermaid, PlantUML, Markdown and diffs have no outline.
- Java, Kotlin and Groovy can also go [by type](protocol.md#going-by-type), with the limits
  [listed there](architecture.md#types).
- A regular expression is colored when it ends within 2,000 bytes.

## Batch

- What a command is given is running text: only variables, strings, numbers and signs have a color in it. A program that
  is started has the color of a label.
- `set` and `for %%i in` declare names for the whole file, at each place where they stand. The further variables of
  `for /f`, such as `%%j`, are not declared. `!name!` is a variable also without `enabledelayedexpansion`.
- Names are the same in any case, also those of `for`, which are not in fact. `%%i` and `%i%` count as one name.
- `toggle comment` puts `rem ` in front, as `::` is no comment between brackets, and takes only that away. Where a line
  ends in `^`, the next one needs a `rem` of its own.
- In `%name%` a name with a blank or over 200 bytes is not read. Brackets count as they do for the program that runs the
  file: in a block, the `)` of `echo (a)` ends it. Blocks are counted up to 24 deep. A label that stands alone in the
  line behind `goto ^` is not known to be one, and `call ^` before `:name` makes it a label of its own. So is a name
  that stands in the line behind `if defined ^` not known to be one.

## C and C++

- A `.h` file is C when it holds code and nothing in its first 64 KiB is C++ alone, such as a `namespace`, a class,
  `std::string` or `#include <vector>`, also behind `#ifdef __cplusplus`. A C++ header that shows none of this is read
  as C, also when it includes one from a folder, as in `#include <a/vector>`.
- A pointer to a function, as in `int (*run)(int size);`, is declared as a parameter only. Elsewhere the names in its
  brackets may be taken for variables.
- In C++ a captured value, as in `[&, limit = 1]`, is not declared.
- In C and C++, `a * b;` alone on a line reads as a pointer named `b`, as only the types could tell.

## C#

- `@string` is another name than `string`, and `complete` offers it behind an `@`. `@row` is the same as `row`.
- `case Row { Size: 1 } row` does not declare `row`, and `this[int index]` does not declare `index`.
- In front of a string between three quotes or more, up to four `$` are counted, and up to 18 quotes around it. In
  `$$"""{{a}}"""`, the inner braces are marks, and the outer ones have the color of the string.

## CSS, SCSS and Less

- A rule is declared by its whole selector, so `.a` finds `.a {` and `.a, .b {`, but not `.a:hover {`. Custom properties
  and variables declare nothing. Variables of Less, `@name`, are no names, so they have no uses.

## Dart

- `extension type Id(int value)` declares `Id` as a function, with `value` as its parameter.

## Elixir

- What a clause, `with` or `for` binds is known up to the end of the function around it. `#{}` in a sigil is code only
  in those with a small letter, and brackets inside a sigil end it as they do in Elixir.
- `@limit -1` sets an attribute, and `@limit - 1` uses it. An arm such as `@limit ->` in `receive`, `after` or `case`
  counts as a declaration too.
- `<<n, rest::binary>> = x` declares nothing, unlike the same pattern in parameters and arms, and behind `<-`.

## Go

- In `var (a int; b = 2)` on one line nothing is declared, and in one over several lines nothing behind a `;` on the
  same line. Parameters of types, as in `func all[T any]()`, are not declared.

## Groovy

- A method named in quotes, as in `def "adds two"() {`, is found by the text between them where it is declared, not
  where it is called by a string, and `complete` does not offer it when it has blanks. One with code in its name, as in
  `"adds ${n}"`, is not declared.
- In code, `row a` calls `row`, so a type before a name is known by its capital or as one of the language: `Row a`,
  `int a`. `record` leads a declaration in front of a name with a capital. Outside of functions and classes, the first
  `a = 1` of a script declares `a`; elsewhere it uses it.
- A slash behind a value divides, and so does one behind a name, as in `println /a/`, which Groovy reads in the same
  way. One that nothing on its line closes opens a string where a value has to follow and no blank stands behind it.

## Haskell

- Only the start of a line declares: signatures, equations and types. Operators, functions in backticks, constructors,
  methods, parameters and what stands behind `where` or `let` are not declared.
- `[name|` opens a quotation unless a `]` without a bar follows on its line. Template Haskell's quotes are marks.

## HTML and XML

- HTML reads every script as JavaScript and every style as CSS. Jinja and other template marks are read as text,
  and so is the Java in a page of JSP.
- `<title>`, `<textarea>`, `<xmp>`, `<noembed>` and `<plaintext>` hold no tags, but in a page of JSP they do. That
  goes for the `<title>` of a drawing in HTML as well, which may hold some. `<listing>` and `<pre>` hold tags, as in
  the standard.
- `<!--` and `-->` open a comment in a script where they start a line of it, and not behind other code.
- In the code blocks of Markdown and the scripts of HTML, quotes get partners by the rules of the document around them.
  So a new line there is not indented further behind the `:` of Python.
- A `.` alone completes no classes when the `<style>` starts on the same line.
- An element is listed by its `id` or else its `name`, or `xml:id`; in XML also by `Id`, `ID`, `x:Name`, `x:Key`,
  `fx:id`, `wsu:Id`, `rdf:ID`, `android:id` and `android:name`, a template of XSLT without a name by what it matches,
  and the parts of a schema by `name` even when they have an `id`. `meta` and `param` in HTML are not, nor is `name` of
  `call-template`, `with-param`, `include` and `exclude` in XML. Headings of HTML are listed by their text, besides an
  `id` that they have, and so are `artifactId` and the `id` of a profile and an execution in Maven. Of a text over
  several lines, only the first one is the name.
- The name is what stands in the file: `a&amp;b` is not `a&b`. It has to stand on one line with its attribute. Blanks
  around it are left out. The name of a heading goes from its first text to its last and holds the tags between them,
  as in `Total</b> of <i>all`.
- Attributes and their values are no names to `follow`, `uses`, `scan` and `complete`, so `const total` in the script of
  a page has nothing to do with `id="total"` or `size="3"`. Who renames a property that is an attribute somewhere looks
  for that with `find`. `complete` offers attributes in a tag, and words in a value as in any string. The words in
  `<!DOCTYPE ...>` and `<?...?>`, such as the class in `<?import a.b.Card?>`, are no names either.
- Scripts and style sheets in HTML declare nothing: `follow` gives the uses of a name there.
- An element of HTML that needs no end tag, such as `<li>` and `<p>`, ends where the next one starts.

### Names in values

`references` finds these names and what refers to them. Two values are one name only when both name the same kind of
thing.

- HTML: an element by `id` or `<a name>`, with `for`, `headers`, `list`, `form`, `itemref`, `popovertarget`,
  `commandfor`, `contextmenu`, the `aria-` attributes that take ids, `href="#total"`, `xlink:href`, `data-target`,
  `data-parent` and these with `data-bs-`, `url(#total)` in `style`, `fill` and the like, `#total` in the rules of a
  `<style>`, and `document.getElementById("total")` in a `<script>` and in attributes such as `onclick`, also with
  `this.`, `window.` or `self.` in front, and in attributes without `document`. A map with `usemap` is apart from these.
- Any XML: an element by `id`, `xml:id`, `Id`, `ID` or `wsu:Id`, with `idref`, `idrefs`, `refid`, `linkend`,
  `linkends`, `URI="#total"`, and `href`, `aria-` and `url()` as in HTML. When several elements of the file have the
  same `id`, it is no name, as nothing says what each of them is; Ant and Spring are known.
- Schemas (XSD) and services (WSDL 1.1): types, elements, attributes, groups, attribute groups, keys, messages, port
  types and bindings, each kind and namespace apart, by the namespaces that the prefixes stand for. The types of
  the schema language are no names, whatever their prefix, and neither is what has a prefix that nothing declares.
- XSLT: named templates, modes and sets of attributes. Spring: beans, by `id`, `name` and `alias`, with `ref`, `parent`,
  `factory-bean`, `depends-on` and all that ends in `-ref`. Ant: targets, and what has an `id`, with `refid` and all
  that ends in `pathref`. A file is one of Ant or Spring by its outermost element.
- Android: `@id/total` and all other resources, each kind apart, where the prefix `android` stands for its namespace.
  Those of Android itself and of other packages are no names.

A name whose text also stands in the value of an attribute that is not known, or in one that a template makes, has no
places but its declarations, as that may be a use: all of the value or any part of it that is not in the middle of a
word or behind a dot. Such are `data-toggle="#total"`, `hx-target`, `v-model="total.sum"` and `:id="total"` in HTML, and
`resultMap="total"`, `sourceRef`, `validator` and `begin="total.click"` in XML. In XML the script of a file counts as
such a value, also behind dots, and so do `#total` and `[id=total]` in its style sheet. An attribute that is known
counts too when its value is not of the usual form, as `idrefs="a,total"`, `URI="#xpointer(id('total'))"`,
`data-target="[id=total]"` or, outside of HTML and SVG, `filter="ns:total"`. What is known to name something else does
not count, except behind `#`, as in `action="#total"`, unless that is a color: `class`, `name`, `title`, `value` and the
like in HTML and SVG, the attributes that schemas, services, XSLT and Spring have themselves, texts, files and
properties in Ant, and what does not start with `@` in the files of Android. The `value` of a property may still name a
bean or a target, and expressions such as `#{total.size}` in Spring, `${toString:total}` in Ant and `@{total.text}` in
Android name what they start with, so all of these count.

Other uses in the file are not found, and stay as they are when a host renames:

- in the scripts and style sheets of HTML, and in attributes such as `onclick`: `$("#total")`, `show("total")`,
  `querySelector("#total")`, `[id=total]`, `window.total`, `frame.document.getElementById("total")`, a name that is put
  together or has an escape in it
- `page.html#total`, `#a%20b` for the `id` `a b`, `javascript:show('total')`, a name with an entity in it, such as
  `&#116;otal`, one that is the text of an element, and one in an expression of XPath
- all in comments, conditional ones too, in `<![CDATA[...]]>` outside of scripts and style sheets, and the elements in a
  `<script type="text/template">`

What others use only in such ways is in the outline, but is no name to `references`: fields of forms and frames by their
`name`, properties of Ant, variables, parameters and keys of XSLT and `<xsl:mode name="total">`, elements inside of a
type of a schema, operations, parts and services in WSDL, parts of Maven, `x:Name`, `x:Key` and `fx:id`, `property` and
`column` of Hibernate, and the resources that Android has in files with `<resources>`.

## JavaScript and TypeScript

- Elements (JSX) are read in `.js`, `.jsx`, `.mjs`, `.cjs` and `.tsx` files, but not in other TypeScript, where
  `<A>b` turns a value into another type. `<A>(b)` is an element when an end tag follows within 1,000 bytes on its line.
- Elements in the code of others are read seven deep, five in the script of a page and three in a code block of
  Markdown. They share the room with strings that have code in them, of which one, with a string in its code, always
  fits. Around each of them eight elements and three braces may be open; with more, only about half as many are read.
  Deeper ones are read as code: an apostrophe in their text opens a string. In a code block of Markdown, so are
  elements in the code of a template string inside an element, and in the script of a page those with one more element
  with code around them.
- Of `type Row = { a: 1 } | { b: 2 }` only the first members are declared, and members named in quotes are not.
- Members of a type with braces are not declared in `class A<T extends { b: 1 }>` and `function f(): { b: 1 } {`.
- `//` toggles comments in the text of an element too, where it is no comment.
- Methods that are called by a keyword are declared in classes and interfaces. `uses` finds `delete(id) {` and
  `static catch(e) {`, but leaves out the place of the declaration where its line reads as a statement: `if(a) {`,
  `for(a) {`, `while(a) {`, `switch(a) {`, `with(a) {` and `catch(a) {` without a word such as `static` in front, and
  any of them without a type when the brace is not on its line, as in `delete(id);`. A signature `new (a): B` declares
  nothing.

## Kotlin

- A name in backticks is found where it stands in them, not where it is written without. So it is in Swift and R.
- Words such as `value`, `data` and `open` are names unless they lead a declaration. One that is alone on its line is
  taken to lead the next one, and `catch {` at the start of a line for the end of a `try`.

## Markdown

- A link, emphasis or tag is colored when it ends within 4,000 bytes. Brackets in a link count up to 32 deep, and a tag
  with a `<` in it is no tag.
- Emphasis, code and the text of a link go on over the lines of a paragraph, for up to eight lines below the first and
  in lines of up to 4,000 bytes. The marks have to be plain: only the first four of a line that nothing on it closes
  are looked at, a mark that ends emphasis does not stand before a letter, and emphasis with another one of its own
  kind or with code over a line end in it stays within its line. The target of a link stands on the line that its text
  ends on. Blocks made by indentation, and text inside HTML, are read as text of a paragraph.
- In front matter and in the rows of a table they end with the line. A table lasts up to a blank line, and a rule of
  columns that no table stands above counts as one. Front matter has the colors of text; when a file starts with `---`
  and a line of text, and no `---` or `...` ends that, all of it is read as front matter.
- Of the lines of a code block in one or two quotes, only as many `>` are marks of quotes, so `> >a` in one quote
  compares. In more quotes than two, every `>` at the start of a line is a mark.
- What has to stand first in its line is not known in a code block in a quote, so `> #include` has no keyword there, and
  Mermaid, PlantUML and Gherkin have none at all.
- The signs in front of a code block are counted up to 31: one of more ends at 31 or more of the same.
- Words of running text are no names, whatever color they have: `follow` and `uses` find those of code blocks only. For
  `complete`, `_` around a word with a color is no part of it, unless the part to complete starts with one.
- The rendered view of Markdown differs from CommonMark and GitHub in these ways: math and emoji names stay text, and
  Markdown inside HTML blocks is not read. Of the named characters, those of HTML 4 and some punctuation are known.
- In the rendered view, quotes and items are at most 32 deep, a paragraph over 4 MiB is plain text, and code has colors
  in the first 1 MiB of a line, or 4,000 bytes for a host that does not ask for more.
- A heading underlined with `=` or `-` makes a section when neither its first line nor the one above that is indented,
  and has no color of its own. Below a line of text, one of dashes with a bar or a colon makes a table, however many
  columns it has. Where a link leads has to stand on the line of its name, or its next line may be taken for a heading.
  An indented `<pre>` or script ends with a blank line. A line that starts with `#` makes a section also between HTML
  tags. Folds do not follow brackets.

## Mermaid, PlantUML and Gherkin

- Only the first word of a line is a keyword, for the rest may be running text, and a comment starts at the start of a
  line. So `B` in `A -> B` and `class` in `abstract class A` are names.

## Perl

- A slash after a name divides, also after a function without brackets that is not known to take a pattern. Code in
  strings and texts, `@{[ ... ]}`, and `@name` in them have no colors, and neither has `$name` in a pattern without `m`,
  as in `/$name/`. Formats are read as code. A second part of `s{...}` on a line of its own is read as code. Brackets in
  a string count up to seven deep.

## PHP

- A property is found as `name`, where it is declared and behind `->` and `::`, and so are a method and a function of
  that name. One that is a parameter of the constructor too is found from `$name` there, but `uses` of the one leaves
  out the other.
- What `set($value)` of a property takes and what `global` names is not declared.
- In strings and texts, `$a->b` is read, and in braces a chain such as `{$a[$i]->b->c}` up to 200 bytes long. Words in
  the square brackets have the color of the string.

## PowerShell

- Names are the same in any case. What stands behind a dot ends before a dash, so `$a.Count-1` calculates. A bare
  argument such as `a.b-c` is split there too.

## Properties

- The property files of Java are read by its rules: `#` and `!` open a comment only at the start of a line, and quotes
  mean nothing. `MANIFEST.MF` is read so too, but where a value goes on behind a blank, its first word there has the
  color of a key. Every word of a key and of a value is a name of its own, so `uses` finds the `port` of `server.port`.

## Python

- Names in a comprehension belong to the function around it.

## R

- `assign` and `setClass` declare nothing.

## Ruby

- `list <<Item` opens a text, `list /2/` a pattern and `list %w[a]` words, as they do behind the name of a method, also
  when `list` is a variable. `<<item` in small letters opens one only behind `puts` and the like, and where a value is
  due. A pattern in slashes that goes over several lines is read as code behind a name. `%|it's|` and `%!it's!` without
  a letter are not read as strings, so the quotes in them open one.

## Rust

- `union` declares nothing, and neither do lifetimes and labels. A constant in an `impl` is shown as a variable.
- Names in strings, as in `"{name}"`, are read in the macros of the standard library that format, and in those of `log`,
  `tracing` and `anyhow`, there also in a string that is only an argument. In the strings of others they have the
  color of the string, and `uses` does not see them. `r#name` is found where it is written so, not as `name`.

## Shells

- Backticks in a string hold code when the second one stands on the same line.
- A `<<` opens a text in a calculation that goes over several lines or started more than 200 bytes before it.
- `read` declares the names behind its options, also behind `IFS=,`. `set` in Fish declares a name that is written out,
  not one that a variable holds.

## Sigil

- Words that are special in one place only, such as `send` and `body`, are colored as names.

## SQL

- `"name"`, `` `name` `` and `[name]` hold a name of letters, digits, blanks and `$#@-` on one line, and their marks are
  no part of it. Brackets hold one only where a name is due: behind a keyword, an operator, a dot, a comma or an opening
  bracket, and not behind `array`.
- Names are the same in any case, without marks as in `` `name` `` and `[name]`. One in double quotes is the same as one
  without only when its letters are all small or all capital: `"total"` is `Total`, but `"Total"` is only `"Total"`.
- MySQL has strings in double quotes, so a file has either names there or strings, though all have the color of a name.
  They are names for `follow`, `uses`, `scan`, `complete` and `change places` when one of them stands where no string
  can: beside the dot of a longer name, behind `join`, `into`, `update`, `table` or `references`, between `update a set`
  and `=`, or as a column in the list of a `create table`, `create index` or `insert into`. In every other file, and in
  one with a name in backticks or a string such as `'it\'s'`, they are strings. The first MiB of a file decides. A
  function that gives a table looks like a table, so `insert into s3("a")` shows names, except when it is called
  `open...`.
- `complete` leaves out names that need their quotes for a blank or a dash, and those that would be another one at the
  cursor: `Total` is not given for `"Total"` outside of double quotes.
- Columns and parameters are not declared. The variables of a `declare` section and of a `for ... in` are, in code
  between dollar quotes.
- What stands between `$$` or `$name$` behind `as` or `do` is read as SQL, whatever its language is, so an apostrophe in
  a comment of Python opens a string there. It ends at the first mark like the one it starts with, as in PostgreSQL. The
  name of the mark is known by 12 bits of its hash, so one in 4,000 others ends it early. In code of this kind, four
  such bodies are read inside each other, and two in a code block of Markdown. Deeper ones are strings, as are those
  that stand elsewhere.
- After a line `delimiter $$`, as clients of MySQL read it, no `$` opens anything until another such line. In a file
  that leaves this line out, a `$$` that stands apart opens a string. `$$` right behind a name never does.

## Swift

- What closures, operators and `set(value)` take is not declared.
- Code in strings between `#` marks, as in `#"\#(name)"#`, has the color of the string. Patterns in slashes are read as
  code.

## Terraform

- The last label of a block is its name, with quotes or without. `var.name`, `module.name`, `type.name` and
  `data.type.name` mean the block of that kind and type, and `local.name` what stands in `locals`. Values in a `.tfvars`
  file declare nothing.
- `uses` goes by the name alone, as in all languages: `this` of one type is found together with `this` of another.

## YAML

- A text without quotes goes on in the lines below it that are indented further than its key, or as far as itself where
  it stands alone on its line, up to a comment or a line with a key.
- Brackets are not counted from one line to the next. In a list over several lines, a comma or bracket behind a value
  has the color of text.
- `tidy` leaves the blanks of an empty line alone that stands behind a text after `|` or `>`, as its color is that of
  the text.
- Folds go by indentation, not by brackets, so a list in brackets folds when its lines are indented.

## Formatting

- Formatting checks brackets, quotes and tags, not all of a language: an unknown property or a repeated attribute
  passes. JSON5's own syntax and JSON Lines are refused.
- Formatting does not join lines, wrap long ones or line up values, and leaves HTML alone.
- XML elements that hold only elements are laid out even if a document type declares their blanks to matter. Several
  outermost elements each get lines of their own, but a declaration such as `<?xml` or `<!DOCTYPE` belongs before them.
