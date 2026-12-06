//! The times the app shows, in this device's time zone and formatted by GLib for the locale: the
//! status's clock time for today, otherwise the month and day, and the audit log's days.

use groupn_linux_core::{admin::AdminClock, status::TimeText};
use gtk::glib;
use shared::Timestamp;

const MINUTES_PER_DAY: i64 = 24 * 60;

#[derive(Debug)]
pub struct LocalTime;

impl AdminClock for LocalTime {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }

    fn days_ago(&self, at: Timestamp) -> i64 {
        let (Some(then), Some(today)) = (
            local_midnight(at.unix_seconds()),
            local_midnight(Timestamp::now().unix_seconds()),
        ) else {
            return i64::MAX;
        };
        // A day across a daylight saving change is 23 or 25 hours long.
        (today.difference(&then).as_minutes() + MINUTES_PER_DAY / 2).div_euclid(MINUTES_PER_DAY)
    }

    fn time(&self, at: Timestamp) -> String {
        format_local(at, "%R")
    }

    fn date_time(&self, at: Timestamp) -> String {
        format_local(at, "%x %R")
    }
}

fn local_midnight(unix_seconds: i64) -> Option<glib::DateTime> {
    let local = glib::DateTime::from_unix_local(unix_seconds).ok()?;
    let (year, month, day) = local.ymd();
    glib::DateTime::new(&local.timezone(), year, month, day, 0, 0, 0.0).ok()
}

fn format_local(at: Timestamp, format: &str) -> String {
    glib::DateTime::from_unix_local(at.unix_seconds())
        .and_then(|time| time.format(format))
        .map(|text| text.to_string())
        .unwrap_or_default()
}

impl TimeText for LocalTime {
    fn describe(&self, at: Timestamp) -> String {
        let (Ok(then), Ok(now)) = (
            glib::DateTime::from_unix_local(at.unix_seconds()),
            glib::DateTime::now_local(),
        ) else {
            return String::new();
        };
        let format = if then.ymd() == now.ymd() {
            "%R"
        } else {
            "%B %-e"
        };
        then.format(format)
            .map(|text| text.to_string())
            .unwrap_or_default()
    }

    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}
