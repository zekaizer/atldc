use std::fs;
use std::time::{Duration, Instant};

/// How long `run` keeps the processor busy, as other programs must not make a test fail. Without Linux, how long it takes.
pub fn time(run: impl FnOnce()) -> Duration {
    let start = (Instant::now(), busy());
    run();
    match (start.1, busy()) {
        (Some(before), Some(after)) => after - before,
        _ => start.0.elapsed(),
    }
}

/// The time that this thread had a processor.
fn busy() -> Option<Duration> {
    let stat = fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    stat.split(' ').next()?.parse().ok().map(Duration::from_nanos)
}
