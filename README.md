# Incant Editor

A fast, embeddable text editor for code and documents. The engine is Rust with no third-party crates; each host
application draws it with its own native frontend.

The engine stores text, edits it with several cursors, undoes and redoes, colors source code, finds where a name is
declared and used in a file, and reformats JSON, XML and CSS. It runs as a program, `incant-engine`, that a host
application talks to over a small [protocol](docs/protocol.md). There is no frontend yet.

## Build and test

Docker is the only requirement; the first run builds the toolchain image.

```sh
tools/cargo.sh test
tools/cargo.sh clippy --all-targets -- -D warnings
```

To read every source file under a folder and time the engine on it:

```sh
INCANT_CORPUS=/path/to/code tools/cargo.sh run --release --example corpus /corpus
```

See [docs/architecture.md](docs/architecture.md) for how it works and what it does not do.

## License

MIT
