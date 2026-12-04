//! Reading `/proc/net/udp`: which socket holds a local UDP port.

/// The inodes of the sockets bound to local `port` in `/proc/net/udp`'s text, on any address.
pub fn udp_inodes(table: &str, port: u16) -> Vec<u64> {
    let port = format!("{port:04X}");
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (_, local_port) = fields.get(1)?.split_once(':')?;
            let inode = fields.get(9)?.parse().ok()?;
            (local_port == port && inode != 0).then_some(inode)
        })
        .collect()
}

/// The inode in a socket's `/proc/<pid>/fd` link text, `socket:[<inode>]`.
pub fn socket_inode(link: &str) -> Option<u64> {
    link.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "\
   sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
  412: 0100007F:CA6D 00000000:0000 07 00000000:00000000 00:00000000 00000000     0        0 48213
  901: 00000000:0044 00000000:0000 07 00000000:00000000 00:00000000 00000000     0        0 1977
  902: 3500007F:0035 00000000:0000 07 00000000:00000000 00:00000000 00000000   991        0 0
";

    #[test]
    fn test_udp_inodes_match_the_port_in_hex() {
        assert_eq!(udp_inodes(TABLE, 51821), [48213]);
        assert_eq!(udp_inodes(TABLE, 68), [1977]);
        assert!(
            udp_inodes(TABLE, 53).is_empty(),
            "inode 0 is no socket of ours"
        );
        assert!(udp_inodes(TABLE, 7000).is_empty());
    }

    #[test]
    fn test_socket_inode_reads_only_socket_links() {
        assert_eq!(socket_inode("socket:[48213]"), Some(48213));
        assert_eq!(socket_inode("pipe:[48213]"), None);
        assert_eq!(socket_inode("/dev/null"), None);
    }
}
