//! What the macOS tools the probe runs print: `lsof -F p` for a port's holder, and
//! `scutil --nc list` for the WireGuard app's tunnels.

/// The WireGuard app's network extension, as `scutil --nc list` names it.
const WIREGUARD_APP: &str = "(com.wireguard.macos)";

/// The process ids in `lsof -F p` output, in order.
pub fn lsof_pids(output: &str) -> Vec<u32> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix('p')?.parse().ok())
        .collect()
}

/// The names of the WireGuard app's tunnels that `scutil --nc list` shows connected or
/// connecting, such as `* (Connected) <id> VPN (com.wireguard.macos) "wg0" [VPN:...]`.
pub fn active_wireguard_tunnels(output: &str) -> Vec<String> {
    output
        .lines()
        .filter(|line| line.contains(WIREGUARD_APP))
        .filter(|line| line.contains("(Connected)") || line.contains("(Connecting)"))
        .filter_map(|line| {
            let (_, rest) = line.split_once(WIREGUARD_APP)?;
            let (_, quoted) = rest.split_once('"')?;
            let (name, _) = quoted.split_once('"')?;
            Some(name.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NC_LIST: &str = "\
Available network connection services in the current set (*=enabled):
* (Connected)      1A2B3C4D-0000-0000-0000-000000000001 VPN (io.tailscale.ipn.macsys) \"Tailscale\"  [VPN:io.tailscale.ipn.macsys]
* (Disconnected)   1A2B3C4D-0000-0000-0000-000000000002 PPP --> L2TP       \"VPN\"   [PPP:L2TP]
* (Disconnected)   1A2B3C4D-0000-0000-0000-000000000003 VPN (com.wireguard.macos) \"wg0\"  [VPN:com.wireguard.macos]
* (Connected)      1A2B3C4D-0000-0000-0000-000000000004 VPN (com.wireguard.macos) \"home lab\"  [VPN:com.wireguard.macos]
";

    #[test]
    fn test_active_wireguard_tunnels_skips_other_and_idle_ones() {
        assert_eq!(active_wireguard_tunnels(NC_LIST), ["home lab"]);
        assert!(active_wireguard_tunnels("").is_empty());
    }

    #[test]
    fn test_lsof_pids_reads_the_p_lines() {
        assert_eq!(
            lsof_pids("p6945\ncGoogle Chrome\nf34\np17\nf3\n"),
            [6945, 17]
        );
        assert!(lsof_pids("").is_empty());
    }
}
