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

/// The metric of a pinned address's route on the WireGuard adapter: high, so the router's TUN
/// route to the same address always wins the lookup, and only a socket bound to WireGuard falls
/// through to this one.
pub const OVERLAY_METRIC: u32 = 9000;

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
    /// The route's own metric; 0 for every route but a pinned address's.
    pub metric: u32,
}

impl Route {
    /// The line the state file keeps for it.
    pub fn state_line(&self) -> String {
        let hop = self
            .next_hop
            .map_or_else(|| "-".to_owned(), |hop| hop.to_string());
        format!("{} {} {hop} {}", self.network, self.luid, self.metric)
    }

    /// Reads a line of the state file; `None` when it is not one. A line an older run wrote has
    /// no metric, which is 0.
    pub fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let network: Network = fields.next()?.parse().ok()?;
        let luid = fields.next()?.parse().ok()?;
        let next_hop = match fields.next()? {
            "-" => None,
            hop => Some(hop.parse().ok()?),
        };
        let metric = match fields.next() {
            Some(metric) => metric.parse().ok()?,
            None => 0,
        };
        Some(Self {
            network,
            luid,
            next_hop,
            metric,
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

/// The routes `wanted` needs: into the TUN, past it on the physical paths, and each pinned
/// address on the WireGuard adapter `overlay` at [`OVERLAY_METRIC`]. An excluded network with no
/// physical path is left out until the next network change, and the pinned addresses are left out
/// while the WireGuard adapter is unknown.
pub fn wanted(
    wanted: &NetworkConfig,
    tun: u64,
    v4: Option<&Path>,
    v6: Option<&Path>,
    overlay: Option<u64>,
) -> Vec<Route> {
    let into_tun = wanted.tun_routes.iter().map(|network| Route {
        network: *network,
        luid: tun,
        next_hop: None,
        metric: 0,
    });
    let past_it = wanted.excluded_routes.iter().filter_map(|network| {
        let path = if network.address.is_ipv4() { v4 } else { v6 }?;
        Some(Route {
            network: *network,
            luid: path.luid,
            next_hop: path.gateway,
            metric: 0,
        })
    });
    let through_overlay = overlay.into_iter().flat_map(|luid| {
        wanted.overlay_routes.iter().map(move |network| Route {
            network: *network,
            luid,
            next_hop: None,
            metric: OVERLAY_METRIC,
        })
    });
    let mut routes: Vec<Route> = Vec::new();
    for route in into_tun.chain(past_it).chain(through_overlay) {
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
            peer_names: false,
            overlay_routes: Vec::new(),
            app_marks: Default::default(),
        }
    }

    fn pinned(addresses: &[&str]) -> NetworkConfig {
        let mut config = config(&["10.66.0.1/32", "0.0.0.0/1"], &[]);
        config.overlay_routes = addresses.iter().map(|text| text.parse().unwrap()).collect();
        config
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

        let routes = wanted(&config, 99, Some(&v4), None, None);

        assert_eq!(routes.len(), 3);
        assert_eq!((routes[0].luid, routes[0].next_hop), (99, None));
        assert_eq!(routes[1].network.to_string(), "::/1");
        assert_eq!(routes[2].luid, ETHERNET);
        assert_eq!(routes[2].next_hop, "192.168.1.1".parse().ok());
        assert_eq!(wanted(&config, 99, None, None, None).len(), 2);
        assert!(routes.iter().all(|route| route.metric == 0));
    }

    #[test]
    fn test_wanted_routes_put_pinned_addresses_on_the_overlay_adapter_at_a_high_metric() {
        let config = pinned(&["10.66.0.1/32", "10.66.0.2/32", "10.66.0.1/32"]);

        let routes = wanted(&config, 99, None, None, Some(7));

        assert_eq!(routes.len(), 4);
        let overlay: Vec<_> = routes.iter().filter(|route| route.luid == 7).collect();
        assert_eq!(overlay.len(), 2);
        for route in overlay {
            assert_eq!((route.metric, route.next_hop), (OVERLAY_METRIC, None));
            assert_eq!(route.network.prefix_len, 32);
        }
        let tun = routes.iter().find(|route| route.luid == 99).unwrap();
        assert_eq!(
            tun.metric, 0,
            "the TUN's own route to the address stays first"
        );
    }

    #[test]
    fn test_wanted_routes_leave_pinned_addresses_out_until_the_overlay_adapter_is_known() {
        let config = pinned(&["10.66.0.1/32"]);

        let without = wanted(&config, 99, None, None, None);
        let with = wanted(&config, 99, None, None, Some(7));

        assert_eq!(without.len(), 2);
        assert_eq!(with.len(), 3);
        assert_eq!(&with[..2], &without[..]);
        assert_eq!(wanted(&pinned(&[]), 99, None, None, Some(7)).len(), 2);
    }

    #[test]
    fn test_overlay_routes_move_with_the_adapter() {
        let config = pinned(&["10.66.0.1/32"]);

        let before = wanted(&config, 99, None, None, Some(7));
        let after = wanted(&config, 99, None, None, Some(8));

        let moved = |routes: &[Route]| routes.iter().filter(|route| route.metric != 0).count();
        assert_eq!((moved(&before), moved(&after)), (1, 1));
        assert!(before.iter().any(|route| route.luid == 7));
        assert!(!after.iter().any(|route| route.luid == 7));
        let gone: Vec<_> = before
            .iter()
            .filter(|route| !after.contains(route))
            .collect();
        assert_eq!(
            gone.len(),
            1,
            "only the overlay route is removed and added again"
        );
    }

    #[test]
    fn test_state_line_round_trips() {
        let mut config = config(&["198.18.0.0/16", "8000::/1"], &["1.1.1.1/32"]);
        config.overlay_routes = vec!["10.66.0.1/32".parse().unwrap()];
        for route in wanted(
            &config,
            (1 << 53) + 5,
            Some(&path(6, Some("192.168.1.1"))),
            None,
            Some(9),
        ) {
            assert_eq!(Route::parse(&route.state_line()), Some(route));
        }
        assert_eq!(Route::parse("198.18.0.0/16 5"), None);
        assert_eq!(Route::parse("x 5 -"), None);
        assert_eq!(Route::parse("198.18.0.0/16 5 - x"), None);
    }

    #[test]
    fn test_state_line_of_an_older_run_has_no_metric() {
        let route = Route::parse("198.18.0.0/16 5 -").unwrap();

        assert_eq!(route.metric, 0);
        assert_eq!(Route::parse("10.66.0.1/32 5 - 9000").unwrap().metric, 9000);
    }
}
