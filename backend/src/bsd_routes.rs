//! macOS's routes as `route(8)` takes them: which ones the router's plan needs, the physical way
//! out as `netstat -rn` lists it, and the state file's lines. Interfaces go by name, since a utun
//! made again may get another index.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use router::{Network, NetworkConfig};

/// The way out of the machine for one address family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    pub interface: String,
    pub index: u32,
    pub gateway: IpAddr,
}

/// Where a route sends its traffic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Via {
    /// Straight onto an interface, as into a utun.
    Interface(String),
    /// Through a gateway on `interface`. A scoped route is seen only by sockets bound to that
    /// interface (`IP_BOUND_IF`).
    Gateway {
        gateway: IpAddr,
        interface: String,
        scoped: bool,
    },
}

/// One route in the routing table, which a reboot clears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub network: Network,
    pub via: Via,
    /// The path MTU for this route alone, as `route ... -mtu` sets it.
    pub mtu: Option<u32>,
}

impl Route {
    /// A route straight onto `interface`.
    pub fn on_interface(network: Network, interface: &str) -> Self {
        Self {
            network,
            via: Via::Interface(interface.to_owned()),
            mtu: None,
        }
    }

    fn via_path(network: Network, path: &Path, scoped: bool) -> Self {
        Self {
            network,
            via: Via::Gateway {
                gateway: path.gateway,
                interface: path.interface.clone(),
                scoped,
            },
            mtu: None,
        }
    }

    /// Whether this is a scoped default, which the system may hold already.
    pub fn is_scoped_default(&self) -> bool {
        self.network.prefix_len == 0 && matches!(self.via, Via::Gateway { scoped: true, .. })
    }

    /// The arguments `route -n add` or `route -n delete` takes after the action.
    pub fn args(&self) -> Vec<String> {
        let mut args = Vec::new();
        let v6 = self.network.address.is_ipv6();
        if v6 {
            args.push("-inet6".to_owned());
        }
        if let Via::Gateway {
            interface,
            scoped: true,
            ..
        } = &self.via
        {
            args.extend(["-ifscope".to_owned(), interface.clone()]);
        }
        let host_len = if v6 { 128 } else { 32 };
        match self.network.prefix_len {
            0 => args.push("default".to_owned()),
            len if len == host_len => {
                args.extend(["-host".to_owned(), self.network.address.to_string()]);
            }
            _ => args.extend(["-net".to_owned(), self.network.to_string()]),
        }
        match &self.via {
            Via::Interface(name) => args.extend(["-interface".to_owned(), name.clone()]),
            Via::Gateway {
                gateway, interface, ..
            } => args.push(gateway_text(*gateway, interface)),
        }
        if let Some(mtu) = self.mtu {
            args.extend(["-mtu".to_owned(), mtu.to_string()]);
        }
        args
    }

    /// The line the state file keeps for it.
    pub fn state_line(&self) -> String {
        let mtu = self
            .mtu
            .map_or_else(|| "-".to_owned(), |mtu| mtu.to_string());
        match &self.via {
            Via::Interface(name) => format!("{} if {name} {mtu}", self.network),
            Via::Gateway {
                gateway,
                interface,
                scoped,
            } => {
                let kind = if *scoped { "scoped" } else { "gw" };
                format!("{} {kind} {gateway} {interface} {mtu}", self.network)
            }
        }
    }

    /// Reads a line of the state file; `None` when it is not one.
    pub fn parse(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let network: Network = fields.first()?.parse().ok()?;
        let (via, mtu) = match fields.as_slice() {
            [_, "if", name, mtu] => (Via::Interface((*name).to_owned()), *mtu),
            [_, kind @ ("gw" | "scoped"), gateway, interface, mtu] => (
                Via::Gateway {
                    gateway: gateway.parse().ok()?,
                    interface: (*interface).to_owned(),
                    scoped: *kind == "scoped",
                },
                *mtu,
            ),
            _ => return None,
        };
        let mtu = match mtu {
            "-" => None,
            mtu => Some(mtu.parse().ok()?),
        };
        Some(Self { network, via, mtu })
    }
}

/// As `route` takes it.
impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.args().join(" "))
    }
}

/// A link-local IPv6 gateway needs its interface as a scope.
fn gateway_text(gateway: IpAddr, interface: &str) -> String {
    match gateway {
        IpAddr::V6(address) if is_link_local(address) => format!("{address}%{interface}"),
        gateway => gateway.to_string(),
    }
}

fn is_link_local(address: Ipv6Addr) -> bool {
    address.segments()[0] & 0xffc0 == 0xfe80
}

/// The physical default route in `netstat -rn -f inet` (or `inet6`) output: the first default
/// through a gateway address, on none of `ours`, unscoped ones (no `I` flag) first. Default
/// routes straight onto an interface, as VPNs add, are never it. The gateway's `%scope` is
/// dropped.
pub fn physical_default(output: &str, ours: &[&str]) -> Option<(IpAddr, String)> {
    let candidates: Vec<(IpAddr, &str, bool)> = gateway_defaults(output)
        .filter(|(_, interface, _)| !ours.contains(interface))
        .collect();
    candidates
        .iter()
        .find(|(_, _, scoped)| !scoped)
        .or_else(|| candidates.first())
        .map(|(gateway, interface, _)| (*gateway, (*interface).to_owned()))
}

/// The scoped defaults through a gateway in `netstat -rn -f inet` (or `inet6`) output, as
/// [`wanted`] would make them. macOS may drop one on a network change, and a socket bound to its
/// interface then gets ENETUNREACH.
pub fn scoped_defaults(output: &str) -> Vec<Route> {
    gateway_defaults(output)
        .filter(|(_, _, scoped)| *scoped)
        .map(|(gateway, interface, _)| Route {
            network: default_for(gateway),
            via: Via::Gateway {
                gateway,
                interface: interface.to_owned(),
                scoped: true,
            },
            mtu: None,
        })
        .collect()
}

/// The default routes through a gateway address in `netstat -rn` output, each with its interface
/// and whether it is scoped (`I` flag). The gateway's `%scope` is dropped.
fn gateway_defaults(output: &str) -> impl Iterator<Item = (IpAddr, &str, bool)> {
    output.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [destination, gateway, flags, interface, ..] = fields.as_slice() else {
            return None;
        };
        if *destination != "default" {
            return None;
        }
        let gateway: IpAddr = gateway.split('%').next()?.parse().ok()?;
        Some((gateway, *interface, flags.contains('I')))
    })
}

/// The routes `wanted` needs: a scoped default for each family whose default halves go into the
/// TUN (or every `IP_BOUND_IF` socket gets ENETUNREACH), then past the TUN on the physical paths,
/// then into the TUN `tun`, so the exit's address is never captured, not even for a moment. An
/// excluded network with no physical path is left out until the next network change.
pub fn wanted(
    wanted: &NetworkConfig,
    tun: &str,
    v4: Option<&Path>,
    v6: Option<&Path>,
) -> Vec<Route> {
    let path_for = |network: &Network| if network.address.is_ipv4() { v4 } else { v6 };
    let scoped = wanted
        .tun_routes
        .iter()
        .filter(|network| network.prefix_len == 1)
        .filter_map(|network| {
            let path = path_for(network)?;
            Some(Route::via_path(default_for(network.address), path, true))
        });
    let into_tun = wanted
        .tun_routes
        .iter()
        .map(|network| Route::on_interface(*network, tun));
    let past_it = wanted
        .excluded_routes
        .iter()
        .filter_map(|network| Some(Route::via_path(*network, path_for(network)?, false)));
    let mut routes: Vec<Route> = Vec::new();
    for route in scoped.chain(past_it).chain(into_tun) {
        if !routes.contains(&route) {
            routes.push(route);
        }
    }
    routes
}

/// The host networks of the physical `resolvers`, for routing them into the TUN when every name is
/// captured, so a resolver on the local subnet is captured too. A resolver that is also a
/// physical gateway, as a home router is, is left out: routing it into the TUN would take the
/// gateway, and every route through it, along.
pub fn resolver_hosts(resolvers: &[IpAddr], v4: Option<&Path>, v6: Option<&Path>) -> Vec<Network> {
    let gateways: Vec<IpAddr> = [v4, v6]
        .into_iter()
        .flatten()
        .map(|path| path.gateway)
        .collect();
    resolvers
        .iter()
        .filter(|address| !gateways.contains(address))
        .map(|&address| Network {
            address,
            prefix_len: if address.is_ipv4() { 32 } else { 128 },
        })
        .collect()
}

/// The default network of `address`'s family.
fn default_for(address: IpAddr) -> Network {
    let address = if address.is_ipv4() {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    } else {
        IpAddr::V6(Ipv6Addr::UNSPECIFIED)
    };
    Network {
        address,
        prefix_len: 0,
    }
}

#[cfg(test)]
mod tests {
    use router::DnsCapture;

    use super::*;

    const TUN: &str = "utun9";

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

    fn wifi() -> Path {
        Path {
            interface: "en0".to_owned(),
            index: 14,
            gateway: "192.168.1.1".parse().unwrap(),
        }
    }

    fn wifi_v6() -> Path {
        Path {
            interface: "en0".to_owned(),
            index: 14,
            gateway: "fe80::1".parse().unwrap(),
        }
    }

    fn lines(routes: &[Route]) -> Vec<String> {
        routes.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn test_wanted_full_capture_scopes_a_default_first() {
        let config = config(
            &["0.0.0.0/1", "128.0.0.0/1", "::/1", "8000::/1"],
            &["203.0.113.10/32"],
        );

        let routes = wanted(&config, TUN, Some(&wifi()), Some(&wifi_v6()));

        assert_eq!(
            lines(&routes),
            [
                "-ifscope en0 default 192.168.1.1",
                "-inet6 -ifscope en0 default fe80::1%en0",
                "-host 203.0.113.10 192.168.1.1",
                "-net 0.0.0.0/1 -interface utun9",
                "-net 128.0.0.0/1 -interface utun9",
                "-inet6 -net ::/1 -interface utun9",
                "-inet6 -net 8000::/1 -interface utun9",
            ]
        );
        assert!(routes[0].is_scoped_default());
        assert!(!routes[2].is_scoped_default());
    }

    #[test]
    fn test_resolver_hosts_leave_out_a_gateway() {
        let resolvers: Vec<IpAddr> = ["192.168.1.1", "192.168.1.53", "fe80::1", "fd00::53"]
            .iter()
            .map(|text| text.parse().unwrap())
            .collect();
        let hosts: Vec<String> = resolver_hosts(&resolvers, Some(&wifi()), Some(&wifi_v6()))
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(hosts, ["192.168.1.53/32", "fd00::53/128"]);
        assert_eq!(resolver_hosts(&resolvers, None, None).len(), 4);
    }

    #[test]
    fn test_wanted_without_paths_keeps_only_the_tun_routes() {
        let config = config(&["198.18.0.0/16", "::/1"], &["1.1.1.1/32"]);
        assert_eq!(
            lines(&wanted(&config, TUN, None, None)),
            [
                "-net 198.18.0.0/16 -interface utun9",
                "-inet6 -net ::/1 -interface utun9"
            ]
        );
    }

    #[test]
    fn test_args_carry_a_route_mtu() {
        let route = Route {
            mtu: Some(9000),
            ..Route::on_interface("10.66.0.30/32".parse().unwrap(), "utun7")
        };
        assert_eq!(
            route.to_string(),
            "-host 10.66.0.30 -interface utun7 -mtu 9000"
        );
    }

    #[test]
    fn test_state_line_round_trips() {
        let mut routes = wanted(
            &config(&["0.0.0.0/1", "8000::/1"], &["1.1.1.1/32"]),
            TUN,
            Some(&wifi()),
            Some(&wifi_v6()),
        );
        routes.push(Route {
            mtu: Some(9000),
            ..Route::on_interface("10.66.0.30/32".parse().unwrap(), "utun7")
        });
        for route in routes {
            assert_eq!(Route::parse(&route.state_line()), Some(route));
        }
        for bad in [
            "198.18.0.0/16 if utun9",
            "198.18.0.0/16 gw x en0 -",
            "198.18.0.0/16 via 1.1.1.1 en0 -",
            "198.18.0.0/16 if utun9 big",
        ] {
            assert_eq!(Route::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn test_physical_default_prefers_unscoped_gateways_off_our_interfaces() {
        let v4 = "Routing tables\n\nInternet:\n\
                  Destination        Gateway            Flags               Netif Expire\n\
                  default            link#26            UCSIg               utun6\n\
                  default            10.151.128.1       UGScIg                en0\n\
                  default            10.153.2.1         UGScg                en11\n\
                  0/1                link#30            UCS                 utun9\n\
                  10.153.2/23        link#18            UCS                  en11      !\n";
        assert_eq!(
            physical_default(v4, &["utun9"]),
            Some(("10.153.2.1".parse().unwrap(), "en11".to_owned()))
        );
        assert_eq!(
            physical_default(v4, &["en11"]),
            Some(("10.151.128.1".parse().unwrap(), "en0".to_owned()))
        );
        let v6 = "default    fe80::%utun0    UGcIg    utun0\n\
                  default    fe80::1%en0     UGcg     en0\n";
        assert_eq!(
            physical_default(v6, &[]),
            Some(("fe80::1".parse().unwrap(), "en0".to_owned()))
        );
        assert_eq!(physical_default("default link#26 UCSIg utun6\n", &[]), None);
    }

    #[test]
    fn test_scoped_defaults_match_the_wanted_ones_and_miss_a_dropped_one() {
        let config = config(&["0.0.0.0/1", "::/1"], &[]);
        let scoped: Vec<Route> = wanted(&config, TUN, Some(&wifi()), Some(&wifi_v6()))
            .into_iter()
            .filter(Route::is_scoped_default)
            .collect();
        let dropped = "0/1                utun9              UScg                utun9\n\
                       default            192.168.1.1        UGScg                 en0\n\
                       default            link#24            UCSIg               utun5\n";
        let held = "default            192.168.1.1        UGScg                 en0\n\
                    default            192.168.1.1        UGScIg                en0\n";
        let held_v6 = "default    fe80::1%en0      UGcg      en0\n\
                       default    fe80::1%en0      UGScIg    en0\n";

        assert!(scoped_defaults(dropped).is_empty());
        assert_eq!(scoped_defaults(held), scoped[..1]);
        assert_eq!(scoped_defaults(held_v6), scoped[1..]);
    }
}
