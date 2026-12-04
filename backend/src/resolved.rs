//! systemd-resolved: the `resolvectl` calls that send names to the router's resolver on the TUN's
//! link, and the physical links' own DNS servers.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use router::DnsCapture;

const DNS_PORT: u16 = 53;

/// The `resolvectl` argument lists that make the TUN's link `link` answer for `dns` through
/// `server`, in order. The settings live with the link, so a crash leaves none behind.
pub fn capture_commands(link: &str, dns: &DnsCapture, server: Ipv4Addr) -> Vec<Vec<String>> {
    let routing: Vec<String> = match dns {
        DnsCapture::None => return vec![args(&["revert", link])],
        DnsCapture::Names(names) if names.is_empty() => return vec![args(&["revert", link])],
        DnsCapture::Names(names) => names.iter().map(|name| format!("~{name}")).collect(),
        DnsCapture::All => vec!["~.".to_owned()],
    };
    // FakeIP answers are unsigned and plaintext, and the link has no neighbours to ask.
    let mut commands: Vec<Vec<String>> = ["dnssec", "dnsovertls", "llmnr", "mdns", "default-route"]
        .into_iter()
        .map(|setting| args(&[setting, link, "no"]))
        .collect();
    let mut domain = args(&["domain", link]);
    domain.extend(routing);
    commands.push(domain);
    // The server comes last, so the link never answers for more than its domains.
    commands.push(args(&["dns", link, &server.to_string()]));
    commands
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|&word| word.to_owned()).collect()
}

/// The servers in `resolvectl dns <link>`'s output, such as
/// `Link 2 (eth0): 192.168.1.1 1.1.1.1#cloudflare-dns.com fe80::1%2`.
pub fn link_servers(output: &str) -> Vec<SocketAddr> {
    output
        .lines()
        .filter_map(|line| line.split_once("): ").map(|(_, servers)| servers))
        .flat_map(str::split_whitespace)
        .filter_map(server)
        .collect()
}

/// The `nameserver` lines of a `resolv.conf`.
pub fn resolv_conf_servers(text: &str) -> Vec<SocketAddr> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("nameserver"))
        .filter_map(|rest| server(rest.trim()))
        .collect()
}

/// One server as resolved writes it: an address, maybe with a port, a `%` scope or a `#` name.
fn server(token: &str) -> Option<SocketAddr> {
    let token = token.split('#').next()?;
    if let Ok(address) = token.parse::<SocketAddr>() {
        return Some(address);
    }
    let address: IpAddr = token.split('%').next()?.parse().ok()?;
    Some(SocketAddr::new(address, DNS_PORT))
}

/// The servers a socket bound to a physical link can reach: no loopback stub, no link-local
/// address (it needs a scope), not `never`, each once.
pub fn usable(servers: impl IntoIterator<Item = SocketAddr>, never: IpAddr) -> Vec<SocketAddr> {
    let mut found = Vec::new();
    for server in servers {
        let ip = server.ip();
        let link_local = match ip {
            IpAddr::V4(ip) => ip.is_link_local(),
            IpAddr::V6(ip) => ip.is_unicast_link_local(),
        };
        if ip != never
            && !ip.is_loopback()
            && !ip.is_unspecified()
            && !link_local
            && !found.contains(&server)
        {
            found.push(server);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESOLVER: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 2);

    fn joined(commands: &[Vec<String>]) -> Vec<String> {
        commands.iter().map(|command| command.join(" ")).collect()
    }

    #[test]
    fn test_capture_of_names_routes_only_those_names() {
        let names = DnsCapture::Names(vec!["example.com".to_owned(), "lan.test".to_owned()]);
        let commands = joined(&capture_commands("groupn-router", &names, RESOLVER));
        assert_eq!(commands.len(), 7);
        assert_eq!(commands[4], "default-route groupn-router no");
        assert_eq!(commands[5], "domain groupn-router ~example.com ~lan.test");
        assert_eq!(commands[6], "dns groupn-router 198.19.0.2");
    }

    #[test]
    fn test_capture_of_everything_routes_the_root() {
        let commands = joined(&capture_commands(
            "groupn-router",
            &DnsCapture::All,
            RESOLVER,
        ));
        assert_eq!(commands[5], "domain groupn-router ~.");
    }

    #[test]
    fn test_no_capture_reverts_the_link() {
        for dns in [DnsCapture::None, DnsCapture::Names(Vec::new())] {
            let commands = joined(&capture_commands("groupn-router", &dns, RESOLVER));
            assert_eq!(commands, ["revert groupn-router"]);
        }
    }

    #[test]
    fn test_link_servers_read_every_form() {
        let output = "Link 2 (eth0): 192.168.1.1 1.1.1.1#cloudflare-dns.com 9.9.9.9:5353 \
                      fe80::1%2 2001:db8::53";
        let servers: Vec<String> = link_servers(output)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            servers,
            [
                "192.168.1.1:53",
                "1.1.1.1:53",
                "9.9.9.9:5353",
                "[fe80::1]:53",
                "[2001:db8::53]:53"
            ]
        );
        assert!(link_servers("Link 2 (eth0):").is_empty());
    }

    #[test]
    fn test_resolv_conf_servers_read_nameserver_lines_only() {
        let text = "# generated\nnameserver 127.0.0.53\noptions edns0\nnameserver 10.0.0.1\n";
        let servers = resolv_conf_servers(text);
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[1].to_string(), "10.0.0.1:53");
    }

    #[test]
    fn test_usable_drops_stubs_link_local_and_our_resolver() {
        let servers = [
            "127.0.0.53:53",
            "198.19.0.2:53",
            "[fe80::1]:53",
            "192.168.1.1:53",
            "192.168.1.1:53",
            "[2001:db8::53]:53",
        ]
        .map(|text| text.parse().unwrap());
        let found: Vec<String> = usable(servers, IpAddr::V4(RESOLVER))
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(found, ["192.168.1.1:53", "[2001:db8::53]:53"]);
    }
}
