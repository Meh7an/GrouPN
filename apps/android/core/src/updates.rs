//! Finding a newer GrouPN release for the app to install (M2.7). Only the build the app updates
//! itself with has this module: Google Play's leaves the `updater` feature out.

use std::{io, os::fd::AsRawFd, sync::Arc};

use tokio::{net::TcpSocket, runtime};
use transport::{Bind, Client};
use update_core::{NewestError, Release, fetch::Fetcher, release};

use crate::CoreError;

/// Puts the updater's sockets on the network the app chose for them.
#[uniffi::export(with_foreign)]
pub trait UpdateNetwork: Send + Sync {
    /// `Network.bindSocket(fd)`: whether the socket now uses that network.
    fn bind(&self, fd: i32) -> bool;
}

/// The newest published release, its signature checked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewestRelease {
    pub version: String,
    /// The release's APK, by its file name.
    pub apk: String,
}

/// Reads the newest release over `network`, for the app at `app_version`. It needs no
/// [`Core`](crate::Core), and blocks until the answer.
///
/// # Errors
/// [`CoreError::Invalid`] for a release that is not signed with GrouPN's release key or has no
/// APK, [`CoreError::Failed`] when it could not be read.
#[uniffi::export]
pub fn newest_release(
    network: Arc<dyn UpdateNetwork>,
    app_version: &str,
) -> Result<NewestRelease, CoreError> {
    let client = Client::new(None);
    let bind: Bind = Arc::new(move |socket: &TcpSocket, _| {
        if network.bind(socket.as_raw_fd()) {
            Ok(())
        } else {
            Err(io::Error::other("the update's network is gone"))
        }
    });
    client.set_bind(Some(bind));
    let agent = format!("groupn-android/{app_version}");
    let fetcher = Fetcher::new(client, update_core::web_roots(), agent);
    let runtime = runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    newest(runtime.block_on(update_core::newest(&fetcher)))
}

fn newest(found: Result<Release, NewestError>) -> Result<NewestRelease, CoreError> {
    let Release { version, sums } = found.map_err(|error| {
        let reason = error.to_string();
        if error.is_refusal() {
            CoreError::Invalid { reason }
        } else {
            CoreError::Failed { reason }
        }
    })?;
    let (apk, _) = release::select_apk(&sums, version).map_err(|error| CoreError::Invalid {
        reason: error.to_string(),
    })?;
    Ok(NewestRelease {
        version: version.to_string(),
        apk,
    })
}

#[cfg(test)]
mod tests {
    use update_core::{fetch::FetchError, release::Version};

    use super::*;

    fn release(file: &str) -> Release {
        Release {
            version: Version::new(0, 3, 1),
            sums: [(file.to_owned(), [0xab; 32])].into(),
        }
    }

    #[test]
    fn test_a_signed_release_names_its_version_and_apk() {
        let found = newest(Ok(release("GrouPN-0.3.1-arm64.apk"))).unwrap();
        assert_eq!(found.version, "0.3.1");
        assert_eq!(found.apk, "GrouPN-0.3.1-arm64.apk");
    }

    #[test]
    fn test_an_unsigned_release_or_one_with_no_apk_is_invalid() {
        for found in [Err(NewestError::Unsigned), Ok(release("GrouPN-0.3.1.pkg"))] {
            assert!(matches!(newest(found), Err(CoreError::Invalid { .. })));
        }
    }

    #[test]
    fn test_a_release_that_was_not_read_failed() {
        let found = newest(Err(NewestError::Sums(FetchError::Redirects)));
        assert!(matches!(found, Err(CoreError::Failed { .. })));
    }
}
