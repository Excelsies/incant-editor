//! The language of a file, also of one that tells it only by its first characters.

use super::headers::{self, JUDGED};
use super::languages::{Language, by_name, for_file};

/// Bytes looked at. Linux itself reads no more of the line than this.
const FIRST: usize = 256;

/// The language of a file by its name and, when that says nothing, by the interpreter in its first line or by the start of
/// a page or of XML. A `.h` file is C or C++ by what is in it. `content` may be the whole file or its first [`JUDGED`]
/// bytes.
pub fn for_content(name: &str, content: &[u8]) -> &'static Language {
    if is_header(name) {
        return headers::language(content);
    }
    by_name(name)
        .or_else(|| by_interpreter(content))
        .or_else(|| by_markup(name, content))
        .unwrap_or_else(|| for_file(""))
}

/// Of a file whose content says what its name leaves open, a short name that leaves open the same.
pub fn open_name(name: &str) -> Option<&'static str> {
    match () {
        () if is_header(name) => Some("a.h"),
        () if by_name(name).is_some() => None,
        () if is_settings(name) => Some("a.config"),
        () => Some(""),
    }
}

/// Whether the name leaves open if the file is C or C++. `.H` is C++.
fn is_header(name: &str) -> bool {
    name.ends_with(".h")
}

/// Whether the name is that of the settings of a .NET program, which other files have as well.
fn is_settings(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("config"))
}

fn by_markup(name: &str, content: &[u8]) -> Option<&'static Language> {
    let content = &content[..content.len().min(JUDGED)];
    let content = content.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(content).trim_ascii_start();
    let starts = |sign: &[u8]| {
        content.get(..sign.len()).is_some_and(|start| start.eq_ignore_ascii_case(sign))
            && content.get(sign.len()).is_some_and(|&b| b == b'>' || b.is_ascii_whitespace())
    };
    match () {
        () if starts(b"<?xml") && content.starts_with(b"<?xml") => by_name("a.xml"),
        () if is_settings(name) && starts(b"<configuration") => by_name("a.xml"),
        () if starts(b"<!doctype html") || starts(b"<html") => by_name("a.html"),
        () => None,
    }
}

fn by_interpreter(content: &[u8]) -> Option<&'static Language> {
    let content = &content[..content.len().min(FIRST)];
    let line = content.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(content).strip_prefix(b"#!")?;
    let line = line.split(|b| matches!(b, b'\n' | b'\r')).next()?;
    // A path may hold any bytes; what is left of a character cut in two matches no name.
    let line = String::from_utf8_lossy(line);
    let mut words = line.split_ascii_whitespace();
    let mut program = words.next()?;
    if base(program) == "env" {
        program = after_env(&mut words)?;
    }
    let program = base(program).to_ascii_lowercase();
    let program = program.strip_suffix(".exe").unwrap_or(&program);
    language(program).or_else(|| {
        // `python3.12`, `lua5.4`, `bash-5`
        language(program.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-')))
    })
}

fn base(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The program `env` starts, past its options and the variables it sets.
fn after_env<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<&'a str> {
    while let Some(mut word) = words.next() {
        // `-S` splits what follows it, which may touch it.
        for split in ["--split-string=", "-vS", "-iS", "-S"] {
            word = word.strip_prefix(split).unwrap_or(word);
        }
        match word {
            "-u" | "--unset" | "-C" | "--chdir" => {
                words.next();
            }
            "" => {}
            _ if word.starts_with('-') || word.contains('=') => {}
            _ => return Some(word),
        }
    }
    None
}

fn language(program: &str) -> Option<&'static Language> {
    let extension = match program {
        "sh" | "ash" | "bash" | "dash" | "ksh" | "mksh" | "rbash" | "zsh" | "bats" => "sh",
        "fish" => "fish",
        "python" | "pypy" | "ipython" | "uv" => "py",
        "node" | "nodejs" | "zx" => "js",
        "bun" | "deno" | "ts-node" | "ts-node-esm" | "tsx" => "ts",
        "ruby" | "jruby" => "rb",
        "perl" => "pl",
        "php" | "php-cli" => "php",
        "lua" | "luajit" => "lua",
        "rscript" | "r" => "r",
        "elixir" | "iex" => "exs",
        "pwsh" | "powershell" => "ps1",
        "runhaskell" | "runghc" | "stack" | "cabal" => "hs",
        "groovy" => "groovy",
        "kotlin" => "kts",
        "dart" => "dart",
        "swift" => "swift",
        "rust-script" => "rs",
        "make" | "gmake" | "just" => "mk",
        "cmake" => "cmake",
        _ => return None,
    };
    by_name(&["a.", extension].concat())
}
