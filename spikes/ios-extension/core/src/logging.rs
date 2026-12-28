//! The core's `tracing` events, sent to the app's log through [`Host::log`].

use std::{
    fmt::{self, Write},
    io::Write as _,
    sync::{Arc, OnceLock, PoisonError, RwLock},
};

use agent::diagnostics::{self, LogRing};
use shared::Timestamp;
use tracing::{
    Event, Level, Subscriber,
    field::{Field, Visit},
};
use tracing_subscriber::{
    Layer, filter::LevelFilter, fmt::MakeWriter, layer::Context, prelude::*, registry::Registry,
};

use crate::{Host, LogLevel};

/// The host the logs go to: the latest core's, since a process sets its subscriber only once.
static HOST: OnceLock<RwLock<Option<Arc<dyn Host>>>> = OnceLock::new();

/// Sends every event at info and above to `host` from now on.
pub fn forward_to(host: Arc<dyn Host>) {
    let slot = HOST.get_or_init(|| {
        let subscriber = Registry::default().with(ToHost.with_filter(LevelFilter::INFO));
        // Another subscriber set first (a test's) keeps its place; the slot still fills.
        let _ = tracing::subscriber::set_global_default(subscriber);
        RwLock::new(None)
    });
    *slot.write().unwrap_or_else(PoisonError::into_inner) = Some(host);
}

struct ToHost;

impl<S: Subscriber> Layer<S> for ToHost {
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        let Some(host) = HOST
            .get()
            .and_then(|slot| slot.read().unwrap_or_else(PoisonError::into_inner).clone())
        else {
            return;
        };
        let metadata = event.metadata();
        let mut line = Line::default();
        event.record(&mut line);
        let line = line.finish();
        let mut kept = ring().make_writer();
        let _ = writeln!(
            kept,
            "{} {} {}: {line}",
            diagnostics::utc(Timestamp::now()),
            metadata.level(),
            metadata.target()
        );
        drop(kept);
        host.log(level(*metadata.level()), metadata.target().to_owned(), line);
    }
}

/// The core's recent lines, for the diagnostics report: the same ring the desktop agent keeps.
pub fn ring() -> &'static LogRing {
    static RING: OnceLock<LogRing> = OnceLock::new();
    RING.get_or_init(LogRing::default)
}

fn level(level: Level) -> LogLevel {
    match level {
        Level::ERROR => LogLevel::Error,
        Level::WARN => LogLevel::Warn,
        Level::INFO => LogLevel::Info,
        _ => LogLevel::Debug,
    }
}

/// An event's message, then its other fields as `name=value`.
#[derive(Debug, Default)]
struct Line {
    message: String,
    fields: String,
}

impl Line {
    fn finish(self) -> String {
        match (self.message.is_empty(), self.fields.is_empty()) {
            (_, true) => self.message,
            (true, false) => self.fields,
            (false, false) => format!("{} {}", self.message, self.fields),
        }
    }
}

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
            return;
        }
        if !self.fields.is_empty() {
            self.fields.push(' ');
        }
        let _ = write!(self.fields, "{}={value:?}", field.name());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
            return;
        }
        if !self.fields.is_empty() {
            self.fields.push(' ');
        }
        let _ = write!(self.fields, "{}={value}", field.name());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::TunRequest;

    #[derive(Default)]
    struct Lines(Mutex<Vec<(LogLevel, String)>>);

    impl Host for Lines {
        fn protect(&self, _fd: i32) -> bool {
            true
        }

        fn tunnel_index(&self) -> u32 {
            0
        }

        fn open_tun(&self, _request: TunRequest) -> i32 {
            -1
        }

        fn log(&self, level: LogLevel, _target: String, message: String) {
            self.0.lock().unwrap().push((level, message));
        }
    }

    #[test]
    fn test_events_reach_the_host_with_message_first_and_debug_left_out() {
        let lines = Arc::new(Lines::default());
        forward_to(Arc::clone(&lines) as Arc<dyn Host>);

        tracing::warn!(port = 51821, reason = "taken", "the port is held");
        tracing::debug!("not sent");

        let sent = lines.0.lock().unwrap().clone();
        assert!(sent.contains(&(
            LogLevel::Warn,
            "the port is held port=51821 reason=taken".to_owned()
        )));
        assert!(sent.iter().all(|(_, message)| message != "not sent"));
    }
}
