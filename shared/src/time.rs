use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// A point in time, in whole seconds since the Unix epoch (UTC).
///
/// Seconds are enough for every time GrouPN shows (handshakes, presence, audit entries), and an
/// integer maps directly to protobuf's `Timestamp` and to an SQLite `INTEGER`. The apps format
/// it for the viewer ("2 h ago").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::BigInt)
)]
pub struct Timestamp(i64);

impl Timestamp {
    /// Wraps a count of seconds since the Unix epoch; negative counts are before it.
    pub const fn from_unix_seconds(seconds: i64) -> Self {
        Self(seconds)
    }

    /// Returns the count of seconds since the Unix epoch.
    pub const fn unix_seconds(self) -> i64 {
        self.0
    }

    /// Returns the current time from the system clock.
    pub fn now() -> Self {
        let seconds = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
            Err(before) => i64::try_from(before.duration().as_secs()).map_or(i64::MIN, |s| -s),
        };
        Self(seconds)
    }

    /// Returns how many seconds `earlier` lies before `self`; negative if it lies after.
    pub const fn seconds_since(self, earlier: Self) -> i64 {
        self.0.saturating_sub(earlier.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_timestamp_serde_is_a_plain_integer() {
        let time = Timestamp::from_unix_seconds(1_764_320_000);
        let json = serde_json::to_string(&time).unwrap();
        assert_eq!(json, "1764320000");
        assert_eq!(serde_json::from_str::<Timestamp>(&json).unwrap(), time);
    }

    #[test]
    fn test_timestamp_seconds_since_earlier_is_positive() {
        let earlier = Timestamp::from_unix_seconds(100);
        let later = Timestamp::from_unix_seconds(280);
        assert_eq!(later.seconds_since(earlier), 180);
        assert_eq!(earlier.seconds_since(later), -180);
    }

    #[test]
    fn test_timestamp_now_is_after_2025() {
        // 2025-01-01T00:00:00Z
        assert!(Timestamp::now().unix_seconds() > 1_735_689_600);
    }
}
