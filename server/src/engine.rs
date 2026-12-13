//! Which server runs the hub: gen.py's sing-box, or `groupn-hub`. The marker file
//! `/etc/groupn/engine` says, read again on every use; a hub without one runs sing-box.

use std::{fmt, path::Path, str::FromStr};

use overlay_core::FileMode;

use crate::{
    error::Error,
    host::{HUB_UNIT, Host, HostError, SING_BOX_UNIT, WGFRAME_UNIT},
};

/// Where the hub records its engine: `hub\n` or `sing-box\n`.
pub const ENGINE_MARKER: &str = "/etc/groupn/engine";

/// The sing-box binary the sing-box engine runs.
pub const SING_BOX_BINARY: &str = "/usr/local/bin/sing-box";

/// The wgframe binary the sing-box engine runs.
pub const WGFRAME_BINARY: &str = "/usr/local/bin/wgframe";

/// How much of a wrong marker an error shows.
const PREVIEW_CHARS: usize = 24;

/// The server that terminates REALITY on the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// sing-box with wgframe beside it, as gen.py installs them.
    SingBox,
    /// `groupn-hub`, which carries the WireGuard frames itself.
    Hub,
}

/// A name that is neither `hub` nor `sing-box`.
#[derive(Debug, thiserror::Error)]
#[error("{0:?} is not an engine; use `hub` or `sing-box`")]
pub struct UnknownEngine(String);

impl Engine {
    /// The name the marker and the command line use.
    pub const fn name(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Hub => "hub",
        }
    }

    /// The marker file's whole contents.
    pub const fn marker(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box\n",
            Self::Hub => "hub\n",
        }
    }

    /// The unit that serves REALITY, which listens on port 443.
    pub const fn unit(self) -> &'static str {
        match self {
            Self::SingBox => SING_BOX_UNIT,
            Self::Hub => HUB_UNIT,
        }
    }

    /// Every unit the engine runs, in the order they start.
    pub const fn units(self) -> &'static [&'static str] {
        match self {
            Self::SingBox => &[WGFRAME_UNIT, SING_BOX_UNIT],
            Self::Hub => &[HUB_UNIT],
        }
    }

    /// The binaries the engine's units run from a fixed path, which the companion never
    /// installs. The hub server's is not listed: [`crate::hub_binary::resolve`] finds it.
    pub const fn binaries(self) -> &'static [&'static str] {
        match self {
            Self::SingBox => &[WGFRAME_BINARY, SING_BOX_BINARY],
            Self::Hub => &[],
        }
    }

    /// The other engine.
    pub const fn other(self) -> Self {
        match self {
            Self::SingBox => Self::Hub,
            Self::Hub => Self::SingBox,
        }
    }

    /// Reads a marker's contents, which must be exactly [`Engine::marker`] of one engine.
    ///
    /// # Errors
    /// [`Error::EngineMarker`], with a short preview of the contents.
    pub fn from_marker(contents: &[u8]) -> Result<Self, Error> {
        [Self::SingBox, Self::Hub]
            .into_iter()
            .find(|engine| engine.marker().as_bytes() == contents)
            .ok_or_else(|| Error::EngineMarker {
                preview: preview(contents),
            })
    }

    /// Reads the engine from the hub's marker, every time: no marker means sing-box.
    ///
    /// # Errors
    /// [`Error::Host`] if the marker cannot be read; [`Error::EngineMarker`] for any content
    /// but one engine's.
    pub fn read(host: &impl Host) -> Result<Self, Error> {
        match host.read_file(Path::new(ENGINE_MARKER))? {
            None => Ok(Self::SingBox),
            Some(contents) => Self::from_marker(&contents),
        }
    }

    /// Records this engine in the marker, in one step.
    ///
    /// # Errors
    /// [`Error::Host`].
    pub fn write(self, host: &impl Host) -> Result<(), Error> {
        host.write_file(
            Path::new(ENGINE_MARKER),
            self.marker().as_bytes(),
            FileMode::Public,
        )?;
        Ok(())
    }

    /// Makes the engine read its config again.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    pub fn reload(self, host: &impl Host) -> Result<(), HostError> {
        match self {
            Self::SingBox => host.reload_sing_box(),
            Self::Hub => host.reload_hub(),
        }
    }
}

impl fmt::Display for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Engine {
    type Err = UnknownEngine;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        [Self::SingBox, Self::Hub]
            .into_iter()
            .find(|engine| engine.name() == name)
            .ok_or_else(|| UnknownEngine(name.to_owned()))
    }
}

fn preview(contents: &[u8]) -> String {
    let text = String::from_utf8_lossy(contents);
    let mut shown: String = text.chars().take(PREVIEW_CHARS).collect();
    if text.chars().nth(PREVIEW_CHARS).is_some() {
        shown.push_str("...");
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::{Call, FakeHost};

    #[test]
    fn test_marker_round_trips_for_both_engines() {
        for engine in [Engine::SingBox, Engine::Hub] {
            assert_eq!(
                Engine::from_marker(engine.marker().as_bytes()).unwrap(),
                engine
            );
            assert_eq!(engine.name().parse::<Engine>().unwrap(), engine);
            assert_eq!(engine.marker(), format!("{engine}\n"));
            assert_eq!(engine.other().other(), engine);
        }
        assert_eq!(Engine::Hub.marker(), "hub\n");
        assert_eq!(Engine::SingBox.marker(), "sing-box\n");
        assert_eq!(Engine::Hub.unit(), "groupn-hub.service");
        assert_eq!(Engine::SingBox.unit(), "sing-box.service");
    }

    #[test]
    fn test_read_defaults_to_sing_box_without_a_marker() {
        assert_eq!(Engine::read(&FakeHost::default()).unwrap(), Engine::SingBox);
    }

    #[test]
    fn test_write_then_read_follows_the_marker_each_time() {
        let host = FakeHost::default();
        Engine::Hub.write(&host).unwrap();
        assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("hub\n"));
        assert_eq!(host.mode(ENGINE_MARKER), Some(FileMode::Public));
        assert_eq!(Engine::read(&host).unwrap(), Engine::Hub);
        Engine::SingBox.write(&host).unwrap();
        assert_eq!(Engine::read(&host).unwrap(), Engine::SingBox);
        assert_eq!(
            host.take_calls(),
            [
                Call::Write(ENGINE_MARKER.into()),
                Call::Write(ENGINE_MARKER.into())
            ]
        );
    }

    #[test]
    fn test_read_refuses_any_other_content_with_a_short_preview() {
        for wrong in ["", "hub", "Hub\n", "hub\nhub\n", "sing-box\r\n", "both\n"] {
            let host = FakeHost::default().with_file(ENGINE_MARKER, wrong);
            assert!(
                matches!(Engine::read(&host), Err(Error::EngineMarker { .. })),
                "{wrong:?}"
            );
        }
        let long = format!("{}\n", "x".repeat(500));
        let host = FakeHost::default().with_file(ENGINE_MARKER, &long);
        let message = Engine::read(&host).unwrap_err().to_string();
        assert!(message.contains(ENGINE_MARKER));
        assert!(message.contains("..."));
        assert!(message.len() < 200, "{message}");
    }

    #[test]
    fn test_from_str_refuses_an_unknown_name() {
        assert!("sing_box".parse::<Engine>().is_err());
        assert!("".parse::<Engine>().is_err());
    }

    #[test]
    fn test_reload_goes_to_the_engines_own_unit() {
        let host = FakeHost::default();
        Engine::SingBox.reload(&host).unwrap();
        Engine::Hub.reload(&host).unwrap();
        assert_eq!(host.take_calls(), [Call::ReloadSingBox, Call::ReloadHub]);
    }
}
