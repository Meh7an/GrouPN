//! Linux's routes: which ones the router's plan needs in the main table, which default route is
//! the physical way out, and the state file's lines. Links go by name, since a link made again
//! gets a new index.

use std::{fmt, net::IpAddr};

use router::{Network, NetworkConfig};

/// The way out of the machine for one address family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    pub link: String,
    pub index: u32,
    pub gateway: IpAddr,
}

/// A default route of the main table, as netlink lists it.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub link: String,
    pub index: u32,
    /// `None` for a default route straight onto a link, as VPNs add.
    pub gateway: Option<IpAddr>,
    pub metric: u32,
}

/// The physical default route: the lowest metric among those via a gateway, on none of `ours`.
pub fn physical(candidates: impl IntoIterator<Item = Candidate>, ours: &[&str]) -> Option<Path> {
    candidates
        .into_iter()
        .filter(|candidate| !ours.contains(&candidate.link.as_str()))
        .filter_map(|candidate| {
            let path = Path {
                link: candidate.link,
                index: candidate.index,
                gateway: candidate.gateway?,
            };
            Some((candidate.metric, path))
        })
        .min_by_key(|(metric, _)| *metric)
        .map(|(_, path)| path)
}

/// One route in the main table, which a reboot clears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub network: Network,
    pub link: String,
    /// `None` for a route straight onto the link.
    pub gateway: Option<IpAddr>,
    /// The path MTU for this route alone, as `ip route ... mtu` sets it.
    pub mtu: Option<u32>,
    /// `None` for metric 0, the lowest, which wins over every other route to the same network.
    /// The state file leaves it out: a deletion that names no metric matches any.
    pub metric: Option<u32>,
}

impl Route {
    /// A route straight onto `link`.
    pub fn on_link(network: Network, link: &str) -> Self {
        Self {
            network,
            link: link.to_owned(),
            gateway: None,
            mtu: None,
            metric: None,
        }
    }

    /// The line the state file keeps for it.
    pub fn state_line(&self) -> String {
        format!(
            "{} {} {} {}",
            self.network,
            self.link,
            dash_or(self.gateway),
            dash_or(self.mtu)
        )
    }

    /// Reads a line of the state file; `None` when it is not one.
    pub fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let network: Network = fields.next()?.parse().ok()?;
        let link = fields.next()?.to_owned();
        let gateway = parse_or_dash(fields.next()?)?;
        let mtu = parse_or_dash(fields.next()?)?;
        Some(Self {
            network,
            link,
            gateway,
            mtu,
            metric: None,
        })
    }
}

fn dash_or(value: Option<impl fmt::Display>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

/// `Some(None)` for a dash, `None` for a field that does not parse.
fn parse_or_dash<T: std::str::FromStr>(field: &str) -> Option<Option<T>> {
    match field {
        "-" => Some(None),
        field => field.parse().ok().map(Some),
    }
}

/// As `ip route` takes it.
impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.network)?;
        if let Some(gateway) = self.gateway {
            write!(f, " via {gateway}")?;
        }
        write!(f, " dev {}", self.link)?;
        if let Some(metric) = self.metric {
            write!(f, " metric {metric}")?;
        }
        if let Some(mtu) = self.mtu {
            write!(f, " mtu {mtu}")?;
        }
        Ok(())
    }
}

/// The routes `wanted` needs: into the TUN `tun`, and past it on the physical paths. An excluded
/// network with no physical path is left out until the next network change.
pub fn wanted(
    wanted: &NetworkConfig,
    tun: &str,
    v4: Option<&Path>,
    v6: Option<&Path>,
) -> Vec<Route> {
    let into_tun = wanted
        .tun_routes
        .iter()
        .map(|network| Route::on_link(*network, tun));
    let past_it = wanted.excluded_routes.iter().filter_map(|network| {
        let path = if network.address.is_ipv4() { v4 } else { v6 }?;
        Some(Route {
            gateway: Some(path.gateway),
            ..Route::on_link(*network, &path.link)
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

    const TUN: &str = "groupn-router";

    fn candidate(link: &str, gateway: Option<&str>, metric: u32) -> Candidate {
        Candidate {
            link: link.to_owned(),
            index: 2,
            gateway: gateway.map(|text| text.parse().unwrap()),
            metric,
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

    fn ethernet() -> Path {
        Path {
            link: "eth0".to_owned(),
            index: 2,
            gateway: "192.168.1.1".parse().unwrap(),
        }
    }

    #[test]
    fn test_physical_takes_the_lowest_metric_off_our_links() {
        let chosen = physical(
            [
                candidate(TUN, Some("198.19.0.2"), 0),
                candidate("wlan0", Some("10.0.0.1"), 600),
                candidate("eth0", Some("192.168.1.1"), 100),
            ],
            &[TUN, "groupn"],
        );
        assert_eq!(chosen, Some(ethernet()));
    }

    #[test]
    fn test_physical_skips_default_routes_without_a_gateway() {
        assert!(physical([candidate("tun0", None, 0)], &[]).is_none());
        let chosen = physical(
            [
                candidate("tun0", None, 0),
                candidate("eth0", Some("192.168.1.1"), 100),
            ],
            &[],
        );
        assert_eq!(chosen.map(|path| path.link), Some("eth0".to_owned()));
    }

    #[test]
    fn test_wanted_routes_follow_the_paths() {
        let config = config(
            &["0.0.0.0/1", "::/1"],
            &["203.0.113.10/32", "fd00::/8", "203.0.113.10/32"],
        );

        let routes = wanted(&config, TUN, Some(&ethernet()), None);

        assert_eq!(routes.len(), 3);
        assert_eq!((routes[0].link.as_str(), routes[0].gateway), (TUN, None));
        assert_eq!(routes[1].network.to_string(), "::/1");
        assert_eq!(
            routes[2].to_string(),
            "203.0.113.10/32 via 192.168.1.1 dev eth0"
        );
        assert_eq!(wanted(&config, TUN, None, None).len(), 2);
    }

    #[test]
    fn test_state_line_round_trips() {
        let mut routes = wanted(
            &config(&["198.18.0.0/16", "8000::/1"], &["1.1.1.1/32"]),
            TUN,
            Some(&ethernet()),
            None,
        );
        routes.push(Route {
            mtu: Some(9000),
            ..Route::on_link("10.66.0.30/32".parse().unwrap(), "groupn")
        });
        for route in routes {
            assert_eq!(Route::parse(&route.state_line()), Some(route));
        }
        assert_eq!(Route::parse("198.18.0.0/16 eth0 -"), None);
        assert_eq!(Route::parse("198.18.0.0/16 eth0 x -"), None);
    }

    #[test]
    fn test_display_is_what_ip_route_takes() {
        let route = Route {
            mtu: Some(9000),
            ..Route::on_link("10.66.0.30/32".parse().unwrap(), "groupn")
        };
        assert_eq!(route.to_string(), "10.66.0.30/32 dev groupn mtu 9000");
    }
}
