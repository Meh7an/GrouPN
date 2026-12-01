//! Log lines stamped with seconds since start, so fail-open times read straight off the log.

use std::{
    fmt,
    sync::OnceLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

static START: OnceLock<Instant> = OnceLock::new();

pub fn start() {
    START.get_or_init(Instant::now);
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    line(format_args!("started at unix time {unix}"));
}

pub fn line(args: fmt::Arguments<'_>) {
    let elapsed = START.get_or_init(Instant::now).elapsed();
    eprintln!("[{:>9.3}] {args}", elapsed.as_secs_f64());
}

macro_rules! log {
    ($($arg:tt)*) => {
        $crate::logging::line(format_args!($($arg)*))
    };
}

pub(crate) use log;
