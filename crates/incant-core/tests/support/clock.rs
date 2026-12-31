//! Times work by what it takes of the processor, as a busy machine must not fail a test.
// No test uses all of it.
#![allow(dead_code)]

use std::time::Duration;

/// The processor time this test took so far.
fn now() -> Duration {
    // The kernel counts it when a thread stops running, and else a thousand times a second or less often.
    std::thread::yield_now();
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").ok();
    let used = own.and_then(|line| line.split(' ').next()?.parse().ok());
    used.map_or_else(|| std::time::UNIX_EPOCH.elapsed().unwrap(), Duration::from_nanos)
}

pub fn time<T>(mut value: T, ask: impl Fn(&mut T)) -> Duration {
    let start = now();
    ask(&mut value);
    now() - start
}

/// Times `ask` on what `ready` makes for a size of `n` and of twice that.
pub fn grows<T>(what: &str, n: usize, ready: impl Fn(usize) -> T, ask: impl Fn(&mut T)) {
    compare(what, [n, 2 * n], ready, ask);
}

/// Holds `ask` to three times as long on what `ready` makes for the second size as for the first, the best of a few
/// tries each. Other programs can only make a try slower, so there are more of them as long as the times do not fit.
pub fn compare<T>(what: &str, sizes: [usize; 2], ready: impl Fn(usize) -> T, ask: impl Fn(&mut T)) {
    let (mut once, mut twice) = (Duration::MAX, Duration::MAX);
    for tries in 1..=40 {
        (once, twice) = (once.min(time(ready(sizes[0]), &ask)), twice.min(time(ready(sizes[1]), &ask)));
        // What takes next to no time is measured badly.
        if tries >= 5 && twice < once * 3 + Duration::from_millis(4) {
            println!("{what}: {:.2} ms, then {:.2} ms", once.as_secs_f64() * 1e3, twice.as_secs_f64() * 1e3);
            return;
        }
    }
    panic!("{what}: {once:?}, then {twice:?}");
}

/// Holds `ask` to `limit` milliseconds on what `ready` makes, in the best of a few tries.
pub fn within<T>(what: &str, limit: u64, ready: impl Fn() -> T, ask: impl Fn(&mut T)) {
    let mut best = Duration::MAX;
    for _ in 0..5 {
        best = best.min(time(ready(), &ask));
        if best < Duration::from_millis(limit) {
            return;
        }
    }
    panic!("{what}: {best:?}");
}
