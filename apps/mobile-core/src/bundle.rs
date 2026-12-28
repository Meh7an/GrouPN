//! What a bundle holds, read before it is imported (M4.2): the review screen shows it, and a
//! bundle made for another device is refused with what it is for.

use shared::{ClientProfile, DeviceKind, bundle::BundleFile};

use crate::{CoreError, ExitRoute};

/// The kind of device a bundle was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BundleKind {
    /// A phone running GrouPN: the only kind this app imports.
    GroupnPhone,
    /// A phone running the sing-box app.
    SingBoxPhone,
    /// A computer (a node).
    Computer,
}

/// A bundle's device, as the review screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BundlePreview {
    pub name: String,
    pub kind: BundleKind,
    /// The device's overlay address.
    pub address: String,
    /// The exit routes it can use.
    pub exits: Vec<ExitRoute>,
}

/// The hub a bundle is from, as an import would take it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HubPreview {
    pub id: String,
    /// The name it has already, or the one it would get.
    pub name: String,
    /// Whether this phone has the hub already, so an import replaces its keys and address.
    pub replaces: bool,
}

/// What an import did.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HubImport {
    pub id: String,
    pub name: String,
    /// Whether it is the selected hub: the first one, or the selected one replaced.
    pub selected: bool,
    /// Whether it replaced a hub the user had left on. One that is the selected hub is off
    /// after the import; any other goes on by itself.
    pub was_on: bool,
}

/// Reads a bundle (a `.groupn` file's bytes or a scanned code's text) without importing it.
///
/// # Errors
/// [`CoreError::Invalid`] for bytes that are not a GrouPN bundle.
#[uniffi::export]
pub fn preview_bundle(bundle: Vec<u8>) -> Result<BundlePreview, CoreError> {
    Ok(preview(&read(&bundle)?))
}

/// The profile of a bundle made for a GrouPN phone.
///
/// # Errors
/// [`CoreError::Invalid`] for bytes that are not a bundle, or a bundle for another device.
pub(crate) fn phone_profile(bundle: &[u8]) -> Result<ClientProfile, CoreError> {
    let profile = read(bundle)?;
    let preview = preview(&profile);
    if preview.kind != BundleKind::GroupnPhone {
        return Err(CoreError::Invalid {
            reason: format!(
                "the bundle is for {}, not a phone running GrouPN",
                preview.name
            ),
        });
    }
    Ok(profile)
}

fn read(bundle: &[u8]) -> Result<ClientProfile, CoreError> {
    BundleFile::read(bundle).map_err(|_| CoreError::Invalid {
        reason: "not a GrouPN device bundle".to_owned(),
    })
}

fn preview(profile: &ClientProfile) -> BundlePreview {
    let peer = &profile.peer;
    let kind = match peer.kind() {
        DeviceKind::Node => BundleKind::Computer,
        DeviceKind::App if peer.is_groupn_phone() => BundleKind::GroupnPhone,
        DeviceKind::App => BundleKind::SingBoxPhone,
    };
    BundlePreview {
        name: peer.name().to_string(),
        kind,
        address: profile.address().to_string(),
        exits: profile.exits().into_iter().map(Into::into).collect(),
    }
}
