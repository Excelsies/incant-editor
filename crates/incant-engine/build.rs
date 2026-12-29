//! Writes `THIRD-PARTY-NOTICES` beside the program: the notices of what it holds besides the code of this repository,
//! for whoever passes it on. That is Unicode's data and Rust's standard library, whose notices come with the compiler.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// The crates of the standard library that are a part of Rust itself.
const OWN: [&str; 15] = [
    "alloc",
    "core",
    "panic_abort",
    "panic_unwind",
    "proc_macro",
    "profiler_builtins",
    "rustc_std_workspace_alloc",
    "rustc_std_workspace_core",
    "rustc_std_workspace_std",
    "std",
    "std_detect",
    "sysroot",
    "test",
    "unwind",
    "rustc_literal_escaper",
];
const UNICODE: &str = include_str!("../../licenses/Unicode-3.0.txt");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../licenses/Unicode-3.0.txt");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // The folder of the program has a folder `build` with one for each package.
    let Some(beside) = out.ancestors().find(|path| path.ends_with("build")).and_then(Path::parent) else {
        println!("cargo:warning=THIRD-PARTY-NOTICES is not written, as {} is not in a folder `build`", out.display());
        return;
    };
    let path = beside.join("THIRD-PARTY-NOTICES");
    // Another compiler may have written there since, and the notices go with the program.
    println!("cargo:rerun-if-changed={}", path.display());
    let version = rustc(&["--version"]);
    let (library, from) = library().unwrap_or_else(|| {
        println!("cargo:warning=THIRD-PARTY-NOTICES lacks Rust's own notices, which this compiler comes without");
        let missing =
            "THEY ARE MISSING HERE. The compiler came without them, so add them before you pass the program on.";
        (missing.to_owned(), "nowhere".to_owned())
    });
    let crates: Vec<_> = crates().into_iter().collect();
    if crates.is_empty() {
        println!("cargo:warning=THIRD-PARTY-NOTICES lacks the crates of Rust's standard library, which are not found");
    }
    // With its version at the start of a line, or as a folder in Debian's file.
    let has = |name: &str| ["\n", "/"].iter().any(|before| library.contains(&format!("{before}{name}-")));
    let is_named = |name: &str| has(name) || has(&name.replace('_', "-"));
    let unnamed: Vec<_> =
        crates.iter().filter(|name| !OWN.contains(&name.as_str()) && !is_named(name)).cloned().collect();
    let unnamed = if unnamed.is_empty() {
        String::new()
    } else {
        println!("cargo:warning=Rust's notices leave out {}, as THIRD-PARTY-NOTICES says", unnamed.join(", "));
        format!("\n   The notices of this compiler LEAVE OUT {}.", unnamed.join(", "))
    };
    let features = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    let runtime = if features.split(',').any(|feature| feature == "crt-static") {
        println!("cargo:warning=THIRD-PARTY-NOTICES lacks those of the C runtime, which is linked into the program");
        "\n3. The C runtime of the target, whose notices are NOT HERE. Add them before you pass the program on."
    } else {
        ""
    };
    let (major, minor, patch) = char::UNICODE_VERSION;
    let line = "=".repeat(80);
    let text = format!(
        "incant-engine {} holds code and data of others. Its own license is in the file LICENSE.

1. Unicode's data: the widths of characters follow Unicode 18.0.0, and the tables of older encodings its mappings.
   Rust's standard library has tables of Unicode {major}.{minor}.{patch}.
2. Rust's standard library, of {version},
   for {}. It is made of these crates, not all of which are in the program:
   {}.{unnamed}{runtime}

{line}
1. Unicode's data
{line}

{}

{line}
2. Rust's standard library, from {from}
{line}

{library}
",
        env::var("CARGO_PKG_VERSION").unwrap(),
        env::var("TARGET").unwrap(),
        crates.join(", "),
        UNICODE.trim(),
    );
    // Each time it is written, the next build runs this again.
    if fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return;
    }
    if let Err(error) = fs::write(&path, text) {
        println!("cargo:warning={} is not written: {error}", path.display());
    }
}

/// What the compiler answers to a question about itself.
fn rustc(question: &[&str]) -> String {
    let answer = Command::new(env::var_os("RUSTC").unwrap()).args(question).output().unwrap();
    String::from_utf8(answer.stdout).unwrap().trim().to_owned()
}

/// The names of the crates that the standard library for the target is made of.
fn crates() -> BTreeSet<String> {
    let folder = rustc(&["--print", "target-libdir", "--target", &env::var("TARGET").unwrap()]);
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|file| file.file_name());
    let name = |file: std::ffi::OsString| {
        let file = file.into_string().ok()?;
        Some(file.strip_prefix("lib")?.strip_suffix(".rlib")?.rsplit_once('-')?.0.to_owned())
    };
    files.filter_map(name).collect()
}

/// The notices of the standard library that came with the compiler, and the file they are from.
fn library() -> Option<(String, String)> {
    let sysroot = PathBuf::from(rustc(&["--print", "sysroot"]));
    let docs = sysroot.join("share/doc/rust");
    if let Ok(page) = fs::read_to_string(docs.join("COPYRIGHT-library.html")) {
        let (own, others) = page.split_once("id=\"out-of-tree-dependencies\"")?;
        let mut text = plain(own.rsplit_once("<h2")?.0);
        // One section for each version of each crate, of which many only build or test the library, or are for others.
        let crates = crates();
        for section in others.split("<h3>").skip(1) {
            let section = plain(section);
            // An emoji stands before the name.
            let section = section.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
            let title = section.lines().next().unwrap_or_default();
            if crates.contains(&name_of(title).replace('-', "_")) {
                text += &format!("\n{}\n{section}", "-".repeat(80));
            }
        }
        // The first part only names these.
        let mut licenses: Vec<_> = fs::read_dir(docs.join("licenses")).ok()?.flatten().collect();
        licenses.sort_by_key(|file| file.file_name());
        let own = plain(own);
        for file in licenses {
            let name = file.path().file_stem()?.to_string_lossy().into_owned();
            if own.contains(&name) {
                text += &format!("\n{}\n{name}\n\n{}\n", "-".repeat(80), fs::read_to_string(file.path()).ok()?.trim());
            }
        }
        return Some((text.trim().to_owned(), "COPYRIGHT-library.html".to_owned()));
    }
    // Debian and Ubuntu keep one for all of the compiler, and the longest license in a place of its own.
    let release = rustc(&["--version"]).split(' ').nth(1)?.rsplit_once('.')?.0.to_owned();
    let path = format!("/usr/share/doc/libstd-rust-{release}/copyright");
    let text = fs::read_to_string(&path).ok()?;
    let apache = fs::read_to_string("/usr/share/common-licenses/Apache-2.0").ok()?;
    Some((format!("{}\n\n{}\n{}", text.trim(), "-".repeat(80), apache.trim_end()), path))
}

/// The name in `name-1.2.3`.
fn name_of(title: &str) -> &str {
    let version = title.match_indices('-').find(|&(at, _)| title[at + 1..].starts_with(|c: char| c.is_ascii_digit()));
    version.map_or(title, |(at, _)| &title[..at])
}

/// The text of a page, with one empty line at most between others.
fn plain(page: &str) -> String {
    let mut text = String::new();
    for (i, part) in page.split('<').enumerate() {
        text += if i == 0 { part } else { part.split_once('>').map_or("", |(_, text)| text) };
    }
    for (code, sign) in
        [("lt", "<"), ("gt", ">"), ("quot", "\""), ("#34", "\""), ("#39", "'"), ("#60", "<"), ("#62", ">")]
    {
        text = text.replace(&format!("&{code};"), sign);
    }
    let mut lines: Vec<&str> = Vec::new();
    let text = text.replace("&amp;", "&");
    for line in text.lines().map(str::trim_end) {
        if !line.is_empty() || lines.last().is_some_and(|last| !last.is_empty()) {
            lines.push(line);
        }
    }
    lines.join("\n")
}
