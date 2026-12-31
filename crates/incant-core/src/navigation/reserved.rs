//! Words of a language that no program can give to something: literals such as `null`, and types such as `int` where
//! they are keywords.

use crate::syntax::{Grammar, Language};

/// What a word would name, as some languages take more words where nothing else can stand.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// What code reaches by its name alone.
    Plain,
    Function,
    /// What is reached through its owner, as in `row.null`.
    Member,
}

/// Whether `word`, which has the color of a type or a constant, is one that nothing of that role can be called by.
pub(crate) fn is_reserved(language: &Language, word: &str, role: Role) -> bool {
    // PHP takes `NULL` and `null` for the same.
    let any_case = language.ignores_case || language.name == "PHP";
    let holds = |list: &str| {
        let is_word = |own: &str| own == word || (any_case && own.eq_ignore_ascii_case(word));
        list.split_ascii_whitespace().any(is_word)
    };
    // The types of most languages are names like others that the language declares first. Where they are not, they are
    // written small.
    let is_reserved_type = match language.name {
        "C" | "C++" | "C#" | "GLSL" | "Groovy" | "Java" | "Zig" => !word.starts_with(|c: char| c.is_ascii_uppercase()),
        name => matches!(word, "Self" | "This") || (word == "void" && name == "Dart"),
    };
    let is_own = holds(language.constants) || (is_reserved_type && holds(language.types));
    is_own && language.grammar == Grammar::Code && !is_free(language, word, role)
}

/// Whether a program can give a word to something all the same, though the language colors it as its own.
fn is_free(language: &Language, word: &str, role: Role) -> bool {
    let is_member = role == Role::Member;
    match language.name {
        "C" => word.ends_with("_t") || matches!(word, "bool" | "true" | "false" | "NULL" | "nullptr"),
        "C++" => {
            let is_character = matches!(word, "char8_t" | "char16_t" | "char32_t" | "wchar_t");
            word == "NULL" || word.ends_with("_t") && !is_character
        }
        "C#" => matches!(word, "dynamic" | "nint" | "nuint"),
        "GLSL" => word == "uint",
        "Go" => true,
        "Groovy" | "Kotlin" => word == "it",
        "JavaScript" | "TypeScript" => is_member || matches!(word, "undefined" | "NaN" | "Infinity"),
        "PHP" => role != Role::Plain,
        "Protobuf" | "Zig" => is_member,
        // `def nil?` and `def true`
        "Ruby" => role == Role::Function,
        "Python" => matches!(word, "self" | "cls"),
        // Commands.
        "Fish" | "Shell" => true,
        _ => false,
    }
}
