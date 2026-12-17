//! A GrouPN phone's bundle as a QR code (v0.2 M4.2): the compact `.groupn` JSON in byte mode at
//! error correction M, so the app reads it with the same parser as a bundle file.

use contract::v1;
use qrcode::{Color, EcLevel, QrCode};
use shared::bundle::BundleFile;

/// Why a bundle has no QR code.
#[derive(Debug, thiserror::Error)]
pub enum QrError {
    #[error("cannot encode the bundle: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the bundle does not fit a QR code: {0}")]
    Qr(#[from] qrcode::types::QrError),
}

/// The QR code of `bundle`, its modules row by row, one byte each (1 dark).
///
/// # Errors
/// [`QrError`] when the bundle cannot be encoded or is too large for a QR code.
pub fn bundle_qr(bundle: &BundleFile) -> Result<v1::QrCode, QrError> {
    let json = serde_json::to_vec(bundle)?;
    let code = QrCode::with_error_correction_level(json, EcLevel::M)?;
    let modules = code
        .to_colors()
        .into_iter()
        .map(|color| u8::from(color == Color::Dark))
        .collect();
    Ok(v1::QrCode {
        size: u32::try_from(code.width()).unwrap_or(u32::MAX),
        modules,
    })
}

#[cfg(test)]
mod tests {
    use shared::{DeviceKind, Peer, PhoneApp};

    use super::*;
    use crate::fake::sample_profile;

    #[test]
    fn test_bundle_qr_is_square_and_holds_the_bundle_json() {
        let mut phone = sample_profile();
        phone.peer = Peer::new(
            "phone-04".parse().unwrap(),
            DeviceKind::App,
            phone.peer.host(),
            Vec::new(),
        )
        .unwrap()
        .with_phone_app(PhoneApp::Groupn);
        let bundle = BundleFile::new(phone);
        let qr = bundle_qr(&bundle).unwrap();
        let size = usize::try_from(qr.size).unwrap();
        assert_eq!(qr.modules.len(), size * size);
        assert!(qr.modules.iter().all(|module| *module <= 1));
        let json = serde_json::to_vec(&bundle).unwrap();
        assert!(json.len() < 1500, "{} bytes", json.len());
        assert_eq!(BundleFile::read(&json).unwrap(), bundle.profile);
    }
}
