//! The agent's own recent log lines, kept in memory so the export reads them the same way on
//! every OS, journald included.

use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Mutex, PoisonError},
};

use tracing_subscriber::fmt::MakeWriter;

/// The most log lines kept.
pub const LOG_LINES: usize = 2000;

/// The last [`LOG_LINES`] lines the agent logged. It is a writer for `tracing_subscriber`'s
/// `fmt`, beside the log's own. Clones share one ring.
#[derive(Debug, Clone, Default)]
pub struct LogRing {
    lines: Arc<Mutex<VecDeque<String>>>,
}

impl LogRing {
    /// The lines kept, oldest first.
    pub fn lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    fn push(&self, text: &str) {
        let text = without_colors(text);
        let mut lines = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        for line in text.lines().filter(|line| !line.is_empty()) {
            if lines.len() == LOG_LINES {
                lines.pop_front();
            }
            lines.push_back(line.to_owned());
        }
    }
}

/// `text` without the color codes a log run in a terminal carries (`ESC [ ... m`).
fn without_colors(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for skipped in chars.by_ref() {
                if skipped.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Collects one log event's text and adds it to the ring when dropped.
#[derive(Debug)]
pub struct RingWriter {
    ring: LogRing,
    buffer: Vec<u8>,
}

impl io::Write for RingWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for RingWriter {
    fn drop(&mut self) {
        self.ring.push(&String::from_utf8_lossy(&self.buffer));
    }
}

impl<'a> MakeWriter<'a> for LogRing {
    type Writer = RingWriter;

    fn make_writer(&'a self) -> RingWriter {
        RingWriter {
            ring: self.clone(),
            buffer: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn test_log_ring_keeps_each_line_and_drops_the_oldest() {
        let ring = LogRing::default();
        for index in 0..LOG_LINES {
            let mut writer = ring.make_writer();
            writer
                .write_all(format!("line {index}\n").as_bytes())
                .unwrap();
        }
        let mut writer = ring.make_writer();
        writer.write_all(b"last one\nand its tail\n").unwrap();
        drop(writer);

        let lines = ring.lines();

        assert_eq!(lines.len(), LOG_LINES);
        assert_eq!(lines[0], "line 2");
        assert_eq!(lines[LOG_LINES - 1], "and its tail");
    }

    #[test]
    fn test_log_ring_drops_terminal_colors() {
        let ring = LogRing::default();
        let mut writer = ring.make_writer();
        writer
            .write_all("\u{1b}[32m INFO\u{1b}[0m agent: connected\n".as_bytes())
            .unwrap();
        drop(writer);

        assert_eq!(ring.lines(), [" INFO agent: connected"]);
    }
}
