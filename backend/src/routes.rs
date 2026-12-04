//! Which routes the router's plan needs, and which way out is the physical one.

use std::{fmt, net::IpAddr};

use router::{Network, NetworkConfig};

/// `IF_TYPE_PPP`: its default route has no gateway.
const PPP: u16 = 23;
/// `IF_TYPE_SOFTWARE_LOOPBACK`.
const LOOPBACK: u16 = 24;
/// `IF_TYPE_PROP_VIRTUAL`: wintun and WireGuardNT, Tailscale's adapter included.
const VIRTUAL: u16 = 53;
/// `IF_TYPE_TUNNEL`.
const TUNNEL: u16 = 131;

/// The type Windows encodes in an interface's LUID.
fn interface_type(luid: u64) -> u16 {
    // The type is the top 16 bits; the shift leaves nothing else.
    (luid >> 48) as u16
}

/// The way out of the machine for one address family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    pub luid: u64,
    pub index: u32,
    /// `None` on point-to-point links.
    pub gateway: Option<IpAddr>,
}

/// A default route as Windows lists it.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: Path,
    /// The route's metric plus the interface's.
    pub metric: u32,
    pub connected: bool,
}

/// The physical default route: the lowest metric among the interfaces that are not tunnels.
pub fn physical(candidates: impl IntoIterator<Item = Candidate>) -> Option<Path> {
    candidates
        .into_iter()
        .filter(|candidate| candidate.connected && is_physical(&candidate.path))
        .min_by_key(|candidate| candidate.metric)
        .map(|candidate| candidate.path)
}

fn is_physical(path: &Path) -> bool {
    match interface_type(path.luid) {
        LOOPBACK | VIRTUAL | TUNNEL => false,
        PPP => true,
        _ => path.gateway.is_some(),
    }
}

/// One route in the active store, which a reboot clears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub network: Network,
    pub luid: u64,
    /// `None` for an on-link route.
    pub next_hop: Option<IpAddr>,
}

impl Route {
    /// The line the state file keeps for it.
    pub fn state_line(&self) -> String {
        let hop = self
            .next_hop
            .map_or_else(|| "-".to_owned(), |hop| hop.to_string());
        format!("{} {} {hop}", self.network, self.luid)
    }

    /// Reads a line of the state file; `None` when it is not one.
    pub fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let network: Network = fields.next()?.parse().ok()?;
        let luid = fields.next()?.parse().ok()?;
        let next_hop = match fields.next()? {
            "-" => None,
            hop => Some(hop.parse().ok()?),
        };
        Some(Self {
            network,
            luid,
            next_hop,
        })
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.next_hop {
            Some(hop) => write!(f, "{} via {hop}", self.network),
            None => write!(f, "{} on-link", self.network),
        }
    }
}

/// The routes `wanted` needs: into the TUN, and past it on the physical paths. An excluded network
/// with no physical path is left out until the next network change.
pub fn wanted(
    wanted: &NetworkConfig,
    tun: u64,
    v4: Option<&Path>,
    v6: Option<&Path>,
) -> Vec<Route> {
    let into_tun = wanted.tun_routes.iter().map(|network| Route {
        network: *network,
        luid: tun,
        next_hop: None,
    });
    let past_it = wanted.excluded_routes.iter().filter_map(|network| {
        let path = if network.address.is_ipv4() { v4 } else { v6 }?;
        Some(Route {
            network: *network,
            luid: path.luid,
            next_hop: path.gateway,
        })
    });
    let mut routes: Vec<Route> = Vec::new();
    for route in into_tun.chain(past_it) {
        if !routes.contains(&route) {
            routes.push(route);
        }
    }
    routes
}

#[cfg(test)]
mod tests {
    use router::DnsCapture;

    use super::*;

    const ETHERNET: u64 = 6 << 48;

    fn path(kind: u64, gateway: Option<&str>) -> Path {
        Path {
            luid: kind << 48 | 0x1234,
            index: 7,
            gateway: gateway.map(|text| text.parse().unwrap()),
        }
    }

    fn candidate(kind: u64, gateway: Option<&str>, metric: u32) -> Candidate {
        Candidate {
            path: path(kind, gateway),
            metric,
            connected: true,
        }
    }

    fn config(tun: &[&str], excluded: &[&str]) -> NetworkConfig {
        let networks = |texts: &[&str]| texts.iter().map(|text| text.parse().unwrap()).collect();
        NetworkConfig {
            tun_routes: networks(tun),
            excluded_routes: networks(excluded),
            dns: DnsCapture::None,
        }
    }

    #[test]
    fn test_physical_skips_tunnels_however_low_their_metric() {
        let chosen = physical([
            candidate(53, Some("198.19.0.2"), 1),
            candidate(131, Some("10.0.0.1"), 2),
            candidate(6, Some("192.168.1.1"), 50),
            candidate(71, Some("192.168.1.1"), 60),
        ]);
        assert_eq!(chosen, Some(path(6, Some("192.168.1.1"))));
    }

    #[test]
    fn test_physical_takes_ppp_without_a_gateway_but_nothing_else() {
        assert!(physical([candidate(6, None, 1)]).is_none());
        assert_eq!(
            physical([candidate(23, None, 1)]),
            Some(path(u64::from(PPP), None))
        );
    }

    #[test]
    fn test_physical_skips_disconnected_interfaces() {
        let mut down = candidate(6, Some("192.168.1.1"), 1);
        down.connected = false;
        let up = candidate(6, Some("192.168.2.1"), 9);
        assert_eq!(
            physical([down, up]).unwrap().gateway,
            "192.168.2.1".parse().ok()
        );
    }

    #[test]
    fn test_wanted_routes_follow_the_paths() {
        let v4 = Path {
            luid: ETHERNET,
            index: 3,
            gateway: "192.168.1.1".parse().ok(),
        };
        let config = config(
            &["0.0.0.0/1", "::/1"],
            &["203.0.113.10/32", "fd00::/8", "203.0.113.10/32"],
        );

        let routes = wanted(&config, 99, Some(&v4), None);

        assert_eq!(routes.len(), 3);
        assert_eq!((routes[0].luid, routes[0].next_hop), (99, None));
        assert_eq!(routes[1].network.to_string(), "::/1");
        assert_eq!(routes[2].luid, ETHERNET);
        assert_eq!(routes[2].next_hop, "192.168.1.1".parse().ok());
        assert_eq!(wanted(&config, 99, None, None).len(), 2);
    }

    #[test]
    fn test_state_line_round_trips() {
        for route in wanted(
            &config(&["198.18.0.0/16", "8000::/1"], &["1.1.1.1/32"]),
            (1 << 53) + 5,
            Some(&path(6, Some("192.168.1.1"))),
            None,
        ) {
            assert_eq!(Route::parse(&route.state_line()), Some(route));
        }
        assert_eq!(Route::parse("198.18.0.0/16 5"), None);
        assert_eq!(Route::parse("x 5 -"), None);
    }
}
