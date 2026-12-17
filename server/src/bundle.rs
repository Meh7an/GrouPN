//! What the signed `ExportBundle` action hands out (Mehran, 2026-12-04): a node, and a phone
//! running GrouPN's app (M4.2), gets one `.groupn` file holding its [`ClientProfile`]
//! (`shared::bundle`); a sing-box phone its sing-box profiles, as gen.py makes them.

use std::fmt;

use diesel::SqliteConnection;
use overlay_core::GeneratedFile;
use shared::{
    ClientProfile, DeviceKind, PeerName, RuleLists,
    api::ApiError,
    bundle::{BUNDLE_EXTENSION, BundleFile},
};

use crate::{error::Error, render};

/// A peer's bundle. It holds the peer's private key and UUID: `Debug` prints names only.
#[derive(Clone, PartialEq, Eq)]
pub enum Bundle {
    /// A node's or a GrouPN phone's `.groupn` file.
    Node { file_name: String, contents: String },
    /// `clients/<name>/sing-box-*.json`, for the sing-box app.
    Phone { files: Vec<GeneratedFile> },
}

impl fmt::Debug for Bundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Node { file_name, .. } => f
                .debug_struct("Node")
                .field("file_name", file_name)
                .finish_non_exhaustive(),
            Self::Phone { files } => f.debug_struct("Phone").field("files", files).finish(),
        }
    }
}

/// The profile of the active peer `name`, as gen.py derives it from the whole overlay.
///
/// # Errors
/// [`ApiError::PeerNotFound`] as [`Error::Refused`]; otherwise as [`render::deployment`].
pub fn client_profile(
    conn: &mut SqliteConnection,
    name: &PeerName,
) -> Result<ClientProfile, Error> {
    let deployment = render::deployment(conn)?;
    let peer = deployment
        .peers()
        .iter()
        .find(|peer| peer.name() == name)
        .ok_or_else(|| Error::Refused(ApiError::PeerNotFound { name: name.clone() }))?;
    Ok(deployment.client_profile(peer)?)
}

/// Makes the bundle of the active peer `name`, with no routing rules (each device keeps its
/// own).
///
/// # Errors
/// As [`client_profile`], and [`Error::Render`] when a file cannot be encoded.
pub fn export_bundle(conn: &mut SqliteConnection, name: &PeerName) -> Result<Bundle, Error> {
    let profile = client_profile(conn, name)?;
    if profile.peer.kind() == DeviceKind::App && !profile.peer.is_groupn_phone() {
        return Ok(Bundle::Phone {
            files: overlay_core::client_files(&profile, &RuleLists::new())?,
        });
    }
    Ok(Bundle::Node {
        file_name: format!("{name}.{BUNDLE_EXTENSION}"),
        contents: encode_node_bundle(profile)?,
    })
}

/// Writes a node bundle file: pretty JSON with a final newline.
///
/// # Errors
/// [`Error::Render`] if the profile cannot be encoded.
pub fn encode_node_bundle(profile: ClientProfile) -> Result<String, Error> {
    Ok(BundleFile::new(profile)
        .to_json()
        .map_err(overlay_core::Error::Json)?)
}

#[cfg(test)]
mod tests {
    use overlay_core::Deployment;
    use shared::{Peer, ServerSettings, ServerState};

    use super::*;
    use crate::testing::{case_file, imported};

    fn name(text: &str) -> PeerName {
        text.parse().unwrap()
    }

    /// The profile gen.py's own inputs give, without the database.
    fn golden_profile(case: &str, peer: &str) -> ClientProfile {
        #[derive(serde::Deserialize)]
        struct Input {
            settings: ServerSettings,
            peers: Vec<Peer>,
        }
        let input: Input = serde_json::from_str(&case_file(case, "input.json")).unwrap();
        let state = ServerState::from_json(&case_file(case, "state.json")).unwrap();
        let deployment = Deployment::new(input.settings, input.peers, state).unwrap();
        let peer = deployment
            .peers()
            .iter()
            .find(|candidate| candidate.name().as_str() == peer)
            .unwrap()
            .clone();
        deployment.client_profile(&peer).unwrap()
    }

    #[test]
    fn test_node_bundle_holds_the_profile_gen_py_would_make() {
        let case = "cdn-edge-subnets";
        let (mut db, _) = imported(case);
        let Bundle::Node {
            file_name,
            contents,
        } = export_bundle(&mut db.conn, &name("lab-05")).unwrap()
        else {
            panic!("expected a node bundle");
        };
        assert_eq!(file_name, "lab-05.groupn");
        assert!(contents.ends_with("}\n"));
        let profile = BundleFile::read(contents.as_bytes()).unwrap();
        assert_eq!(profile, golden_profile(case, "lab-05"));
    }

    #[test]
    fn test_phone_bundle_is_gen_py_sing_box_profiles() {
        let case = "cdn-edge-subnets";
        let (mut db, _) = imported(case);
        let Bundle::Phone { files } = export_bundle(&mut db.conn, &name("phone-03")).unwrap()
        else {
            panic!("expected a phone bundle");
        };
        assert_eq!(files.len(), 6);
        for file in &files {
            assert!(
                file.path.starts_with("clients/phone-03/sing-box-"),
                "{}",
                file.path
            );
            assert_eq!(file.contents, case_file(case, &file.path), "{}", file.path);
        }
    }

    #[test]
    fn test_groupn_phone_bundle_is_one_groupn_file() {
        use diesel::{ExpressionMethods, QueryDsl, RunQueryDsl};

        use crate::db::schema::peers;

        let case = "cdn-edge-subnets";
        let (mut db, _) = imported(case);
        diesel::update(peers::table.filter(peers::name.eq(name("phone-03"))))
            .set(peers::phone_app.eq(shared::PhoneApp::Groupn))
            .execute(&mut db.conn)
            .unwrap();
        let Bundle::Node {
            file_name,
            contents,
        } = export_bundle(&mut db.conn, &name("phone-03")).unwrap()
        else {
            panic!("expected one .groupn file");
        };
        assert_eq!(file_name, "phone-03.groupn");
        let mut golden = golden_profile(case, "phone-03");
        golden.peer = golden.peer.with_phone_app(shared::PhoneApp::Groupn);
        assert_eq!(BundleFile::read(contents.as_bytes()).unwrap(), golden);
    }

    #[test]
    fn test_bundle_of_unknown_peer_is_not_found_and_debug_hides_keys() {
        let (mut db, _) = imported("base");
        assert!(matches!(
            export_bundle(&mut db.conn, &name("nobody")),
            Err(Error::Refused(ApiError::PeerNotFound { .. }))
        ));
        let bundle = export_bundle(&mut db.conn, &name("desk-01")).unwrap();
        let profile = client_profile(&mut db.conn, &name("desk-01")).unwrap();
        let debug = format!("{bundle:?}");
        assert!(debug.contains("desk-01.groupn"));
        assert!(!debug.contains(profile.wg_private_key.expose_text().as_str()));
    }
}
