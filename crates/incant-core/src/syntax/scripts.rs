//! The language of a file, also of a script that names its interpreter in the first line.

use super::headers;
use super::languages::{Language, by_name, for_file};

/// Bytes looked at. Linux itself reads no more of the line than this.
const FIRST: usize = 256;

/// The language of a file by its name and, when that says nothing, by the interpreter in its first line. A `.h` file is C
/// or C++ by what is in it. `content` may be the whole file or its first [`super::JUDGED`] bytes.
pub fn for_content(name: &str, content: &[u8]) -> &'static Language {
    if is_header(name) {
        return headers::language(content);
    }
    by_name(name).or_else(|| by_interpreter(content)).unwrap_or_else(|| for_file(""))
}

/// Whether the name leaves open if the file is C or C++. `.H` is C++.
pub fn is_header(name: &str) -> bool {
    name.ends_with(".h")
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
