//! What sets one language apart from another, as data.

pub struct Comment {
    pub open: &'static str,
    pub close: &'static str,
    pub nests: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Interpolation {
    None,
    /// `${code}`
    DollarBraces,
    /// `${code}` and `$name`
    Dollar,
    /// `{code}`
    Braces,
    /// `{code}`, in strings with an `f` before the quote.
    PrefixedBraces,
}

pub struct Quote {
    pub open: &'static str,
    pub close: &'static str,
    pub escape: Option<u8>,
    pub multiline: bool,
    /// The closing mark twice stands for itself.
    pub doubles: bool,
    pub interpolation: Interpolation,
}

/// How a language writes declarations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// It has none the engine reads.
    None,
    /// `int size`: the type comes first.
    TypeFirst,
    /// `val size: Int`: a word, then the name. Braces hold the body.
    Named,
    /// Like `Named`, with the body indented.
    Indented,
    /// `create table size`.
    Create,
}

/// How the lines of a language are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grammar {
    /// Words, strings, comments and marks.
    Code,
    /// Code with selectors and properties.
    Style,
    /// Tags in running text.
    Markup,
    Markdown,
    Yaml,
    Diff,
}

pub struct Language {
    pub name: &'static str,
    pub grammar: Grammar,
    /// Scripts and style sheets stand in it as they are.
    pub embeds: bool,
    /// Separated by spaces, lowercase.
    pub extensions: &'static str,
    /// Whole file names, separated by spaces, lowercase.
    pub file_names: &'static str,
    pub line_comments: &'static [&'static str],
    /// The code stands between `<?php` or `<?=` and `?>`; around it is markup, which has no tokens.
    pub tagged: bool,
    /// `#[` starts an attribute and not a comment.
    pub attributes: bool,
    /// A backslash outside of strings takes the next character with it.
    pub escapes: bool,
    /// A line comment starts only after a blank, a bracket or a semicolon.
    pub spaced_comments: bool,
    pub block_comment: Option<&'static Comment>,
    /// A longer mark comes before a shorter one it starts with.
    pub quotes: &'static [Quote],
    /// Letters allowed before a quote, lowercase, separated by spaces.
    pub prefixes: &'static str,
    pub keywords: &'static str,
    pub types: &'static str,
    pub constants: &'static str,
    /// Names are ASCII and Greek letters; any other character is a mark by itself, and may be in the word lists.
    pub glyphs: bool,
    /// Marks that are part of a name.
    pub name_marks: &'static str,
    pub ignores_case: bool,
    /// A name with a capital first letter is a type, and one in capitals a constant.
    pub capital_types: bool,
    pub annotations: bool,
    /// `#word` at the start of a line is an instruction to a preprocessor.
    pub directives: bool,
    pub lifetimes: bool,
    pub hashed_strings: bool,
    pub raw_delimiters: bool,
    pub regexes: bool,
    pub shape: Shape,
    /// The arrow between a lambda's parameters and its body.
    pub arrow: &'static str,
}

const fn quote(mark: &'static str) -> Quote {
    Quote {
        open: mark,
        close: mark,
        escape: Some(b'\\'),
        multiline: false,
        doubles: false,
        interpolation: Interpolation::None,
    }
}

const fn block(mark: &'static str) -> Quote {
    Quote { multiline: true, ..quote(mark) }
}

const fn literal(mark: &'static str) -> Quote {
    Quote { escape: None, ..block(mark) }
}

const fn with(quote: Quote, interpolation: Interpolation) -> Quote {
    Quote { interpolation, ..quote }
}

const SLASH: Comment = Comment { open: "/*", close: "*/", nests: false };
const NESTED: Comment = Comment { open: "/*", close: "*/", nests: true };
const PLAIN_QUOTES: &[Quote] = &[quote("\""), quote("'")];

const BASE: Language = Language {
    name: "Plain Text",
    grammar: Grammar::Code,
    embeds: false,
    extensions: "txt text log",
    file_names: "license readme authors",
    line_comments: &[],
    tagged: false,
    attributes: false,
    escapes: false,
    spaced_comments: false,
    block_comment: None,
    quotes: &[],
    prefixes: "",
    keywords: "",
    types: "",
    constants: "",
    glyphs: false,
    name_marks: "",
    ignores_case: false,
    capital_types: false,
    annotations: false,
    directives: false,
    lifetimes: false,
    hashed_strings: false,
    raw_delimiters: false,
    regexes: false,
    shape: Shape::None,
    arrow: "",
};

/// Languages with C's comments and braces.
const BRACES: Language = Language {
    extensions: "",
    file_names: "",
    line_comments: &["//"],
    block_comment: Some(&SLASH),
    quotes: PLAIN_QUOTES,
    capital_types: true,
    ..BASE
};

const HASH: Language = Language { extensions: "", file_names: "", line_comments: &["#"], quotes: PLAIN_QUOTES, ..BASE };

const TEMPLATE: Quote = with(block("`"), Interpolation::DollarBraces);

const JAVASCRIPT_WORDS: &str = "async await break case catch class const continue debugger default delete do else export \
    extends finally for from function get if import in instanceof let new of return set static super switch this throw \
    try typeof var void while with yield";

const TAGS: Comment = Comment { open: "<!--", close: "-->", nests: false };

const MARKUP: Language = Language {
    extensions: "",
    file_names: "",
    grammar: Grammar::Markup,
    block_comment: Some(&TAGS),
    quotes: &[literal("\""), literal("'"), Quote { open: "<![CDATA[", close: "]]>", ..literal("") }],
    name_marks: "-:.",
    ..BASE
};

const STYLE: Language = Language {
    name: "CSS",
    grammar: Grammar::Style,
    extensions: "css",
    line_comments: &[],
    name_marks: "-$",
    constants: "inherit initial unset revert none auto important",
    annotations: true,
    capital_types: false,
    ..BRACES
};

/// PHP without its tags, as code blocks in Markdown hold it.
const PHP: Language = Language {
    name: "PHP",
    name_marks: "$",
    shape: Shape::Named,
    attributes: true,
    line_comments: &["//", "#"],
    quotes: &[with(block("\""), Interpolation::Dollar), block("'"), literal("`")],
    keywords: "abstract and as break callable case catch class clone const continue declare default do echo else \
        elseif empty enum extends final finally fn for foreach function global goto if implements include \
        include_once instanceof insteadof interface isset list match namespace new or print private protected \
        public readonly require require_once return static switch throw trait try unset use var while xor yield",
    types: "array bool float int iterable mixed never object string void",
    constants: "true false null",
    ..BRACES
};

static LANGUAGES: &[Language] = &[
    BASE,
    Language {
        name: "Java",
        shape: Shape::TypeFirst,
        arrow: "->",
        extensions: "java",
        quotes: &[block("\"\"\""), quote("\""), quote("'")],
        keywords: "abstract assert break case catch class const continue default do else enum extends final finally for \
            goto if implements import instanceof interface native new non-sealed package permits private protected \
            public record return sealed static strictfp super switch synchronized this throw throws transient try var \
            volatile while yield",
        types: "boolean byte char double float int long short void",
        constants: "true false null",
        name_marks: "$",
        annotations: true,
        ..BRACES
    },
    Language {
        name: "Kotlin",
        shape: Shape::Named,
        arrow: "->",
        extensions: "kt kts",
        block_comment: Some(&NESTED),
        quotes: &[with(literal("\"\"\""), Interpolation::Dollar), with(quote("\""), Interpolation::Dollar), quote("'")],
        keywords: "abstract actual annotation as break by catch class companion const constructor continue crossinline \
            data do else enum expect external final finally for fun if import in infix init inline inner interface \
            internal is lateinit noinline object open operator out override package private protected public reified \
            return sealed super suspend tailrec this throw try typealias val value var vararg when where while",
        constants: "true false null it",
        annotations: true,
        ..BRACES
    },
    Language {
        name: "Groovy",
        shape: Shape::TypeFirst,
        arrow: "->",
        extensions: "groovy gradle gvy",
        file_names: "jenkinsfile",
        quotes: &[
            with(block("\"\"\""), Interpolation::Dollar),
            block("'''"),
            with(quote("\""), Interpolation::Dollar),
            quote("'"),
        ],
        keywords: "abstract as assert break case catch class continue def default do else enum extends final finally \
            for if implements import in instanceof interface new package private protected public return static super \
            switch synchronized this throw throws trait transient try var volatile while",
        types: "boolean byte char double float int long short void",
        constants: "true false null it",
        annotations: true,
        ..BRACES
    },
    Language {
        name: "JavaScript",
        shape: Shape::Named,
        arrow: "=>",
        extensions: "js mjs cjs jsx",
        quotes: &[TEMPLATE, quote("\""), quote("'")],
        keywords: JAVASCRIPT_WORDS,
        constants: "true false null undefined NaN Infinity",
        name_marks: "$",
        annotations: true,
        regexes: true,
        ..BRACES
    },
    Language {
        name: "TypeScript",
        shape: Shape::Named,
        arrow: "=>",
        extensions: "ts mts cts tsx",
        quotes: &[TEMPLATE, quote("\""), quote("'")],
        keywords: "abstract accessor as asserts async await break case catch class const continue debugger declare \
            default delete do else enum export extends finally for from function get if implements import in infer \
            instanceof interface is keyof let module namespace new of out override private protected public readonly \
            return satisfies set static super switch this throw try type typeof var void while with yield",
        types: "any bigint boolean never number object string symbol unknown",
        constants: "true false null undefined NaN Infinity",
        name_marks: "$",
        annotations: true,
        regexes: true,
        ..BRACES
    },
    Language {
        name: "Python",
        shape: Shape::Indented,
        extensions: "py pyi pyw",
        quotes: &[
            with(block("\"\"\""), Interpolation::PrefixedBraces),
            with(block("'''"), Interpolation::PrefixedBraces),
            with(quote("\""), Interpolation::PrefixedBraces),
            with(quote("'"), Interpolation::PrefixedBraces),
        ],
        prefixes: "r b u f t rb br rf fr rt tr",
        keywords: "and as assert async await break case class continue def del elif else except finally for from global \
            if import in is lambda match nonlocal not or pass raise return try type while with yield",
        types: "bool bytes dict float frozenset int list object set str tuple",
        constants: "True False None self cls",
        capital_types: true,
        annotations: true,
        ..HASH
    },
    Language {
        name: "C",
        shape: Shape::TypeFirst,
        extensions: "c",
        prefixes: "l u u8",
        keywords: "break case const constexpr continue default do else enum extern for goto if inline register restrict \
            return sizeof static struct switch typedef typeof union volatile while alignas alignof static_assert",
        types: "auto bool char double float int long short signed size_t ssize_t unsigned void int8_t int16_t int32_t \
            int64_t uint8_t uint16_t uint32_t uint64_t intptr_t uintptr_t ptrdiff_t",
        constants: "true false NULL nullptr",
        directives: true,
        ..BRACES
    },
    Language {
        name: "C++",
        shape: Shape::TypeFirst,
        extensions: "cpp cc cxx h hpp hh hxx ipp inl",
        prefixes: "l u u8 r lr ur u8r",
        keywords: "alignas alignof and asm break case catch class co_await co_return co_yield concept const const_cast \
            consteval constexpr constinit continue decltype default delete do dynamic_cast else enum explicit export \
            extern final for friend goto if import inline module mutable namespace new noexcept not operator or \
            override private protected public register reinterpret_cast requires return sizeof static static_assert \
            static_cast struct switch template this thread_local throw try typedef typeid typename union using virtual \
            volatile while",
        types: "auto bool char char8_t char16_t char32_t double float int long short signed size_t unsigned void \
            wchar_t int8_t int16_t int32_t int64_t uint8_t uint16_t uint32_t uint64_t ptrdiff_t",
        constants: "true false NULL nullptr",
        directives: true,
        raw_delimiters: true,
        ..BRACES
    },
    Language {
        name: "C#",
        shape: Shape::TypeFirst,
        arrow: "=>",
        extensions: "cs csx",
        quotes: &[
            Quote { multiline: true, ..literal("\"\"\"") },
            Quote { open: "@\"", close: "\"", doubles: true, ..literal("\"") },
            with(Quote { open: "$\"", close: "\"", ..quote("\"") }, Interpolation::Braces),
            quote("\""),
            quote("'"),
        ],
        keywords: "abstract as async await base break case catch checked class const continue default delegate do else \
            enum event explicit extern finally fixed for foreach get goto if implicit in init interface internal is \
            lock namespace new operator out override params partial private protected public readonly record ref \
            required return sealed set sizeof stackalloc static struct switch this throw try typeof unchecked unsafe \
            using value var virtual volatile when where while with yield",
        types: "bool byte char decimal double dynamic float int long nint nuint object sbyte short string uint ulong \
            ushort void",
        constants: "true false null",
        directives: true,
        ..BRACES
    },
    Language {
        name: "Go",
        shape: Shape::Named,
        extensions: "go",
        quotes: &[literal("`"), quote("\""), quote("'")],
        keywords: "break case chan const continue default defer else fallthrough for func go goto if import interface \
            map package range return select struct switch type var",
        types: "any bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune string uint \
            uint8 uint16 uint32 uint64 uintptr",
        constants: "true false nil iota",
        ..BRACES
    },
    Language {
        name: "Rust",
        shape: Shape::Named,
        arrow: "=>",
        extensions: "rs",
        block_comment: Some(&NESTED),
        quotes: &[block("\""), quote("'")],
        prefixes: "r b br c cr",
        keywords: "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod \
            move mut pub ref return self static struct super trait type unsafe use where while yield",
        types: "bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize Self",
        constants: "true false",
        lifetimes: true,
        hashed_strings: true,
        ..BRACES
    },
    Language {
        name: "Sigil",
        glyphs: true,
        shape: Shape::Named,
        arrow: "=>",
        extensions: "sg sigil",
        line_comments: &["//", "~~"],
        quotes: &[block("\"\"\""), with(block("\""), Interpolation::PrefixedBraces), quote("'")],
        prefixes: "r b f σ ρ",
        // The language's own words and marks, then the Rust spellings its compiler still reads, then the stages of a
        // pipe. Words that only mean something in one place, such as `send` and `body`, are mostly names.
        keywords: "rite sigil aspect scroll invoke tome forever each of vary this as type super actor extern macro \
            rune move unsafe static asm atomic await simd volatile naked packed no_grad yield affine linear relevant \
            twin cede mundane sole glimpse tether ward conjure banish mortal sworn knell \
            ≔ Δ ◆ ☉ Σ ᛈ Θ ⊢ ⎇ ⎉ ⌥ ⟳ ∀ ∃ ∈ ∉ ⊲ ⊗ ↻ ⊳ ⤺ ↩ ⌛ ∋ † \
            async break const continue dyn let loop mut ref return self where while \
            τ Τ φ Φ σ ρ Ρ Π λ Λ α ω Ω μ Μ χ Χ ν Ν ξ Ξ",
        types: "bool char str f16 f32 f64 f128 i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize This Self ↯",
        constants: "yea nay true false yay null ∅ ∞ ◯ ⊤ ⊥",
        lifetimes: true,
        hashed_strings: true,
        ..BRACES
    },
    PHP,
    Language { extensions: "php phtml", tagged: true, ..PHP },
    Language {
        name: "Swift",
        shape: Shape::Named,
        extensions: "swift",
        block_comment: Some(&NESTED),
        quotes: &[block("\"\"\""), quote("\"")],
        keywords: "actor as async await break case catch class continue default defer deinit do else enum extension \
            fallthrough fileprivate final for func guard if import in init inout internal is lazy let mutating open \
            operator override private protocol public repeat required rethrows return self static struct subscript \
            super switch throw throws try typealias unowned var weak where while",
        constants: "true false nil",
        annotations: true,
        ..BRACES
    },
    Language {
        name: "GLSL",
        shape: Shape::TypeFirst,
        extensions: "glsl vert frag comp geom tesc tese",
        keywords: "attribute break case const continue default discard do else flat for highp if in inout layout lowp \
            mediump out precision return smooth struct switch uniform varying while",
        types: "bool bvec2 bvec3 bvec4 float int ivec2 ivec3 ivec4 mat2 mat3 mat4 sampler2D samplerCube uint uvec2 \
            uvec3 uvec4 vec2 vec3 vec4 void",
        constants: "true false",
        directives: true,
        ..BRACES
    },
    Language {
        name: "SQL",
        shape: Shape::Create,
        extensions: "sql psql ddl",
        line_comments: &["--"],
        quotes: &[literal("$$"), Quote { doubles: true, ..literal("'") }, Quote { doubles: true, ..literal("\"") }],
        keywords: "add all alter and any as asc begin between by cascade case check column commit constraint create \
            cross declare default delete desc distinct do drop else elsif end except exception execute exists explain \
            fetch for foreign from full function grant group having if ilike in index inner insert intersect into is \
            join key language lateral left like limit loop materialized natural not offset on or order outer over \
            partition perform primary procedure raise recursive references replace return returning returns revoke \
            right rollback row rows select sequence set table temp temporary then to transaction trigger truncate \
            union unique update using values view when where while window with",
        types: "bigint bit blob boolean bytea char character clob date decimal double float int integer interval json \
            jsonb money numeric real serial smallint text time timestamp timestamptz tinyint uuid varchar varchar2",
        constants: "true false null",
        ignores_case: true,
        capital_types: false,
        ..BRACES
    },
    Language {
        name: "Shell",
        shape: Shape::Named,
        spaced_comments: true,
        escapes: true,
        extensions: "sh bash zsh ksh",
        file_names: ".bashrc .bash_profile .profile .zshrc pkgbuild",
        quotes: &[with(block("\""), Interpolation::Dollar), literal("'")],
        keywords: "break case continue do done elif else esac eval exec exit export fi for function if in local \
            readonly return select set shift source then trap unset until while declare typeset",
        constants: "true false",
        ..HASH
    },
    Language {
        name: "Fish",
        shape: Shape::Named,
        spaced_comments: true,
        escapes: true,
        extensions: "fish",
        quotes: &[block("\""), block("'")],
        keywords: "and begin break case continue else end for function if in not or return set switch while",
        constants: "true false",
        ..HASH
    },
    Language {
        name: "Ruby",
        shape: Shape::Named,
        extensions: "rb rake gemspec",
        file_names: "gemfile rakefile",
        quotes: &[block("\""), block("'"), quote("`")],
        keywords: "alias and begin break case class def defined? do else elsif end ensure for if in module next not or \
            redo rescue retry return self super then undef unless until when while yield",
        constants: "true false nil",
        capital_types: true,
        ..HASH
    },
    Language {
        name: "Lua",
        shape: Shape::Named,
        extensions: "lua",
        line_comments: &["--"],
        block_comment: Some(&Comment { open: "--[[", close: "]]", nests: false }),
        quotes: &[Quote { open: "[[", close: "]]", ..literal("[[") }, quote("\""), quote("'")],
        keywords: "and break do else elseif end for function goto if in local not or repeat return then until while",
        constants: "true false nil",
        ..HASH
    },
    Language {
        name: "Nix",
        extensions: "nix",
        block_comment: Some(&SLASH),
        quotes: &[with(literal("''"), Interpolation::DollarBraces), with(block("\""), Interpolation::DollarBraces)],
        keywords: "assert else if in inherit let or rec then with",
        constants: "true false null",
        ..HASH
    },
    Language {
        name: "JSON",
        extensions: "json jsonc json5 webmanifest",
        file_names: ".prettierrc .eslintrc",
        capital_types: false,
        constants: "true false null",
        ..BRACES
    },
    // One value on each line, so it is not laid out like JSON.
    Language {
        name: "JSON Lines",
        extensions: "jsonl ndjson",
        capital_types: false,
        constants: "true false null",
        ..BRACES
    },
    Language {
        name: "TOML",
        extensions: "toml",
        file_names: "cargo.lock uv.lock poetry.lock",
        quotes: &[block("\"\"\""), literal("'''"), quote("\""), Quote { escape: None, ..quote("'") }],
        constants: "true false inf nan",
        name_marks: "-",
        ..HASH
    },
    Language {
        name: "INI",
        spaced_comments: true,
        extensions: "ini cfg conf properties desktop service editorconfig",
        file_names: ".gitconfig .editorconfig .npmrc",
        line_comments: &["#", ";", "!"],
        quotes: &[],
        name_marks: "-",
        ..HASH
    },
    Language {
        name: "Dockerfile",
        extensions: "dockerfile containerfile",
        file_names: "dockerfile containerfile",
        keywords: "add arg as cmd copy entrypoint env expose from healthcheck label onbuild run shell stopsignal user \
            volume workdir",
        ignores_case: true,
        ..HASH
    },
    Language {
        name: "Makefile",
        extensions: "mk mak",
        file_names: "makefile gnumakefile justfile",
        keywords: "define else endef endif export ifdef ifeq ifndef ifneq include override unexport",
        ..HASH
    },
    Language {
        name: "CMake",
        extensions: "cmake",
        file_names: "cmakelists.txt",
        quotes: &[with(block("\""), Interpolation::DollarBraces)],
        keywords: "break continue else elseif endforeach endfunction endif endmacro endwhile foreach function if macro \
            return while",
        constants: "ON OFF TRUE FALSE",
        ..HASH
    },
    Language {
        name: "Meson",
        file_names: "meson.build meson_options.txt meson.options",
        quotes: &[literal("'''"), quote("'")],
        keywords: "and break continue elif else endforeach endif foreach if in not or",
        constants: "true false",
        ..HASH
    },
    Language { name: "HTML", extensions: "html htm xhtml vue svelte", embeds: true, ..MARKUP },
    Language {
        name: "XML",
        extensions: "xml svg xsd xsl xslt wsdl plist pom csproj props targets resx xaml ui qrc jrxml kml rss iml",
        ..MARKUP
    },
    STYLE,
    Language { name: "SCSS", extensions: "scss less", line_comments: &["//"], ..STYLE },
    Language {
        name: "YAML",
        grammar: Grammar::Yaml,
        extensions: "yaml yml",
        file_names: ".clang-format .clang-tidy pnpm-lock.yaml",
        line_comments: &["#"],
        spaced_comments: true,
        quotes: &[block("\""), Quote { doubles: true, ..literal("'") }],
        constants: "true false null yes no on off ~",
        ignores_case: true,
        ..BASE
    },
    Language {
        name: "Markdown",
        grammar: Grammar::Markdown,
        extensions: "md markdown mdx mdc",
        file_names: "",
        block_comment: Some(&TAGS),
        ..BASE
    },
    Language { name: "Diff", grammar: Grammar::Diff, extensions: "diff patch", file_names: "", ..BASE },
];

pub fn all() -> &'static [Language] {
    LANGUAGES
}

/// The language of a file by its name; plain text when nothing matches.
pub fn for_file(name: &str) -> &'static Language {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
    let has = |list: &str, word: &str| list.split_whitespace().any(|w| w == word);
    let extension = name.rsplit_once('.').map(|(_, e)| e);
    let by_name = LANGUAGES.iter().find(|l| has(l.file_names, &name));
    by_name
        .or_else(|| LANGUAGES.iter().find(|l| extension.is_some_and(|e| has(l.extensions, e))))
        .unwrap_or(&LANGUAGES[0])
}

/// The languages of code blocks in Markdown.
pub fn fenced() -> impl Iterator<Item = &'static Language> {
    LANGUAGES.iter().filter(|l| matches!(l.grammar, Grammar::Code | Grammar::Style) && !l.tagged)
}

/// The place in [`fenced`] of the language a code block names, by name or extension.
pub fn for_fence(word: &str) -> Option<usize> {
    let word = word.to_ascii_lowercase();
    let known = match word.as_str() {
        "" => return None,
        "console" | "shell" | "zsh" => "sh",
        "golang" => "go",
        "c++" => "cpp",
        "csharp" => "cs",
        word => word,
    };
    fenced().position(|l| l.name.eq_ignore_ascii_case(known) || l.extensions.split_whitespace().any(|e| e == known))
}
