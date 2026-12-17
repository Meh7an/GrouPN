//! A GrouPN phone's bundle QR code in the terminal (v0.2 M4.2). It is drawn on the terminal's
//! alternate screen and taken away after Enter or two minutes, so it stays out of the
//! scrollback: it holds the phone's private key.

use std::{
    io::{self, BufRead, Write},
    sync::mpsc,
    thread,
    time::Duration,
};

use anyhow::{Result, bail};
use contract::v1;

/// How long the code stays up without Enter.
const SHOW_FOR: Duration = Duration::from_secs(120);
/// The light margin a scanner needs around the code, in modules.
const QUIET_ZONE: usize = 4;

const UPPER_HALF: u32 = 0x2580;
const LOWER_HALF: u32 = 0x2584;
const FULL_BLOCK: u32 = 0x2588;

/// The code as text lines, two module rows per line, dark modules in the foreground. The caller
/// sets black on white around it.
///
/// # Errors
/// When `qr` is not a square of 0 and 1 bytes.
pub fn lines(qr: &v1::QrCode) -> Result<Vec<String>> {
    let size = usize::try_from(qr.size)?;
    if size == 0 || qr.modules.len() != size * size || qr.modules.iter().any(|module| *module > 1) {
        bail!("the agent sent a QR code this build cannot draw");
    }
    let side = size + 2 * QUIET_ZONE;
    let dark = |row: usize, column: usize| {
        let (Some(row), Some(column)) =
            (row.checked_sub(QUIET_ZONE), column.checked_sub(QUIET_ZONE))
        else {
            return false;
        };
        row < size && column < size && qr.modules[row * size + column] == 1
    };
    let cell = |code: u32| char::from_u32(code).unwrap_or(' ');
    Ok((0..side)
        .step_by(2)
        .map(|row| {
            (0..side)
                .map(|column| match (dark(row, column), dark(row + 1, column)) {
                    (true, true) => cell(FULL_BLOCK),
                    (true, false) => cell(UPPER_HALF),
                    (false, true) => cell(LOWER_HALF),
                    (false, false) => ' ',
                })
                .collect()
        })
        .collect())
}

/// Shows `qr` for `name` until Enter or two minutes, then restores the screen.
///
/// # Errors
/// When the code cannot be drawn or the terminal cannot be written.
pub fn show(qr: &v1::QrCode, name: &str) -> Result<()> {
    let lines = lines(qr)?;
    let mut out = io::stdout().lock();
    write!(out, "\x1b[?1049h\x1b[H\x1b[2J")?;
    for line in &lines {
        writeln!(out, "\x1b[30;47m{line}\x1b[0m")?;
    }
    writeln!(
        out,
        "\nScan this code in GrouPN on {name}. It holds the phone's keys: press Enter when done \
         (it goes away in 2 minutes)."
    )?;
    out.flush()?;
    let (done, wait) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = io::stdin().lock().read_line(&mut line);
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(SHOW_FOR);
    write!(out, "\x1b[2J\x1b[?1049l")?;
    out.flush()?;
    println!("the code for {name} is no longer shown");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lines_pair_rows_and_keep_a_quiet_zone() {
        let qr = v1::QrCode {
            size: 2,
            modules: vec![1, 0, 1, 1],
        };
        let lines = lines(&qr).unwrap();
        assert_eq!(lines.len(), 5);
        let blank = " ".repeat(10);
        assert_eq!(lines[0], blank);
        assert_eq!(lines[1], blank);
        let middle: Vec<char> = lines[2].chars().collect();
        assert_eq!(middle.len(), 10);
        assert_eq!(middle[4], char::from_u32(FULL_BLOCK).unwrap());
        assert_eq!(middle[5], char::from_u32(LOWER_HALF).unwrap());
        assert_eq!(middle[3], ' ');
    }

    #[test]
    fn test_lines_refuse_a_broken_code() {
        let qr = v1::QrCode {
            size: 3,
            modules: vec![1; 4],
        };
        assert!(lines(&qr).is_err());
    }
}
