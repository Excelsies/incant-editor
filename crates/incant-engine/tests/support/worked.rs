//! Times requests by what the engine takes of the processor, as a busy machine must not fail a test.

#[path = "../../../incant-core/tests/support/clock.rs"]
mod clock;

use std::process::Child;
use std::time::Instant;

/// Whether `ask` takes less than `limit` milliseconds in one of a few tries, and a little more on a slow machine.
#[allow(dead_code)]
pub fn is_within(limit: f64, mut ask: impl FnMut() -> f64) -> bool {
    (1..=15).any(|tries| ask() < limit * clock::slack(tries))
}

/// Processor time the engine took so far, in milliseconds, all of its threads together.
fn worked(engine: &Child) -> Option<f64> {
    let threads = std::fs::read_dir(format!("/proc/{}/task", engine.id())).ok()?;
    let used = threads.map(|thread| {
        let line = std::fs::read_to_string(thread.ok()?.path().join("schedstat")).ok()?;
        line.split(' ').next()?.parse::<f64>().ok()
    });
    used.sum::<Option<f64>>().map(|nanoseconds| nanoseconds / 1e6)
}

/// Milliseconds that the engine of `host` works until `ask` has its answer. While it waits for others does not count.
pub fn time<H, R>(host: &mut H, engine: impl Fn(&H) -> &Child, ask: impl FnOnce(&mut H) -> R) -> (f64, R) {
    let (start, before) = (Instant::now(), worked(engine(host)));
    let reply = ask(host);
    let passed = start.elapsed().as_secs_f64() * 1e3;
    (worked(engine(host)).zip(before).map_or(passed, |(after, before)| passed.min(after - before)), reply)
}
