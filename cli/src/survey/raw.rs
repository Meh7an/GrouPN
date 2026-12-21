//! Reads the survey script's output: `<tag> <rest>` records and `begin <name>` ... `end <name>`
//! blocks whose lines start with "| ".

use anyhow::{Result, bail};

/// The script's output, split into records and blocks.
#[derive(Debug)]
pub struct Raw<'a> {
    records: Vec<(&'a str, &'a str)>,
    blocks: Vec<(&'a str, Vec<&'a str>)>,
}

impl<'a> Raw<'a> {
    /// Splits the output, which must start with `survey <format>` and end with `done`.
    ///
    /// # Errors
    ///
    /// When the output is not the script's, comes from another format, or stops early.
    pub fn read(output: &'a str, format: u32) -> Result<Self> {
        let mut records = Vec::new();
        let mut blocks = Vec::new();
        let mut open: Option<(&str, Vec<&str>)> = None;
        for line in output.lines() {
            if let Some((name, lines)) = open.as_mut() {
                if line.strip_prefix("end ") == Some(*name) {
                    blocks.extend(open.take());
                } else if let Some(body) = line.strip_prefix("| ") {
                    lines.push(body);
                } else if line == "|" {
                    lines.push("");
                } else {
                    bail!("the survey's block {name} holds a line that is not quoted: {line}");
                }
            } else if let Some(name) = line.strip_prefix("begin ") {
                open = Some((name, Vec::new()));
            } else if !line.is_empty() {
                let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));
                records.push((tag, rest));
            }
        }
        if open.is_some() {
            bail!("the survey stopped inside a block; the connection may have dropped");
        }
        let raw = Self { records, blocks };
        match raw.first("survey").map(str::parse::<u32>) {
            Some(Ok(found)) if found == format => {}
            Some(Ok(found)) => bail!("the survey answered in format {found}, not {format}"),
            _ => bail!("this is not the survey's output (no `survey` record)"),
        }
        if raw.records.last().map(|(tag, _)| *tag) != Some("done") {
            bail!("the survey stopped before its end; the connection may have dropped");
        }
        Ok(raw)
    }

    /// Returns the rest of every record with `tag`, in order.
    pub fn all(&self, tag: &str) -> impl Iterator<Item = &'a str> {
        self.records
            .iter()
            .filter(move |(found, _)| *found == tag)
            .map(|(_, rest)| *rest)
    }

    /// Returns the rest of the first record with `tag`.
    pub fn first(&self, tag: &str) -> Option<&'a str> {
        self.all(tag).next()
    }

    /// Whether a record with `tag` exists.
    pub fn has(&self, tag: &str) -> bool {
        self.first(tag).is_some()
    }

    /// Returns the lines of the block called `name`; `None` when the script wrote no such block.
    pub fn block(&self, name: &str) -> Option<&[&'a str]> {
        self.blocks
            .iter()
            .find(|(found, _)| *found == name)
            .map(|(_, lines)| lines.as_slice())
    }

    /// Returns the lines of the block called `name`, empty when there is none.
    pub fn lines(&self, name: &str) -> &[&'a str] {
        self.block(name).unwrap_or_default()
    }

    /// Returns the first block whose name starts with `prefix`, with the rest of its name.
    pub fn block_with_prefix(&self, prefix: &str) -> Option<(&'a str, &[&'a str])> {
        self.blocks.iter().find_map(|(name, lines)| {
            name.strip_prefix(prefix)
                .map(|rest| (rest, lines.as_slice()))
        })
    }
}

/// Splits `line` into its first `count` whitespace-separated fields and the rest, trimmed; `None`
/// when it has fewer fields.
pub fn fields(line: &str, count: usize) -> Option<(Vec<&str>, &str)> {
    let mut rest = line.trim_start();
    let mut found = Vec::with_capacity(count);
    for _ in 0..count {
        if rest.is_empty() {
            return None;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        found.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    Some((found, rest.trim_end()))
}

/// A `file:line:content` line from the script's greps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfLine<'a> {
    pub file: &'a str,
    pub content: &'a str,
}

/// Splits a `conf` block into its grep lines and the files it could not read.
pub fn conf_lines<'a>(lines: &[&'a str]) -> (Vec<ConfLine<'a>>, Vec<&'a str>) {
    let mut found = Vec::new();
    let mut unreadable = Vec::new();
    for line in lines {
        if let Some(path) = line.strip_prefix("!unreadable ") {
            unreadable.push(path);
        } else if let Some((file, rest)) = line.split_once(':')
            && let Some((number, content)) = rest.split_once(':')
            && number.bytes().all(|byte| byte.is_ascii_digit())
        {
            found.push(ConfLine {
                file,
                content: content.trim(),
            });
        }
    }
    (found, unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "survey 1\nuser lab 1000\nbegin conf nginx\n\
        | /etc/nginx/sites-enabled/a:3:    listen 443 ssl;\n| !unreadable /etc/nginx/b\n\
        end conf nginx\nempty\ndone\n";

    #[test]
    fn test_read_when_complete_splits_records_and_blocks() {
        let raw = Raw::read(SAMPLE, 1).unwrap();
        assert_eq!(raw.first("user"), Some("lab 1000"));
        assert_eq!(raw.first("empty"), Some(""));
        let (lines, unreadable) = conf_lines(raw.lines("conf nginx"));
        assert_eq!(
            lines,
            [ConfLine {
                file: "/etc/nginx/sites-enabled/a",
                content: "listen 443 ssl;",
            }]
        );
        assert_eq!(unreadable, ["/etc/nginx/b"]);
        assert!(raw.block("conf caddy").is_none());
    }

    #[test]
    fn test_read_when_cut_short_fails() {
        let cut = SAMPLE.trim_end_matches("done\n");
        assert!(Raw::read(cut, 1).is_err());
        assert!(Raw::read("survey 1\nbegin ps\n| 1 root sshd\n", 1).is_err());
    }

    #[test]
    fn test_read_when_other_format_or_output_fails() {
        assert!(Raw::read(&SAMPLE.replace("survey 1", "survey 2"), 1).is_err());
        assert!(Raw::read("Welcome to Ubuntu\ndone\n", 1).is_err());
    }

    #[test]
    fn test_read_when_block_holds_forged_end_keeps_it_quoted() {
        let output = "survey 1\nbegin ps\n| end ps\n| x\nend ps\ndone\n";
        assert_eq!(Raw::read(output, 1).unwrap().lines("ps"), ["end ps", "x"]);
    }

    #[test]
    fn test_fields_when_short_is_none_and_rest_keeps_spaces() {
        assert_eq!(
            fields("  12 root  nginx  nginx: master process", 3),
            Some((vec!["12", "root", "nginx"], "nginx: master process"))
        );
        assert_eq!(fields("12 root", 3), None);
    }
}
