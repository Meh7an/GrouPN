use std::fmt;

/// The permissions gen.py leaves on a file it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMode {
    /// 0600: anything with a key or a UUID in it, and every sing-box config.
    Secret,
    /// 0644: units and the CDN certificate (gen.py leaves them to the umask, 022 on the server).
    Public,
    /// 0755: the CDN firewall script and the macOS installer.
    Executable,
}

impl FileMode {
    /// Returns the Unix permission bits.
    pub const fn unix_mode(self) -> u32 {
        match self {
            Self::Secret => 0o600,
            Self::Public => 0o644,
            Self::Executable => 0o755,
        }
    }
}

/// One file of gen.py's `out/` tree.
#[derive(Clone, PartialEq, Eq)]
pub struct GeneratedFile {
    /// The path under `out/`, with `/` separators, as in `clients/desk-01/wg0.conf`.
    pub path: String,
    pub contents: String,
    pub mode: FileMode,
}

impl GeneratedFile {
    pub(crate) fn new(
        path: impl Into<String>,
        contents: impl Into<String>,
        mode: FileMode,
    ) -> Self {
        Self {
            path: path.into(),
            contents: contents.into(),
            mode,
        }
    }
}

impl fmt::Debug for GeneratedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratedFile")
            .field("path", &self.path)
            .field("len", &self.contents.len())
            .field("mode", &self.mode)
            .finish()
    }
}
