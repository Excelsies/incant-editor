//! What the index of types takes on the shapes that are worst for it. What it finds is tested beside its code.

mod support {
    pub mod clock;
}

use incant_core::navigation::{
    CodeReader, FamilyReader, Knowledge, NO_FILE, TypeIndex, TypeReader, TypedAnswer, Verdict,
};
use incant_core::syntax::for_file;
use support::clock;

fn give(index: &mut TypeIndex, file: u32, name: &str, text: &str) {
    assert!(index.give(file, name, for_file(name), text), "{name}");
}

/// What the last `a` in the code of a file means.
fn ask_last(index: &mut TypeIndex, name: &str, code: &CodeReader, text: &str) -> TypedAnswer {
    let at = text.rfind('a').unwrap_or_else(|| panic!("no a in {name}"));
    index.ask(code, NO_FILE, at..at + 1)
}

fn code(name: &str, text: &str) -> CodeReader {
    CodeReader::of(name, for_file(name), text).expect("a file")
}

/// Pieces of code that are bad for one reader or another when they come many times.
const PIECES: &[(&str, &str)] = &[
    ("A.java", "class A{"),
    ("A.java", "class A extends A{"),
    ("A.java", "class A{int a;}"),
    ("A.java", "class A extends B{B a(){return a();}}\n"),
    ("A.java", "void a("),
    ("A.java", "void a(){"),
    ("A.java", "int a,"),
    ("A.java", "int a=a;"),
    ("A.java", "A<"),
    ("A.java", "A<a,"),
    ("A.java", "<A>"),
    ("A.java", "@A("),
    ("A.java", "@A "),
    ("A.java", "a."),
    ("A.java", "a()."),
    ("A.java", "a(a,"),
    ("A.java", "(a)"),
    ("A.java", "(A)"),
    ("A.java", "new A(){"),
    ("A.java", "new A(){int a;}"),
    ("A.java", "{int a;}"),
    ("A.java", "a->"),
    ("A.java", "(a,b)->{"),
    ("A.java", "a instanceof A a&&"),
    ("A.java", "for(A a:a){"),
    ("A.java", "enum A{a,"),
    ("A.java", "enum A{a{int a;},"),
    ("A.java", "import a.*;"),
    ("A.java", "import static a.A.*;"),
    ("A.java", "class A<A>{"),
    ("A.kt", "class A{"),
    ("A.kt", "class A(a:A):A(a){"),
    ("A.kt", "class A{companion object{val a=1}}\n"),
    ("A.kt", "fun a("),
    ("A.kt", "fun a()=a()\n"),
    ("A.kt", "fun A.a(){"),
    ("A.kt", "fun <A> A.a()=a\n"),
    ("A.kt", "a{"),
    ("A.kt", "a.apply{"),
    ("A.kt", "a{a->"),
    ("A.kt", "val a=a\n"),
    ("A.kt", "val a:A="),
    ("A.kt", "val a get()=a\n"),
    ("A.kt", "a?."),
    ("A.kt", "a.a()\n."),
    ("A.kt", "a is A&&"),
    ("A.kt", "a as A\n"),
    ("A.kt", "\"${a"),
    ("A.kt", "object:A(){"),
    ("A.kt", "typealias A=A\n"),
    ("A.kt", "(A)->"),
    ("A.kt", "a!!"),
    ("A.kt", "a["),
    ("A.groovy", "def a="),
    ("A.groovy", "def a=a\n"),
    ("A.groovy", "a{"),
    ("A.groovy", "a{a->"),
    ("A.groovy", "a a\n"),
    ("A.groovy", "class A{def a}\n"),
    ("A.groovy", "A a,"),
    ("A.groovy", "def 'a'(){"),
    ("A.groovy", "[a:"),
];

#[test]
fn reading_a_file_takes_as_long_as_it_is() {
    for (name, piece) in PIECES {
        let what = format!("{name}: {piece:?}");
        clock::grows(&what, 8_000, |n| piece.repeat(n), |text| give(&mut TypeIndex::new(), 1, name, text));
        let ready = |n: usize| {
            let text = piece.repeat(n) + " a";
            let mut index = TypeIndex::new();
            give(&mut index, 1, name, &text);
            (index, code(name, &text), text)
        };
        clock::grows(&format!("the last of {what}"), 8_000, ready, |(index, code, text)| {
            ask_last(index, name, code, text);
        });
    }
}

#[test]
fn a_file_is_read_in_steps_to_the_same_end() {
    for (name, piece) in PIECES {
        let text = piece.repeat(50);
        let (mut whole, mut stepped) = (TypeIndex::new(), TypeIndex::new());
        give(&mut whole, 1, name, &text);
        let mut reader = TypeReader::new(name, for_file(name), &text).expect("a file");
        while !reader.advance(&text, 1) {}
        stepped.put(1, reader, [0; 8]);
        assert_eq!(whole.sizes(), stepped.sizes(), "{piece:?}");
    }
}

/// An index of files that each hold one type, whose text goes by its number.
fn many(n: usize, text: impl Fn(usize) -> String) -> TypeIndex {
    let mut index = TypeIndex::new();
    (0..n).for_each(|i| give(&mut index, i as u32, "A.java", &text(i)));
    index
}

/// Asks what `a` means in a file, and which uses of the member at a place mean it.
fn ask_both(index: &mut TypeIndex, text: &str, declared: (u32, usize)) -> (TypedAnswer, Verdict) {
    let code = code("Use.java", text);
    let answer = ask_last(index, "Use.java", &code, text);
    let mut reader = FamilyReader::new(index, declared.0, declared.1).expect("a declaration");
    while !reader.advance(index, 1000) {}
    let at = text.rfind('a').unwrap();
    let (verdicts, _) = index.judge(&code, NO_FILE, &reader.finish(), std::iter::once(at..at + 1), &mut 1);
    (answer, verdicts[0])
}

#[test]
fn questions_to_large_projects_do_not_take_long() {
    let first = "class T0{void a(){}}";
    let a = first.find("a()").unwrap();
    type Shape = (&'static str, fn(usize) -> String, &'static str);
    let shapes: &[Shape] = &[
        (
            "types one above the other",
            |i| format!("class T{i} extends T{}{{}}", i.max(1) - 1),
            "class U{void u(T0 t){t.a();}}",
        ),
        (
            "types that each inherit from one that is missing",
            |i| format!("class T{i} extends T{} implements Gone{i}{{}}", i.max(1) - 1),
            "class U{void u(T0 t){t.a();}}",
        ),
        ("types below one", |i| format!("class T{i} extends T0{{void a(){{}}}}"), "class U{void u(T0 t){t.a();}}"),
        ("a circle of types", |i| format!("class T{i} extends T{}{{}}", i + 1), "class U{void u(T0 t){t.a();}}"),
        ("one type in many files", |_| "class T0{void a(){} void b(){}}".to_owned(), "class U{void u(T0 t){t.a();}}"),
        ("a name in many types", |i| format!("class T{i}{{void a(){{}}}}"), "class U{void u(T0 t){t.a();}}"),
        (
            "many interfaces",
            |i| format!("interface T{i} extends T{},T{}{{}}", i / 2, i / 3),
            "class U{void u(T9 t){t.a();}}",
        ),
    ];
    for (what, text, asked) in shapes {
        let ready = |n: usize| {
            let mut index = many(n, |i| if i == 0 { first.to_owned() } else { text(i) });
            let last = format!("class Last extends T{}{{}}", n - 1);
            give(&mut index, n as u32, "Last.java", &last);
            index
        };
        clock::grows(what, 4_000, ready, |index| {
            let (answer, verdict) = ask_both(index, asked, (0, a));
            assert_ne!((answer.knowledge, verdict), (Knowledge::Outside, Verdict::Other), "{what}");
            // The deepest one.
            ask_both(index, "class U{void u(Last t){t.a();}}", (0, a));
        });
    }
}

#[test]
fn a_file_with_very_many_types_does_not_take_long() {
    let ready = |n: usize| {
        let types: String = (1..n).map(|i| format!("class T{i} extends T{}{{}}\n", i - 1)).collect();
        let mut index = TypeIndex::new();
        give(&mut index, 0, "T0.java", &format!("class T0{{void a(){{}}}}\n{types}class Last extends T{}{{}}", n - 1));
        index
    };
    clock::grows("types of one file", 10_000, ready, |index| {
        ask_both(index, "class U{void u(Last t){t.a();}}", (0, 14));
    });
    let ready = |n: usize| {
        let types: String = (1..n).map(|i| format!("open class T{i} : T{}(), Runnable\n", i - 1)).collect();
        let mut index = TypeIndex::new();
        give(&mut index, 0, "T0.kt", &format!("open class T0 {{ open fun run() {{}} }}\n{types}"));
        index
    };
    clock::grows("types of a file that all inherit from a library", 10_000, ready, |index| {
        let mut reader = FamilyReader::new(index, 0, 25).expect("a declaration");
        while !reader.advance(index, 1000) {}
        reader.finish();
    });
    // Each type stands in another one, beside the one above it.
    let ready = |n: usize| {
        let java: String = (1..n).map(|i| format!("static class T{i} extends T{}{{}}\n", i - 1)).collect();
        let kotlin: String = (1..n).map(|i| format!("open class T{i} : T{}()\n", i - 1)).collect();
        let mut index = TypeIndex::new();
        give(&mut index, 0, "O.java", &format!("class O {{ static class T0{{void a(){{}}}}\n{java}}}"));
        give(&mut index, 1, "K.kt", &format!("class K {{ open class T0 {{ open fun a() {{}} }}\n{kotlin} }}"));
        (index, n)
    };
    clock::grows("types in one type", 10_000, ready, |(index, n)| {
        ask_both(index, &format!("class U{{void u(O.T{} t){{t.a();}}}}", *n - 1), (0, 31));
        ask_both(index, &format!("class U{{void u(K.T{} t){{t.a();}}}}", *n - 1), (1, 35));
    });
    // Each type names the one above it with its package.
    let ready = |n: usize| {
        let types: String = (1..n).map(|i| format!("class T{i} extends a.b.c.d.T{}{{}}\n", i - 1)).collect();
        let mut index = TypeIndex::new();
        let first = "package a.b.c.d;class T0{void a(){}}\n";
        give(&mut index, 0, "T0.java", &format!("{first}{types}class Last extends T{}{{}}", n - 1));
        index
    };
    clock::grows("types with their package", 10_000, ready, |index| {
        ask_both(index, "class U{void u(a.b.c.d.Last t){t.a();}}", (0, 30));
    });
    // Each type stands in another file than the one above it.
    let ready = |n: usize| {
        let mut files = ["class T0{void a(){}}\n".to_owned(), "class Last extends T1{}\n".to_owned()];
        (1..n).for_each(|i| files[i % 2].push_str(&format!("class T{i} extends T{}{{}}\n", i - 1)));
        let mut index = TypeIndex::new();
        (0..2).for_each(|at| give(&mut index, at, &format!("T{at}.java"), &files[at as usize]));
        index
    };
    clock::grows("types of two files", 10_000, ready, |index| {
        ask_both(index, "class U{void u(Last t){t.a();}}", (0, 14));
    });
}

#[test]
fn a_large_type_and_a_name_with_many_declarations_do_not_take_long() {
    let ready = |n: usize| {
        let members: String = (0..n).map(|i| format!("void m{i}(){{}} void a(int b){{}}\n")).collect();
        let mut index = TypeIndex::new();
        give(&mut index, 0, "T0.java", &format!("class T0{{void a(){{}}{members}}}"));
        (index, n)
    };
    clock::grows("members of one type", 25_000, ready, |(index, _)| {
        let (answer, verdict) = ask_both(index, "class U{void u(T0 t){t.a();}}", (0, 14));
        assert_eq!((answer.knowledge, answer.places.len(), verdict), (Knowledge::Known, 1, Verdict::Meant));
    });
    clock::grows("declarations of a name", 25_000, ready, |(index, n)| {
        let mut places = Vec::new();
        assert_eq!(index.named("a", for_file("A.java"), NO_FILE, 0, usize::MAX, &mut places), None);
        assert_eq!(places.len(), *n + 1);
    });
}

#[test]
fn a_chain_of_a_thousand_calls_is_followed_to_its_end() {
    let text = format!("class U{{T0 u(T0 t){{return t{}.a();}}}}", ".b()".repeat(1000));
    let mut index = TypeIndex::new();
    give(&mut index, 0, "T0.java", "class T0{T0 b(){return this;} void a(){}}");
    let answer = ask_last(&mut index, "U.java", &code("U.java", &text), &text);
    assert_eq!((answer.knowledge, answer.places.len()), (Knowledge::Known, 1));
}

#[test]
fn files_given_again_take_no_more_memory() {
    let text = |i: usize| format!("package p{};class T{i} extends T{}{{int a{i};T0 b{i}(){{}}}}", i % 7, i / 2);
    let mut index = many(500, text);
    let once = index.sizes();
    for _ in 0..3 {
        (0..500).for_each(|i| give(&mut index, i as u32, "A.java", &text(i)));
    }
    assert_eq!((index.sizes().names, index.sizes().members), (once.names, once.members));
    assert!(index.sizes().bytes <= once.bytes * 11 / 10, "{:?}, then {:?}", once, index.sizes());
}
