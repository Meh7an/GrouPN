//! What a release holds and which of its files fit this device. A release names its files by
//! version, so the signed `SHA256SUMS` alone says what there is: no API call is needed.

use std::{collections::BTreeMap, fmt, str::FromStr};

/// The trusted comment the release workflow signs `SHA256SUMS` with, before the version.
pub const TRUSTED_PREFIX: &str = "groupn-release ";

/// A release version, `X.Y.Z`; the MSI takes no other shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

impl FromStr for Version {
    type Err = ReleaseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || ReleaseError::Version(text.to_owned());
        let mut parts = text.split('.').map(|part| {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(bad());
            }
            part.parse::<u32>().map_err(|_| bad())
        });
        let version = Self::new(
            parts.next().ok_or_else(bad)??,
            parts.next().ok_or_else(bad)??,
            parts.next().ok_or_else(bad)??,
        );
        if parts.next().is_some() {
            return Err(bad());
        }
        Ok(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Why a release cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReleaseError {
    #[error("{0:?} is not an X.Y.Z version")]
    Version(String),
    #[error("the signed comment {0:?} names no GrouPN release")]
    Comment(String),
    #[error("SHA256SUMS line {0} is not a checksum and a file name")]
    Line(usize),
    #[error("SHA256SUMS lists {0} twice")]
    Twice(String),
    #[error("release {version} has no {name}")]
    Missing { version: Version, name: String },
    #[error("there is no build of GrouPN for this device")]
    NoBuild,
}

/// The version a signed comment names: `groupn-release X.Y.Z`.
///
/// # Errors
/// [`ReleaseError::Comment`] or [`ReleaseError::Version`].
pub fn signed_version(comment: &str) -> Result<Version, ReleaseError> {
    comment
        .trim()
        .strip_prefix(TRUSTED_PREFIX)
        .ok_or_else(|| ReleaseError::Comment(comment.to_owned()))?
        .parse()
}

/// A file's SHA-256.
pub type Digest = [u8; 32];

/// `SHA256SUMS` as `sha256sum` writes it: a hex digest, two spaces (or a space and `*`), the
/// file name.
///
/// # Errors
/// [`ReleaseError::Line`] or [`ReleaseError::Twice`].
pub fn parse_sums(text: &str) -> Result<BTreeMap<String, Digest>, ReleaseError> {
    let mut sums = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let bad = || ReleaseError::Line(index + 1);
        let (hex, rest) = line.split_at_checked(64).ok_or_else(bad)?;
        let name = rest
            .strip_prefix("  ")
            .or_else(|| rest.strip_prefix(" *"))
            .ok_or_else(bad)?;
        if name.is_empty() || name.contains(['/', '\\']) {
            return Err(bad());
        }
        let digest = decode_hex(hex).ok_or_else(bad)?;
        if sums.insert(name.to_owned(), digest).is_some() {
            return Err(ReleaseError::Twice(name.to_owned()));
        }
    }
    Ok(sums)
}

fn decode_hex(hex: &str) -> Option<Digest> {
    let mut digest = [0; 32];
    for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks(2)) {
        let pair = std::str::from_utf8(pair).ok()?;
        *byte = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(digest)
}

/// How GrouPN was installed on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    Msi,
    Pkg,
    Deb,
    Rpm,
}

impl Package {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Msi => "msi",
            Self::Pkg => "pkg",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
        }
    }
}

/// The processor this agent was built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X64,
    Arm64,
}

impl Arch {
    /// This build's.
    pub const fn current() -> Option<Self> {
        if cfg!(target_arch = "x86_64") {
            Some(Self::X64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Self::Arm64)
        } else {
            None
        }
    }
}

/// What this device runs: the package type, the processor, and on Linux whether the desktop
/// app's package sits beside the agent's (it needs the same version, so both go together).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Device {
    pub package: Package,
    pub arch: Arch,
    pub desktop: bool,
}

/// The files of release `version` this device installs, in the order the installer takes them,
/// with their checksums.
///
/// # Errors
/// [`ReleaseError::NoBuild`] when no build fits, [`ReleaseError::Missing`] when the release
/// lacks a file this device needs.
pub fn select(
    sums: &BTreeMap<String, Digest>,
    version: Version,
    device: Device,
) -> Result<Vec<(String, Digest)>, ReleaseError> {
    file_names(version, device)?
        .into_iter()
        .map(|name| listed(sums, version, name))
        .collect()
}

/// Release `version`'s Android APK, with its checksum. Phones take one file for every build.
///
/// # Errors
/// [`ReleaseError::Missing`] when the release has no APK.
pub fn select_apk(
    sums: &BTreeMap<String, Digest>,
    version: Version,
) -> Result<(String, Digest), ReleaseError> {
    listed(sums, version, format!("GrouPN-{version}-arm64.apk"))
}

fn listed(
    sums: &BTreeMap<String, Digest>,
    version: Version,
    name: String,
) -> Result<(String, Digest), ReleaseError> {
    match sums.get(&name) {
        Some(digest) => Ok((name, *digest)),
        None => Err(ReleaseError::Missing { version, name }),
    }
}

fn file_names(version: Version, device: Device) -> Result<Vec<String>, ReleaseError> {
    let names = match (device.package, device.arch) {
        (Package::Msi, Arch::X64) => vec![format!("GrouPN-{version}-x64.msi")],
        (Package::Msi, Arch::Arm64) => vec![format!("GrouPN-{version}-arm64.msi")],
        (Package::Pkg, Arch::Arm64) => vec![format!("GrouPN-{version}.pkg")],
        (Package::Pkg, Arch::X64) => return Err(ReleaseError::NoBuild),
        (Package::Deb, arch) => {
            let arch = match arch {
                Arch::X64 => "amd64",
                Arch::Arm64 => "arm64",
            };
            let mut names = vec![format!("groupn_{version}-1_{arch}.deb")];
            if device.desktop {
                names.push(format!("groupn-desktop_{version}-1_{arch}.deb"));
            }
            names
        }
        (Package::Rpm, arch) => {
            let arch = match arch {
                Arch::X64 => "x86_64",
                Arch::Arm64 => "aarch64",
            };
            let mut names = vec![format!("groupn-{version}-1.{arch}.rpm")];
            if device.desktop {
                names.push(format!("groupn-desktop-{version}-1.{arch}.rpm"));
            }
            names
        }
    };
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMS: &str = "\
1111111111111111111111111111111111111111111111111111111111111111  GrouPN-0.2.0-arm64.msi
2222222222222222222222222222222222222222222222222222222222222222  GrouPN-0.2.0-x64.msi
3333333333333333333333333333333333333333333333333333333333333333  GrouPN-0.2.0.pkg
4444444444444444444444444444444444444444444444444444444444444444  groupn-0.2.0-1.aarch64.rpm
5555555555555555555555555555555555555555555555555555555555555555  groupn-0.2.0-1.x86_64.rpm
6666666666666666666666666666666666666666666666666666666666666666  groupn-desktop-0.2.0-1.x86_64.rpm
7777777777777777777777777777777777777777777777777777777777777777  groupn-desktop_0.2.0-1_amd64.deb
8888888888888888888888888888888888888888888888888888888888888888  groupn_0.2.0-1_amd64.deb
9999999999999999999999999999999999999999999999999999999999999999  groupn_0.2.0-1_arm64.deb
";

    const V020: Version = Version::new(0, 2, 0);

    fn device(package: Package, arch: Arch, desktop: bool) -> Device {
        Device {
            package,
            arch,
            desktop,
        }
    }

    fn names(device: Device) -> Result<Vec<String>, ReleaseError> {
        let sums = parse_sums(SUMS).unwrap();
        select(&sums, V020, device).map(|files| files.into_iter().map(|(name, _)| name).collect())
    }

    #[test]
    fn test_version_order_is_numeric_not_textual() {
        let older: Version = "0.9.10".parse().unwrap();
        let newer: Version = "0.10.2".parse().unwrap();
        assert!(older < newer);
        assert!("0.2.0".parse::<Version>().unwrap() > "0.1.99".parse().unwrap());
        assert_eq!(newer.to_string(), "0.10.2");
    }

    #[test]
    fn test_version_other_shapes_are_refused() {
        for text in [
            "",
            "0.2",
            "0.2.0.1",
            "v0.2.0",
            "0.2.0-test.1",
            "0..1",
            "0.2.x",
            "+1.0.0",
        ] {
            assert!(text.parse::<Version>().is_err(), "{text:?} was taken");
        }
    }

    #[test]
    fn test_signed_version_reads_the_comment() {
        assert_eq!(signed_version("groupn-release 0.2.0"), Ok(V020));
        assert!(matches!(
            signed_version("timestamp:1 file:SHA256SUMS hashed"),
            Err(ReleaseError::Comment(_))
        ));
        assert!(signed_version("groupn-release 0.2").is_err());
    }

    #[test]
    fn test_sums_parse_both_sha256sum_modes() {
        let text = format!("{}  a.msi\n{} *b.pkg\n", "ab".repeat(32), "0F".repeat(32));
        let sums = parse_sums(&text).unwrap();
        assert_eq!(sums["a.msi"], [0xab; 32]);
        assert_eq!(sums["b.pkg"], [0x0f; 32]);
    }

    #[test]
    fn test_sums_bad_lines_are_refused() {
        let hex = "ab".repeat(32);
        assert_eq!(parse_sums("abc  a.msi\n"), Err(ReleaseError::Line(1)));
        assert_eq!(
            parse_sums(&format!("{hex} a.msi\n")),
            Err(ReleaseError::Line(1))
        );
        assert_eq!(
            parse_sums(&format!("{hex}  ../a.msi\n")),
            Err(ReleaseError::Line(1))
        );
        assert_eq!(
            parse_sums(&format!("{}  a.msi\n", "zz".repeat(32))),
            Err(ReleaseError::Line(1))
        );
        assert_eq!(
            parse_sums(&format!("{hex}  a.msi\n{hex}  a.msi\n")),
            Err(ReleaseError::Twice("a.msi".to_owned()))
        );
    }

    #[test]
    fn test_select_picks_each_device_its_files() {
        let cases = [
            (
                device(Package::Msi, Arch::X64, false),
                vec!["GrouPN-0.2.0-x64.msi"],
            ),
            (
                device(Package::Msi, Arch::Arm64, false),
                vec!["GrouPN-0.2.0-arm64.msi"],
            ),
            (
                device(Package::Pkg, Arch::Arm64, false),
                vec!["GrouPN-0.2.0.pkg"],
            ),
            (
                device(Package::Deb, Arch::Arm64, false),
                vec!["groupn_0.2.0-1_arm64.deb"],
            ),
            (
                device(Package::Deb, Arch::X64, true),
                vec![
                    "groupn_0.2.0-1_amd64.deb",
                    "groupn-desktop_0.2.0-1_amd64.deb",
                ],
            ),
            (
                device(Package::Rpm, Arch::X64, true),
                vec![
                    "groupn-0.2.0-1.x86_64.rpm",
                    "groupn-desktop-0.2.0-1.x86_64.rpm",
                ],
            ),
            (
                device(Package::Rpm, Arch::Arm64, false),
                vec!["groupn-0.2.0-1.aarch64.rpm"],
            ),
        ];
        for (device, expected) in cases {
            assert_eq!(names(device).unwrap(), expected, "{device:?}");
        }
    }

    #[test]
    fn test_select_apk_takes_the_releases_own_apk_only() {
        let name = "GrouPN-0.2.0-arm64.apk".to_owned();
        let sums = parse_sums(&format!("{}  {name}\n", "ab".repeat(32))).unwrap();
        assert_eq!(select_apk(&sums, V020), Ok((name.clone(), [0xab; 32])));
        assert_eq!(
            select_apk(&parse_sums(SUMS).unwrap(), V020),
            Err(ReleaseError::Missing {
                version: V020,
                name
            })
        );
        assert!(select_apk(&sums, Version::new(0, 2, 1)).is_err());
    }

    #[test]
    fn test_select_a_missing_file_or_build_is_refused() {
        assert_eq!(
            names(device(Package::Rpm, Arch::Arm64, true)),
            Err(ReleaseError::Missing {
                version: V020,
                name: "groupn-desktop-0.2.0-1.aarch64.rpm".to_owned()
            })
        );
        assert_eq!(
            names(device(Package::Pkg, Arch::X64, false)),
            Err(ReleaseError::NoBuild)
        );
    }
}
