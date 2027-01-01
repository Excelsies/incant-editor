//! Gives the code a number for its own sources, by which an index of types tells whether the engine that reads it back
//! would read files the same way as the one that wrote it.

use std::path::Path;

#[path = "build/sources.rs"]
mod sources;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build");
    println!("cargo:rerun-if-changed=src");
    let files = sources::read(Path::new("src")).expect("the sources");
    println!("cargo:rustc-env=INCANT_SOURCES={:016x}", sources::number(&files));
}
