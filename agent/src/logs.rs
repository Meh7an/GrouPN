//! Child output kept on disk: `<dir>/<name>.log`, rotated by size into `.log.1` ... `.log.4`.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

/// The size at which the current file is rotated.
pub const LOG_FILE_LIMIT: u64 = 10 * 1024 * 1024;
/// Files kept per log, the current one included.
pub const LOG_FILES: usize = 5;

/// An append-only log file that rotates when it would grow past its limit.
#[derive(Debug)]
pub struct RotatingLog {
    path: PathBuf,
    limit: u64,
    files: usize,
    file: File,
    size: u64,
}

impl RotatingLog {
    /// Opens `<dir>/<name>.log` for appending, creating the folder when it is missing.
    ///
    /// # Errors
    /// Returns the OS error from creating the folder or opening the file.
    pub fn open(dir: &Path, name: &str) -> io::Result<Self> {
        Self::with_limits(dir, name, LOG_FILE_LIMIT, LOG_FILES)
    }

    fn with_limits(dir: &Path, name: &str, limit: u64, files: usize) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("{name}.log"));
        let file = append(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            limit,
            files: files.max(1),
            file,
            size,
        })
    }

    /// Appends `line` and a newline, rotating first when the file would pass its limit.
    ///
    /// # Errors
    /// Returns the OS error from rotating or writing.
    pub fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        let len = u64::try_from(line.len())
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        if self.size > 0 && self.size.saturating_add(len) > self.limit {
            self.rotate()?;
        }
        let mut record = Vec::with_capacity(line.len() + 1);
        record.extend_from_slice(line);
        record.push(b'\n');
        self.file.write_all(&record)?;
        self.size = self.size.saturating_add(len);
        Ok(())
    }

    /// Flushes the current file.
    ///
    /// # Errors
    /// Returns the OS error from flushing.
    pub fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }

    fn rotate(&mut self) -> io::Result<()> {
        if self.files == 1 {
            self.file = File::create(&self.path)?;
            self.size = 0;
            return Ok(());
        }
        remove_if_present(&self.numbered(self.files - 1))?;
        for number in (1..self.files - 1).rev() {
            rename_if_present(&self.numbered(number), &self.numbered(number + 1))?;
        }
        fs::rename(&self.path, self.numbered(1))?;
        self.file = append(&self.path)?;
        self.size = 0;
        Ok(())
    }

    fn numbered(&self, number: usize) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(format!(".{number}"));
        PathBuf::from(name)
    }
}

/// Each write is one record: a trailing newline is dropped, since [`RotatingLog::write_line`]
/// adds its own. tracing's formatter writes each event in one call.
impl Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_line(buf.strip_suffix(b"\n").unwrap_or(buf))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        RotatingLog::flush(self)
    }
}

fn append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn rename_if_present(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn test_rotating_log_appends_lines_to_name_log() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RotatingLog::open(dir.path(), "wireguard-go").unwrap();
        log.write_line(b"first").unwrap();
        log.write_line(b"second").unwrap();
        assert_eq!(
            read(&dir.path().join("wireguard-go.log")),
            "first\nsecond\n"
        );
    }

    #[test]
    fn test_rotating_log_keeps_only_its_file_count() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RotatingLog::with_limits(dir.path(), "part", 6, 3).unwrap();
        for line in ["aaaaa", "bbbbb", "ccccc", "ddddd"] {
            log.write_line(line.as_bytes()).unwrap();
        }
        assert_eq!(read(&dir.path().join("part.log")), "ddddd\n");
        assert_eq!(read(&dir.path().join("part.log.1")), "ccccc\n");
        assert_eq!(read(&dir.path().join("part.log.2")), "bbbbb\n");
        assert!(!dir.path().join("part.log.3").exists());
    }

    #[test]
    fn test_rotating_log_reopened_counts_the_existing_size() {
        let dir = tempfile::tempdir().unwrap();
        RotatingLog::with_limits(dir.path(), "part", 10, 2)
            .unwrap()
            .write_line(b"12345678")
            .unwrap();
        let mut reopened = RotatingLog::with_limits(dir.path(), "part", 10, 2).unwrap();
        reopened.write_line(b"next").unwrap();
        assert_eq!(read(&dir.path().join("part.log")), "next\n");
        assert_eq!(read(&dir.path().join("part.log.1")), "12345678\n");
    }
}
