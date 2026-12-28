//! Finding a newer GrouPN release for the app to install, and downloading it (M2.7). Only the
//! build the app updates itself with has this module: Google Play's leaves the `updater` feature
//! out.

use std::{
    fmt, io,
    net::IpAddr,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    sync::Arc,
};

use tokio::{net::TcpSocket, runtime};
use transport::{Bind, Client, Resolve};
use update_core::{
    NewestError, Release,
    fetch::{FetchError, Fetcher},
    release::{self, Digest, Version},
};

/// The network the app chose for the updater, which its sockets and names stay on.
#[uniffi::export(with_foreign)]
pub trait UpdateNetwork: Send + Sync {
    /// `Network.bindSocket(fd)`: whether the socket now uses that network.
    fn bind(&self, fd: i32) -> bool;

    /// `Network.getAllByName(host)`: the addresses as text, none when there are none. While the
    /// VPN is up, the phone's own resolver may answer with addresses only the VPN knows.
    fn resolve(&self, host: String) -> Vec<String>;
}

/// Follows a download.
#[uniffi::export(with_foreign)]
pub trait DownloadWatch: Send + Sync {
    /// The bytes here so far, and how many there will be when the server says; false stops the
    /// download.
    fn progress(&self, taken: u64, total: Option<u64>) -> bool;
}

/// The newest published release, its signature checked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewestRelease {
    pub version: String,
    /// Whether it is newer than the app that asked.
    pub newer: bool,
    /// How many bytes its APK has, when it is newer and the server says so.
    pub size: Option<u64>,
}

/// A newer release's APK on the phone, its checksum checked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DownloadedRelease {
    pub version: String,
    pub path: String,
}

/// Why a release was not found or not downloaded.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum UpdateError {
    /// The release is not signed with GrouPN's release key.
    Unsigned { reason: String },
    /// The release has no APK newer than the app, or its APK is not the one that was signed.
    WrongFile { reason: String },
    /// It could not be read; a later try may work.
    Failed { reason: String },
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Self::Unsigned { reason } | Self::WrongFile { reason } | Self::Failed { reason }) =
            self;
        f.write_str(reason)
    }
}

impl std::error::Error for UpdateError {}

impl From<NewestError> for UpdateError {
    fn from(error: NewestError) -> Self {
        let reason = error.to_string();
        if error.is_refusal() {
            Self::Unsigned { reason }
        } else {
            Self::Failed { reason }
        }
    }
}

impl From<FetchError> for UpdateError {
    fn from(error: FetchError) -> Self {
        let reason = error.to_string();
        match error {
            FetchError::Checksum(_) => Self::WrongFile { reason },
            _ => Self::Failed { reason },
        }
    }
}

impl From<io::Error> for UpdateError {
    fn from(error: io::Error) -> Self {
        Self::Failed {
            reason: error.to_string(),
        }
    }
}

/// Reads the newest release over `network`, for the app at `app_version`. It needs no
/// [`Core`](crate::Core), and blocks until the answer.
///
/// # Errors
/// [`UpdateError`].
#[uniffi::export]
pub fn newest_release(
    network: Arc<dyn UpdateNetwork>,
    app_version: &str,
) -> Result<NewestRelease, UpdateError> {
    let installed = parse(app_version)?;
    let fetcher = fetcher(&network, app_version);
    blocking(async {
        let release = update_core::newest(&fetcher).await?;
        let newer = release.version > installed;
        let mut size = None;
        if newer {
            let Apk { url, .. } = apk(&release, installed)?;
            size = fetcher.length(&url).await.ok().flatten();
        }
        Ok(NewestRelease {
            version: release.version.to_string(),
            newer,
            size,
        })
    })
}

/// Downloads the newest release's APK into `folder`, over `network`, for the app at
/// `app_version`, and checks it. It blocks until it is done, and leaves no file when it fails.
///
/// # Errors
/// [`UpdateError`], [`UpdateError::Failed`] when `watch` stopped it.
#[uniffi::export]
pub fn download_release(
    network: Arc<dyn UpdateNetwork>,
    app_version: &str,
    folder: &str,
    watch: Arc<dyn DownloadWatch>,
) -> Result<DownloadedRelease, UpdateError> {
    let installed = parse(app_version)?;
    let fetcher = fetcher(&network, app_version);
    blocking(async {
        let release = update_core::newest(&fetcher).await?;
        let apk = apk(&release, installed)?;
        let path: PathBuf = Path::new(folder).join(&apk.name);
        fetcher
            .file_watched(&apk.url, &path, &apk.digest, &|taken, total| {
                watch.progress(taken, total)
            })
            .await?;
        Ok(DownloadedRelease {
            version: release.version.to_string(),
            path: path.to_string_lossy().into_owned(),
        })
    })
}

fn parse(app_version: &str) -> Result<Version, UpdateError> {
    app_version
        .parse()
        .map_err(|error: release::ReleaseError| UpdateError::Failed {
            reason: error.to_string(),
        })
}

fn fetcher(network: &Arc<dyn UpdateNetwork>, app_version: &str) -> Fetcher {
    let client = Client::new(None);
    let kept = Arc::clone(network);
    let bind: Bind = Arc::new(move |socket: &TcpSocket, _| {
        if kept.bind(socket.as_raw_fd()) {
            Ok(())
        } else {
            Err(io::Error::other("the update's network is gone"))
        }
    });
    client.set_bind(Some(bind));
    let kept = Arc::clone(network);
    let resolve: Resolve = Arc::new(move |host| addresses(&kept.resolve(host.to_owned())));
    client.set_resolve(Some(resolve));
    let agent = format!("groupn-android/{app_version}");
    Fetcher::direct(client, update_core::web_roots(), agent)
}

fn addresses(found: &[String]) -> io::Result<Vec<IpAddr>> {
    found
        .iter()
        .map(|address| address.parse().map_err(io::Error::other))
        .collect()
}

fn blocking<T>(work: impl Future<Output = Result<T, UpdateError>>) -> Result<T, UpdateError> {
    runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(work)
}

struct Apk {
    name: String,
    url: String,
    digest: Digest,
}

/// The APK of a release newer than the one installed.
fn apk(release: &Release, installed: Version) -> Result<Apk, UpdateError> {
    let version = release.version;
    if version <= installed {
        return Err(UpdateError::WrongFile {
            reason: format!("release {version} is not newer than {installed}"),
        });
    }
    let (name, digest) =
        release::select_apk(&release.sums, version).map_err(|error| UpdateError::WrongFile {
            reason: error.to_string(),
        })?;
    Ok(Apk {
        url: update_core::file_url(version, &name),
        name,
        digest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALLED: Version = Version::new(0, 3, 0);

    fn release(version: Version, file: &str) -> Release {
        Release {
            version,
            sums: [(file.to_owned(), [0xab; 32])].into(),
        }
    }

    #[test]
    fn test_a_newer_release_gives_its_apk() {
        let newer = release(Version::new(0, 3, 1), "GrouPN-0.3.1-arm64.apk");
        let apk = apk(&newer, INSTALLED).unwrap();
        assert_eq!(apk.name, "GrouPN-0.3.1-arm64.apk");
        assert!(apk.url.ends_with("/download/v0.3.1/GrouPN-0.3.1-arm64.apk"));
        assert_eq!(apk.digest, [0xab; 32]);
    }

    #[test]
    fn test_an_older_or_equal_release_or_one_with_no_apk_is_a_wrong_file() {
        for found in [
            release(Version::new(0, 2, 9), "GrouPN-0.2.9-arm64.apk"),
            release(INSTALLED, "GrouPN-0.3.0-arm64.apk"),
            release(Version::new(0, 3, 1), "GrouPN-0.3.1.pkg"),
        ] {
            let refused = apk(&found, INSTALLED).err();
            assert!(matches!(refused, Some(UpdateError::WrongFile { .. })));
        }
    }

    #[test]
    fn test_errors_tell_a_refused_release_from_one_not_read() {
        let unsigned = UpdateError::from(NewestError::Unsigned);
        assert!(matches!(unsigned, UpdateError::Unsigned { .. }));
        let unread = UpdateError::from(NewestError::Sums(FetchError::Redirects));
        assert!(matches!(unread, UpdateError::Failed { .. }));
        let changed = UpdateError::from(FetchError::Checksum("GrouPN.apk".to_owned()));
        assert!(matches!(changed, UpdateError::WrongFile { .. }));
        let stopped = UpdateError::from(FetchError::Cancelled);
        assert!(matches!(stopped, UpdateError::Failed { .. }));
    }

    #[test]
    fn test_the_networks_addresses_are_read_and_a_bad_one_fails() {
        let found = ["192.0.2.7".to_owned(), "2001:db8::7".to_owned()];
        assert_eq!(addresses(&found).unwrap().len(), 2);
        assert!(addresses(&["github.com".to_owned()]).is_err());
    }

    #[test]
    fn test_an_app_version_that_is_no_release_fails_before_the_network() {
        struct Unused;
        impl UpdateNetwork for Unused {
            fn bind(&self, _fd: i32) -> bool {
                unreachable!("no socket is made")
            }

            fn resolve(&self, _host: String) -> Vec<String> {
                unreachable!("no name is looked up")
            }
        }
        let refused = newest_release(Arc::new(Unused), "0.3");
        assert!(matches!(refused, Err(UpdateError::Failed { .. })));
    }
}
