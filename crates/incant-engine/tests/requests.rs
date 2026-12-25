//! What the requests that edit and complete refuse, and how long they hold up others. INCANT_ENGINE names another
//! program to hold to the same behavior.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

struct Host(Child);

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_le_bytes()
}

fn numbers(values: &[usize]) -> Vec<u8> {
    values.iter().flat_map(|&value| number(value)).collect()
}

fn text(value: &str) -> Vec<u8> {
    [&number(value.len())[..], value.as_bytes()].concat()
}

impl Host {
    fn start() -> Self {
        let own = env!("CARGO_BIN_EXE_incant-engine").to_owned();
        let mut command = Command::new(std::env::var("INCANT_ENGINE").unwrap_or(own));
        Self(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap())
    }

    /// The kind of the reply and what follows it.
    fn ask(&mut self, operation: u8, document: usize, fields: &[u8]) -> (u8, Vec<u8>) {
        let body = [&number(7)[..], &[operation], &number(document), fields].concat();
        self.0.stdin.as_mut().unwrap().write_all(&[&number(body.len())[..], &body].concat()).unwrap();
        loop {
            let mut length = [0; 4];
            let output = self.0.stdout.as_mut().unwrap();
            output.read_exact(&mut length).unwrap();
            let mut body = vec![0; u32::from_le_bytes(length) as usize];
            output.read_exact(&mut body).unwrap();
            if body[..4] == number(7) {
                return (body[4], body[5..].to_vec());
            }
        }
    }

    fn open(&mut self, document: usize, name: &str, content: &str) {
        assert_eq!(self.ask(1, document, &[text(name), text(content)].concat()).0, 1);
    }

    fn error(&mut self, operation: u8, document: usize, fields: &[u8]) -> String {
        let (kind, reply) = self.ask(operation, document, fields);
        assert_eq!(kind, 0, "operation {operation} is refused");
        String::from_utf8(reply[4..reply.len() - 1].to_vec()).unwrap()
    }

    /// The text as it stands, and that the request at hand did or did not touch it.
    fn rescued(&mut self, document: usize) -> String {
        let (kind, reply) = self.ask(21, document, &[]);
        assert_eq!(kind, 4);
        String::from_utf8(reply[8..].to_vec()).unwrap()
    }

    /// Every shorter form of a request gets an error and leaves the text and the selections as they are.
    fn refuses_what_ends_early(&mut self, operation: u8, document: usize, fields: &[u8]) {
        let (before, rows) = (self.rescued(document), self.ask(3, document, &numbers(&[0, 5])));
        for length in 0..fields.len() {
            assert_eq!(self.error(operation, document, &fields[..length]), "the request ends early", "{length}");
        }
        assert_eq!((self.rescued(document), self.ask(3, document, &numbers(&[0, 5]))), (before, rows));
    }

    /// Milliseconds a request takes, the best of a few tries, each after `ready`.
    fn time(&mut self, what: &str, operation: u8, document: usize, fields: &[u8], ready: &[(u8, Vec<u8>)]) -> f64 {
        let tries = (0..5).map(|_| {
            for (operation, fields) in ready {
                assert_ne!(self.ask(*operation, document, fields).0, 0);
            }
            let start = Instant::now();
            let (kind, reply) = self.ask(operation, document, fields);
            assert_ne!(kind, 0, "{what}: {}", String::from_utf8_lossy(&reply));
            start.elapsed().as_secs_f64() * 1e3
        });
        let best = tries.min_by(f64::total_cmp).unwrap();
        println!("{what}: {best:.2} ms");
        best
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        assert!(self.0.wait().unwrap().success(), "the engine ends cleanly when its input closes");
    }
}

/// Fields of `select` for these anchors and heads.
fn selections(places: impl Iterator<Item = (usize, usize)>) -> Vec<u8> {
    let places: Vec<u8> = places.flat_map(|(anchor, head)| numbers(&[anchor, head])).collect();
    [&number(places.len() / 8)[..], &places].concat()
}

/// Lines of code, 1 MB of them, as an ordinary large file.
fn code() -> String {
    "public int size(Foo foo) { return foo.count + 12; } // end\n".repeat(17_000)
}

/// A limit that leaves room for a busy machine; what is printed is what counts.
const SLOW: f64 = 60.0;

#[test]
fn occurrence_and_go_refuse_what_they_do_not_know() {
    let mut host = Host::start();
    host.open(1, "a.txt", "one one");
    assert_eq!(host.error(37, 1, &[2]), "no such action");
    assert_eq!(host.error(37, 9, &[0]), "no such document");
    host.refuses_what_ends_early(37, 1, &[0]);
    host.refuses_what_ends_early(38, 1, &numbers(&[0, 1]));
}

#[test]
fn occurrence_and_go_hold_up_nobody() {
    let mut host = Host::start();
    host.open(1, "A.java", &code());
    let one = selections([(0, 6)].into_iter());
    assert!(host.time("the next occurrence", 37, 1, &[0], &[(4, one)]) < SLOW);
    let all = selections((0..17_000).map(|i| (i * 59, i * 59 + 6)));
    assert!(host.time("no occurrence left of 17,000", 37, 1, &[0], &[(4, all)]) < SLOW);
    host.open(2, "a.txt", &("ab".to_owned() + &"a ".repeat(500_000)));
    let one = selections([(0, 2)].into_iter());
    assert!(host.time("no occurrence in one long line", 37, 2, &[0], &[(4, one)]) < SLOW);
    assert!(host.time("the end of a long line", 38, 2, &numbers(&[0, usize::MAX]), &[]) < SLOW);
}
