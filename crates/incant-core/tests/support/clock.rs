//! Times work by what it takes of the processor, as a busy machine must not fail a test.
// No test uses all of it.
#![allow(dead_code)]

use std::time::Duration;

/// The processor time this test took so far. Only Linux tells it without a library, elsewhere it is the time of day.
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

/// How often a size is timed at most, and the time after which that was enough to tell.
const TRIES: usize = 15;
const LONG_ENOUGH: Duration = Duration::from_secs(2);

/// A pair of sizes, and how many times as long the second one may take, with some milliseconds more, as what takes next
/// to no time is measured badly.
type Step = ([usize; 2], f64, f64);

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1e3
}

/// Whether the times of `ask` fit one of these steps. Other programs can only make a try slower, so the best one of each
/// size counts, and a step that does not fit may be the fault of a cache that the second size no longer fits in. What
/// takes long as it is gets no larger.
fn fits<T>(what: &str, steps: &[Step], ready: impl Fn(usize) -> T, ask: impl Fn(&mut T)) {
    let (mut wrong, mut longest) = (Vec::new(), None);
    for &(sizes, factor, more) in steps {
        let [small, large] = longest.unwrap_or(sizes);
        let (mut once, mut then, mut spent) = (Duration::MAX, Duration::MAX, Duration::ZERO);
        let timed = |size: usize, best: &mut Duration| {
            let took = time(ready(size), &ask);
            *best = took.min(*best);
            took
        };
        for tries in 1..=TRIES {
            spent += timed(large, &mut then);
            if ms(then) >= more {
                spent += timed(small, &mut once) + timed(small, &mut once);
            }
            if ms(then) < more || ms(then) < ms(once) * factor + more {
                return println!("{what}: {:.2} ms for {large} at try {tries}, step {}", ms(then), wrong.len());
            }
            if spent > LONG_ENOUGH {
                break;
            }
        }
        longest = longest.or((ms(then) > 500.0).then_some([small, large]));
        wrong.push(format!("{small}: {:.2} ms, {large}: {:.2} ms", ms(once), ms(then)));
    }
    panic!("{what}: {}", wrong.join("; "));
}

/// Holds `ask` to about twice as long on what `ready` makes for twice the size. A part that grows faster and is worth a
/// word shows at `n`, seen from half of it; only where it seems to are larger sizes timed.
pub fn grows<T>(what: &str, n: usize, ready: impl Fn(usize) -> T, ask: impl Fn(&mut T)) {
    fits(what, &[([n / 2, n], 2.2, 0.5), ([n, 2 * n], 3.0, 4.0), ([2 * n, 4 * n], 3.0, 4.0)], ready, ask);
}

/// The same where nothing past `most` counts, so that a larger size says nothing.
pub fn grows_up_to<T>(what: &str, most: usize, ready: impl Fn(usize) -> T, ask: impl Fn(&mut T)) {
    let whole = ([most / 2, most], 3.0, 4.0);
    fits(what, &[([most / 4, most / 2], 2.2, 0.5), whole, whole], ready, ask);
}

/// Holds `ask` to three times as long on what `ready` makes for the second size as for the first.
pub fn compare<T>(what: &str, sizes: [usize; 2], ready: impl Fn(usize) -> T, ask: impl Fn(&mut T)) {
    fits(what, &[(sizes, 3.0, 4.0); 2], ready, ask);
}

/// Holds `ask` to `limit` milliseconds on what `ready` makes, in the best of a few tries, and to more where the machine
/// is slower than most.
pub fn within<T>(what: &str, limit: u64, ready: impl Fn() -> T, ask: impl Fn(&mut T)) {
    let mut best = f64::MAX;
    for tries in 1..=TRIES {
        best = best.min(ms(time(ready(), &ask)));
        let limit = limit as f64 * slack(tries);
        if best < limit {
            return println!("{what}: {best:.2} ms of {limit:.0} at try {tries}");
        }
    }
    panic!("{what}: {best:.2} ms");
}

/// By how much to stretch a limit after so many tries: how many times as long as usual the machine takes now for what
/// always is the same work, or 1.
pub fn slack(tries: usize) -> f64 {
    if tries < 3 {
        return 1.0;
    }
    const USUAL: f64 = 17.0;
    let numbers = || (0..200_000_u64).map(|i| i.wrapping_mul(0x9E37_79B9_7F4A_7C15)).collect::<Vec<_>>();
    let took = (0..3).map(|_| ms(time(numbers(), |numbers| std::hint::black_box(numbers).sort_unstable())));
    (took.fold(f64::MAX, f64::min) / USUAL).max(1.0)
}
