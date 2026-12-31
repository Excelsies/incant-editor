//! The engine of the Incant editor: text, edits, undo and syntax. It does no I/O, starts no threads and draws
//! nothing; a frontend opens files, passes input in and paints what the engine describes.

#![forbid(unsafe_code)]

pub mod brackets;
pub mod cells;
pub mod changes;
pub mod cluster;
mod comments;
pub mod complete;
pub mod config;
pub mod document;
pub mod encoding;
pub mod files;
pub mod folds;
pub mod format;
mod held;
mod journey;
pub mod layout;
pub mod lines;
mod long_runs;
pub mod markdown;
pub mod marks;
pub mod motion;
pub mod navigation;
mod occurrence;
pub mod opening;
mod packed;
mod pairing;
mod reader;
pub mod regex;
pub mod replace;
mod rows;
pub mod search;
pub mod sort;
pub mod syntax;
pub mod text;
mod tidy;
pub mod typing;
mod version;
pub mod wrap;
