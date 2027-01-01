use super::*;
use crate::syntax::for_file;
use std::collections::BTreeMap;

/// The name that starts at `at`, with its quotes.
pub(super) fn name_from(text: &str, at: usize) -> Range<usize> {
    let rest = &text[at..];
    let end = match rest.strip_prefix('`') {
        Some(rest) => rest.find('`').map_or(text.len() - at, |end| end + 2),
        None => rest.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '$').unwrap_or(rest.len()),
    };
    at..at + end
}

/// What is found for the names behind `«` in some files, and the places behind `»` that should be.
fn asked(files: &[(&str, &str)]) -> (Vec<TypedAnswer>, Vec<(u32, usize)>) {
    let mut index = TypeIndex::new();
    let (mut asks, mut wanted, mut plain) = (Vec::new(), Vec::new(), Vec::new());
    for (file, (name, marked)) in (0..).zip(files) {
        let mut text = String::new();
        for c in marked.chars() {
            match c {
                '«' => asks.push((file, text.len())),
                '»' => wanted.push((file, text.len())),
                _ => text.push(c),
            }
        }
        assert!(index.give(file, name, for_file(name), &text));
        plain.push(text);
    }
    let own_file = |file: u32, own: u32| if file == NO_FILE { own } else { file };
    let answers = asks.into_iter().map(|(file, at)| {
        let name = files[file as usize].0;
        let code = CodeReader::of(name, for_file(name), &plain[file as usize]).expect("a file");
        let mut answer = index.ask(&code, file, name_from(&plain[file as usize], at));
        answer.places.iter_mut().for_each(|place| place.file = own_file(place.file, file));
        if answer.likely == 0 {
            answer.places.sort_unstable();
        }
        answer
    });
    (answers.collect(), wanted)
}

#[track_caller]
fn known(files: &[(&str, &str)]) {
    let (answers, wanted) = asked(files);
    assert!(!answers.is_empty() && !wanted.is_empty());
    for (at, answer) in answers.iter().enumerate() {
        let found: Vec<_> = answer.places.iter().map(|place| (place.file, place.start)).collect();
        assert_eq!((answer.knowledge, found), (Knowledge::Known, wanted.clone()), "number {at}");
    }
}

#[test]
fn groovy_reads_methods_of_java_as_properties() {
    let ways =
        [("isOK", "OK"), ("isURLSafe", "URLSafe"), ("isXAxis", "XAxis"), ("getURL", "URL"), ("isEmpty", "empty")];
    for (method, property) in ways {
        let declared = format!("package p; public class A {{ public boolean »{method}() {{ return true; }} }}");
        let user = format!("package p; class U {{ def f(A a) {{ a.«{property} }} }}");
        likely(&[("A.java", &declared), ("U.groovy", &user)]);
        judged(&[("A.java", &declared), ("U.groovy", &user)], &[Possible]);
    }
}

#[test]
fn methods_that_are_made_from_a_field_are_told_of() {
    let ways = [
        ("import lombok.Data; @Data ", ALSO_ELSEWHERE),
        ("import lombok.*; ", ALSO_ELSEWHERE),
        ("import lombok.experimental.Accessors; ", ALSO_ELSEWHERE),
        ("import lombok.experimental.*; ", ALSO_ELSEWHERE),
        ("import lombok.NonNull; ", 0),
        ("import lombok.extern.slf4j.Slf4j; ", 0),
        ("import java.util.*; ", 0),
        ("import static lombok.AccessLevel.PRIVATE; ", 0),
        ("@lombok.Data ", ALSO_ELSEWHERE),
        ("@lombok.extern.slf4j.Slf4j ", 0),
        ("@lombok.NonNull ", 0),
        ("", 0),
    ];
    for (imports, wanted) in ways {
        let text = format!("package p; {imports}class A {{ private int size; int count() {{ return 1; }} }}");
        let mut index = TypeIndex::new();
        assert!(index.give(0, "A.java", for_file("A.java"), &text));
        let mut notes = |name: &str| family_of(&mut index, 0, text.find(name).expect("a name"), 100).notes();
        assert_eq!((notes("size"), notes("count")), (wanted, 0), "{imports}");
    }
}

/// The types lead there, but it is not sure.
#[track_caller]
fn likely(files: &[(&str, &str)]) {
    let (answers, wanted) = asked(files);
    assert!(!answers.is_empty() && !wanted.is_empty());
    for (at, answer) in answers.iter().enumerate() {
        let found: Vec<_> = answer.places[..answer.likely].iter().map(|place| (place.file, place.start)).collect();
        assert_eq!((answer.knowledge, found), (Knowledge::Unknown, wanted.clone()), "number {at}");
        let mut places = answer.places.clone();
        places.sort_unstable();
        places.dedup();
        assert_eq!(places.len(), answer.places.len(), "number {at}");
    }
}

#[track_caller]
fn outside(files: &[(&str, &str)]) {
    let (answers, _) = asked(files);
    assert!(!answers.is_empty());
    answers.iter().enumerate().for_each(|(at, a)| assert_eq!(a.knowledge, Knowledge::Outside, "number {at}: {a:?}"));
}

#[track_caller]
fn unknown(files: &[(&str, &str)]) {
    let (answers, _) = asked(files);
    assert!(!answers.is_empty());
    answers.iter().enumerate().for_each(|(at, a)| assert_eq!(a.knowledge, Knowledge::Unknown, "number {at}: {a:?}"));
}

/// One type in each file, named like it.
const SHELF: (&str, &str) = (
    "Shelf.java",
    "package shop; public class Shelf { public int size() { return 1; } int size(int a) { return a; } }",
);

#[test]
fn a_call_goes_to_the_type_before_the_dot() {
    known(&[
        ("a/Shelf.java", "package shop;\npublic class Shelf {\n    public int »size() { return 1; }\n}\n"),
        ("b/Crate.java", "package shop;\npublic class Crate {\n    public int size() { return 2; }\n}\n"),
        (
            "c/Use.java",
            "package shop;\nclass Use {\n    int use(Shelf shelf, Crate crate) { return shelf.«size(); }\n}\n",
        ),
    ]);
}

#[test]
fn a_member_that_is_inherited_is_that_of_the_nearest_type() {
    known(&[
        ("A.java", "class A { int size() { return 1; } int length() { return 2; } }"),
        ("B.java", "class B extends A { int »size() { return 3; } }"),
        ("C.java", "class C extends B { int use() { return size(); } }"),
        ("Use.java", "class Use { int use(C c) { return c.«size(); } }"),
    ]);
    known(&[
        ("Base.java", "interface Base { int »size(); }"),
        ("Next.java", "interface Next extends Base { }"),
        ("Use.java", "class Use { int use(Next next) { return next.«size(); } }"),
    ]);
    // Above it, `super` starts.
    known(&[
        ("A.java", "class A { int »size() { return 1; } }"),
        ("B.java", "class B extends A { int size() { return super.«size(); } }"),
    ]);
}

#[test]
fn overloads_go_by_the_number_of_arguments() {
    known(&[
        (
            "A.java",
            "class A { void put(int a) { } void »put(int a, int b) { } void »put(long a, int b) { } void put() { } }",
        ),
        ("Use.java", "class Use { void use(A a) { a.«put(b(1, 2), 3); } }"),
    ]);
    known(&[
        ("A.java", "class A { void put() { } void »put(int... all) { } }"),
        ("Use.java", "class Use { void use(A a) { a.«put(1, 2, 3); } }"),
    ]);
    // A type above has the one that takes so many.
    known(&[
        ("A.java", "class A { void »put(int a, int b) { } }"),
        ("B.java", "class B extends A { void put(int a) { } }"),
        ("Use.java", "class Use { void use(B b) { b.«put(1, 2); } }"),
    ]);
}

#[test]
fn chains_go_by_what_each_link_gives() {
    let files = [
        (
            "Shop.java",
            "package shop; public class Shop { public static Shop open() { return null; } public Shelf shelf(int i) { return null; } Shelf[] all; }",
        ),
        ("Shelf.java", "package shop; public class Shelf { public Box box; }"),
        ("Box.java", "package shop; public class Box { public int »size() { return 1; } }"),
        ("Other.java", "package shop; public class Other { public int size() { return 1; } }"),
    ];
    let uses = [
        "Shop.open().shelf(1).box.«size()",
        "shop.shelf(2)\n    .box\n    .«size()",
        "shop.all[1].box.«size()",
        "((Shelf) other).box.«size()",
        "new Shop().shelf(1).box.«size()",
        "(shop).shelf(shop.all.length).box.«size()",
    ];
    for code in uses {
        let text = format!("package shop; class Use {{ int use(Shop shop, Object other) {{ return {code}; }} }}");
        known(&[&files[..], &[("Use.java", &text)]].concat());
    }
}

#[test]
fn variables_are_found_from_the_inside_out() {
    known(&[("A.java", "class A { int size; int use(int »size) { return «size; } }")]);
    known(&[("A.java", "class A { int size; int use() { int »size = 1; return «size; } }")]);
    known(&[("A.java", "class A { int »size; int use() { { int size = 1; } return «size + this.«size; } }")]);
    known(&[(
        "A.java",
        "class A { int »size; int other() { int size = 2; return size; } int use() { return «size; } }",
    )]);
    known(&[("A.java", "class A { void use(Object o) { for (String »s : all()) { «s.trim(); } } }")]);
    known(&[("A.java", "class A { void use(Object o) { try { a(); } catch (Error »e) { throw «e; } } }")]);
    known(&[("A.java", "class A { void use(Object o) { if (o instanceof String »s) { «s.trim(); } } }")]);
    known(&[("A.java", "class A { void use() { all().map(»s -> «s.trim()); } }")]);
    known(&[("A.java", "class A { void use() { all().map((a, »s) -> { return «s.trim(); }); } }")]);
    known(&[("A.java", "class A { int »size() { return 1; } void use(int size) { «size(); } }")]);
}

#[test]
fn var_has_the_type_of_its_value() {
    let shelf = ("Shelf.java", "class Shelf { static Shelf make() { return null; } int »size() { return 1; } }");
    for value in ["new Shelf()", "Shelf.make()", "(Shelf) other", "this.shelf"] {
        let text = format!("class Use {{ Shelf shelf; void use(Object other) {{ var a = {value}; a.«size(); }} }}");
        known(&[shelf, ("Use.java", &text)]);
    }
    for value in ["a ? b : c", "list.get(0)", "() -> shelf"] {
        let text = format!("class Use {{ Shelf shelf; void use(Object other) {{ var a = {value}; a.«size(); }} }}");
        unknown(&[SHELF, ("Use.java", &text)]);
    }
}

#[test]
fn a_type_that_is_a_parameter_is_not_known() {
    let t = ("T.java", "class T { int size() { return 1; } }");
    unknown(&[t, ("Use.java", "class Use<T> { int use(T t) { return t.«size(); } }")]);
    unknown(&[t, ("Use.java", "class Use { <T> int use(T t) { return t.«size(); } }")]);
    known(&[
        ("T.java", "class T { int »size() { return 1; } }"),
        ("Use.java", "class Use { <T> int no(T t) { return 1; } int use(T t) { return t.«size(); } }"),
    ]);
}

#[test]
fn types_are_found_as_the_language_does_it() {
    // By an import, though the package has one of that name.
    known(&[
        ("a/Shelf.java", "package a; public class »Shelf { }"),
        ("b/Shelf.java", "package b; public class Shelf { }"),
        ("b/Use.java", "package b; import a.«Shelf; class Use { «Shelf shelf = new «Shelf(); }"),
    ]);
    // The package comes before imports of all types.
    known(&[
        ("a/Shelf.java", "package a; public class Shelf { }"),
        ("b/Shelf.java", "package b; public class »Shelf { }"),
        ("b/Use.java", "package b; import a.*; class Use { «Shelf shelf; }"),
    ]);
    known(&[
        ("a/Shelf.java", "package a; public class »Shelf { }"),
        ("b/Use.java", "package b; import a.*; class Use { «Shelf shelf; a.«Shelf other; }"),
    ]);
    // In the type itself, and in one that it inherits from.
    known(&[
        ("A.java", "class A { static class »Inner { } }"),
        ("Inner.java", "class Inner { }"),
        ("B.java", "class B extends A { «Inner inner; A.«Inner other; }"),
    ]);
    // Two imports of all types that both have it.
    unknown(&[
        ("a/Shelf.java", "package a; public class Shelf { }"),
        ("b/Shelf.java", "package b; public class Shelf { }"),
        ("c/Use.java", "package c; import a.*; import b.*; class Use { «Shelf shelf; }"),
    ]);
    outside(&[
        ("a/Shelf.java", "package a; public class Shelf { }"),
        ("b/Use.java", "package b; import java.util.*; class Use { «Shelf shelf; void use(List s) { s.«size(); } }"),
    ]);
    // The package may have one in a file that is not there.
    unknown(&[
        ("a/Shelf.java", "package a; public class Shelf { }"),
        ("b/Use.java", "package b; import java.util.*; class Use { void use(Shelf s) { s.«size(); } }"),
    ]);
}

#[test]
fn a_constructor_is_what_new_names() {
    known(&[("A.java", "class A { A() { } »A(int a) { } }"), ("Use.java", "class Use { A a = new «A(1); }")]);
    known(&[("A.java", "class »A { }"), ("Use.java", "class Use { A a = new «A(); }")]);
}

#[test]
fn static_names_come_by_their_imports() {
    known(&[
        ("a/Sizes.java", "package a; public class Sizes { public static int »LEAST = 1; public static int LEAST() { return 1; } }"),
        ("b/Use.java", "package b; import static a.Sizes.«LEAST; class Use { int a = «LEAST; }"),
    ][..1].iter().copied().chain([("b/Use.java", "package b; import static a.Sizes.LEAST; class Use { int a = «LEAST; }")]).collect::<Vec<_>>());
    known(&[
        ("a/Sizes.java", "package a; public class Sizes { public static int »least(int a) { return a; } }"),
        ("b/Use.java", "package b; import static a.Sizes.*; class Use { int a = «least(1); }"),
    ]);
    outside(&[("b/Use.java", "package b; import static org.Sizes.least; class Use { int a = «least(1); }")]);
}

#[test]
fn constants_of_an_enum_are_of_its_type() {
    let color = (
        "Color.java",
        "enum Color { »RED(1), BLUE(2) { int size() { return 3; } }; Color(int a) { } int size() { return 1; } }",
    );
    known(&[color, ("Use.java", "class Use { Color a = Color.«RED; }")]);
    known(&[
        ("Color.java", "enum Color { RED, BLUE { int size() { return 3; } }; int »size() { return 1; } }"),
        ("Use.java", "class Use { int a = Color.RED.«size(); }"),
    ]);
    outside(&[color, ("Use.java", "class Use { String a = Color.RED.«name(); Object b = Color.«values(); }")]);
}

#[test]
fn a_class_without_a_name_has_members_of_its_own() {
    known(&[
        ("Task.java", "interface Task { void run(); }"),
        (
            "A.java",
            "class A { int size; Task task = new Task() { int »size; public void run() { «size = 1; this.«size = 2; } }; }",
        ),
    ]);
    known(&[("A.java", "class A { int »size; Object task = new Runnable() { public void run() { «size = 1; } }; }")]);
    // What it inherits from may have the name.
    unknown(&[("A.java", "class A { int size; Object task = new Frame() { public void go() { «size = 1; } }; }")]);
}

#[test]
fn what_is_not_of_the_project_is_said_to_be_so() {
    outside(&[(
        "A.java",
        "import java.util.List; class A { int size; int use(List<A> a, String b) { return a.«size() + b.«length() + \"\".«length(); } }",
    )]);
    // Its superclass is not known, and may have it.
    outside(&[(
        "A.java",
        "import lib.Frame; class A extends Frame { } class B { int use(A a) { return a.«size(); } }",
    )]);
    unknown(&[("A.java", "class A extends Frame { } class B { int use(A a) { return a.«size(); } }")]);
    unknown(&[("A.java", "class A { } class B { int use(A a) { return a.«size(); } }")]);
    outside(&[("A.java", "class A { } class B { int use(A a) { return a.«hashCode(); } }")]);
}

#[test]
fn a_getter_that_is_made_later_leads_to_its_field() {
    known(&[
        ("A.java", "import lombok.Data; @Data class A { private int »size; private boolean full; }"),
        ("Use.java", "class Use { int use(A a) { a.«setSize(1); return a.«getSize(); } }"),
    ]);
    known(&[
        ("P.java", "record P(int »size, int b) { int more() { return «size; } }"),
        ("Use.java", "class Use { int use(P p) { return p.«size(); } }"),
    ]);
}

#[test]
fn annotations_are_types_and_their_values_members() {
    known(&[("Size.java", "@interface »Size { int least(); }"), ("A.java", "class A { @«Size(least = 1) int a; }")]);
    known(&[("Size.java", "@interface Size { int »least(); }"), ("A.java", "class A { @Size(«least = 1) int a; }")]);
}

#[test]
fn a_declaration_is_itself() {
    known(&[
        ("A.java", "class A { int size; void »«put(int a) { } void put(long a) { } }"),
        ("B.java", "class B { void put(int a) { } }"),
    ]);
    known(&[("A.java", "class »«A { }"), ("b/A.java", "package b; class A { }")]);
    known(&[("A.kt", "class A(val »«size: Int)")]);
    // Without a name of its own.
    known(&[("A.kt", "class A { companion »«object { fun make() = 1 }\n val a = A.«Companion }")]);
}

#[test]
fn kotlin_reads_the_getters_of_java() {
    let a = "class A { public int »getSize() { return 1; } public void setSize(int a) { } public boolean isFull() { return true; } }";
    known(&[("A.java", a), ("Use.kt", "class Use { fun use(a: A) = a.«size + a?.«size!! + a.let { a.«size } }")]);
    known(&[
        ("A.java", &a.replace('»', "").replace("setSize", "»setSize")),
        ("Use.kt", "class Use { fun use(a: A) { a.«size = 1 } }"),
    ]);
    known(&[
        ("A.java", &a.replace('»', "").replace("isFull", "»isFull")),
        ("Use.kt", "class Use { fun use(a: A) = a.«isFull }"),
    ]);
    known(&[
        ("A.java", "class A { String »getURLPath() { return null; } }"),
        ("Use.kt", "class Use { fun use(a: A) = a.«urlPath }"),
    ]);
}

#[test]
fn java_calls_the_properties_of_kotlin() {
    known(&[
        ("A.kt", "class A(var »size: Int) { val other = 1 }"),
        ("Use.java", "class Use { int use(A a) { a.«setSize(2); return a.«getSize(); } }"),
    ]);
    known(&[
        ("A.kt", "class A { companion object { fun »make() = A() } }"),
        ("Use.java", "class Use { A a = A.Companion.«make(); }"),
    ]);
    known(&[
        ("Sizes.kt", "@file:JvmName(\"Sizes\")\npackage shop\nfun »least(a: Int) = a\n"),
        ("Use.java", "package shop; class Use { int a = Sizes.«least(1); }"),
    ]);
    known(&[
        ("Sizes.kt", "package shop\nfun »least(a: Int) = a\n"),
        ("Use.java", "package shop; class Use { int a = SizesKt.«least(1); }"),
    ]);
    known(&[
        ("Desk.kt", "object Desk { fun »least(a: Int) = a }"),
        ("Use.java", "class Use { int a = Desk.INSTANCE.«least(1); }"),
    ]);
}

#[test]
fn objects_and_companions_answer_to_the_name_of_their_type() {
    known(&[("Desk.kt", "object Desk { fun »open() = 1 }"), ("Use.kt", "val a = Desk.«open()")]);
    known(&[
        ("A.kt", "class A { fun size() = 1\n companion object { const val »LEAST = 1 } fun use() = «LEAST }"),
        ("Use.kt", "val a = A.«LEAST + A.Companion.«LEAST"),
    ]);
    known(&[
        ("A.kt", "class A { companion object Maker { fun »make(): A = A() } }"),
        ("Use.kt", "val a = A.«make()\nval b = A.Maker.«make()"),
    ]);
    known(&[
        ("A.kt", "class A { fun »size() = 1\n companion object { fun make(): A = A() } }"),
        ("Use.kt", "val a = A.make().«size()"),
    ]);
}

/// Whether a `<` opens a list of types is only looked for in so many words. Behind it nothing is taken for a declaration
/// that may be one more type.
#[test]
fn a_type_in_a_long_list_declares_nothing() {
    let long = "a.".repeat(100);
    let shelf = ("Shelf.java", "class »Shelf { static int size() { return 1; } }");
    let field =
        format!("class A {{ Object a = C.<{long}B, Shelf, String>of(1); int b() {{ return «Shelf.size(); }} }}");
    known(&[shelf, ("A.java", &field)]);
    let local = format!("class A {{ void a() {{ Object a = C.<{long}B, Shelf, String>of(1); «Shelf.size(); }} }}");
    unknown(&[shelf, ("A.java", &local)]);
    // What surely is one more is told, and in brackets there is none.
    known(&[("A.java", "class A { boolean a = 1 < 2, »b = 3 > 2, c; boolean d() { return «b; } }")]);
    known(&[("A.java", "class A { int a = 1 < 2 ? 1 : 2, »b, c; int d() { return «b; } }")]);
}

#[test]
fn values_of_kotlin_have_the_type_of_what_makes_them() {
    let a = (
        "A.kt",
        "package shop\nclass A { fun »size() = 1 }\nclass B(val a: A) { fun make(): A = a }\nfun open(): B = B(A())\n",
    );
    for value in ["A()", "B(A()).a", "B(A()).make()", "open().a", "b.a", "x as A", "x as? A ?: return", "b?.a!!"] {
        let text = format!(
            "package shop\nfun use(b: B, x: Any) {{\n    val made = {value}\n    made.«size()\n    made?.«size()\n}}\n"
        );
        known(&[a, ("Use.kt", &text)]);
    }
    let a = ("A.kt", "class A { fun size() = 1 }");
    for value in ["listOf(A())", "if (b) A() else C()", "x", "A() ?: C()", "x.run { A() }"] {
        let text = format!("fun use(b: B, x: Any) {{\n    val made = {value}\n    made.«size()\n}}\n");
        let (answers, _) = asked(&[a, ("Use.kt", &text)]);
        assert_ne!(answers[0].knowledge, Knowledge::Known, "{value}");
    }
}

#[test]
fn extensions_go_by_what_they_extend() {
    let sizes = "package sizes\nimport shop.*\nfun A.»least() = 1\nfun B.least() = 2\nval A.most: Int get() = 1\n";
    let shop = ("shop/A.kt", "package shop\nopen class A\nclass B\nclass C : A()\n");
    known(&[
        shop,
        ("Sizes.kt", sizes),
        ("Use.kt", "import sizes.least\nimport shop.*\nfun use(a: A, c: C) = a.«least() + c.«least()\n"),
    ]);
    known(&[
        shop,
        ("Sizes.kt", &sizes.replace('»', "").replace("most", "»most")),
        ("Use.kt", "import sizes.*\nimport shop.*\nfun use(c: C) = c.«most\n"),
    ]);
    // One of another file may be only for that file.
    let private = "private fun »most() = 1\nfun use() = «most()\n";
    known(&[("Own.kt", private)]);
    unknown(&[("Own.kt", &private.replace(['»', '«'], "")), ("Use.kt", "fun use() = «most()\n")]);
    // Not without its import.
    unknown(&[shop, ("Sizes.kt", &sizes.replace('»', "")), ("Use.kt", "import shop.*\nfun use(a: A) = a.«least()\n")]);
    // A member and an extension take as many arguments: either may be meant.
    known(&[
        ("A.kt", "class A { fun »put(a: Int) = 1 }"),
        ("Use.kt", "fun A.»put(a: String) = 2\nfun use(a: A) = a.«put(b)\n"),
    ]);
}

#[test]
fn labels_of_kotlin_name_types_and_functions() {
    let out = |rest: &str| {
        format!("class Out {{ fun size() = 1\n inner class In {{ fun size() = 2\n fun f(a: Out) {{ {rest} }} }} }}")
    };
    let of_type = |text: String| text.replace("class Out", "class »Out");
    known(&[("A.kt", &of_type(out("this@«Out.size() + super@«Out.hashCode()")))]);
    known(&[("A.kt", &out("this@Out.«size()").replacen("size", "»size", 1))]);
    let each = "fun each(a: () -> Int) = a()\n";
    for label in ["return@«each 1", "this@«each", "break@«each", "a.run { return@«Out }"] {
        unknown(&[("A.kt", &format!("{each}{}", out(label)))]);
    }
}

#[test]
fn names_in_lambdas_may_mean_their_receiver() {
    let a = ("A.kt", "class A { val »size = 1 }\nclass Other { val size = 2 }\n");
    known(&[a, ("Use.kt", "fun use(a: A) { val size = 3\n a.apply { this.«size } }\n")]);
    known(&[a, ("Use.kt", "class Use { val size = 3\n fun use(a: A) { with(a) { «size } } }\n")]);
    known(&[a, ("Use.kt", "class Use { val size = 3\n fun A.use() = «size }\n")]);
    known(&[
        ("A.kt", "class A { val size = 1 }"),
        ("Use.kt", "class Use { val »size = 3\n fun use(a: A) { a.let { «size } } }\n"),
    ]);
    // A function that is not known may be for a lambda with members of its own.
    unknown(&[
        ("A.kt", "class A { val size = 1 }"),
        ("Use.kt", "class Use { val size = 3\n fun use(a: A) { build(a) { «size } } }\n"),
    ]);
}

#[test]
fn what_is_asked_about_a_value_may_change_its_type() {
    let files = ("A.kt", "open class A { fun size() = 1 }\nclass B : A() { fun size(a: Int) = 1 }\n");
    unknown(&[files, ("Use.kt", "fun use(a: A) {\n    if (a is B) {\n        a.«size(1)\n    }\n}\n")]);
    unknown(&[files, ("Use.kt", "fun use(a: A) = when (a) {\n    is B -> a.«size(1)\n    else -> 1\n}\n")]);
}

#[test]
fn locals_of_functions_around_an_object_may_come_first() {
    unknown(&[
        ("Task.kt", "open class Task { val state = 1 }"),
        (
            "Use.kt",
            "fun use(state: String) {\n    val task = object : Task() {\n        fun run() = «state\n    }\n}\n",
        ),
    ]);
    known(&[
        ("Task.kt", "open class Task { val »state = 1 }"),
        (
            "Use.kt",
            "class Use {\n    val state = 2\n    val task = object : Task() {\n        fun run() = «state\n    }\n}\n",
        ),
    ]);
}

#[test]
fn kotlin_finds_what_functions_and_heads_declare() {
    known(&[(
        "A.kt",
        "class A {\n    fun f(id: Long): Int {\n        val »own = api.login(id)\n        return «own.run { 1 }\n    }\n}\n",
    )]);
    known(&[("A.kt", "class A(»size: Int) {\n    val a = «size\n    init { print(«size) }\n}\n")]);
    known(&[("A.kt", "class A(size: Int) {\n    val »size = 2\n    fun a() = «size\n}\n")]);
    known(&[(
        "A.kt",
        "class A {\n    fun use() {\n        fun »own() = 1\n        «own()\n        val (a, b) = c\n    }\n}\n",
    )]);
    known(&[("A.kt", "fun use() {\n    val (a, »b) = c\n    «b.d()\n}\n")]);
    known(&[("A.kt", "fun use() {\n    for (»b in c) { «b.d() }\n}\n")]);
    known(&[("A.kt", "fun use() {\n    a.forEach { »b -> «b.d() }\n    a.map { (_, c) -> c }\n}\n")]);
    known(&[(
        "A.kt",
        "class A {\n    val a = 1\n    val »b: Int get() = a\n    fun use(a: Int) = \"$«b ${«b} $a\"\n}\n",
    )]);
    known(
        &[("A.kt", "class A { fun `»a b`() = 1 }")][..0]
            .iter()
            .copied()
            .chain([("A.kt", "class A { fun »`a b`() = 1\n fun use() = «`a b`() }")])
            .collect::<Vec<_>>(),
    );
    known(&[(
        "A.kt",
        "class A {\n    companion object {\n        private enum class Use { ONE, »TWO }\n        fun g(id: Use) = g(Use.«TWO)\n    }\n}\n",
    )]);
    known(&[("A.kt", "typealias Name = A\nclass A { fun »size() = 1 }\nfun use(a: Name) = a.«size()\n")]);
}

#[test]
fn groovy_reads_properties_and_calls_without_brackets() {
    // A text goes on with members of what it names.
    unknown(&[("A.groovy", "class A { int size\n def f(A a) { def size = 1\n \"$a.«size\" } }")]);
    known(&[("A.groovy", "class A { int size\n def f(A a) { def »size = 1\n \"$«size\" } }")]);
    likely(&[
        ("A.java", "class A { public int »getSize() { return 1; } public void setSize(int a) { } }"),
        (
            "Use.groovy",
            "class Use {\n    def use(A a) {\n        assert a.«size == 1\n        a.«getSize()\n    }\n}\n",
        ),
    ]);
    likely(&[
        ("A.java", "class A { public void »put(int a) { } }"),
        (
            "Use.groovy",
            "class Use {\n    A a = new A()\n    def \"puts one\"() {\n        given:\n        A b = new A()\n        b.«put 1\n        a.«put(2)\n    }\n}\n",
        ),
    ]);
    likely(&[(
        "A.groovy",
        "class A {\n    static final LIMIT = 5\n    static final String »NAME = 'a'\n    String other\n    def use() { «NAME }\n}\n",
    )]);
    likely(&[(
        "A.groovy",
        "class A {\n    int size = 1\n    String »name\n    long other\n    def use() { «name + this.«name }\n}\n",
    )]);
    known(&[("A.groovy", "def »a = 1\nprintln «a\n")]);
    known(&[("A.groovy", "class A { def use(b) { b.each { »c -> «c.d() } } }")]);
    // What `def` holds may be anything.
    unknown(&[
        ("A.java", "class A { public void put(int a) { } }"),
        ("Use.groovy", "class Use {\n    def use(a) { a.«put(1) }\n}\n"),
    ]);
}

#[test]
fn types_that_go_in_circles_end() {
    let files = [
        ("A.java", "class A extends B { int a() { return 1; } }"),
        ("B.java", "class B extends C { }"),
        ("C.java", "class C extends A { }"),
    ];
    unknown(&[&files[..], &[("Use.java", "class Use { int use(A a) { return a.«size(); } }")]].concat());
    known(&[
        ("A.java", "class A extends B { int »a() { return 1; } }"),
        ("B.java", "class B extends A { }"),
        ("Use.java", "class Use { int use(B a) { return a.«a(); } }"),
    ]);
    unknown(&[("A.kt", "typealias A = B\ntypealias B = A\nfun use(a: A) = a.«size()\n")]);
    // Through what a type inherits its types from.
    unknown(&[
        ("A.java", "class A extends B.A { }"),
        ("B.java", "class B extends A { }"),
        ("Use.java", "class Use { int use(A a, B b) { return a.«size() + b.«size(); } }"),
    ]);
    // One after another without a circle, more than there is room for.
    let far = |count: usize| {
        let types: String = (0..count).map(|n| format!("class A{n} extends A{}.I {{ }}\n", n + 1)).collect();
        let last = format!("class A{count} {{ static class I extends A{count} {{ int »size() {{ return 1; }} }} }}");
        (types + &last, "class Use { int use(A0 a) { return a.«size(); } }")
    };
    let (types, user) = far(4);
    known(&[("A.java", &types), ("Use.java", user)]);
    let (types, user) = far(50_000);
    unknown(&[("A.java", &types.replace('»', "")), ("Use.java", user)]);
}

/// Also when its code is broken.
#[test]
fn what_uses_lombok_goes_by_the_words_of_a_file() {
    let ways = [
        "class A { int size; Object a = new A() { @lombok.Data class B { } }; int b() { @lombok.Data class C { } } }",
        "class A { int size; } } ) import lombok.Data; {",
        "class A { int size; { import lombok.*; } }",
        "class A { int size; } // import lombok.Data;",
        "class A { int size; String a = \"import lombok.Data;\"; }",
        "class A { int size; Object lombok; int b() { lombok.Data a; } }",
    ];
    let has_made = ways.map(|text| {
        let mut index = TypeIndex::new();
        assert!(index.give(0, "A.java", for_file("A.java"), text));
        let is_made = index.files[0].1.has_made();
        let code = CodeReader::of("A.java", for_file("A.java"), text).expect("a file");
        index.lend(&code, 0);
        assert_eq!(index.files[0].1.has_made(), is_made, "{text}");
        is_made
    });
    assert_eq!(has_made, [true, true, true, false, false, false]);
}

#[test]
fn what_is_not_known_has_the_places_of_its_own_file() {
    let (answers, wanted) = asked(&[
        ("A.java", "class A { int size() { return 1; } }"),
        ("Use.java", "class Use { int »size() { return 1; } int use(Object a) { return a.b().«size(); } }"),
    ]);
    assert_eq!(answers[0].knowledge, Knowledge::Unknown);
    assert_eq!(answers[0].places.iter().map(|p| (p.file, p.start)).collect::<Vec<_>>(), wanted);
}

/// The whole of what `named` finds, by names of files and lines.
fn by_name(files: &[(&str, &str)], name: &str, language: &str) -> Vec<(u32, usize)> {
    let mut index = TypeIndex::new();
    (0..).zip(files).for_each(|(at, (file, text))| assert!(index.give(at, file, for_file(file), text)));
    let (mut places, mut from) = (Vec::new(), Some(0));
    while let Some(file) = from {
        from = index.named(name, for_file(language), NO_FILE, file, 1, &mut places);
    }
    places.into_iter().map(|p| (p.file, p.line)).collect()
}

#[test]
fn by_name_the_other_language_is_known_as_well() {
    let files = [
        ("A.java", "class A {\n int getSize() { return 1; }\n int size;\n}"),
        ("B.kt", "class B {\n val size = 1\n val getSize = 2\n}"),
        ("C.java", "class size {\n}"),
    ];
    assert_eq!(by_name(&files, "size", "Use.kt"), [(0, 2), (0, 1), (1, 1), (2, 0)]);
    assert_eq!(by_name(&files, "getSize", "Use.java"), [(0, 1), (1, 2), (1, 1)]);
    assert_eq!(by_name(&files, "nothing", "Use.java"), []);
    // Only what goes by that name.
    let files = [
        ("A.kt", "class A {\n private val size = 1\n fun size() = 1\n}\nclass size"),
        ("B.java", "class B {\n int size;\n int getSize() { return 1; }\n}"),
        ("C.java", "import lombok.Data;\n@Data class C {\n int size;\n static int isSize;\n}"),
    ];
    assert_eq!(by_name(&files, "getSize", "Use.java"), [(1, 2), (2, 2)]);
    assert_eq!(by_name(&files, "setSize", "Use.java"), [(2, 2)]);
    assert_eq!(by_name(&files, "size", "Use.java"), [(0, 1), (0, 2), (0, 4), (1, 1), (2, 2)]);
}

/// By a name, a declaration is found where its uses are looked for by that name, and nowhere else.
#[test]
fn by_name_is_found_what_has_its_uses_by_that_name() {
    #[rustfmt::skip]
    let names = [
        "size", "Size", "URL", "url", "uRL", "urlPath", "URLPath", "open", "isOpen", "isopen", "isURL", "x", "X", "xAxis",
        "XAxis", "get", "set", "is", "issue", "settle", "getter", "état", "État", "getÉtat", "isÉtat", "getSize", "getsize",
        "setSize", "isSize", "getURL", "getUrl", "setURLPath", "getX", "setXAxis", "isX", "getIsOpen", "setOpen",
        "setIsOpen", "getOpen", "getGetSize",
    ];
    #[rustfmt::skip]
    let shapes = [
        ("A.java", "class A { NAME; }", ["int", "static int"]),
        ("A.java", "@lombok.Data class A { NAME; }", ["int", "static int"]),
        ("A.java", "class A { NAME() { return 1; } }", ["int", "private int"]),
        ("A.java", "class A { NAME(int a) { } }", ["void", "static void"]),
        ("A.kt", "open class A { NAME = 1 }", ["var", "private val"]),
        ("A.kt", "open class A { NAME = 1 }", ["override val", "const val"]),
        ("A.kt", "open class A { NAME() = 1 }", ["fun", "override fun"]),
        ("A.kt", "NAME(a: Int) = 1", ["fun", "fun String."]),
        ("A.kt", "NAME", ["class", "object"]),
        ("A.groovy", "class A { NAME }", ["def", "private int"]),
        ("A.groovy", "class A { NAME() { 1 } }", ["def", "static def"]),
        ("A.groovy", "class A { NAME(a) { } }", ["def", "private def"]),
    ];
    let mut index = TypeIndex::new();
    let mut declared = Vec::new();
    for (file, shape, before) in shapes {
        for before in before {
            for name in names {
                // A word of the language itself.
                if (file, name) == ("A.kt", "is") {
                    continue;
                }
                let blank = if before.ends_with('.') { "" } else { " " };
                let text = shape.replace("NAME", &format!("{before}{blank}{name}"));
                let number = declared.len() as u32;
                assert!(index.give(number, file, for_file(file), &text));
                declared.push((text.rfind(name).unwrap(), text));
            }
        }
    }
    let families: Vec<_> =
        (0..).zip(&declared).map(|(file, own)| family_of(&mut index, file, own.0, usize::MAX)).collect();
    let mut asked = std::collections::BTreeSet::new();
    let languages = ["A.java", "A.kt", "A.groovy"].map(for_file);
    let by_language = languages.map(|language| families.iter().map(|own| own.names(language)).collect::<Vec<_>>());
    by_language.iter().flatten().flatten().for_each(|name| _ = asked.insert(read::bare(name).to_owned()));
    assert!(asked.len() > 2 * names.len());
    for (language, by_file) in languages.iter().zip(&by_language) {
        for name in &asked {
            let mut places = Vec::new();
            index.named(name, language, NO_FILE, 0, usize::MAX, &mut places);
            let found: Vec<_> = places.iter().map(|place| (place.file as usize, place.start)).collect();
            let is_so = |at: &usize| by_file[*at].contains(name);
            let wanted: Vec<_> = (0..declared.len()).filter(is_so).map(|at| (at, declared[at].0)).collect();
            let what = found.iter().chain(&wanted).find(|own| found.contains(own) != wanted.contains(own));
            assert_eq!(what.map(|own| &declared[own.0].1), None, "{name} in {}", language.name);
            assert_eq!(found.len(), wanted.len(), "{name}");
        }
    }
}

fn family_of(index: &mut TypeIndex, file: u32, start: usize, amount: usize) -> Family {
    let mut reader = FamilyReader::new(index, file, start).expect("one that is known");
    while !reader.advance(index, amount) {}
    reader.finish()
}

/// What all places of a file are, as many at once as there may be, and whether a file is missing.
fn judged_all(
    index: &mut TypeIndex,
    code: &CodeReader,
    file: u32,
    family: &Family,
    places: &[Range<usize>],
) -> (Vec<Verdict>, bool) {
    let (mut verdicts, mut is_gap, mut kept) = (Vec::new(), false, Kept::default());
    while verdicts.len() < places.len() {
        let left = places[verdicts.len()..].iter().cloned();
        // In parts, so that what is kept goes from one to the next.
        let (some, has_gap) = index.judge(code, file, family, left, &mut 2_000, &mut kept);
        verdicts.extend(some);
        is_gap |= has_gap;
    }
    (verdicts, is_gap)
}

/// What each `«` is to the declaration behind `»`.
#[track_caller]
fn judged(files: &[(&str, &str)], wanted: &[Verdict]) {
    let mut index = TypeIndex::new();
    let (mut asks, mut declared) = (Vec::new(), None);
    for (file, (name, marked)) in (0..).zip(files) {
        let mut text = String::new();
        let mut own = Vec::new();
        for c in marked.chars() {
            match c {
                '«' => own.push(text.len()),
                '»' => declared = Some((file, text.len())),
                _ => text.push(c),
            }
        }
        assert!(index.give(file, name, for_file(name), &text));
        asks.push((file, *name, text, own));
    }
    let (file, start) = declared.expect("a declaration");
    // In the smallest steps, but for very long texts.
    let amount = 1 + asks.iter().map(|ask| ask.2.len()).sum::<usize>() / 1000;
    let family = family_of(&mut index, file, start, amount);
    let mut verdicts = Vec::new();
    for (file, name, text, own) in asks {
        let code = CodeReader::of(name, for_file(name), &text).expect("a file");
        let names: Vec<_> = own.iter().map(|&at| name_from(&text, at)).collect();
        let names_of_it = family.names(for_file(name));
        names.iter().for_each(|n| assert!(names_of_it.iter().any(|known| known == &text[n.clone()]), "{n:?}"));
        let mut done = 0;
        while done < names.len() {
            let (some, _) =
                index.judge(&code, file, &family, names[done..].iter().cloned(), &mut 1, &mut Kept::default());
            assert_eq!(some.len(), 1);
            done += some.len();
            verdicts.extend(some);
        }
    }
    assert_eq!(verdicts, wanted);
}

/// The names by which a host finds the files that may use what is asked about, besides the name itself.
#[test]
fn a_declaration_goes_by_other_names_elsewhere() {
    let others = |files: &[(&str, &str)]| {
        let mut others = asked(files).0.remove(0).others;
        others.sort();
        others
    };
    let kotlin = ("A.kt", "class A { var size = 1 }");
    assert_eq!(others(&[kotlin, ("B.java", "class B { int b(A a) { return a.«getSize(); } }")]), ["setSize", "size"]);
    assert_eq!(others(&[kotlin, ("B.kt", "fun b(a: A) = a.«size")]), ["getSize", "setSize"]);
    let java = ("A.java", "class A { int getSize() { return 1; } }");
    assert_eq!(others(&[java, ("B.kt", "fun b(a: A) = a.«size")]), ["Size", "getSize"]);
    assert_eq!(others(&[java, ("B.java", "class B { int b(A a) { return a.«getSize(); } }")]), ["Size", "size"]);
    let below = "class B : A() { override fun getSize() = 2 }\nfun b(a: B) = a.«size";
    assert_eq!(others(&[java, ("B.kt", below)]), ["Size", "getSize"]);
    // It is not sure where it leads to, but a host may ask about that.
    assert_eq!(others(&[java, ("B.groovy", "def b(A a) { a.«size }")]), ["Size", "getSize"]);
    let below = "class A : B { override fun getSize() = 1\n fun getArea() = 2 }";
    let mut index = TypeIndex::new();
    assert!(index.give(0, "A.kt", for_file("A.kt"), below));
    let mut names = |own: &str, file: &str| {
        family_of(&mut index, 0, below.find(own).expect("a name"), 100).names(for_file(file)).join(" ")
    };
    assert_eq!(names("getSize", "B.kt"), "getSize size Size `getSize` `size` `Size`");
    assert_eq!(names("getArea", "B.kt"), "getArea `getArea`");
    assert_eq!((names("getSize", "B.java"), names("getSize", "b.js")), ("getSize".to_owned(), "getSize".to_owned()));
    assert_eq!(names("getArea", "B.groovy"), "getArea area Area");
    let made = "import lombok.Data; @Data class A { int »size; static int most; }";
    let of_lombok = others(&[("A.java", made), ("B.java", "class B { int b(A a) { return a.«getSize(); } }")]);
    assert_eq!(of_lombok, ["isSize", "setSize", "size"]);
    let text = made.replace('»', "");
    let mut index = TypeIndex::new();
    assert!(index.give(0, "A.java", for_file("A.java"), &text));
    let mut names = |own: &str, file: &str| {
        family_of(&mut index, 0, text.find(own).expect("a name"), 100).names(for_file(file)).join(" ")
    };
    assert_eq!(names("size", "B.java"), "size getSize setSize isSize");
    assert_eq!((names("most", "B.java"), names("size", "b.js")), ("most".to_owned(), "size".to_owned()));
    let alias = "import a.A as B\nval b: «B? = null";
    assert_eq!(others(&[("A.java", "package a; public class A { }"), ("B.kt", alias)]), ["A"]);
}

#[test]
fn the_brackets_of_when_declare_only_with_val() {
    known(&[(
        "A.kt",
        "class A(val »size: Int) {\n    fun f() = when (g(size, 1)) {\n        1 -> «size\n        else -> 2\n    }\n}\n",
    )]);
    known(&[(
        "A.kt",
        "class A(val size: Int) {\n    fun f() = when (val »size = g()) {\n        1 -> «size\n        else -> 2\n    }\n}\n",
    )]);
}

use Verdict::{Meant, Other, Possible};

#[test]
fn uses_of_another_type_are_others() {
    judged(
        &[
            ("A.java", "class A { int »size() { return 1; } int use() { return «size(); } }"),
            (
                "B.java",
                "class B { int «size() { return 2; } int use(A a) { return a.«size() + «size() + c().«size(); } }",
            ),
        ],
        &[Meant, Other, Meant, Other, Possible],
    );
}

#[test]
fn a_call_through_a_type_above_or_below_may_reach_a_method() {
    let files = [
        ("Base.java", "interface Base { int «size(); }"),
        ("A.java", "class A implements Base { public int »size() { return 1; } }"),
        ("B.java", "class B extends A { public int «size() { return super.«size(); } }"),
        ("C.java", "class C implements Base { public int «size() { return 3; } }"),
        (
            "Use.java",
            "class Use { int use(Base x, A a, B b, C c) { return x.«size() + a.«size() + b.«size() + c.«size(); } }",
        ),
    ];
    judged(&files, &[Possible, Possible, Meant, Possible, Possible, Meant, Possible, Possible]);
    // A class below may join an interface with the method of a class above.
    judged(
        &[
            ("Base.java", "interface Base { int «size(); }"),
            ("A.java", "class A { public int »size() { return 1; } }"),
            ("B.java", "class B extends A implements Base { }"),
        ],
        &[Possible],
    );
}

#[test]
fn what_cannot_be_declared_anew_means_itself_only() {
    judged(
        &[
            ("A.java", "class A { static int »size() { return 1; } }"),
            (
                "B.java",
                "class B extends A { static int «size() { return 2; } int use() { return A.«size() + B.«size(); } }",
            ),
        ],
        &[Other, Meant, Other],
    );
    judged(
        &[
            ("A.java", "class A { int »size; int size() { return «size; } }"),
            ("B.java", "class B extends A { int use() { return «size + «size() + this.«size; } }"),
        ],
        &[Meant, Meant, Other, Meant],
    );
}

#[test]
fn a_method_with_other_parameters_is_another() {
    judged(
        &[
            ("A.java", "class A { void »put(int a) { } void «put(int a, int b) { } }"),
            ("B.java", "class B extends A { void «put(int a, int b) { } void use() { «put(1); «put(1, 2); } }"),
        ],
        &[Other, Other, Meant, Other],
    );
    // Java writes a type in one way, and in Kotlin only the number of parameters tells them apart.
    judged(
        &[
            ("A.java", "class A { void put(int a) { } }"),
            ("B.java", "class B extends A { void »put(String a) { } }"),
            ("C.java", "class C extends B { void «put(int a) { } void «put(String a) { } }"),
        ],
        &[Other, Possible],
    );
    judged(
        &[
            ("A.kt", "open class A { open fun »put(a: Int) = 1 }"),
            ("B.kt", "class B : A() { fun «put(a: Int, b: Int) = 1; override fun «put(a: Int) = 1 }"),
        ],
        &[Other, Possible],
    );
    // One of two.
    judged(&[("A.java", "class A { void »put(int a) { } void put(long a) { } void use() { «put(1); } }")], &[Possible]);
}

#[test]
fn types_are_told_apart_by_their_packages() {
    judged(
        &[
            ("a/Shelf.java", "package p.a; public class »Shelf { }"),
            ("b/Shelf.java", "package p.b; public class «Shelf { «Shelf next; }"),
            ("c/Use.java", "package p.c; import p.a.«Shelf; class Use { «Shelf a; p.b.«Shelf c; }"),
        ],
        &[Other, Other, Meant, Meant, Other],
    );
}

#[test]
fn a_property_and_its_getter_are_the_same() {
    judged(
        &[
            ("A.java", "class A { public int »getSize() { return 1; } }"),
            ("B.kt", "class B(val size: Int) { fun use(a: A, b: B) = a.«size + b.«size + a.«getSize() }"),
        ],
        &[Meant, Other, Meant],
    );
    judged(
        &[
            ("A.kt", "class A(val »size: Int)"),
            (
                "B.java",
                "class B { int «getSize() { return 1; } int use(A a, B b) { return a.«getSize() + b.«getSize(); } }",
            ),
        ],
        &[Other, Meant, Other],
    );
}

#[test]
fn a_type_from_outside_above_leaves_uses_open() {
    judged(
        &[
            ("A.java", "class A implements Runnable { public void »run() { } }"),
            ("Use.java", "class Use { void use(Runnable r, A a, String s) { r.«run(); a.«run(); } }"),
        ],
        &[Possible, Meant],
    );
    judged(
        &[
            ("A.java", "class A { public void »run() { } }"),
            ("Use.java", "class Use { void use(Runnable r) { r.«run(); } }"),
        ],
        &[Other],
    );
}

pub(super) fn numbers(seed: u64) -> impl FnMut(usize) -> usize {
    let mut state = seed;
    move |below| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % below
    }
}

/// A small made-up file; what is in it goes by the numbers.
pub(super) fn made(random: &mut impl FnMut(usize) -> usize) -> (String, String) {
    let (own, package) = (random(12), random(3));
    let (base, other) = (random(12), random(12));
    match random(3) {
        0 => {
            let made = if random(2) == 0 { "@lombok.Getter " } else { "" };
            let text = format!(
                "package p{package};\nimport p{}.T{other};\npublic class T{own} extends T{base} {{\n  {made}T{other} f{};\n  public T{base} m{}(int a) {{ return new T{other}(a) {{ int g; }}; }}\n  enum E {{ A, B }}\n}}\n",
                random(3),
                random(9),
                random(9)
            );
            (format!("T{own}.java"), text)
        }
        1 => {
            let text = format!(
                "package p{package}\nimport p{}.*\nclass T{own}(val f{}: T{other}) : T{base}() {{\n  fun m{}() = T{other}()\n  companion object {{ val c = 1 }}\n}}\nfun T{other}.x{}() = 1\ntypealias N{own} = T{base}\n",
                random(3),
                random(9),
                random(9),
                random(9)
            );
            (format!("T{own}.kt"), text)
        }
        _ => (
            format!("T{own}.groovy"),
            format!("package p{package}\nclass T{own} {{\n  def m{}(a) {{ a }}\n  T{base} f\n}}\n", random(9)),
        ),
    }
}

/// All that an index knows, without the numbers of its names.
pub(super) fn told(index: &mut TypeIndex) -> Vec<String> {
    index.sizes();
    let text = |name| index.names.text(name);
    let mut all = Vec::new();
    for (file, r) in &index.files {
        let marks = (r.tongue(), r.has_made(), r.stamp());
        all.push(format!("{file} {} {marks:?} {}", text(r.package()), r.hash()));
        for i in r.imports() {
            all.push(format!("{} {} {} {}", text(i.path), text(i.name), text(i.alias), i.is_static));
        }
        for at in 0..r.type_count() {
            let t = r.type_at(at);
            all.push(format!("{} {:?} {} {} {} {}", text(t.name), t.kind, t.start, t.line, t.outer, t.is_local));
            all.extend(r.supers(at).map(|(name, is_interface)| format!("{} {is_interface}", text(name))));
            for m in r.members_of(at) {
                let m = r.member(m);
                let (name, written, receiver) = (text(m.name), text(m.written.name), m.receiver.map(text));
                let marks = (
                    m.kind,
                    m.start,
                    m.line,
                    m.params,
                    m.signature,
                    m.is_protected,
                    m.is_public,
                    m.is_static,
                    m.is_field,
                );
                all.push(format!("{name} {marks:?} {written} {receiver:?}"));
            }
        }
    }
    for (slot, (file, record)) in (0..).zip(&index.files) {
        assert_eq!(index.slot_of(*file), Some(slot));
        for t in record.types().filter(|t| t.outer == 0 && t.kind != TypeKind::File && !t.is_local) {
            assert!(index.tops.declares(record.package(), t.name, slot));
            assert!(index.tops.files_with(record.package(), t.name).any(|own| own == slot));
        }
    }
    all[..].sort();
    all.push(format!("{} tops", index.tops.len()));
    all
}

#[test]
fn after_any_changes_the_index_is_as_a_new_one() {
    let mut random = numbers(11);
    let mut index = TypeIndex::new();
    let mut files: BTreeMap<u32, (String, String)> = BTreeMap::new();
    for round in 0..600 {
        let file = random(20) as u32;
        if random(4) == 0 {
            index.forget(file);
            files.remove(&file);
        } else {
            let (name, text) = made(&mut random);
            assert!(index.give(file, &name, for_file(&name), &text));
            files.insert(file, (name, text));
        }
        // Asking leaves nothing behind.
        if let Some((&file, (name, text))) = files.iter().nth(random(20)) {
            let code = CodeReader::of(name, for_file(name), text).expect("a file");
            let at = text.find("T").expect("a type");
            index.ask(&code, if random(2) == 0 { file } else { NO_FILE }, name_from(text, at));
        }
        if round % 20 == 0 {
            let mut new = TypeIndex::new();
            files.iter().for_each(|(&file, (name, text))| assert!(new.give(file, name, for_file(name), text)));
            assert_eq!(told(&mut index), told(&mut new), "round {round}");
            assert_eq!((index.len(), index.sizes().names), (files.len(), new.sizes().names), "round {round}");
        }
    }
    files.keys().for_each(|&file| index.forget(file));
    assert_eq!((index.len(), index.sizes().names, index.tops.len()), (0, 0, 0));
}

#[test]
fn a_file_that_cannot_be_read_is_forgotten() {
    let mut index = TypeIndex::new();
    assert!(index.give(1, "A.java", for_file("A.java"), "class A { }"));
    assert!(!index.give(1, "A.py", for_file("A.py"), "class A: pass"));
    assert_eq!((index.len(), index.sizes().names), (0, 0));
    assert!(index.give(1, "A.java", for_file("A.java"), "class A { }"));
    index.clear();
    assert!(index.is_empty());
}

/// A file of `tests/forms.txt`: its name, its text, and the marks in it: where a name starts, whether it is declared
/// there, and what is said of it.
struct Form<'t> {
    name: &'t str,
    text: String,
    marks: Vec<(usize, bool, &'t str)>,
}

fn forms() -> Vec<(&'static str, Vec<Form<'static>>)> {
    let all = include_str!("tests/forms.txt").strip_prefix("## ").expect("a title").split("\n## ");
    let form = |file: &'static str| {
        let (name, text) = file.split_once('\n').expect("a text");
        let mut marks = Vec::new();
        for (at, _) in text.match_indices("/*") {
            let (mark, rest) = text[at + 2..].split_once("*/").expect("an end");
            let is_mark = |mark: &str| {
                !mark.is_empty() && mark.bytes().all(|b| b.is_ascii_alphanumeric() || b"|?=-~^".contains(&b))
            };
            // The mark of an annotation is no part of its name.
            let rest = rest.strip_prefix('@').unwrap_or(rest);
            if is_mark(mark) && rest.starts_with(|c: char| c.is_alphabetic()) {
                let own = mark.trim_start_matches('=');
                marks.push((text.len() - rest.len(), own != mark, own));
            }
        }
        Form { name, text: text.to_owned(), marks }
    };
    let files = |all: &'static str| {
        let (title, files) = all.split_once("\n# ").expect("a file");
        (title, files.split("\n# ").map(form).collect())
    };
    all.map(files).collect()
}

/// Where the words of a text are that stand in no comment.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let is_part = |c: char| c.is_alphanumeric() || c == '_';
        let end = match text[at..].strip_prefix("/*") {
            Some(rest) => rest.find("*/").map_or(text.len(), |end| at + end + 4),
            None if is_part(c) => at + text[at..].find(|c| !is_part(c)).unwrap_or(text.len() - at),
            None => at + c.len_utf8(),
        };
        if c.is_alphabetic() {
            words.push(at..end);
        }
        at = end;
    }
    words
}

/// `/*=a*/name` declares `a`, and `/*a*/name` means it. It is one of several behind `/*a|b*/`, it cannot be told behind
/// `/*a?*/`, and none that is marked behind `/*-*/`. Behind `/*a~b*/` it is a use of `b` that is not sure as well, and
/// behind `/*a^b*/` surely none.
#[test]
fn every_form_is_told_as_it_is() {
    let mut wrong = Vec::new();
    for (title, files) in forms() {
        let mut index = TypeIndex::new();
        for (at, file) in (0..).zip(&files) {
            assert!(index.give(at, file.name, for_file(file.name), &file.text));
        }
        let all = || (0..).zip(&files).flat_map(|(at, file)| file.marks.iter().map(move |mark| (at, file, *mark)));
        let declared: BTreeMap<_, _> =
            all().filter(|(_, _, mark)| mark.1).map(|(at, _, mark)| (mark.2, (at, mark.0))).collect();
        let codes: Vec<_> = files
            .iter()
            .map(|file| CodeReader::of(file.name, for_file(file.name), &file.text).expect("a file"))
            .collect();
        // Constructors that are meant are uses of their type as well.
        let mut made = Vec::new();
        for (at, file, (start, _, mark)) in all() {
            let mark = mark.split(['~', '^']).next().unwrap_or("");
            let mut answer = index.ask(&codes[at as usize], at, name_from(&file.text, start));
            answer.places.iter_mut().filter(|place| place.file == NO_FILE).for_each(|place| place.file = at);
            let mut found: Vec<_> = answer.places.iter().map(|place| (place.file, place.start)).collect();
            found.sort_unstable();
            assert!(answer.places.iter().all(|place| place.start < place.end), "{title}: {mark} at {start}");
            let mut meant: Vec<_> =
                mark.trim_end_matches('?').split('|').filter_map(|own| declared.get(own).copied()).collect();
            meant.sort_unstable();
            let is_right = match answer.knowledge {
                Knowledge::Known if mark == "-" => !found.iter().any(|place| declared.values().any(|own| own == place)),
                Knowledge::Known => !mark.ends_with('?') && found == meant,
                Knowledge::Unknown => mark.ends_with('?') || mark == "-",
                Knowledge::Outside => mark == "-",
            };
            if !is_right {
                wrong.push(format!("{title}: {mark} at {start} of {} is {:?} {found:?}", file.name, answer.knowledge));
            }
            let is_type_name = file.text[start..].starts_with(char::is_uppercase);
            if is_type_name && answer.places.iter().any(|place| place.kind == SymbolKind::Function) {
                made.push((at, start));
            }
        }
        // What a name leads to is found by that name.
        for (at, (file, code)) in (0..).zip(files.iter().zip(&codes)) {
            for name in words(&file.text) {
                let text = file.text[name.clone()].trim_matches('`');
                let answer = index.ask(code, at, name.clone());
                let count = if answer.knowledge == Knowledge::Known { answer.places.len() } else { answer.likely };
                for place in &answer.places[..count] {
                    let own = if place.file == NO_FILE { at } else { place.file };
                    let Some(mut reader) = FamilyReader::new(&mut index, own, place.start) else { continue };
                    while !reader.advance(&mut index, usize::MAX) {}
                    let family = reader.finish();
                    let is_named = family.names(for_file(file.name)).iter().any(|own| own == text);
                    let verdict =
                        index.judge(code, at, &family, [name.clone()].into_iter(), &mut 1, &mut Kept::default()).0[0];
                    let is_itself = (at, name.start) == (own, place.start);
                    let is_known = answer.knowledge == Knowledge::Known;
                    if is_known && !(is_named || is_itself) || verdict == Other {
                        let own = family.name();
                        wrong.push(format!("{title}: {text} at {name:?} of {} is no use of {own}", file.name));
                    }
                }
            }
        }
        for (&own, &(file, start)) in &declared {
            // What is declared in a function has no uses elsewhere, and the index knows nothing of it.
            let Some(mut reader) = FamilyReader::new(&mut index, file, start) else { continue };
            while !reader.advance(&mut index, usize::MAX) {}
            let family = reader.finish();
            for (at, file, (start, _, mark)) in all() {
                let name = name_from(&file.text, start);
                if !family.names(for_file(file.name)).iter().any(|known| known == &file.text[name.clone()]) {
                    continue;
                }
                let verdict = index
                    .judge(&codes[at as usize], at, &family, [name].into_iter(), &mut 1, &mut Kept::default())
                    .0[0];
                let (mark, rest) = mark.split_at(mark.find(['~', '^']).unwrap_or(mark.len()));
                let is_meant = mark.trim_end_matches('?').split('|').any(|meant| meant == own);
                let is_right = match verdict {
                    _ if rest.strip_prefix('~') == Some(own) => verdict == Possible,
                    _ if rest.strip_prefix('^') == Some(own) => verdict == Other,
                    Meant => is_meant && !mark.ends_with('?') || made.contains(&(at, start)),
                    Possible => true,
                    Other => !is_meant,
                };
                if !is_right {
                    wrong.push(format!("{title}: {mark} at {start} of {} is {verdict:?} for {own}", file.name));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} are wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// A type that inherits from so many that are looked for in so many packages that this ends without an answer.
fn endless(members: &str) -> String {
    let stars: String = (0..4000).map(|n| format!("import s{n}.*; ")).collect();
    let above: Vec<_> = (0..100).map(|n| format!("I{n}")).collect();
    format!("package p; {stars}interface Far extends {} {{ {members} }}", above.join(", "))
}

#[test]
fn what_takes_too_long_is_not_known() {
    let other =
        ("Near.java", "package p; class Near { void «size() {} void f(Near a, lib.Far b) { b.«size(); a.«size(); } }");
    let far = endless("void »size();");
    judged(&[("Far.java", &far), other], &[Possible, Possible, Possible]);
    judged(&[("Far.java", "package p; interface Far { void »size(); }"), other], &[Other, Other, Other]);
    let far = endless("int size(); default int f(Far a) { return a.«size(); }");
    unknown(&[("Far.java", &far)]);
}

#[test]
fn heads_that_stand_in_very_many_others_are_not_known() {
    let user = |count: usize| {
        let (open, close) = ("try (".repeat(count), ")".repeat(count));
        format!("class A {{ int »size; void f(int b) {{ {open}b{close} «size++; }} }}")
    };
    known(&[("A.java", &user(5))]);
    unknown(&[("A.java", &user(5_000).replace('»', ""))]);
}

#[test]
fn a_parameter_of_a_long_function_may_reach_further_than_it() {
    let file = |count: usize| {
        let sum = "1 + ".repeat(count);
        format!("class T {{ fun »size() = 1 }}\nfun <T> a(b: T) = {sum}1\nfun f(c: T) = c.«size()")
    };
    known(&[("A.kt", &file(20))]);
    unknown(&[("A.kt", &file(200).replace('»', ""))]);
}

#[test]
fn a_type_that_very_many_files_declare_is_not_known() {
    let with = |count: usize| {
        let files: Vec<_> =
            (0..count).map(|n| (format!("A{n}.java"), format!("package p; class Pot {{ int a{n}; }}"))).collect();
        let user = "package p; class U { int f(Pot a) { return a.«a0; } }";
        let mut all: Vec<_> = files.iter().map(|file| (&file.0[..], &file.1[..])).collect();
        all.push(("U.java", user));
        asked(&all).0.remove(0).knowledge
    };
    assert_eq!((with(2), with(150)), (Knowledge::Known, Knowledge::Unknown));
}

#[test]
fn uses_reach_through_other_names_of_a_type_above() {
    let base = ("Base.kt", "package q\nopen class Base { open fun »size() = 1 }");
    let below = "open class Own : Root() { override fun «size() = 2 }\nclass Not { fun «size() = 3 }\nfun f(a: Own, b: Not) { a.«size()\n b.«size() }";
    let wanted = [Possible, Other, Possible, Other];
    let import = format!("package p\nimport q.Base as Root\n{below}");
    judged(&[base, ("Own.kt", &import)], &wanted);
    let alias = format!("package p\ntypealias Root = q.Base\n{below}");
    judged(&[base, ("Own.kt", &alias)], &wanted);
}

#[test]
fn what_every_object_has_may_be_meant_by_any_value() {
    judged(
        &[(
            "A.java",
            "class A { public boolean »equals(Object a) { return true; } boolean f(lib.B a) { return a.«equals(1); } }",
        )],
        &[Possible],
    );
}

#[test]
fn constructors_belong_to_their_type_only() {
    let other =
        ("q/Pot.java", "package q; public class «Pot { public «Pot(int a) {} Object f() { return new «Pot(1); } }");
    let uses = ("p/U.java", "package p; class U { «Pot f() { new q.«Pot(1); new «Pot(1, 2); return new «Pot(1); } }");
    judged(
        &[("p/Pot.java", "package p; class »Pot { «Pot(int a) {} }"), other, uses],
        &[Meant, Other, Other, Other, Meant, Other, Meant, Meant],
    );
    // No constructor takes two, so one of them may be meant.
    judged(
        &[("p/Pot.java", "package p; class «Pot { »Pot(int a) {} }"), other, uses],
        &[Other, Other, Other, Other, Other, Other, Possible, Meant],
    );
    judged(
        &[
            ("p/Pot.java", "package p; class «Pot { »Pot(int a) {} }"),
            ("p/U.java", "package p; class U { q.Pot f() { new q.«Pot(1, 2); return null; } }"),
            ("q/Pot.java", "package q; public class Pot { public Pot(int a) {} }"),
        ],
        &[Other, Other],
    );
}

#[test]
fn a_type_above_that_is_one_of_two_leaves_uses_open() {
    let twice =
        [("a/Dup.java", "package a; public interface Dup {}"), ("b/Dup.java", "package b; public interface Dup {}")];
    let imports = "package p; import a.*; import b.*; ";
    let own = format!("{imports}class A implements Dup {{ public void »size() {{}} }}");
    let other = ("B.java", "package p; class B { void «size() {} void f(B a) { a.«size(); } }");
    judged(&[twice[0], twice[1], ("A.java", &own), other], &[Possible, Possible]);
    let own = ("A.java", "package p; class A { void »size() {} }");
    let local = format!(
        "{imports}class B {{ void f() {{ class In implements Dup {{ public void size() {{}} }} new In().«size(); class Un {{ void size() {{}} }} new Un().«size(); }} }}"
    );
    judged(&[twice[0], twice[1], own, ("B.java", &local)], &[Possible, Other]);
}

/// Given or taken from what is typed, a text is known the same, also when its code is broken.
#[test]
fn a_text_gives_the_same_index_whichever_way_it_came() {
    let words: Vec<_> =
        "class interface object enum record fun val constructor set companion Foo bar { { } } ( ) [ ] < > \
                         ; , : . = -> new switch case return try \n \n \" ' \"\"\" ${ // /* */ @lombok.Data import"
            .split(' ')
            .collect();
    let mut random = numbers(3);
    let broken = [
        ("A.kt", "object{interface Foo"),
        ("A.java", "enum B { c o o = class o, l foo = "),
        ("A.java", "class A { int size; Object a = new A() { class B { int b; } }; int b() { class C { } } }"),
        ("A.kt", "class A { val a = object : B { val b = 1 }; fun b() { class C } }"),
    ];
    let mut texts: Vec<_> = broken.iter().map(|file| (file.0, file.1.to_owned())).collect();
    for _ in 0..3_000 {
        let name = ["A.java", "A.kt", "A.groovy"][random(3)];
        let count = 2 + random(14);
        texts.push((name, (0..count).map(|_| words[random(words.len())]).collect::<Vec<_>>().join(" ")));
    }
    for (name, text) in texts {
        let (mut given, mut renewed) = (TypeIndex::new(), TypeIndex::new());
        assert!(given.give(1, name, for_file(name), &text) && renewed.give(1, name, for_file(name), "class Old"));
        let document = Text::new(&text);
        let mut highlighter = Highlighter::new(for_file(name), &document);
        highlighter.advance(&document, usize::MAX);
        let mut code = CodeReader::new(name, &highlighter, &document).expect("a file");
        while !code.advance(&document, &highlighter, usize::MAX) {}
        assert!(renewed.renew(&code, 1), "{text:?}");
        assert_eq!(told(&mut given), told(&mut renewed), "{name} {text:?}");
    }
}

/// The reader of a file and what follows from its name.
fn code(name: &str, text: &str) -> CodeReader {
    CodeReader::of(name, for_file(name), text).expect("a file")
}

fn put(index: &mut TypeIndex, file: u32, text: &str) {
    let mut reader = TypeReader::new("A.java", for_file("A.java"), text).expect("a file");
    while !reader.advance(text, usize::MAX) {}
    index.put(file, reader, [1; 8]);
}

/// Where the declarations of a text have their names, and the marks of these.
fn marks_of(index: &mut TypeIndex, text: &str, names: &[&str]) -> Vec<u32> {
    put(index, 1, text);
    let marks = index.marks(1);
    assert!(marks.is_sorted_by(|a, b| a.0 < b.0) && marks.iter().all(|mark| mark.1 != 0), "{marks:?}");
    let at = |name: &&str| marks.binary_search_by_key(&(text.find(name).expect("a name") as u64), |mark| mark.0);
    let found: Vec<_> = names.iter().map(|name| marks[at(name).expect("a mark")].1).collect();
    for (mark, name) in found.iter().zip(names) {
        assert_eq!(index.marked(1, *mark), text.find(name), "{name}");
    }
    found
}

#[test]
fn a_mark_holds_as_long_as_its_declaration() {
    let mut index = TypeIndex::new();
    let names = ["A", "a;", "f(int"];
    let first = marks_of(&mut index, "class A { int a; void f(int b) {} }", &names);
    assert_eq!(marks_of(&mut index, "class B { int  a ; } class A { int c; int a; void f(int c) {} }", &names), first);
    // Another name, another place, other parameters, another kind.
    for (text, is_there) in [
        ("class A { int b; void f(int b) {} }", [true, false, true]),
        ("class B { int a; void f(int b) {} }", [false; 3]),
        ("class C { class A { int a; void f(int b) {} } }", [false; 3]),
        ("class A { int a; void f(long b) {} void f(int a, int b) {} }", [true, true, false]),
        ("class A { int a() {} int f; }", [true, false, false]),
    ] {
        put(&mut index, 1, text);
        assert_eq!(first.iter().map(|&mark| index.marked(1, mark).is_some()).collect::<Vec<_>>(), is_there, "{text}");
    }
    index.forget(1);
    assert_eq!((index.marked(1, first[0]), index.marks(1)), (None, Vec::new()));
}

#[test]
fn a_mark_of_one_of_several_that_are_the_same_is_for_one_text() {
    let mut index = TypeIndex::new();
    let text = "class A { int a; int  a; int b; }";
    let marks = marks_of(&mut index, text, &["a; int  a", "a; int b", "b;"]);
    assert!(marks[0] != marks[1]);
    let one = marks_of(&mut index, "class A { int a; int b; }", &["a;", "b;"]);
    assert!(one[1] == marks[2] && !marks[..2].contains(&one[0]));
    // They are gone as well where they stand in the same places.
    for text in ["class A { int c; int a; int  a; int b; }", "class A { int a; int  a; int b; int c; }"] {
        put(&mut index, 1, text);
        let are_there: Vec<_> = marks.iter().map(|&mark| index.marked(1, mark).is_some()).collect();
        assert_eq!(are_there, [false, false, true], "{text}");
    }
}

#[test]
fn what_a_function_extends_belongs_to_its_mark() {
    let mut index = TypeIndex::new();
    let mut give = |text: &str, names: &[&str]| -> Vec<u32> {
        assert!(index.give(1, "A.kt", for_file("A.kt"), text));
        let marks = index.marks(1);
        let at = |name: &&str| text.find(name).expect("a name") as u64;
        names.iter().map(|name| marks.iter().find(|mark| mark.0 == at(name)).expect("a mark").1).collect()
    };
    let names = ["size() = 1", "size() = 2", "size() = 3", "wide"];
    let own = "fun Int.size() = 1\nfun size() = 2\nfun <T> T.size() = 3\nval Int.wide get() = 4\n";
    let first = give(own, &names);
    assert!((1..4).all(|at| !first[..at].contains(&first[at])));
    assert_eq!(give(&format!("val a = 1\n{own}val b = 2"), &names), first);
    let other = give("fun String.size() = 1\nval String.wide get() = 4", &[names[0], names[3]]);
    assert!(other.iter().all(|mark| !first.contains(mark)));
}

#[test]
fn a_text_that_is_asked_about_is_not_the_one_that_was_given() {
    let mut index = TypeIndex::new();
    let texts = ["class A { int a; }", "class A { int bb; }"];
    put(&mut index, 1, texts[0]);
    index.ask(&code("A.java", texts[1]), 1, 6..7);
    assert_eq!(texts.map(|text| index.has_other_text(1, text)), [false, true]);
}

#[test]
fn a_file_has_a_limit() {
    let text = |len: usize| format!("class A {{ }}{}", " ".repeat(len - 11));
    let is_read = |len: usize| {
        let text = text(len);
        (
            TypeReader::new("A.java", for_file("A.java"), &text).is_some(),
            CodeReader::of("A.java", for_file("A.java"), &text).is_some(),
        )
    };
    assert_eq!((is_read(MAX_TYPED_FILE - 1), is_read(MAX_TYPED_FILE)), ((true, true), (false, false)));
}

#[test]
fn a_record_may_leave_out_the_parameters_of_its_constructor() {
    let text =
        "package p; public record »R(int size) { public «R { check(size); } static R one() { return new «R(1); } }";
    known(&[("R.java", text)]);
}

/// The second package with a type of this name is not reached, and what was found by then is not taken for all there is
/// when the next use is looked at.
#[test]
fn a_type_that_was_not_looked_for_everywhere_is_not_known() {
    let stars = "import s.t.*;\n".repeat(120_000);
    let near = format!("package p; import a.*;\n{stars}import b.*; public class F {{ public B b; }}");
    let user = "package p; class U { int f(F a) { return a.b.size + a.b.size; } }";
    let first = "package a; public class B { public int size; }";
    let mut index = TypeIndex::new();
    for (file, text) in (0..).zip([first, "package b; public class B { }", &near]) {
        assert!(index.give(file, "A.java", for_file("A.java"), text));
    }
    let mut reader = FamilyReader::new(&mut index, 0, first.find("size").expect("a name")).expect("a field");
    while !reader.advance(&mut index, usize::MAX) {}
    let uses: Vec<_> = user.match_indices("size").map(|(at, name)| at..at + name.len()).collect();
    let code = code("U.java", user);
    assert_eq!(judged_all(&mut index, &code, NO_FILE, &reader.finish(), &uses).0, [Possible, Possible]);
    for name in uses {
        assert_eq!(index.ask(&code, NO_FILE, name).knowledge, Knowledge::Unknown);
    }
}

/// The same for the functions that a file of Kotlin imports with all else.
#[test]
fn a_function_that_was_not_looked_for_everywhere_is_not_known() {
    let stars = "import s.t.*\n".repeat(120_000);
    let user = format!("package p\nimport a.*\n{stars}import b.*\nfun f() = «size(1)");
    unknown(&[
        ("a/B.kt", "package a\nfun size(a: Int) = 1"),
        ("b/B.kt", "package b\nfun size(a: Int) = 1"),
        ("p/U.kt", &user),
    ]);
}

/// The types above one that has very many of them are not looked at to the end, and all that asks for them again knows so.
#[test]
fn a_type_above_that_was_not_looked_for_is_not_known() {
    let mut all = "class T0 { int size() { return 1; } }\n".to_owned();
    let start = all.find("size").expect("one");
    (1..60_000).for_each(|at| all.push_str(&format!("class T{at} extends T{} {{ }}\n", at - 1)));
    let mut index = TypeIndex::new();
    put(&mut index, 0, &all);
    let family = family_of(&mut index, 0, start, 50_000);
    // The last step may be taken at any point on the way to the next type.
    for more in 0..12 {
        let more: String = (0..more).map(|at| format!(", java.util.List{at}")).collect();
        let user = format!(
            "class X extends T59999 implements Runnable{more} {{ int f(X x) {{ return x.size() + x.size(); }} }}"
        );
        put(&mut index, 1, &user);
        let uses: Vec<_> = user.match_indices("size").map(|(at, name)| at..at + name.len()).collect();
        let (verdicts, _) = judged_all(&mut index, &code("A.java", &user), 1, &family, &uses);
        assert_eq!(verdicts, [Possible, Possible], "{more}");
    }
}

#[test]
fn places_of_the_document_that_come_first_are_told_once() {
    let place = |(file, start)| TypedPlace { file, start, end: start + 1, line: 0, kind: SymbolKind::Function };
    let likely = [(NO_FILE, 5), (1, 3), (1, 9), (7, 1)];
    let named = [(NO_FILE, 1), (NO_FILE, 5), (1, 3), (1, 4), (1, 9), (2, 5), (7, 1)];
    let places = likely.iter().chain(&named).copied().map(place).collect();
    let mut answer = TypedAnswer { knowledge: Knowledge::Unknown, places, likely: likely.len(), others: Vec::new() };
    answer.drop_twice();
    let wanted = likely.into_iter().chain([(NO_FILE, 1), (1, 4), (2, 5)]);
    assert_eq!(answer.places, wanted.map(place).collect::<Vec<_>>());
}

/// Each name behind the brackets is asked for through all of them.
#[test]
fn a_name_that_takes_longer_than_a_slice_counts_in_full() {
    let user = format!("class A {{ def a\ndef b() {{ {}{} }} }}", "(".repeat(5_000), ") -> a".repeat(5_000));
    let mut index = TypeIndex::new();
    assert!(index.give(0, "A.groovy", for_file("A.groovy"), &user));
    let family = family_of(&mut index, 0, user.find("a\n").unwrap(), 50_000);
    let code = CodeReader::of("A.groovy", for_file("A.groovy"), &user).expect("a file");
    let uses = || user.match_indices("> a").take(20).map(|(at, _)| at + 2..at + 3);
    let mut steps = |mut amount: usize, from: usize| {
        let (verdicts, _) = index.judge(&code, 0, &family, uses().skip(from), &mut amount, &mut Kept::default());
        (verdicts.len(), amount)
    };
    assert_eq!(steps(1, 0).0, 1);
    let (told, whole) = steps(usize::MAX, 0);
    let parts: usize = (0..20).map(|from| steps(100, from).1).sum();
    // What was found out once is not looked for again in the same slice.
    assert!(told == 20 && whole > 20 * 10_000 && parts.abs_diff(whole) < whole / 100, "{told}: {parts} of {whole}");
}

/// Asks for the uses of what is declared at `start` by each name there is like it: one by one, and then from each place
/// on, forward and backward, as many at once as there may be. Gives what each of them is, in the order of the text.
#[track_caller]
fn alike(name: &str, text: &str, start: usize, others: &[&str]) -> Vec<Verdict> {
    let mut index = TypeIndex::new();
    assert!(index.give(0, name, for_file(name), text));
    (1..).zip(others).for_each(|(file, other)| put(&mut index, file, other));
    let family = family_of(&mut index, 0, start, 50_000);
    let code = CodeReader::of(name, for_file(name), text).expect("a file");
    let own = family.name().to_owned();
    let is_part = |c: char| c.is_alphanumeric() || c == '_';
    let all: Vec<_> = text
        .match_indices(&own)
        .map(|(at, _)| at..at + own.len())
        .filter(|at| !text[..at.start].ends_with(is_part) && !text[at.end..].starts_with(is_part))
        .collect();
    let mut told = |places: &[Range<usize>]| judged_all(&mut index, &code, 0, &family, places);
    let (alone, gaps): (Vec<_>, Vec<_>) = all.iter().map(|at| told(std::slice::from_ref(at))).unzip();
    let alone = alone.concat();
    let back = |from: usize| all[..from].iter().rev().cloned().collect::<Vec<_>>();
    for from in 0..all.len() {
        assert_eq!(told(&all[from..]), (alone[from..].to_vec(), gaps[from..].contains(&true)), "from {from} on");
        let (mut verdicts, has_gap) = told(&back(from + 1));
        verdicts.reverse();
        assert_eq!((verdicts, has_gap), (alone[..=from].to_vec(), gaps[..=from].contains(&true)), "from {from} back");
    }
    alone
}

/// Names that lead to each other, each through the next one, and uses by each of them: how many links it takes until
/// nothing is known does not go by what was asked before.
#[test]
fn what_was_asked_before_changes_no_answer() {
    let numbers = |count: usize| 0..=count;
    let of = |count: usize, one: &dyn Fn(usize) -> String| numbers(count).map(one).collect::<String>();
    let alias = |count: usize| {
        let uses = of(count, &|i| format!("fun f(a: T{i}) = a.size()\n"));
        of(count, &|i| format!("typealias T{i} = T{}\n", i + 1))
            + &format!("class T{} {{ fun size() = 1 }}\n{uses}", count + 1)
    };
    let above = |count: usize| {
        let types = of(count, &|i| format!("class A{i} extends A{}.B implements J {{ }}\n", i + 1));
        let last = format!("class A{} {{ static class B extends A{0} {{ int size() {{ return 1; }} }} }}\n", count + 1);
        let uses = of(count, &|i| format!("void f(A{i} a) {{ a.size(); }}\n"));
        format!("interface J {{ }}\n{last}{types}class Use {{ {uses} }}\n")
    };
    let inside = |count: usize| {
        let (open, close) = ("new T() { int size() { return 1; } T a = ".repeat(count), "; }".repeat(count));
        format!("class T {{ int size() {{ return 0; }} T a = {open}a{close}; int b = a.size() + size(); }}")
    };
    let blocks = |count: usize| {
        let open: String = (0..count).map(|i| format!("with(a{i}) {{ val a{} = b; size()\n", i + 1)).collect();
        format!("class T {{ val b = T(); fun size() = 1 }}\nfun f(a0: T) {{ {open}{} }}", "}".repeat(count))
    };
    let mut told = [[0; 3]; 4];
    for count in (8..24).chain(36..46) {
        let files =
            [("A.kt", alias(count)), ("A.java", above(count)), ("A.java", inside(count)), ("A.kt", blocks(count))];
        for ((name, text), told) in files.iter().zip(&mut told) {
            let verdicts = alike(name, text, text.find("size").expect("a name"), &[]);
            verdicts.iter().for_each(|&verdict| told[verdict as usize] += 1);
        }
    }
    // Some are known in each of them, and some are behind too many others.
    assert!(told[..3].iter().all(|told| told[0] > 0 && told[1] > 0), "{told:?}");
}

/// Types that lead to themselves, in whatever order they are asked for.
#[test]
fn circles_are_the_same_from_wherever_they_are_entered() {
    let circles = [
        (
            "A.java",
            "class A extends B.X { int »size; } class B extends C.Y { static class X { int z; } } \
                    class C extends A { static class Y extends A { } } class D extends B.Z { } \
                    class U { int f(A a, B b, C c, D d, B.X x) { return d.size + a.size + b.size + c.size + x.size; } \
                    int g(C c, B b, A a) { return c.size + b.size + a.size; } }",
        ),
        (
            "A.kt",
            "typealias A = B.C\nclass B : A() { class C : D() { val »size = 1 } }\nopen class D : B.E() { val b = 1 }\n\
                  fun f(a: A, b: B, c: B.C, d: D) = a.size + b.size + c.size + d.size\n\
                  fun g(d: D, c: B.C, b: B, a: A) = d.size + c.size + b.size + a.size\n",
        ),
        (
            "B.kt",
            "open class F { class P { val »size = 1 } }\nclass A { companion object : F() { class Q : P() }\n\
                  fun f(p: P, q: Q) = p.size + q.size\nfun g(q: Q, p: P) = q.size + p.size }\n\
                  fun h(p: A.P, q: A.Q) = q.size + p.size\n",
        ),
        (
            "C.kt",
            "typealias A = B\ntypealias B = C\ntypealias C = A\nclass D : A() { val »size = 1 }\n\
                  fun f(a: A, b: B, c: C, d: D) = a.size + b.size + c.size + d.size + c.size + b.size\n",
        ),
    ];
    for (name, marked) in circles {
        let start = marked.find('»').expect("a declaration");
        alike(name, &marked.replace('»', ""), start, &[]);
    }
}

/// Two files declare `X`: for one of them it is its own, and for all others it may be either.
#[test]
fn a_type_of_two_files_is_the_same_whoever_names_it_first() {
    let text = "package p; class Base { int size; void f(X x, Y y) { x.size++; y.size++; x.size++; } }";
    let others = [
        "package p; class X extends Base { static class In extends Base { } } class Y extends X.In { }",
        "package p; class X { int size; }",
    ];
    let verdicts = alike("A.java", text, text.find("size").expect("a name"), &others);
    assert_eq!(verdicts, [Meant, Possible, Meant, Possible]);
}

/// Two files of a package declare the same types. No other file tells which of them it means, in whatever order they
/// came.
#[test]
fn no_copy_of_a_type_is_taken_for_the_other_one() {
    let base = "class A { int size() { return 1; } B b() { return null; } }";
    let same = format!("{base} class B extends A {{ }}");
    let java = |one: &str, other: &str| [("A.java", one.to_owned()), ("B.java", other.to_owned())];
    let kotlin = |one: &str, other: &str| [("A.kt", one.to_owned()), ("B.kt", other.to_owned())];
    let pairs = [
        java(&same, &same),
        // One of them has what the other one inherits.
        java(&same, &format!("{base} class B extends A {{ int size() {{ return 2; }} }}")),
        java(&same, &base.replace("class A", "class B")),
        // They inherit from different types, or are of different kinds.
        java(&same, &same.replace('A', "C")),
        java(&same, "interface A { int size(); B b(); } class B implements A { }"),
        java(&same, "interface B { int size(); B b(); }"),
        // What they inherit from is in a type that only one of them has.
        java(
            &format!("class C {{ static {base} }} class B extends C.A {{ }}"),
            &format!("class C extends D {{ }} class D {{ static {base} }} class B extends C.A {{ }}"),
        ),
        // Names for others.
        kotlin(
            "open class A { fun size() = 1; fun b(): B = this }\ntypealias B = A",
            "open class C { fun size() = 1; fun b(): B = this }\ntypealias B = C",
        ),
        kotlin(
            "open class A { fun size() = 1; fun b(): B = this }\ntypealias B = A",
            "class B { fun size() = 1; fun b(): B = this }",
        ),
    ];
    // The same for fields.
    let methods = ["int size() { return 1; }", "int size() { return 2; }", "int size();"];
    let fields =
        |text: &str| methods.iter().fold(text.to_owned(), |text, method| text.replace(method, "int size = 1;"));
    let more: Vec<_> = pairs.iter().map(|pair| pair.each_ref().map(|(name, text)| (*name, fields(text)))).collect();
    let calls = pairs.len();
    let pairs: Vec<_> = pairs.into_iter().chain(more).collect();
    for (number, files) in pairs.iter().enumerate() {
        for name in ["U.java", "U.kt", "U.groovy"] {
            let text = match name {
                "U.kt" => "package p\nfun u(a: B) { a.size(); a.b().size() }",
                _ => "package p; class U { void u(B a) { a.size(); a.b().size(); } }",
            };
            let text = if number < calls { text.to_owned() } else { text.replace("size()", "size") };
            let uses: Vec<_> = text.match_indices("size").map(|(at, _)| at..at + 4).collect();
            for order in [[0, 1], [1, 0]] {
                let mut index = TypeIndex::new();
                let given = (1..).zip(order.map(|at| (files[at].0, format!("package p; {}", files[at].1))));
                let given: Vec<_> = given.collect();
                for (file, (name, text)) in &given {
                    assert!(index.give(*file, name, for_file(name), text));
                }
                for (file, (_, declared)) in &given {
                    for (start, _) in declared.match_indices("size") {
                        let family = family_of(&mut index, *file, start, 100);
                        let verdicts = judged_all(&mut index, &code(name, &text), NO_FILE, &family, &uses).0;
                        assert_eq!(verdicts, [Possible, Possible], "{number} {name} {order:?} {file} {start}");
                    }
                }
            }
        }
    }
}

/// The same for what a companion has, for a type in another one, and for a field behind a method that Lombok makes.
#[test]
fn no_copy_of_what_is_in_a_type_is_taken_for_the_other_one() {
    let with = |body: &str| format!("package p\nclass A {{ {body} }}");
    let inner = "package p; class A { static class In { int size; } }";
    let above = "package p; class A extends Up { } class Up { static class In { int size; } }";
    let lombok = "package p; @lombok.Data class A { int size; }";
    let below = "package p; @lombok.Data class A extends Up { int size; }";
    let sets = [
        // Where only one of them has it, there is no other one.
        ("A.kt", with(""), with("companion object { val size = 1 }"), "A.size", Meant),
        (
            "A.kt",
            with("companion object { val size = 1 }"),
            with("companion object { val size = 1 }"),
            "A.size",
            Possible,
        ),
        ("A.java", inner.to_owned(), inner.to_owned(), "i.size", Possible),
        ("A.java", inner.to_owned(), above.to_owned(), "i.size", Possible),
        ("A.java", lombok.to_owned(), lombok.to_owned(), "a.getSize()", Possible),
        ("A.java", lombok.to_owned(), lombok.replace("@lombok.Data ", ""), "a.getSize()", Possible),
        ("A.java", below.to_owned(), below.replace("int size;", ""), "a.getSize()", Possible),
    ];
    for (number, (name, one, other, used, wanted)) in sets.iter().enumerate() {
        let user = format!("package p\nfun u(a: A, i: A.In) {{ {used} }}");
        let at = user.find(used).expect("a use") + 2;
        let uses = at..at + used.trim_end_matches("()").len() - 2;
        for files in [[one, other], [other, one]] {
            let mut index = TypeIndex::new();
            (1..).zip(files).for_each(|(file, text)| assert!(index.give(file, name, for_file(name), text)));
            put(&mut index, 3, "package p; @lombok.Data class Up { int size; }");
            for (file, text) in (1..).zip(files) {
                let Some(start) = text.find("size") else { continue };
                let family = family_of(&mut index, file, start, 100);
                let verdicts =
                    judged_all(&mut index, &code("U.kt", &user), NO_FILE, &family, std::slice::from_ref(&uses)).0;
                assert_eq!(verdicts, [*wanted], "{number} {file}");
            }
        }
    }
}

/// What is known of types that have to do with copies of one does not go by which of them came first.
#[test]
fn which_copy_came_first_changes_nothing() {
    let sets = [
        // `A` declares it anew, whichever `D` it inherits from.
        (
            ["interface A extends D { int size(); }", "interface D { int size(); }", "interface D { }"],
            "class U { void u(A a) { a.size(); } }",
            Meant,
        ),
        // `B` inherits from the `D` of its file, and that from both.
        (
            [
                "interface D extends A { int size = 1; } class B implements D { }",
                "interface A extends D { }",
                "interface D { }",
            ],
            "class U { int u = B.size; }",
            Possible,
        ),
    ];
    for (texts, user, wanted) in sets {
        for order in [[0, 1, 2], [0, 2, 1], [2, 0, 1], [2, 1, 0]] {
            let mut index = TypeIndex::new();
            order.iter().for_each(|&at| put(&mut index, at as u32, &format!("package p; {}", texts[at])));
            let start = "package p; ".len() + texts[0].find("size").expect("a name");
            let family = family_of(&mut index, 0, start, 100);
            let user = format!("package p; {user}");
            let at = user.find("size").expect("a use");
            let verdicts =
                judged_all(&mut index, &code("U.java", &user), NO_FILE, &family, std::slice::from_ref(&(at..at + 4))).0;
            assert_eq!(verdicts, [wanted], "{order:?} {user}");
        }
    }
}

/// What copies of a type inherit alike is known.
#[test]
fn what_is_above_copies_of_a_type_is_known() {
    let mut index = TypeIndex::new();
    let up = "package p; class Up { int size; }";
    put(&mut index, 0, up);
    (1..3).for_each(|file| put(&mut index, file, "package p; class A extends Up { } class B extends A { }"));
    let text = "package p; class U { void u(B b) { b.size++; } }";
    let family = family_of(&mut index, 0, up.find("size").expect("a name"), 100);
    let at = text.find("size").expect("a use");
    assert_eq!(
        judged_all(&mut index, &code("U.java", text), NO_FILE, &family, std::slice::from_ref(&(at..at + 4))).0,
        [Meant]
    );
}

/// In the file of one, a name for another type is that one, and where another file leads to it, it may be either.
#[test]
fn a_name_for_a_type_of_two_files_is_the_same_whoever_names_it_first() {
    let text =
        "package p\nopen class A { val size = 1 }\ntypealias B = A\nfun f(b: B, z: Z) { b.size + z.b.size + b.size }";
    let mut index = TypeIndex::new();
    assert!(index.give(0, "A.kt", for_file("A.kt"), text));
    for (file, other) in
        [(1, "package p\nopen class C { val size = 1 }\ntypealias B = C"), (2, "package p\nclass Z { val b: B = c() }")]
    {
        assert!(index.give(file, "B.kt", for_file("B.kt"), other));
    }
    let family = family_of(&mut index, 0, text.find("size").expect("a name"), 100);
    let uses: Vec<_> = text.match_indices(".size").map(|(at, _)| at + 1..at + 5).collect();
    let code = code("A.kt", text);
    for from in 0..uses.len() {
        let wanted = &[Meant, Possible, Meant][from..];
        assert_eq!(judged_all(&mut index, &code, 0, &family, &uses[from..]).0, wanted, "{from}");
    }
}

/// A question about another file may come between two parts of an answer. The names of both may get other numbers then.
#[test]
fn what_is_kept_is_not_for_another_reading_of_the_file() {
    let mut index = TypeIndex::new();
    let base = "package p; class Base { int size; }";
    put(&mut index, 0, base);
    let family = family_of(&mut index, 0, base.find("size").expect("a name"), 100);
    let text = "package p; class U { void f(P p, Q q, R r) { int b = p.size; b = q.size; b = r.size; b = p.size; } } \
                class P extends Base { } class Q { int size; } class R extends Q { }";
    let uses: Vec<_> = text.match_indices(".size").map(|(at, _)| at + 1..at + 5).collect();
    for (first, more) in (0..=uses.len()).flat_map(|first| (0..16).map(move |more| (first, more))) {
        // Somebody else may have asked about this file again by then.
        let (more, is_back) = (more / 2, more % 2 == 1);
        let of = |name: &str| (0..more).map(|i| format!(" int {name}{i};")).collect::<String>();
        let (own, other) =
            (code("U.java", &format!("{text} class More {{{}}}", of("a"))), code("V.java", "class Base { int size; }"));
        let mut kept = Kept::default();
        let mut told = |index: &mut TypeIndex, uses: &[Range<usize>]| {
            index.judge(&own, NO_FILE, &family, uses.iter().cloned(), &mut usize::MAX.clone(), &mut kept).0
        };
        let mut verdicts = told(&mut index, &uses[..first]);
        index.ask(&other, NO_FILE, 6..10);
        if is_back {
            index.ask(&own, NO_FILE, uses[0].clone());
        }
        verdicts.extend(told(&mut index, &uses[first..]));
        assert_eq!(verdicts, [Meant, Other, Other, Meant], "{first} {more} {is_back}");
    }
}

/// Where a name is given up, what led there is not taken for an answer to the next one.
#[test]
fn what_is_given_up_is_given_up_each_time() {
    let text =
        "package p; class A extends Pot { int size; void f(A a) { int b = a.size; b = a.size; b = this.size; } }";
    let others = vec!["package p; class Pot { }"; 150];
    let verdicts = alike("A.java", text, text.find("size").expect("a name"), &others);
    assert_eq!(verdicts, [Meant, Possible, Possible, Possible]);
}

/// A name that takes nearly as long as one may, next to others: how much is left for it does not go by these.
#[test]
fn what_is_found_in_time_does_not_go_by_what_was_asked_before() {
    let stars = |count: usize| (0..count).map(|n| format!("import s{n}.*; ")).collect::<String>();
    let above = |count: usize| (0..count).map(|n| format!("I{n}")).collect::<Vec<_>>().join(", ");
    let mut told = [0; 3];
    for count in (10..130).step_by(8) {
        let text = format!(
            "package p; {}interface Far extends {} {{ void size(); }} class Near {{ void size() {{}} \
             void f(Near a, Far b) {{ a.size(); b.size(); a.size(); b.size(); b.size(); }} }}",
            stars(1000),
            above(count)
        );
        let verdicts = alike("A.java", &text, text.find("size").expect("a name"), &[]);
        verdicts.iter().for_each(|&verdict| told[verdict as usize] += 1);
    }
    assert!(told[0] > 0 && told[1] > 0, "{told:?}");
}

/// How many steps it takes to tell all uses of the first `size` in a file, each of them by itself.
fn steps_alone(name: &str, text: &str, others: &[&str]) -> Vec<usize> {
    let mut index = TypeIndex::new();
    assert!(index.give(0, name, for_file(name), text));
    (1..).zip(others).for_each(|(file, other)| put(&mut index, file, other));
    let family = family_of(&mut index, 0, text.find("size").expect("a name"), 50_000);
    let code = CodeReader::of(name, for_file(name), text).expect("a file");
    let mut steps = |at: usize| {
        let mut amount = 1;
        index.judge(&code, 0, &family, std::iter::once(at..at + 4), &mut amount, &mut Kept::default());
        amount
    };
    // The first one puts in what the file declares.
    steps(text.find("size").expect("a name"));
    text.match_indices("size").map(|(at, _)| steps(at)).collect()
}

/// Each lambda is asked for what it is called on, and that hangs on all lambdas around it.
#[test]
fn lambdas_in_each_other_are_looked_at_once_for_each_depth() {
    let most = |count: usize| {
        let (open, close) = ("size { a -> ".repeat(count), "}".repeat(count));
        let text = format!("class T {{ fun size(a: T) = 1; val size = {open}a{close} }}");
        steps_alone("A.kt", &text, &[]).into_iter().max().expect("a use")
    };
    let (once, twice) = (most(50), most(100));
    assert!(twice < once * 2, "{once} steps for 50, {twice} for 100");
}

/// A place in too many lambdas is not known, and that says nothing of the place behind it in the same slice.
#[test]
fn a_place_behind_too_many_lambdas_is_known() {
    for (count, wanted) in [(1, Meant), (20, Possible), (40, Possible)] {
        let (open, close) = ("with(b) { ".repeat(count), " }".repeat(count));
        let text = format!(
            "class T {{ val size = 1; val b = T(); fun f(a: T) {{ {open}size{close}\na.size\nwith(a) {{ size }} }} }}"
        );
        let mut index = TypeIndex::new();
        assert!(index.give(0, "A.kt", for_file("A.kt"), &text));
        let starts: Vec<_> = text.match_indices("size").map(|(at, _)| at).collect();
        let family = family_of(&mut index, 0, starts[0], 100);
        let uses = starts[1..].iter().map(|&at| at..at + 4);
        let (mut amount, mut kept) = (usize::MAX, Kept::default());
        let told = index.judge(&code("A.kt", &text), 0, &family, uses, &mut amount, &mut kept);
        assert_eq!(told.0, [wanted, Meant, Meant], "{count}");
    }
}

/// The name of each type above leads to all types around it, and behind too many of them nothing is known.
#[test]
fn types_in_each_other_take_few_steps_however_deep_they_are() {
    let most = |count: usize| {
        let (open, close) = ("new T() { int b = size; T a = ".repeat(count), "; }".repeat(count));
        let text = format!("class T {{ int size; T a = {open}a{close}; }}");
        steps_alone("A.java", &text, &[]).into_iter().max().expect("a use")
    };
    let (few, many) = (most(30), most(120));
    // Nothing is given up.
    assert!(few < WORK / 8 && many < WORK / 2, "{few} steps for 30, {many} for 120");
}

/// What a type around a name inherits from may declare the name; an import of it counts all the same.
#[test]
fn an_import_is_taken_where_a_type_around_it_is_not_known() {
    let text =
        "package p; import q.Box; class A extends A.B.C { int size; class In { int f(Box b) { return b.size; } } }";
    for (import, wanted) in [("import q.Box;", Other), ("import q.*;", Possible)] {
        let text = text.replace("import q.Box;", import);
        let others = ["package q; public class Box { public int size; }"];
        let verdicts = alike("A.java", &text, text.find("size").expect("a name"), &others);
        assert_eq!(verdicts, [Meant, wanted], "{import}");
    }
}

/// The type around `In` may have a `Base` of its own, but most likely has none. No file is missing for that.
#[test]
fn a_type_below_counts_where_the_type_around_it_is_not_known() {
    let text = "package p; class Base { int size() { return 1; } } class A extends A.B.C { \
                class In extends Base { int size() { return 2; } int f(In in) { return in.size(); } } }";
    let mut index = TypeIndex::new();
    put(&mut index, 0, text);
    let starts: Vec<_> = text.match_indices("size").map(|(at, _)| at).collect();
    let family = family_of(&mut index, 0, starts[0], 100);
    let uses: Vec<_> = starts[1..].iter().map(|&at| at..at + 4).collect();
    let told = judged_all(&mut index, &code("A.java", text), 0, &family, &uses);
    assert_eq!(told, (vec![Possible, Possible], false));
}

/// What is given up early leaves its time to others.
#[test]
fn a_name_that_is_given_up_counts_as_what_it_took() {
    let (open, close) = ("try (".repeat(50), ")".repeat(50));
    let text = format!("class A {{ int size; void f(int b) {{ {open}b{close} size++; }} }}");
    let steps = steps_alone("A.java", &text, &[]);
    assert!(steps.iter().all(|&steps| steps < 10_000), "{steps:?}");
}

/// The types of a large file are noted when one of them is asked for, for all questions to come.
#[test]
fn a_question_that_comes_first_takes_no_more_steps() {
    let many: String = (0..5_000).map(|i| format!("class X{i} {{ }} ")).collect();
    let many = format!("package p; class Far {{ static class In {{ }} }} {many}");
    let text = "package p; class A { int size; void f(Far.In a, Far.In b) { a.size++; b.size++; } }";
    let steps = steps_alone("A.java", text, &[&many]);
    assert!(steps[1] > 5_000 && steps[1].abs_diff(steps[2]) < 100, "{steps:?}");
}

/// Each of two names may be told in time, and one that hangs on what both do may not be.
#[test]
fn what_others_found_gives_a_name_no_more_time() {
    let stars: String = (0..1_000).map(|n| format!("import s{n}.*; ")).collect();
    let above = |name: &str, count: usize| (0..count).map(|n| format!("{name}{n}")).collect::<Vec<_>>().join(", ");
    let mut told = [0; 3];
    for count in (10..130).step_by(8) {
        let text = format!(
            "package p; {stars}interface X extends {} {{ void size(); }} interface Y extends {} {{ }} \
             interface Z extends X, Y {{ }} class U {{ void f(X a, Y b, Z c) {{ a.size(); b.size(); c.size(); }} }}",
            above("I", count),
            above("J", count)
        );
        let verdicts = alike("A.java", &text, text.find("size").expect("a name"), &[]);
        verdicts.iter().for_each(|&verdict| told[verdict as usize] += 1);
    }
    assert!(told[0] > 0 && told[1] > 0, "{told:?}");
}

/// Whether a file is missing is said for the places that hang on it, not for others.
#[test]
fn a_missing_file_counts_for_its_own_places() {
    let text = "package p; import q.Gone; class A { int size; void f(A a, Object o, Gone g, Near n) \
                { g.size++; o.b().size++; a.size++; n.size(); n.b().size++; } } class Near extends Gone implements Far \
                { int size() { return 1; } } interface Far extends Farther { } interface Farther { }";
    let mut index = TypeIndex::new();
    put(&mut index, 1, "package q; class Other { }");
    put(&mut index, 0, text);
    let family = family_of(&mut index, 0, text.find("size").expect("a name"), 100);
    let code = code("A.java", text);
    let at = |text_of: &str| text.find(text_of).map(|at| at + text_of.len() - 4..at + text_of.len()).expect("a use");
    let mut told = |uses: &[&str]| {
        let uses: Vec<_> = uses.iter().map(|own| at(own)).collect();
        judged_all(&mut index, &code, 0, &family, &uses)
    };
    assert_eq!(told(&["g.size"]), (vec![Possible], true));
    assert_eq!(told(&["b().size"]), (vec![Possible], false));
    assert_eq!(told(&["a.size", "b().size"]), (vec![Meant, Possible], false));
    // What it inherits from does not matter for this one.
    assert_eq!(told(&["n.size", "o.b().size"]), (vec![Other, Possible], false));
    assert_eq!(told(&["n.size", "n.b().size"]), (vec![Other, Possible], true));
    assert_eq!(told(&["b().size", "a.size", "g.size"]), (vec![Possible, Meant, Possible], true));
}

/// What inherits from a type is not looked for to the end either, and then any other type may have to do with it.
#[test]
fn a_file_with_very_many_types_leaves_uses_open() {
    let many = "class a:b\n".repeat(120_000);
    for (many, wanted) in [("class a:b\n", Other), (&many[..], Possible)] {
        judged(
            &[
                ("A.kt", many),
                ("B.kt", "open class B { open fun »size() = 1 }"),
                ("C.kt", "class C { fun «size() = 1 }"),
            ],
            &[wanted],
        );
    }
}

/// What a rule looks for before or behind a word may not be there: all texts of up to two words, and many longer ones.
#[test]
fn a_few_words_of_any_kind_are_read() {
    let words: Vec<_> = "a A 1 \"a\" \"$a\" \"${ @a @A( ( ) { } [ ] < > , ; : :: . .. ? ?. = -> - ! | & !! ' \n class interface \
                         enum object record fun val var import package new for if while when case catch try return as is \
                         in this super def static void it typealias extends companion by"
        .split(' ')
        .filter(|word| !word.is_empty())
        .collect();
    let all = words.len() + words.len() * words.len();
    let mut state = 7u64;
    let mut random = |below: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % below
    };
    for name in ["A.java", "A.kt", "A.groovy"] {
        let language = for_file(name);
        for number in 0..all + 10_000 {
            let text = match number {
                _ if number < words.len() => words[number].to_owned(),
                _ if number < all => format!("{} {}", words[number / words.len() - 1], words[number % words.len()]),
                _ => {
                    let blank = [" ", "", "\n"][random(3)];
                    (0..3 + random(8)).map(|_| words[random(words.len())]).collect::<Vec<_>>().join(blank)
                }
            };
            let mut index = TypeIndex::new();
            assert!(index.give(0, name, language, &text));
            let code = CodeReader::of(name, language, &text).expect("a file");
            for (start, c) in text.char_indices() {
                index.ask(&code, 0, start..start + c.len_utf8());
            }
        }
    }
}
