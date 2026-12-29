//! The file with the notices of others that the build writes beside the program.

use std::path::Path;

fn has(bytes: &[u8], part: &str) -> bool {
    bytes.windows(part.len()).any(|bytes| bytes == part.as_bytes())
}

#[test]
fn the_notices_of_what_the_program_holds_are_beside_it() {
    let program = Path::new(env!("CARGO_BIN_EXE_incant-engine"));
    let path = program.with_file_name("THIRD-PARTY-NOTICES");
    let text = std::fs::read_to_string(&path).unwrap();
    let line = "=".repeat(80);
    let parts: Vec<&str> = text.split(&format!("{line}\n")).collect();
    let [head, _, unicode, from, library] = parts[..] else { panic!("{} parts", parts.len()) };
    assert!(!text.contains("MISSING HERE"), "the compiler has no notices");

    let widths = include_str!("../../incant-core/src/cells.rs").split("Unicode ").nth(1).unwrap();
    let widths = widths.split(':').next().unwrap();
    let (major, minor, patch) = char::UNICODE_VERSION;
    assert!(head.contains(&format!("follow Unicode {widths},")), "{widths} is what the widths follow");
    assert!(head.contains(&format!("tables of Unicode {major}.{minor}.{patch}.")), "{head}");
    assert!(unicode.contains("UNICODE LICENSE V3") && unicode.contains("authorization of the copyright holder."));

    // They are of the compiler that built the program: the paths of the library in it have the compiler's hash, or in a
    // compiler of Debian its number.
    let mut compiler = head.split("of rustc ").nth(1).unwrap().split(['(', ' ']).filter(|part| !part.is_empty());
    let (number, hash) = (compiler.next().unwrap(), compiler.next().unwrap());
    let program = std::fs::read(program).unwrap();
    assert!(
        has(&program, &format!("/rustc/{hash}")) || has(&program, &format!("-{number}+")),
        "not of {number} ({hash})"
    );

    // The licenses of the library, and the authors of a crate that is always in it.
    for part in ["END OF TERMS AND CONDITIONS", "Permission is hereby granted", "Amanieu d'Antras"] {
        assert!(library.contains(part), "{part} is not in {}", path.display());
    }
    assert!(library.len() > 30_000, "{} bytes", library.len());
    for part in ["&#", "&lt;", "</p>", "<p>"] {
        assert!(!library.contains(part), "{part} is not text");
    }
    // Rust's own page starts with the library itself, and only names the licenses, which are files beside it.
    if from.contains("COPYRIGHT-library.html") {
        for part in ["Copyrights in the Rust Standard Library", "\nApache-2.0\n", "\nMIT\n"] {
            assert!(library.contains(part), "{part:?} is not in {}", path.display());
        }
    }
    // Each crate from elsewhere has its notices or is said to have none.
    let left_out = head.split("LEAVE OUT ").nth(1).unwrap_or_default().split('.').next().unwrap();
    let everywhere = ["compiler_builtins", "hashbrown", "rustc_demangle"];
    // Windows has functions of its own for what these are there for.
    let elsewhere: &[&str] =
        if cfg!(windows) { &[] } else { &["addr2line", "gimli", "memchr", "miniz_oxide", "object"] };
    for name in everywhere.iter().chain(elsewhere) {
        assert!(head.contains(&format!(" {name},")), "{name} is not listed");
        let title = |name: &str| library.contains(&format!("\n{name}-")) || library.contains(&format!("/{name}-"));
        let is_here = title(name) || title(&name.replace('_', "-"));
        assert_ne!(is_here, left_out.split(", ").any(|left| left == *name), "{name}");
    }
}
