//! The machine's network adapters, read the same way on every OS, with a wake-up on each change
//! and the choice of the adapter the tunnel's outer socket should leave from.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::{fmt, net::Ipv4Addr};

#[cfg(target_os = "linux")]
pub use linux::{read, watch};
#[cfg(target_os = "macos")]
pub use macos::{read, watch};
#[cfg(windows)]
pub use windows::{read, watch};

/// The overlay, `10.66.0.0/24`.
pub const OVERLAY: (Ipv4Addr, u8) = (Ipv4Addr::new(10, 66, 0, 0), 24);
/// The router's TUN and FakeIP ranges, inside `198.18.0.0/15`.
const ROUTER: (Ipv4Addr, u8) = (Ipv4Addr::new(198, 18, 0, 0), 15);
/// Tailscale's addresses come from the shared address space, `100.64.0.0/10`.
const SHARED_SPACE: (Ipv4Addr, u8) = (Ipv4Addr::new(100, 64, 0, 0), 10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Wired,
    Wireless,
    Tunnel,
    Virtual,
    Loopback,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Wired => "wired",
            Self::Wireless => "wireless",
            Self::Tunnel => "tunnel",
            Self::Virtual => "virtual",
            Self::Loopback => "loopback",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    pub index: u32,
    pub name: String,
    /// What survives a reboot and a rename: the GUID on Windows, else the MAC, else the name.
    pub id: String,
    pub kind: Kind,
    /// Up with a link: a cable or an association.
    pub up: bool,
    pub ipv4: Vec<Ipv4Addr>,
    /// The gateway of this adapter's IPv4 default route.
    pub gateway: Option<Ipv4Addr>,
    /// The default route's metric as the OS ranks it: route plus interface metric on Windows,
    /// the route's metric on Linux, the default's place in the table on macOS.
    pub metric: Option<u32>,
}

impl Adapter {
    /// Whose tunnel or virtual adapter this is, when it is GrouPN's own or Tailscale's.
    pub fn owner(&self) -> Option<&'static str> {
        let name = self.name.to_ascii_lowercase();
        let tunnel = matches!(self.kind, Kind::Tunnel | Kind::Virtual);
        let holds = |network| tunnel && self.ipv4.iter().any(|&address| inside(address, network));
        if name.contains("groupn") || holds(OVERLAY) || holds(ROUTER) {
            Some("groupn")
        } else if name.contains("tailscale") || holds(SHARED_SPACE) {
            Some("tailscale")
        } else {
            None
        }
    }

    /// Whether the outer socket may leave from it: up, with an address and a default route, and
    /// never a tunnel, our own TUN or Tailscale's.
    pub fn usable(&self) -> bool {
        self.up
            && self.gateway.is_some()
            && !self.ipv4.is_empty()
            && !matches!(self.kind, Kind::Tunnel | Kind::Loopback)
            && self.owner().is_none()
    }

    pub fn matches(&self, wanted: &str) -> bool {
        self.id.eq_ignore_ascii_case(wanted) || self.name == wanted
    }

    fn rank(&self) -> (u32, &str) {
        (self.metric.unwrap_or(u32::MAX), &self.id)
    }
}

pub fn inside(address: Ipv4Addr, (network, prefix): (Ipv4Addr, u8)) -> bool {
    let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
    u32::from(address) & mask == u32::from(network) & mask
}

/// The adapter for the outer socket: the first of `prefer` that is usable, else the usable one
/// with the lowest metric, a tie broken by id so the choice never flips by itself. Adapters whose
/// id is in `avoid` are passed over.
pub fn choose<'a>(
    adapters: &'a [Adapter],
    prefer: &[String],
    avoid: &[String],
) -> Option<&'a Adapter> {
    let usable: Vec<&Adapter> = adapters
        .iter()
        .filter(|adapter| adapter.usable() && !avoid.contains(&adapter.id))
        .collect();
    prefer
        .iter()
        .find_map(|wanted| {
            usable
                .iter()
                .copied()
                .find(|adapter| adapter.matches(wanted))
        })
        .or_else(|| usable.into_iter().min_by(|a, b| a.rank().cmp(&b.rank())))
}

/// The adapters the OS's own default route could pick: every usable one at the lowest metric.
pub fn os_default(adapters: &[Adapter]) -> Vec<&Adapter> {
    let usable = adapters.iter().filter(|adapter| adapter.usable());
    let lowest = usable.clone().filter_map(|adapter| adapter.metric).min();
    usable
        .filter(|adapter| adapter.metric.is_some() && adapter.metric == lowest)
        .collect()
}

/// One line per adapter, for the log.
pub fn table(adapters: &[Adapter]) -> String {
    adapters.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// What changed between two reads, one line per adapter that is new, gone or different.
pub fn diff(before: &[Adapter], after: &[Adapter]) -> Vec<String> {
    let find =
        |list: &[Adapter], index| list.iter().find(|adapter| adapter.index == index).cloned();
    let mut lines = Vec::new();
    for adapter in after {
        match find(before, adapter.index) {
            None => lines.push(format!("new  {}", line(adapter))),
            Some(old) if old != *adapter => lines.push(format!("now  {}", line(adapter))),
            Some(_) => {}
        }
    }
    for adapter in before {
        if find(after, adapter.index).is_none() {
            lines.push(format!("gone {}", line(adapter)));
        }
    }
    lines
}

/// The spike's choice and the OS's, in words.
pub fn choices(adapters: &[Adapter], prefer: &[String]) -> String {
    let ours = choose(adapters, prefer, &[]).map_or("none", |adapter| adapter.name.as_str());
    let os: Vec<&str> = os_default(adapters)
        .into_iter()
        .map(|adapter| adapter.name.as_str())
        .collect();
    let tie = if os.len() > 1 { " (a tie)" } else { "" };
    format!(
        "spike chooses {ours}; the OS default is {}{tie}",
        os.join(" or ")
    )
}

pub fn line(adapter: &Adapter) -> String {
    let ipv4: Vec<String> = adapter.ipv4.iter().map(Ipv4Addr::to_string).collect();
    let optional = |value: Option<String>| value.unwrap_or_else(|| "-".to_owned());
    format!(
        "{index:>3} {name:<20} {kind:<8} {state:<4} {usable:<6} owner={owner:<9} ipv4={ipv4} \
         gw={gateway} metric={metric} id={id}",
        index = adapter.index,
        name = adapter.name,
        kind = adapter.kind,
        state = if adapter.up { "up" } else { "down" },
        usable = if adapter.usable() { "usable" } else { "-" },
        owner = adapter.owner().unwrap_or("-"),
        ipv4 = if ipv4.is_empty() {
            "-".to_owned()
        } else {
            ipv4.join(",")
        },
        gateway = optional(adapter.gateway.map(|gateway| gateway.to_string())),
        metric = optional(adapter.metric.map(|metric| metric.to_string())),
        id = adapter.id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(index: u32, name: &str, kind: Kind, metric: u32) -> Adapter {
        Adapter {
            index,
            name: name.to_owned(),
            id: format!("id-{name}"),
            kind,
            up: true,
            ipv4: vec![Ipv4Addr::new(192, 168, 1, 10 + index as u8)],
            gateway: Some(Ipv4Addr::new(192, 168, 1, 1)),
            metric: Some(metric),
        }
    }

    fn names(chosen: Option<&Adapter>) -> Option<&str> {
        chosen.map(|adapter| adapter.name.as_str())
    }

    #[test]
    fn test_choose_takes_the_first_preferred_adapter_that_is_usable() {
        let mut wifi = adapter(2, "wlan0", Kind::Wireless, 600);
        let wired = adapter(1, "eth0", Kind::Wired, 100);
        let adapters = vec![wired.clone(), wifi.clone()];
        let prefer = vec!["id-wlan0".to_owned(), "eth0".to_owned()];

        assert_eq!(names(choose(&adapters, &prefer, &[])), Some("wlan0"));

        wifi.up = false;
        let adapters = vec![wired, wifi];
        assert_eq!(names(choose(&adapters, &prefer, &[])), Some("eth0"));
    }

    #[test]
    fn test_choose_without_a_preference_takes_the_lowest_metric_then_the_id() {
        let adapters = vec![
            adapter(3, "eth2", Kind::Wired, 100),
            adapter(1, "eth1", Kind::Wired, 100),
            adapter(2, "eth0", Kind::Wired, 200),
        ];

        assert_eq!(names(choose(&adapters, &[], &[])), Some("eth1"));
        assert_eq!(os_default(&adapters).len(), 2, "both at 100 are tied");
    }

    #[test]
    fn test_choose_never_takes_a_tunnel_ours_or_tailscale_even_when_preferred() {
        let mut tailscale = adapter(4, "tailscale0", Kind::Tunnel, 1);
        tailscale.ipv4 = vec![Ipv4Addr::new(100, 100, 7, 1)];
        let mut ours = adapter(5, "GrouPN Router", Kind::Virtual, 1);
        ours.ipv4 = vec![Ipv4Addr::new(198, 19, 0, 1)];
        let mut wireguard = adapter(6, "wg-other", Kind::Tunnel, 1);
        wireguard.ipv4 = vec![Ipv4Addr::new(10, 9, 0, 2)];
        let wired = adapter(1, "eth0", Kind::Wired, 100);
        let adapters = vec![tailscale, ours, wireguard, wired];
        let prefer = vec![
            "tailscale0".to_owned(),
            "GrouPN Router".to_owned(),
            "wg-other".to_owned(),
        ];

        assert_eq!(names(choose(&adapters, &prefer, &[])), Some("eth0"));
        assert_eq!(adapters[0].owner(), Some("tailscale"));
        assert_eq!(adapters[1].owner(), Some("groupn"));
        assert_eq!(adapters[2].owner(), None);
    }

    #[test]
    fn test_a_wired_adapter_in_the_shared_space_is_no_tailscale() {
        let mut carrier = adapter(1, "eth0", Kind::Wired, 100);
        carrier.ipv4 = vec![Ipv4Addr::new(100, 72, 3, 9)];

        assert_eq!(carrier.owner(), None);
        assert!(carrier.usable());
    }

    #[test]
    fn test_choose_passes_over_avoided_adapters() {
        let adapters = vec![
            adapter(1, "eth0", Kind::Wired, 100),
            adapter(2, "eth1", Kind::Wired, 200),
        ];

        let chosen = choose(&adapters, &[], &["id-eth0".to_owned()]);

        assert_eq!(names(chosen), Some("eth1"));
        assert_eq!(
            names(choose(&adapters, &[], &adapters_ids(&adapters))),
            None
        );
    }

    fn adapters_ids(adapters: &[Adapter]) -> Vec<String> {
        adapters.iter().map(|adapter| adapter.id.clone()).collect()
    }
}
