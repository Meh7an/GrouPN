//! Where an authenticated client's TCP request may go, and the dial there. The rules are the hub's
//! sing-box config's: any destination, domains resolved to IPv4 only, the hub's loopback refused
//! except wgframe's port, which is served in-process and never dialled. An unspecified address
//! (0.0.0.0, ::) reaches the hub's own services on Linux, so it is refused as loopback is.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

use shared::method::FRAME_PORT;
use tokio::{
    net::{TcpStream, lookup_host},
    time::timeout,
};
use transport::{Target, TargetHost};

/// The destination our nodes' wgframe streams ask for.
pub(crate) const FRAME_DESTINATION: SocketAddr =
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), FRAME_PORT);
/// sing-box's direct dial timeout.
const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

/// Where a request is served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Route {
    /// wgframe, in this process.
    Frame,
    /// A TCP dial to the first of these addresses that answers.
    Dial(Vec<SocketAddr>),
}

/// Why a request's destination is not served.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("a loopback or unspecified destination")]
    Local,
    #[error("a destination with no IPv4 address")]
    NoAddress,
    #[error("the destination's lookup failed")]
    Lookup(#[source] io::Error),
}

/// Decides where `target` goes, resolving a domain to its IPv4 addresses. `refuse_local` is off
/// only in tests.
///
/// # Errors
/// [`Refused`] for a local destination, a domain with no IPv4 address or a failed lookup.
pub(crate) async fn route(target: &Target, refuse_local: bool) -> Result<Route, Refused> {
    let addresses = resolve(target).await?;
    if addresses.contains(&FRAME_DESTINATION) {
        return Ok(Route::Frame);
    }
    if refuse_local && addresses.iter().any(|address| is_local(address.ip())) {
        return Err(Refused::Local);
    }
    Ok(Route::Dial(addresses))
}

/// Decides where a UDP datagram for `target` goes, the first address it has. The rules are the
/// same as [`route`]'s, except that the hub's WireGuard at `wireguard` is reachable (the phones'
/// sing-box app sends its WireGuard there as XUDP) and wgframe's TCP port is not special.
///
/// # Errors
/// [`Refused`] for a local destination other than `wireguard`, a domain with no IPv4 address or a
/// failed lookup.
pub(crate) async fn route_udp(
    target: &Target,
    refuse_local: bool,
    wireguard: SocketAddr,
) -> Result<SocketAddr, Refused> {
    let addresses = resolve(target).await?;
    if addresses.contains(&wireguard) {
        return Ok(wireguard);
    }
    if refuse_local && addresses.iter().any(|address| is_local(address.ip())) {
        return Err(Refused::Local);
    }
    addresses.first().copied().ok_or(Refused::NoAddress)
}

/// The addresses of `target`: itself, or a domain's IPv4 addresses.
async fn resolve(target: &Target) -> Result<Vec<SocketAddr>, Refused> {
    match &target.host {
        TargetHost::Ipv4(ip) => Ok(vec![SocketAddr::from((*ip, target.port))]),
        TargetHost::Ipv6(ip) => Ok(vec![SocketAddr::from((*ip, target.port))]),
        TargetHost::Domain(name) => {
            let found = timeout(LOOKUP_TIMEOUT, lookup_host((name.as_str(), target.port)))
                .await
                .map_err(|_| Refused::Lookup(io::ErrorKind::TimedOut.into()))?
                .map_err(Refused::Lookup)?;
            let found: Vec<SocketAddr> = found.filter(SocketAddr::is_ipv4).collect();
            if found.is_empty() {
                return Err(Refused::NoAddress);
            }
            Ok(found)
        }
        _ => Err(Refused::NoAddress),
    }
}

fn is_local(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    ip.is_loopback() || ip.is_unspecified()
}

/// Dials the first address that answers within sing-box's 5 s in all.
///
/// # Errors
/// When none does.
pub(crate) async fn dial(addresses: &[SocketAddr]) -> io::Result<TcpStream> {
    let attempt = async {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
        for address in addresses {
            match TcpStream::connect(address).await {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    return Ok(stream);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    };
    timeout(DIAL_TIMEOUT, attempt)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the destination did not answer"))?
}

#[cfg(test)]
mod tests {
    use std::net::Ipv6Addr;

    use super::*;

    fn target(address: &str) -> Target {
        Target::from(address.parse::<SocketAddr>().unwrap())
    }

    #[tokio::test]
    async fn test_route_serves_the_frame_destination_in_process() {
        assert_eq!(
            route(&target("127.0.0.1:7001"), true).await.unwrap(),
            Route::Frame
        );
        let by_name = Target {
            host: TargetHost::Domain("localhost".into()),
            port: FRAME_PORT,
        };
        assert_eq!(route(&by_name, true).await.unwrap(), Route::Frame);
    }

    #[tokio::test]
    async fn test_route_refuses_loopback_and_unspecified_destinations() {
        for address in [
            "127.0.0.1:22",
            "127.8.9.10:443",
            "0.0.0.0:22",
            "[::1]:22",
            "[::]:22",
            "[::ffff:127.0.0.1]:22",
        ] {
            assert!(
                matches!(route(&target(address), true).await, Err(Refused::Local)),
                "{address}"
            );
        }
        let by_name = Target {
            host: TargetHost::Domain("localhost".into()),
            port: 22,
        };
        assert!(matches!(route(&by_name, true).await, Err(Refused::Local)));
    }

    #[tokio::test]
    async fn test_route_dials_other_addresses_as_given() {
        assert_eq!(
            route(&target("10.66.0.1:22"), true).await.unwrap(),
            Route::Dial(vec!["10.66.0.1:22".parse().unwrap()])
        );
        let v6 = SocketAddr::from((Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1), 443));
        assert_eq!(
            route(&Target::from(v6), true).await.unwrap(),
            Route::Dial(vec![v6])
        );
        assert_eq!(
            route(&target("127.0.0.1:22"), false).await.unwrap(),
            Route::Dial(vec!["127.0.0.1:22".parse().unwrap()])
        );
    }

    #[tokio::test]
    async fn test_route_udp_reaches_only_the_hubs_wireguard_on_loopback() {
        let wireguard: SocketAddr = "127.0.0.1:51820".parse().unwrap();
        for address in ["127.0.0.1:51820", "10.66.0.1:443", "198.51.100.2:51820"] {
            let expected = address.parse().unwrap();
            assert_eq!(
                route_udp(&target(address), true, wireguard).await.unwrap(),
                expected,
                "{address}"
            );
        }
        let by_name = Target {
            host: TargetHost::Domain("localhost".into()),
            port: 51820,
        };
        assert_eq!(
            route_udp(&by_name, true, wireguard).await.unwrap(),
            wireguard
        );
        for address in [
            "127.0.0.1:22",
            "127.0.0.1:7001",
            "127.0.0.2:51820",
            "0.0.0.0:51820",
            "[::1]:51820",
        ] {
            assert!(
                matches!(
                    route_udp(&target(address), true, wireguard).await,
                    Err(Refused::Local)
                ),
                "{address}"
            );
        }
        assert!(
            route_udp(&target("127.0.0.1:22"), false, wireguard)
                .await
                .is_ok()
        );
    }
}
