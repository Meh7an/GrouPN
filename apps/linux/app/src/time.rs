//! The times the status shows, in this device's time zone: a clock time for today, otherwise the
//! month and day, formatted by GLib for the locale.

use groupn_linux_core::status::TimeText;
use gtk::glib;
use shared::Timestamp;

#[derive(Debug)]
pub struct LocalTime;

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
