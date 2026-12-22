//! The cgroups of the two rule lists, behind a trait so the state machine runs on a fake.

use std::io;

/// The agent's cgroups, which sit at the top of the cgroup v2 hierarchy.
pub trait CgroupFs: Send + Sync {
    /// Returns the id of the top-level cgroup `name`, making it when it is missing. A rule that
    /// names the cgroup holds this id, so it changes when the cgroup is made again.
    ///
    /// # Errors
    /// `Unsupported` where cgroup v2 is not mounted; otherwise why the OS refused.
    fn ensure(&self, name: &str) -> io::Result<u64>;

    /// Removes the cgroup `name`. A cgroup that is gone is no error.
    ///
    /// # Errors
    /// `ResourceBusy` while a process is in it; otherwise why the OS refused.
    fn remove(&self, name: &str) -> io::Result<()>;

    /// Returns the names of the top-level cgroups that start with `prefix`; none when they cannot
    /// be read.
    fn starting_with(&self, prefix: &str) -> Vec<String>;

    /// Moves the process `pid`, with all its threads, into the cgroup `name`.
    ///
    /// # Errors
    /// `NotFound` when the cgroup or the process is gone; otherwise why the OS refused.
    fn place(&self, name: &str, pid: u32) -> io::Result<()>;

    /// Returns the real user id of the process `pid`.
    ///
    /// # Errors
    /// `NotFound` when the process is gone.
    fn process_uid(&self, pid: u32) -> io::Result<u32>;
}

/// The real user id in the text of `/proc/<pid>/status`.
pub fn parse_status_uid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[cfg(target_os = "linux")]
pub use sys::SysCgroups;

#[cfg(unix)]
mod sys {
    use std::{
        fs, io,
        os::unix::fs::MetadataExt,
        path::{Path, PathBuf},
    };

    use super::{CgroupFs, parse_status_uid};

    /// Where cgroup v2 is mounted.
    const CGROUP_ROOT: &str = "/sys/fs/cgroup";

    /// The kernel's cgroup v2 hierarchy and `/proc`.
    #[derive(Debug, Clone)]
    pub struct SysCgroups {
        root: PathBuf,
        proc: PathBuf,
    }

    impl SysCgroups {
        /// The hierarchy at its usual mount point.
        pub fn new() -> Self {
            Self::at(CGROUP_ROOT, "/proc")
        }

        /// A hierarchy under `root` and process list under `proc`, for tests that stand in
        /// for the kernel's.
        pub fn at(root: impl Into<PathBuf>, proc: impl Into<PathBuf>) -> Self {
            Self {
                root: root.into(),
                proc: proc.into(),
            }
        }

        fn dir(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }
    }

    impl Default for SysCgroups {
        fn default() -> Self {
            Self::new()
        }
    }

    impl CgroupFs for SysCgroups {
        fn ensure(&self, name: &str) -> io::Result<u64> {
            // Only a cgroup v2 mount has this file; a v1 or hybrid layout has none.
            if !Path::new(&self.root).join("cgroup.controllers").exists() {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("cgroup v2 is not mounted at {}", self.root.display()),
                ));
            }
            let dir = self.dir(name);
            match fs::create_dir(&dir) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            // A cgroup's id is its directory's inode number.
            Ok(fs::metadata(&dir)?.ino())
        }

        fn remove(&self, name: &str) -> io::Result<()> {
            match fs::remove_dir(self.dir(name)) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                // A cgroup holding processes answers EBUSY; one with children, ENOTEMPTY.
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                    Err(io::ErrorKind::ResourceBusy.into())
                }
                Err(error) => Err(error),
            }
        }

        fn starting_with(&self, prefix: &str) -> Vec<String> {
            let Ok(entries) = fs::read_dir(&self.root) else {
                return Vec::new();
            };
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| name.starts_with(prefix))
                .collect()
        }

        fn place(&self, name: &str, pid: u32) -> io::Result<()> {
            fs::write(self.dir(name).join("cgroup.procs"), format!("{pid}\n"))
        }

        fn process_uid(&self, pid: u32) -> io::Result<u32> {
            let status = fs::read_to_string(self.proc.join(pid.to_string()).join("status"))?;
            parse_status_uid(&status)
                .ok_or_else(|| io::Error::other(format!("no user id in the status of {pid}")))
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::atomic::{AtomicU32, Ordering};

        use super::*;

        /// A directory of its own that stands in for the cgroup root, with the file that marks
        /// a v2 mount unless `v2` is false.
        fn root(v2: bool) -> PathBuf {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "groupn-cgroups-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            if v2 {
                fs::write(dir.join("cgroup.controllers"), "cpu memory\n").unwrap();
            }
            dir
        }

        fn cgroups(root: &Path) -> SysCgroups {
            SysCgroups::at(root, root.join("proc"))
        }

        fn clean(root: &Path) {
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn test_ensure_makes_the_cgroup_once_and_returns_its_inode_as_the_id() {
            let root = root(true);
            let cgroups = cgroups(&root);

            let first = cgroups.ensure("groupn-never").unwrap();
            let again = cgroups.ensure("groupn-never").unwrap();

            assert_eq!(first, again);
            assert_eq!(
                first,
                fs::metadata(root.join("groupn-never")).unwrap().ino()
            );
            assert_ne!(first, cgroups.ensure("groupn-always").unwrap());
            clean(&root);
        }

        #[test]
        fn test_ensure_refuses_where_cgroup_v2_is_not_mounted() {
            let root = root(false);

            let error = cgroups(&root).ensure("groupn-never").unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
            assert!(!root.join("groupn-never").exists());
            clean(&root);
        }

        #[test]
        fn test_remove_takes_an_empty_cgroup_and_forgives_a_missing_one() {
            let root = root(true);
            let cgroups = cgroups(&root);
            cgroups.ensure("groupn-never").unwrap();

            cgroups.remove("groupn-never").unwrap();
            cgroups.remove("groupn-never").unwrap();

            assert!(!root.join("groupn-never").exists());
            clean(&root);
        }

        #[test]
        fn test_remove_reports_a_cgroup_that_is_still_in_use_as_busy() {
            let root = root(true);
            let cgroups = cgroups(&root);
            cgroups.ensure("groupn-never").unwrap();
            cgroups.place("groupn-never", 4242).unwrap();

            let error = cgroups.remove("groupn-never").unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::ResourceBusy);
            assert!(root.join("groupn-never").exists());
            clean(&root);
        }

        #[test]
        fn test_starting_with_names_the_cgroups_of_that_prefix_alone() {
            let root = root(true);
            let cgroups = cgroups(&root);
            for name in ["groupn-always", "groupn-always-0a", "user.slice"] {
                cgroups.ensure(name).unwrap();
            }

            assert_eq!(
                cgroups.starting_with("groupn-always-"),
                ["groupn-always-0a"]
            );
            assert!(cgroups.starting_with("none").is_empty());
            clean(&root);
            assert!(cgroups.starting_with("groupn").is_empty());
        }

        #[test]
        fn test_place_writes_the_pid_to_the_cgroups_procs_file() {
            let root = root(true);
            let cgroups = cgroups(&root);
            cgroups.ensure("groupn-always").unwrap();

            cgroups.place("groupn-always", 31337).unwrap();

            let procs = fs::read_to_string(root.join("groupn-always/cgroup.procs")).unwrap();
            assert_eq!(procs, "31337\n");
            clean(&root);
        }

        #[test]
        fn test_place_into_a_missing_cgroup_is_not_found() {
            let root = root(true);

            let error = cgroups(&root).place("groupn-never", 1).unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::NotFound);
            clean(&root);
        }

        #[test]
        fn test_process_uid_reads_the_status_file_and_a_gone_process_is_not_found() {
            let root = root(true);
            let cgroups = cgroups(&root);
            fs::create_dir_all(root.join("proc/77")).unwrap();
            fs::write(
                root.join("proc/77/status"),
                "Name:\tgroupn\nUid:\t1000\t0\t0\t1000\n",
            )
            .unwrap();

            assert_eq!(cgroups.process_uid(77).unwrap(), 1000);
            assert_eq!(
                cgroups.process_uid(78).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
            clean(&root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_status_uid_is_the_real_one_of_the_first_uid_line() {
        let status = "Name:\tcat\nUid:\t1000\t1001\t1002\t1003\nGid:\t5\t5\t5\t5\n";

        assert_eq!(parse_status_uid(status), Some(1000));
    }

    #[test]
    fn test_status_without_a_readable_uid_gives_none() {
        assert_eq!(parse_status_uid("Name:\tcat\n"), None);
        assert_eq!(parse_status_uid("Uid:\n"), None);
        assert_eq!(parse_status_uid("Uid:\tnobody\n"), None);
    }
}
