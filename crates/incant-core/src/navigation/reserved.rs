//! Words of a language that no program can give to something: literals such as `null`, and types such as `int` where
//! they are keywords.

use crate::syntax::{Grammar, Language};

/// Whether `word`, which has the color of a type or a constant, is one that nothing can be called by. `member` says
/// that it is reached through what it belongs to, as in `row.null`.
pub(crate) fn is_reserved(language: &Language, word: &str, member: bool) -> bool {
    let holds = |list: &str| {
        let is_word = |own: &str| own == word || (language.ignores_case && own.eq_ignore_ascii_case(word));
        list.split_ascii_whitespace().any(is_word)
    };
    // The types of most languages are names like others that the language declares first. Where they are not, they are
    // written small.
    let is_reserved_type = match language.name {
        "C" | "C++" | "C#" | "GLSL" | "Groovy" | "Java" | "Zig" => !word.starts_with(|c: char| c.is_ascii_uppercase()),
        name => matches!(word, "Self" | "This") || (word == "void" && name == "Dart"),
    };
    let is_own = holds(language.constants) || (is_reserved_type && holds(language.types));
    is_own && language.grammar == Grammar::Code && !is_free(language, word, member)
}

/// Whether a program can give a word to something all the same, though the language colors it as its own.
fn is_free(language: &Language, word: &str, member: bool) -> bool {
    match language.name {
        "C" => word.ends_with("_t") || matches!(word, "bool" | "true" | "false" | "NULL"),
        "C++" => {
            let is_character = matches!(word, "char8_t" | "char16_t" | "char32_t" | "wchar_t");
            word == "NULL" || word.ends_with("_t") && !is_character
        }
        "C#" => matches!(word, "dynamic" | "nint" | "nuint"),
        "Groovy" | "Kotlin" => word == "it",
        "JavaScript" | "TypeScript" => member || matches!(word, "undefined" | "NaN" | "Infinity"),
        "PHP" | "Protobuf" | "Zig" => member,
        "Python" => matches!(word, "self" | "cls"),
        // Commands.
        "Fish" | "Shell" => true,
        _ => false,
    }
}
