//! The simulated connection status, shared by the window and the tray.

pub const PRODUCT_NAME: &str = "GrouPN";
pub const PROFILES: [&str; 3] = ["lan", "internet", "full"];

/// What both surfaces render. The GTK side owns it; the tray gets a copy after every change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub connected: bool,
    /// An index into [`PROFILES`]; only valid indexes are ever stored.
    pub profile: usize,
    pub auto_flip: bool,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            connected: false,
            profile: 0,
            auto_flip: true,
        }
    }
}

impl Status {
    pub fn summary(&self) -> String {
        if self.connected {
            format!("Connected ({})", PROFILES[self.profile])
        } else {
            "Disconnected".to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_summary_connected_names_the_profile() {
        let status = Status {
            connected: true,
            profile: 2,
            auto_flip: false,
        };
        assert_eq!(status.summary(), "Connected (full)");
    }

    #[test]
    fn test_summary_disconnected_omits_the_profile() {
        assert_eq!(Status::default().summary(), "Disconnected");
    }
}
