//! Keeps secret values out of logs and wipes them from memory when dropped.

use std::fmt;

use zeroize::Zeroize;

/// What every secret type prints in place of its value, through `Debug` and `Display`.
pub const REDACTED: &str = "[redacted]";

/// Holds a secret value: `Debug` prints [`REDACTED`], and the value is zeroed on drop.
///
/// Copies made elsewhere (by a serializer, or in the text of a file read from disk) are not
/// covered. This keeps the long-lived copy out of logs and out of freed memory.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Secret<T: Zeroize>(T);

impl<T: Zeroize> Secret<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(value)
    }

    pub(crate) fn expose(&self) -> &T {
        &self.0
    }
}

impl<T: Zeroize> Drop for Secret<T> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

/// Implements `Display` as [`REDACTED`] for a type that holds a secret.
macro_rules! redacted_display {
    ($type:ty) => {
        impl std::fmt::Display for $type {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str($crate::secret::REDACTED)
            }
        }
    };
}

pub(crate) use redacted_display;
