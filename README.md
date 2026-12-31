# Incant Editor

A fast, light text editor for code and documents, made to be built into other applications.

Incant is an engine, not a window: one small program that holds the text and does the work, while each application draws
the editor with its own native interface, in its own colors and fonts. The engine is written in Rust without a single
third-party crate.

It is used in [Luciole](https://github.com/Excelsies/luciole), a native Wayland file manager, for editing files and for
showing what changed in them, and in OmniMux, an Electron application for running coding agents side by side, for
editing files and for reviewing changes and merge requests.

## Screenshots

Each application draws the editor with its own interface and in its own colors.

### Luciole

| Dark | Light |
|---|---|
| ![Editing a file in the dark theme](docs/screenshots/editor-dark.png) | ![Editing a file in the light theme](docs/screenshots/editor-light.png) |

All uses of a name in a project:

![A list of the places in four files where a function is used](docs/screenshots/uses-dialog.png)

What changed in a file since the last commit:

| Inline | Side by side |
|---|---|
| ![Changes shown inline](docs/screenshots/diff-inline.png) | ![Changes shown side by side](docs/screenshots/diff-side-by-side.png) |

### OmniMux

| Dark | Light |
|---|---|
| ![Editing a file beside a terminal in the dark theme](docs/screenshots/omnimux-editor-dark.png) | ![Editing a file beside a terminal in the light theme](docs/screenshots/omnimux-editor-light.png) |

All uses of a name in a project:

![A list over the editor with the eight places in four files where a function is
used](docs/screenshots/omnimux-uses.png)

The changes of a session with a note between the lines, and a merge request side by side:

| Inline | Side by side |
|---|---|
| ![Changes of a session shown inline, with a note under a line](docs/screenshots/omnimux-diff-inline.png) | ![A merge request shown side by side](docs/screenshots/omnimux-diff-side-by-side.png) |

## What it does

- **Colors** for 46 languages and file formats, from C, C++, Rust, Go, Java and TypeScript to Markdown, YAML and SQL.
- **Finding code:** where a name is declared, all its uses in a file or a project, and an outline of a file, also of the
  named elements and headings of XML and HTML. In these two, also what refers to an `id` and to other names in
  attributes, within the file.
- **Going by type** in Java, Kotlin and Groovy: `shelf.size()` leads to the `size` of a `Shelf`. A list of its uses has
  every place with the name and says of each whether it means this one, another one, or is not known, as members in
  Groovy never are. It is there to look through, not to rename by, as the engine is no compiler. An application asks for
  it and gives the engine the files of the project.
- **Editing** with several cursors, also one after another at the places that hold the same text: undo and redo,
  partners for brackets and quotes, indentation, moving, copying and commenting lines, and folding.
- **Completion** with the names of the document, nearest first.
- **Find and replace** with regular expressions of its own, which give up on a pattern that takes too long.
- **Renaming:** a text is changed at the places given, in open files and others, or nowhere when one of them holds
  another text by now.
- **Formatting** of JSON, XML, CSS, SCSS and Less. For other languages, an application runs the project's own formatter
  and hands over the result; cursors stay at their text.
- **Tidying:** blanks at line ends and line breaks at the end of a text go, without touching strings.
- **Project settings** from `.editorconfig` files: the step of an indent and the line break of new lines.
- **Soft wrap** at any width, by words and with wide characters, also in a file of a single line, with an exact count of
  the rows for the scrollbar.
- **Comparing** two versions of a file down to the words, for inline and side-by-side views, and taking single changes
  back or over.
- **Markdown** as formatted blocks that an application draws natively, without a web view.
- **Files of any size and encoding:** up to 1 GiB, and besides UTF-8 also UTF-16, UTF-32 and 40 older encodings, such as
  windows-1252, KOI8-R and Shift_JIS. The encoding is found by the bytes and by the name that a file gives itself, or
  else by how the text reads. It can be changed, and is kept when saving.
- **What a file is:** the engine tells pictures, PDFs, sounds, archives and more from text by their first bytes, so an
  application can show each in its own way.
- **Marks:** an application or its plugins can tie notes or findings to a range of text. They follow it through edits,
  moved lines and reloads.

What it does not do is listed under [Limits](docs/architecture.md#limits) and, for each language, in
[Languages](docs/languages.md). It does not check code and knows nothing of libraries: it is not a language server.

### Languages

- **Colors and declarations:** Batch, C, C++, C#, CSS, Dart, Elixir, Fish, GLSL, Go, Groovy, Haskell, Java, JavaScript,
  Kotlin, Lua, Perl, PHP, PowerShell, Protobuf, Python, R, Ruby, Rust, SCSS (also Less), Shell, Sigil, SQL, Swift,
  Terraform, TypeScript and Zig.
- **Colors:** CMake, CODEOWNERS, Diff, Dockerfile, Gherkin, HTML (also Vue and Svelte), INI, JSON, JSON Lines,
  Makefile, Markdown, Mermaid, Meson, Nix, PlantUML, Properties, TOML, XML, YAML, and lists such as `.gitignore`.

The uses of a name are found in both kinds, as far as a format has names. The engine goes by the name of the file. When
that says nothing, it goes by the interpreter that a script names in its first line, or by the start of XML or HTML;
anything else is plain text.

## Light on resources

| | |
|---|---|
| The program | 2.5 MB, needs only the system's C runtime |
| Memory with a 1 MB source file open | about 4.5 MB, of which 2.5 MB is its own and the rest shared program code |
| Memory with a 32 MB source file open | about 45 MB |
| Memory with a 1 GB log open | about its size, and 5 s to open |
| One keystroke in a 1 MB file, or in that log | less than 0.3 ms |
| At rest | no processor time at all |

Measured on Linux with the memory settings from the [protocol](docs/protocol.md). An application starts the engine with
the first file and ends it with the last one, so it costs nothing while no file is open.

A name is found in a whole project without an index, and its declarations are told from its other uses. These are the
times for a project of 28,000 files with 171 MiB of code, mostly Java and Kotlin, when an application sends all of them:

| A name that is | One engine | Four engines |
|---|---|---|
| in no file | 0.3 s | 0.15 s |
| in 900 files, at 11,000 places | 0.6 s | 0.2 s |
| in 5,200 files, at 19,000 places | 1.5 s | 0.5 s |
| in 13,000 files, at 123,000 places | 2.3 s | 0.9 s |

Each engine takes at most 6 MB for it. Half of the single files that have the name take 0.2 ms or less, and 99 of 100
less than 2 ms. The files were in memory already, and the processor was a Core i7-10850H at about 3 GHz.

Going by type needs an index of the project, which an application builds by giving the engine its files once. For a
project of 20,600 files with 112 MiB of code, in Java, Kotlin and Groovy:

| | |
|---|---|
| Building the index, with one engine | 2.1 s |
| Giving it one file again, after a save | 0.1 ms, and 10 ms for the largest files |
| Its memory | 19 MiB |
| Storing it for the next start, in 15 MB | 0.05 s |
| Reading it back instead of building it | 0.15 s, and as long to look at all files for changes |
| Where a name is declared | less than 1 ms for half of the files, 10 ms for 99 of 100, reading the file included |
| Names of the project's own for which that is known | 97 of 100 in Java, 91 of 100 in Kotlin |

The last row was compared with what the compilers make of every name, in samples of 80,000 names in Java and 120,000 in
Kotlin. In seven libraries of Java it is known for 83 to 99 of 100 names, the fewest where most code is in lambdas.
Where the type is not known, the engine says so and gives all declarations by that name.

What the engine says of the uses of a declaration was compared with the compilers as well, in seven libraries of Java,
five of Kotlin and the parts of Groovy that are written in it. In Java and Groovy, no place that the compiler takes for
a use was missing. In Kotlin 12 of 184,000 were, which finding by name misses too: a `value` alone on its line, or a
`catch` that starts one. These are the places of which it was right:

| | Means this one | Means another one | Not known |
|---|---|---|---|
| Java | 99.9 of 100 (62,000 places) | 100 of 100 (529,000) | 29 of 100 (13) |
| Kotlin | 99.9 of 100 (27,000 places) | 100 of 100 (99,000) | 32 of 100 (37) |
| Types in Groovy | 100 of 100 (4,200 places) | 99.9 of 100 (930) | 3 of 100 (75) |

The last column has their share of all places and, in brackets, how many of 100 of them do mean the declaration or the
same method in a type above or below. All this holds for that code: a form that the engine misreads may be common in
yours. Members in Groovy are never known. The `expect` and the `actual` of a declaration count as one here.

## How it fits into an application

```text
 your application                          incant-engine
 +-----------------------------+           +---------------------------+
 | draws rows, cursors, marks  |  frames   | text, undo, colors,       |
 | reads keys and the mouse    | <-------> | names, formatting,        |
 | opens and saves files       |  stdin,   | comparing, Markdown       |
 |                             |  stdout   |                           |
 +-----------------------------+           +---------------------------+
```

The two talk in small binary frames over standard input and output, so an application can be written in any language and
a failure of the engine does not take it down. The engine opens no files and uses no network: what it may read stays the
application's decision. [docs/protocol.md](docs/protocol.md) describes every message.

This opens a document, types into it and prints the result:

```python
import struct, subprocess

engine = subprocess.Popen(["target/release/incant-engine"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

def number(value):
    return struct.pack("<I", value)

def string(text):
    return number(len(text.encode())) + text.encode()

def ask(request, operation, document, fields=b""):
    frame = number(request) + bytes([operation]) + number(document) + fields
    engine.stdin.write(number(len(frame)) + frame)
    engine.stdin.flush()
    size = struct.unpack("<I", engine.stdout.read(4))[0]
    return engine.stdout.read(size)[5:]  # after the request's number and the kind of reply

ask(1, 1, 1, string("hello.rs") + string("fn main() {}\n"))  # open
ask(2, 4, 1, number(1) + number(11) + number(11))            # select: one cursor, inside the braces
ask(3, 27, 1, string("\n"))                                  # type: Enter puts the brace on its own line
ask(4, 27, 1, string("greet();"))
print(ask(5, 13, 1)[8:].decode())                            # save: the text after its number and length
```

## Ready-made programs

A [release](https://github.com/Excelsies/incant-editor/releases) has the program for Linux with glibc 2.28 or newer, for
macOS, both for Intel or AMD and for ARM processors, and for Windows on Intel or AMD, which needs the Microsoft Visual
C++ runtime. The tests that talk to an engine ran with exactly these programs. Each package holds the program, its
license and the notices that go with it.

An application pins to a package by its name and its sum in `SHA256SUMS`. GitHub signs where a package was built:

```sh
sha256sum --check --ignore-missing SHA256SUMS
gh attestation verify incant-engine-v0.1.0-x86_64-unknown-linux-gnu.tar.gz --repo Excelsies/incant-editor
```

The programs carry no signature of Apple or Microsoft. An application signs the one it ships along with itself.

## Building

The engine is built and tested on Linux, macOS and Windows. With Rust 1.88 or newer:

```sh
cargo build --release
```

Or in a container, with Docker as the only requirement; the first run builds the image:

```sh
tools/cargo.sh build --release
```

The build writes `THIRD-PARTY-NOTICES` beside the program: the notices of Rust's standard library, taken from the
compiler that built it, and of Unicode's data. Whoever passes the program on includes that file and `LICENSE`. Some
compilers leave out a few crates; the file and a warning of the build then name them. Where cargo has a build folder
apart from the target folder, the file is in that one, and `cargo install` does not copy it.

The program is then `target/release/incant-engine`.

An application pins to one of the [releases](https://github.com/Excelsies/incant-editor/releases), whose tags never move.
Until 1.0, a new middle number can bring changes that an application has to adapt to, and a new last number brings fixes
only.

### Trying it in Luciole

[Luciole](https://github.com/Excelsies/luciole) builds the engine and installs it with itself when it finds cargo; its
[building guide](https://github.com/Excelsies/luciole/blob/main/docs/user/building.md) has the steps. To use a build of
your own instead, start Luciole with `INCANT_ENGINE` set to the full path of the program. The Show Changes button
appears for text files in a git repository. The editor is off until Settings, Views, Workbench, Incant Editor is
switched on; Luciole's own editor is used otherwise.

## Development

```sh
tools/cargo.sh test --workspace
tools/cargo.sh fmt --check
tools/cargo.sh clippy --workspace --all-targets -- -D warnings
```

GitHub runs the same for every pull request, with a newer formatter and linter than those of the container: the version
is in `.github/workflows/ci.yml`.

`conformance/` holds the expected results as plain text, so another implementation of the engine can be held to the same
ones. With `INCANT_ENGINE` set to the full path of a program, the engine's tests talk to that one:

```sh
INCANT_ENGINE=/path/to/engine cargo test -p incant-engine
```

To read every source file under a folder and time the engine on it:

```sh
INCANT_CORPUS=/path/to/code tools/cargo.sh run --release --example corpus /corpus
```

The other programs in `crates/incant-core/examples` measure or check one part each, and say at their top how to run
them.

The tests also send the engine random requests on random texts for a few seconds, always the same ones. To look
further, start elsewhere and give it more time. This needs Rust on the machine, as `tools/cargo.sh` hands only
`INCANT_CORPUS` on:

```sh
INCANT_FUZZ_SEED=42 INCANT_FUZZ_SECONDS=600 cargo test -p incant-engine random_requests -- --nocapture
```

A request that takes far too long is a failure too. A failure prints the texts, the last requests and the seed of its
round; with that seed, the same commit fails at once.
Every week, GitHub does this for ten minutes from a new seed.

[docs/architecture.md](docs/architecture.md) explains how the engine works inside, and
[docs/languages.md](docs/languages.md) what it does not read in each language.

## License

[MIT](LICENSE). The tables made from Unicode's data are under the [Unicode License](licenses/Unicode-3.0.txt).
