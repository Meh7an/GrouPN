//! The hub's WireGuard link: the interface's name, from the marker file `/etc/groupn/interface`
//! (no marker means `wg0`, as on every 0.2.x hub), and the hub's overlay from the settings. A
//! v0.3 hub on a host that already has a `wg0` takes another name (v0.3 M1.2).

use std::{fmt, path::Path, str::FromStr};

use diesel::SqliteConnection;
use overlay_core::FileMode;
use shared::Overlay;

use crate::{db::repo, error::Error, host::Host};

/// Where the hub records its interface's name, with a newline.
pub const INTERFACE_MARKER: &str = "/etc/groupn/interface";

/// The name every 0.2.x hub uses.
pub const DEFAULT_INTERFACE: &str = "wg0";

/// The name a v0.3 hub takes when `wg0` belongs to something else on the host.
pub const ALTERNATE_INTERFACE: &str = "groupn0";

/// The longest interface name Linux takes (`IFNAMSIZ` less the final NUL).
const MAX_NAME_LEN: usize = 15;

/// A WireGuard interface's name: 1 to 15 ASCII letters, digits, `_`, `-` or `.`, not starting
/// with `-` or `.`, as both Linux and wg-quick's config file name take it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WgInterface(String);

/// A name that cannot be a WireGuard interface.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "{0:?} is not an interface name: 1 to 15 letters, digits, `_`, `-` or `.`, not starting \
     with `-` or `.`"
)]
pub struct BadInterface(pub String);

impl WgInterface {
    /// Returns the name.
    pub fn name(&self) -> &str {
        &self.0
    }

    /// Where wg-quick reads its config, `/etc/wireguard/<name>.conf`.
    pub fn conf_path(&self) -> String {
        format!("/etc/wireguard/{}.conf", self.0)
    }

    /// The unit that brings the interface up, `wg-quick@<name>.service`.
    pub fn quick_unit(&self) -> String {
        format!("wg-quick@{}.service", self.0)
    }

    /// Whether this is `wg0`, which needs no marker.
    pub fn is_default(&self) -> bool {
        self.0 == DEFAULT_INTERFACE
    }

    /// Reads the hub's interface from its marker, every time: no marker means `wg0`.
    ///
    /// # Errors
    /// [`Error::Host`] if the marker cannot be read; [`Error::InterfaceMarker`] for anything
    /// but one name and a newline.
    pub fn read(host: &impl Host) -> Result<Self, Error> {
        let Some(contents) = host.read_file(Path::new(INTERFACE_MARKER))? else {
            return Ok(Self::default());
        };
        let text = String::from_utf8_lossy(&contents);
        text.strip_suffix('\n')
            .and_then(|name| name.parse().ok())
            .ok_or_else(|| Error::InterfaceMarker {
                preview: text.chars().take(MAX_NAME_LEN + 4).collect(),
            })
    }

    /// Records this name in the marker, in one step.
    ///
    /// # Errors
    /// [`Error::Host`].
    pub fn write(&self, host: &impl Host) -> Result<(), Error> {
        host.write_file(
            Path::new(INTERFACE_MARKER),
            format!("{}\n", self.0).as_bytes(),
            FileMode::Public,
        )?;
        Ok(())
    }
}

impl Default for WgInterface {
    fn default() -> Self {
        Self(DEFAULT_INTERFACE.to_owned())
    }
}

impl FromStr for WgInterface {
    type Err = BadInterface;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let allowed = |b: u8| b.is_ascii_alphanumeric() || b"_-.".contains(&b);
        let valid = (1..=MAX_NAME_LEN).contains(&name.len())
            && name.bytes().all(allowed)
            && !name.starts_with(['-', '.']);
        if valid {
            Ok(Self(name.to_owned()))
        } else {
            Err(BadInterface(name.to_owned()))
        }
    }
}

impl fmt::Display for WgInterface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What the companion needs to reach the hub's WireGuard: the interface and the overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub interface: WgInterface,
    pub overlay: Overlay,
}

impl Link {
    /// Reads the interface from its marker and the overlay from the settings; before the
    /// settings are stored, the overlay is [`Overlay::DEFAULT`].
    ///
    /// # Errors
    /// As [`WgInterface::read`]; [`Error::Db`].
    pub fn read(conn: &mut SqliteConnection, host: &impl Host) -> Result<Self, Error> {
        Ok(Self {
            interface: WgInterface::read(host)?,
            overlay: repo::load_overlay(conn)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::FakeHost;

    #[test]
    fn test_interface_defaults_to_wg0_without_a_marker() {
        let interface = WgInterface::read(&FakeHost::default()).unwrap();
        assert!(interface.is_default());
        assert_eq!(interface.conf_path(), "/etc/wireguard/wg0.conf");
        assert_eq!(interface.quick_unit(), "wg-quick@wg0.service");
    }

    #[test]
    fn test_interface_marker_round_trips() {
        let host = FakeHost::default();
        let own: WgInterface = ALTERNATE_INTERFACE.parse().unwrap();
        own.write(&host).unwrap();
        assert_eq!(host.file(INTERFACE_MARKER).as_deref(), Some("groupn0\n"));
        assert_eq!(WgInterface::read(&host).unwrap(), own);
        assert_eq!(own.conf_path(), "/etc/wireguard/groupn0.conf");
        assert_eq!(own.quick_unit(), "wg-quick@groupn0.service");
    }

    #[test]
    fn test_interface_names_are_checked() {
        for good in ["wg0", "groupn0", "wg_hub-2.a", "a23456789012345"] {
            assert!(good.parse::<WgInterface>().is_ok(), "{good}");
        }
        for bad in [
            "",
            "-wg",
            ".wg",
            "wg 0",
            "wg/0",
            "a234567890123456",
            "wg0\n",
        ] {
            assert!(bad.parse::<WgInterface>().is_err(), "{bad:?}");
        }
        for marker in ["", "wg0", "wg0\n\n", "bad name\n"] {
            let host = FakeHost::default().with_file(INTERFACE_MARKER, marker);
            assert!(
                matches!(WgInterface::read(&host), Err(Error::InterfaceMarker { .. })),
                "{marker:?}"
            );
        }
    }
}
