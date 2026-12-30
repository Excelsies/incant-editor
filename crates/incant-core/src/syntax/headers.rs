//! Whether a header is C or C++, which `.h` does not say.

use super::languages::for_file;
use super::{Kind, Language, Lexer, State, Token};

/// Bytes of a file that are looked at to tell its language.
pub const JUDGED: usize = 64 * 1024;

/// A header is C++ when something in it is no C, or when it holds no code at all. C++ reads what is C well enough, but not
/// the other way round, so lines count that only a C++ compiler sees; `extern "C"` around the rest says nothing.
pub(super) fn language(content: &[u8]) -> &'static Language {
    let text = String::from_utf8_lossy(&content[..content.len().min(JUDGED)]);
    let cpp = for_file("a.cpp");
    let lexer = Lexer::new(cpp);
    let (mut state, mut tokens, mut has_code) = (State::default(), Vec::new(), false);
    for line in text.lines() {
        state = lexer.line(line, state, &mut tokens);
        tokens.retain(|token| token.kind != Kind::Comment);
        let is_directive = tokens.first().is_some_and(|token| token.kind == Kind::Directive);
        if if is_directive { includes_cpp(line) } else { is_cpp(line, &tokens) } {
            return cpp;
        }
        has_code |= !is_directive && !tokens.is_empty();
    }
    if has_code { for_file("a.c") } else { cpp }
}

/// Whether the directive is one like `#include <vector>`. `<sys/new>` may be of anybody.
fn includes_cpp(line: &str) -> bool {
    let word = line.trim_start().trim_start_matches('#').trim_start();
    let name = word.strip_prefix("include").and_then(|rest| rest.trim_start().strip_prefix('<')?.split_once('>'));
    name.is_some_and(|(name, _)| !name.contains(['.', '/']))
}

/// Whether a line holds what is no C. Words such as `class` and `new` are names in C, so where they stand tells.
fn is_cpp(line: &str, tokens: &[Token]) -> bool {
    let text = |at: usize| tokens.get(at).map_or("", |token| &line[token.start as usize..token.end as usize]);
    let is_name = |at: usize| {
        let kind = tokens.get(at).map(|token| token.kind);
        kind.is_some_and(crate::navigation::is_name)
    };
    (0..tokens.len()).any(|at| {
        let first = at == 0 || matches!(text(at - 1), ";" | "{" | "}");
        match text(at) {
            "class" => is_name(at + 1) && first || at > 0 && text(at - 1) == "enum" && is_name(at + 1),
            "namespace" => first && (is_name(at + 1) || text(at + 1) == "{"),
            "template" => first && text(at + 1) == "<",
            "public" | "private" | "protected" => first && text(at + 1) == ":" && !is_number(tokens.get(at + 2)),
            "using" | "virtual" | "explicit" | "friend" => first && (is_name(at + 1) || is_keyword(tokens.get(at + 1))),
            "static_cast" | "reinterpret_cast" | "const_cast" | "dynamic_cast" => text(at + 1) == "<",
            "default" | "delete" => at > 0 && text(at - 1) == "=" && text(at + 1) == ";",
            "noexcept" => at > 0 && text(at - 1) == ")",
            "struct" => is_name(at + 1) && text(at + 2) == ":",
            // `[[gnu::packed]]` is C too.
            ":" => {
                at > 0 && text(at + 1) == ":" && is_name(at - 1) && is_name(at + 2) && text(at.wrapping_sub(2)) != "["
            }
            _ => false,
        }
    })
}

fn is_number(token: Option<&Token>) -> bool {
    token.is_some_and(|token| token.kind == Kind::Number)
}

fn is_keyword(token: Option<&Token>) -> bool {
    token.is_some_and(|token| token.kind == Kind::Keyword)
}
