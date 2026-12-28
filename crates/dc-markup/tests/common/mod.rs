use std::fs;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use dc_markup::Theme;

/// Not every test writes for Jira.
#[allow(dead_code)]
pub static THEME: LazyLock<Theme> =
    LazyLock::new(|| serde_json::from_str(include_str!("theme.json")).expect("a theme"));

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
