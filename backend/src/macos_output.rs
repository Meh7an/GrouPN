//! What the macOS tools the probe runs print: `lsof -F p` for a port's holder.

/// The process ids in `lsof -F p` output, in order.
pub fn lsof_pids(output: &str) -> Vec<u32> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix('p')?.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lsof_pids_reads_the_p_lines() {
        assert_eq!(
            lsof_pids("p6945\ncGoogle Chrome\nf34\np17\nf3\n"),
            [6945, 17]
        );
        assert!(lsof_pids("").is_empty());
    }
}
