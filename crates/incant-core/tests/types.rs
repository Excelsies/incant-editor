//! What the index of types takes on the shapes that are worst for it. What it finds is tested beside its code.

mod support {
    pub mod clock;
}

use incant_core::navigation::{
    CodeReader, FamilyReader, IndexReader, IndexWriter, Kept, Knowledge, NO_FILE, TypeIndex, TypeReader, TypedAnswer,
    Verdict,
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
    ("A.java", "class A{int a="),
    ("A.java", "class A{int a=1,b="),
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
    ("A.kt", "fun <A> a()=1 "),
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
    ("A.groovy", "class A{def a="),
    ("A.groovy", "class A{def a=[{"),
    ("A.groovy", "a{"),
    ("A.groovy", "a{a->"),
    ("A.groovy", "a a\n"),
    ("A.groovy", "class A{def a}\n"),
    ("A.groovy", "A a,"),
    ("A.groovy", "def 'a'(){"),
    ("A.groovy", "[a:"),
];

/// The same for code that is in code of its own kind: what comes before the inner one, and what behind it.
const NESTED: &[(&str, &str, &str)] = &[
    ("A.java", "class A{void a(){", "}}"),
    ("A.java", "new A(){A a=", "};"),
    ("A.java", "class A{int a=(", ")"),
    ("A.java", "class A{int a=", ",b=1"),
    ("A.java", "class A{int a=new A(){int a=", "},b;}"),
    ("A.java", "a(", ")"),
    ("A.java", "a(1,", ")"),
    ("A.java", "try(", ")"),
    ("A.java", "for(", ")"),
    ("A.java", "catch(", ")"),
    ("A.java", "if(a instanceof A a&&", ")"),
    ("A.java", "switch(a){case a->", "}"),
    ("A.java", "@A(", ")"),
    ("A.kt", "class A{fun a(){", "}}"),
    ("A.kt", "class A{inner class A{", "}}"),
    ("A.kt", "class A{fun a(", ")}"),
    ("A.kt", "class A(val a:A=object:A{", "})"),
    ("A.kt", "class A{fun a(a:A=object:A{", "})}"),
    ("A.kt", "fun a(a:A=object:A{", "})"),
    ("A.kt", "fun a(a:A.()->A={", "}){}"),
    ("A.kt", "a(", ")"),
    ("A.kt", "a{", "}"),
    ("A.kt", "a.apply{", "}"),
    ("A.kt", "for(a in ", ")"),
    ("A.kt", "when(val a=", ")"),
    ("A.kt", "\"${", "}\""),
    ("A.groovy", "class A{def a(){", "}}"),
    ("A.groovy", "class A{def a=new A(){def a=", "},\nb\n}"),
    ("A.groovy", "a(", ")"),
    ("A.groovy", "a{a->", "}"),
    ("A.groovy", "for(a in ", ")"),
    ("A.groovy", "try(", ")"),
    ("A.groovy", "[a:", "]"),
];

#[test]
fn reading_a_file_takes_as_long_as_it_is() {
    let pieces = PIECES.iter().map(|&(name, piece)| (name, piece, ""));
    for (name, piece, end) in pieces.chain(NESTED.iter().copied()) {
        let what = format!("{name}: {piece:?} {end:?}");
        let text = |n: usize| piece.repeat(n) + &end.repeat(n);
        clock::grows(&what, 8_000, text, |text| give(&mut TypeIndex::new(), 1, name, text));
        let ready = |n: usize| {
            let text = text(n) + " a";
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
    let (verdicts, _) =
        index.judge(&code, NO_FILE, &reader.finish(), std::iter::once(at..at + 1), &mut 1, &mut Kept::default());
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

fn read_back(bytes: &[u8]) -> TypeIndex {
    let mut reader = IndexReader::new(bytes.len());
    assert!(reader.push(bytes));
    while !reader.advance(1 << 20).expect("an index") {}
    reader.finish().expect("an index")
}

/// A type with aliases that each lead to the next one twice, and `more` types beside it.
fn aliases(count: usize, more: usize) -> String {
    let aliases: String = (0..count).map(|i| format!("typealias T{i} = T.T{0}.T{0}\n", i + 1)).collect();
    let types: String = (0..more).map(|i| format!("class P{i}\n")).collect();
    format!("class T {{\nfun a() {{}}\n{aliases}typealias T{count} = T\n}}\n{types}")
}

#[test]
fn aliases_that_lead_to_each_other_twice_are_looked_at_once() {
    let user = "fun use(t: T.T0) { t.a() }";
    for more in [0, 100] {
        let ready = || {
            let mut index = TypeIndex::new();
            give(&mut index, 0, "T.kt", &aliases(35, more));
            // Another engine may have written it as well.
            let mut writer = IndexWriter::new(&mut index);
            let mut bytes = Vec::new();
            while !writer.write(&index, 1 << 20, &mut bytes) {}
            (index, bytes)
        };
        let ask = |index: &mut TypeIndex| {
            let code = code("Use.kt", user);
            assert_eq!(ask_last(index, "Use.kt", &code, user).knowledge, Knowledge::Known, "{more}");
            let mut reader = FamilyReader::new(index, 0, aliases(0, 0).find("a()").unwrap()).expect("a declaration");
            while !reader.advance(index, 1000) {}
            let at = user.rfind('a').unwrap();
            let (verdicts, _) = index.judge(
                &code,
                NO_FILE,
                &reader.finish(),
                std::iter::once(at..at + 1),
                &mut 1,
                &mut Kept::default(),
            );
            assert_eq!(verdicts, [Verdict::Meant], "{more}");
        };
        clock::within("aliases", 50, ready, |(index, _)| ask(index));
        clock::within("aliases that were read back", 50, ready, |(_, bytes)| ask(&mut read_back(bytes)));
    }
}

#[test]
fn members_behind_values_with_members_are_in_their_lines() {
    let open: String = (0..200).map(|i| format!("int a{i} = new A() {{ // é{}", "\n".repeat(1 + i / 2))).collect();
    let close: String = (0..200).rev().map(|i| format!("}},\nb{i};\n")).collect();
    let text = format!("class A {{\n{open}{close}}}\n");
    let (mut index, code) = (TypeIndex::new(), code("A.java", &text));
    for name in (0..200).flat_map(|i| [format!("a{i} "), format!("b{i};")]) {
        let start = text.find(&name).unwrap();
        let answer = index.ask(&code, NO_FILE, start..start + name.len() - 1);
        let [place] = answer.places[..] else { panic!("{name}: {answer:?}") };
        assert_eq!((place.start, place.line), (start, text[..start].matches('\n').count()), "{name}");
    }
}

#[test]
fn places_that_types_and_the_name_lead_to_are_told_once() {
    let user = "class U{void f(A b){b.a(1);}}";
    let ready = |n: usize| {
        let mut index = TypeIndex::new();
        let own: String = (0..n).map(|i| format!("A a(int a,B{i} b){{}}")).collect();
        give(&mut index, 1, "A.java", &format!("class A{{{own}}}"));
        give(&mut index, 2, "D.java", &format!("class D{{{}}}", "int a;".repeat(4 * n)));
        let answer = ask_last(&mut index, "U.java", &code("U.java", user), user);
        (n, index, answer)
    };
    clock::grows("places by name", 8_000, ready, |(n, index, answer)| {
        assert_eq!((answer.knowledge, answer.likely, answer.places.len()), (Knowledge::Unknown, *n, *n));
        assert_eq!(index.named("a", for_file("U.java"), NO_FILE, 0, usize::MAX, &mut answer.places), None);
        assert_eq!(answer.places.len(), 6 * *n);
        answer.drop_twice();
        assert_eq!(answer.places.len(), 5 * *n);
    });
}

/// The name of a file, and what is in it by a size.
type Growing = (&'static str, fn(usize) -> String);

/// Code that asks for much at each name. The first `a` that is a member is the one asked for.
const HARD: &[Growing] = &[
    ("A.java", |n| format!("class A{{int a;void b(){{{}}}}}", "a=a;".repeat(n))),
    ("A.java", |n| format!("class A{{int a(int b){{return {}1{};}}}}", "a(".repeat(n), ")".repeat(n))),
    ("A.java", |n| format!("class A{{A a(int b,int c){{return a{};}}}}", ".a(1,2,3,4,5,6,7,8)".repeat(n))),
    ("A.java", |n| {
        let imports: String = (0..n).map(|i| format!("import static p{i}.B.*;\n")).collect();
        format!("{imports}class A{{void a(){{}}}}class C{{void c(){{{}}}}}", "a();".repeat(2000))
    }),
    ("A.java", |n| {
        let imports = "import p.B;\n".repeat(7 * n);
        format!("{imports}class A{{void a(){{}}}}class C{{void c(){{{}}}}}", "a();".repeat(20_000))
    }),
    ("A.java", |n| {
        let above: Vec<_> = (0..n / 5).map(|i| format!("java.p.L{i}Listener")).collect();
        let calls = "a();".repeat(20_000);
        format!("class A{{void a(){{}}class C implements {}{{void c(){{{calls}}}}}}}", above.join(","))
    }),
    ("A.java", |n| format!("class A{{{}void c(){{{}}}}}", "void a(){}".repeat(n), "getA().a();".repeat(10_000))),
    ("A.java", |n| {
        let above: Vec<_> = (0..n).map(|i| format!("L{i}Listener")).collect();
        format!("class A implements {}{{void a(){{{}}}}}", above.join(","), "a();".repeat(2000))
    }),
    ("A.java", |n| {
        let own = |i: usize| format!("void a(T{i} b){{}}");
        let (above, below): (String, String) = ((0..n).map(own).collect(), (0..n).map(own).collect());
        format!("class A{{{above}}}class B extends A{{{below}void b(){{{}}}}}", "a(1);".repeat(200))
    }),
    ("A.java", |n| format!("class A{{int a;void b(){{{}1{};{}}}}}", "(".repeat(n), ")".repeat(n), "c(a);".repeat(n))),
    ("A.kt", |n| format!("class A\n{}", "fun A.a(b:A){a(b)}\n".repeat(n))),
    ("A.kt", |n| {
        let imports: String = (0..n).map(|i| format!("import p{i}.*\n")).collect();
        format!("{imports}class A{{fun a(){{}}}}\nfun b(){{{}}}", "a()\n".repeat(2000))
    }),
    ("A.kt", |n| {
        let open: String = (0..n / 20).map(|i| format!("class A{i}{{")).collect();
        format!("{open}fun a()=1;fun b(){{{}}}{}", "a();".repeat(2000), "}".repeat(n / 20))
    }),
    ("A.kt", |n| format!("class A{{{}{}}}", "fun a(b:A=object:A{".repeat(n), "})".repeat(n))),
    ("A.groovy", |n| format!("class A{{def a\ndef b(){{{}}}}}", "a=a\n".repeat(n))),
];

/// What is done is counted where it is done, so that no code makes so many steps take longer.
#[test]
fn a_step_takes_as_long_in_any_code() {
    for (name, text) in HARD {
        let text = text(20_000);
        let what = format!("{name}: {:?}", text[text.len() / 2..].chars().take(40).collect::<String>());
        let is_part = |at: usize| text.as_bytes().get(at).is_some_and(u8::is_ascii_alphanumeric);
        let uses = || text.match_indices('a').map(|(at, _)| at..at + 1);
        let uses: Vec<_> = uses().filter(|at| !is_part(at.end) && !is_part(at.start.wrapping_sub(1))).collect();
        let ready = || {
            let mut index = TypeIndex::new();
            give(&mut index, 0, name, &text);
            let mut reader = uses.iter().find_map(|at| FamilyReader::new(&mut index, 0, at.start)).expect("a member");
            while !reader.advance(&mut index, 1000) {}
            (reader.finish(), code(name, &text), index)
        };
        clock::within(&what, 250, ready, |(family, code, index)| {
            (0..2).for_each(|_| {
                _ = index.judge(code, 0, family, uses.iter().cloned(), &mut 2_000_000, &mut Kept::default())
            });
        });
    }
}
