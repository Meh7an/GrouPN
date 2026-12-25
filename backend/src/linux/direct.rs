//! A LAN direct link on Linux (v0.3 M3.2): a second kernel WireGuard link beside a hub's, with
//! this device's key and overlay address, that listens on the slot's direct port. A peer's
//! traffic is moved onto it by a `/32` route alone: it wins over the hub link's routes, and the
//! hub's take over the moment it goes, so there is nothing to restore.
//!
//! WireGuard holds a peer to its own source address but not to a destination, so an nftables
//! table drops whatever comes in through the link for any address but this device's overlay one,
//! before the kernel routes it: the hub would not carry it either. Where `nft` is missing the
//! link is not opened. Forwarding stays as it is on the link, since a port a container publishes
//! on this device is reached that way through the hub too.

use std::{
    fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    num::NonZeroU32,
};

use netlink_packet_wireguard::{
    WireguardAttribute, WireguardCmd, WireguardPeer, WireguardPeerAttribute, WireguardPeerFlags,
};
use router::Network;
use rtnetlink::packet_core::{NLM_F_ACK, NLM_F_DUMP, NLM_F_REQUEST};
use shared::{
    WgPublicKey,
    tunnel::{LinkSpec, PeerSpec, Slot},
};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::task::spawn_blocking;

use super::{
    netlink::Netlink,
    wireguard::{Error, device, direct_link_name, link_name, peer_message, request},
};
use crate::{
    app_rules::{Commands, SysCommands},
    kernel_routes::Route,
};

/// The discard port, where a probe goes. The guard drops it, once WireGuard has counted it.
const DISCARD_PORT: u16 = 9;
/// What a probe carries, and the UDP length the guard knows it by.
const PROBE: &[u8] = &[0];
const PROBE_UDP_LEN: usize = 8 + PROBE.len();
/// `rp_filter`'s modes: a peer's packets come in by either link while the two sides switch, which
/// only the strict one drops.
const STRICT: &str = "1";
const LOOSE: &str = "2";

/// A peer's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerStats {
    pub public_key: WgPublicKey,
    pub received_bytes: u64,
    pub shook_hands: bool,
}

/// An open direct link. The kernel keeps one that is only dropped, until [`sweep`].
#[derive(Debug)]
pub struct DirectLink {
    name: String,
    hub_link: String,
    table: String,
    address: Ipv4Addr,
    /// Where the probes leave from: bound to the link, whichever way a peer's traffic goes.
    probes: Socket,
}

impl DirectLink {
    /// Opens `slot`'s direct link as `link` says, replacing one that is up. No traffic goes
    /// through it yet.
    ///
    /// # Errors
    /// Returns why the guard or the link could not be made; nothing of it is left then.
    pub async fn open(slot: Slot, link: &LinkSpec) -> Result<Self, Error> {
        let name = direct_link_name(slot);
        let table = table_name(slot);
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        netlink
            .delete_link(&name)
            .await
            .map_err(Error::kernel("removing the link up before"))?;
        guard(&table, &name, link.address).await?;
        match set_up(&netlink, slot, &name, link).await {
            Ok(probes) => Ok(Self {
                hub_link: link_name(slot),
                name,
                table,
                address: link.address,
                probes,
            }),
            Err(error) => {
                if let Err(error) = remove(&netlink, &name, &table).await {
                    tracing::warn!(%error, link = %name, "removing the half-made link failed");
                }
                Err(error)
            }
        }
    }

    /// Adds `peer`, or points it at another endpoint and keeps its session.
    ///
    /// # Errors
    /// Returns why the kernel refused.
    pub async fn set_peer(&self, peer: &PeerSpec) -> Result<(), Error> {
        self.change(peer_message(peer))
            .await
            .map_err(Error::kernel("setting a direct peer"))
    }

    /// Forgets the peer with `key`; an unknown one is no error.
    ///
    /// # Errors
    /// Returns why the kernel refused.
    pub async fn remove_peer(&self, key: &WgPublicKey) -> Result<(), Error> {
        self.change(WireguardPeer(vec![
            WireguardPeerAttribute::PublicKey(*key.as_bytes()),
            WireguardPeerAttribute::Flags(WireguardPeerFlags::RemoveMe),
        ]))
        .await
        .map_err(Error::kernel("removing a direct peer"))
    }

    async fn change(&self, peer: WireguardPeer) -> io::Result<()> {
        let attributes = vec![
            WireguardAttribute::IfName(self.name.clone()),
            WireguardAttribute::Peers(vec![peer]),
        ];
        request(
            WireguardCmd::SetDevice,
            attributes,
            NLM_F_REQUEST | NLM_F_ACK,
        )
        .await
        .map(drop)
    }

    /// Reads every peer's counters.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn stats(&self) -> Result<Vec<PeerStats>, Error> {
        let messages = request(
            WireguardCmd::GetDevice,
            vec![WireguardAttribute::IfName(self.name.clone())],
            NLM_F_REQUEST | NLM_F_DUMP,
        )
        .await
        .map_err(Error::kernel("reading the direct link's peers"))?;
        Ok(messages
            .into_iter()
            .flat_map(|message| message.attributes)
            .filter_map(|attribute| match attribute {
                WireguardAttribute::Peers(peers) => Some(peers),
                _ => None,
            })
            .flatten()
            .filter_map(|peer| counters(&peer))
            .collect())
    }

    /// Sends the peer at the overlay `address` one datagram through the link, to its discard
    /// port. One that is lost is made up for by the next.
    pub fn probe(&self, address: Ipv4Addr) {
        let to = SocketAddr::from((address, DISCARD_PORT));
        if let Err(error) = self.probes.send_to(PROBE, &to.into()) {
            tracing::debug!(%error, link = %self.name, "a probe was not sent");
        }
    }

    /// Routes the overlay `address` into the link.
    ///
    /// # Errors
    /// Returns why the kernel refused; the address stays on the hub's link then.
    pub async fn go_direct(&self, address: Ipv4Addr) -> Result<(), Error> {
        // The hub's link may have been made again since the last time.
        loosen(&self.hub_link);
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        netlink
            .add_route(&self.route(address))
            .await
            .map_err(Error::kernel("routing a peer to the direct link"))
    }

    /// Takes the route of the overlay `address` out of the link, so the hub's link carries it.
    ///
    /// # Errors
    /// Returns why the kernel refused.
    pub async fn go_hub(&self, address: Ipv4Addr) -> Result<(), Error> {
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        netlink
            .delete_route(&self.route(address))
            .await
            .map_err(Error::kernel("routing a peer to the hub"))
    }

    /// Checks that the link stands, and loads its guard again: a firewall that starts over
    /// flushes every table, and nothing tells the agent.
    ///
    /// # Errors
    /// Returns that the link is gone, or why the guard could not be loaded.
    pub async fn check(&self) -> Result<(), Error> {
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        let up = netlink
            .link(&self.name)
            .await
            .map_err(Error::kernel("reading the direct link"))?
            .is_some_and(|link| link.up);
        if !up {
            return Err(Error::kernel("finding the direct link")(
                io::ErrorKind::NotFound.into(),
            ));
        }
        loosen(&self.hub_link);
        guard(&self.table, &self.name, self.address).await
    }

    /// Removes the link with its routes, then its guard.
    ///
    /// # Errors
    /// Returns why one of them could not be removed.
    pub async fn close(self) -> Result<(), Error> {
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        remove(&netlink, &self.name, &self.table).await
    }

    /// At metric 0, below which there is none: the hub link's own `/32`s, which are the phones',
    /// have a higher one. On a hub link an older version made they have not, so a phone stays on
    /// the hub path until that link is made again.
    fn route(&self, address: Ipv4Addr) -> Route {
        Route::on_link(
            Network {
                address: IpAddr::V4(address),
                prefix_len: 32,
            },
            &self.name,
        )
    }
}

/// Removes every slot's direct link and guard that a crashed run left. Neither is handed over, so
/// it runs before each start.
///
/// # Errors
/// Returns why a link could not be removed.
pub async fn sweep() -> Result<(), Error> {
    let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
    for slot in Slot::all() {
        let name = direct_link_name(slot);
        if netlink
            .link(&name)
            .await
            .map_err(Error::kernel("reading a direct link"))?
            .is_some()
        {
            remove(&netlink, &name, &table_name(slot)).await?;
            tracing::info!(link = %name, "swept the LAN direct link a crash left");
        }
    }
    Ok(())
}

/// Removes the link, then the guard that no packet needs any more.
async fn remove(netlink: &Netlink, name: &str, table: &str) -> Result<(), Error> {
    netlink
        .delete_link(name)
        .await
        .map_err(Error::kernel("removing the direct link"))?;
    match load(empty(table)).await {
        // Without nft there is no table to remove.
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result.map_err(Error::kernel("removing the direct link's guard")),
    }
}

async fn set_up(
    netlink: &Netlink,
    slot: Slot,
    name: &str,
    link: &LinkSpec,
) -> Result<Socket, Error> {
    let index = netlink
        .add_wireguard(name)
        .await
        .map_err(Error::kernel("making the direct link"))?;
    let mut attributes = device(name, link);
    attributes.push(WireguardAttribute::ListenPort(slot.direct_port().get()));
    request(
        WireguardCmd::SetDevice,
        attributes,
        NLM_F_REQUEST | NLM_F_ACK,
    )
    .await
    .map_err(Error::kernel("configuring the direct link"))?;
    // The kernel checks where a packet came from only on a link that has an address.
    netlink
        .add_address(index, IpAddr::V4(link.address), 32)
        .await
        .map_err(Error::kernel("setting the direct link's address"))?;
    netlink
        .set_up(index, u32::from(link.mtu))
        .await
        .map_err(Error::kernel("bringing the direct link up"))?;
    loosen(name);
    loosen(&link_name(slot));
    probe_socket(index, link.address).map_err(Error::kernel("opening the probes' socket"))
}

fn probe_socket(index: u32, address: Ipv4Addr) -> io::Result<Socket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Bound to the link, a peer needs no route there: the kernel takes it as on the link.
    socket.bind_device_by_index_v4(NonZeroU32::new(index))?;
    socket.bind(&SocketAddr::from((address, 0)).into())?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn counters(peer: &WireguardPeer) -> Option<PeerStats> {
    let mut key = None;
    let mut received_bytes = 0;
    let mut shook_hands = false;
    for attribute in &peer.0 {
        match attribute {
            WireguardPeerAttribute::PublicKey(bytes) => key = Some(*bytes),
            WireguardPeerAttribute::RxBytes(bytes) => received_bytes = *bytes,
            WireguardPeerAttribute::LastHandshake(time) => shook_hands = time.seconds != 0,
            _ => {}
        }
    }
    Some(PeerStats {
        public_key: WgPublicKey::from_bytes(key?),
        received_bytes,
        shook_hands,
    })
}

/// Turns strict reverse-path filtering on `link` into loose. A link with none keeps none.
fn loosen(link: &str) {
    let path = |name: &str| format!("/proc/sys/net/ipv4/conf/{name}/rp_filter");
    let is_strict =
        |name: &str| fs::read_to_string(path(name)).is_ok_and(|mode| mode.trim() == STRICT);
    // The kernel uses the higher of the two.
    if !(is_strict(link) || is_strict("all")) {
        return;
    }
    if let Err(error) = fs::write(path(link), LOOSE)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, %link, "loosening reverse-path filtering failed");
    }
}

fn table_name(slot: Slot) -> String {
    format!("groupn_direct{slot}")
}

/// The guard, in one transaction: declared, deleted and made anew, so no packet sees a moment
/// without it. It runs before the kernel tracks or redirects a connection, on the destination
/// the peer sent to.
fn ruleset(table: &str, link: &str, address: Ipv4Addr) -> String {
    let mut text = empty(table);
    text.push_str(&format!(
        "table inet {table} {{
    chain incoming {{
        type filter hook prerouting priority raw; policy accept;
        iifname \"{link}\" ip daddr != {address} drop
        iifname \"{link}\" meta nfproto ipv6 drop
        iifname \"{link}\" udp dport {DISCARD_PORT} udp length {PROBE_UDP_LEN} drop
    }}
}}
"
    ));
    text
}

/// What leaves no table called `table`.
fn empty(table: &str) -> String {
    format!("table inet {table}\ndelete table inet {table}\n")
}

/// Loads the guard of `link`, new or again.
async fn guard(table: &str, link: &str, address: Ipv4Addr) -> Result<(), Error> {
    load(ruleset(table, link, address)).await.map_err(unguarded)
}

fn unguarded(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::NotFound => Error::NoNftables,
        _ => Error::kernel("setting the direct link's guard")(error),
    }
}

/// Runs `nft` on `ruleset`; `NotFound` says that it is not installed.
async fn load(ruleset: String) -> io::Result<()> {
    let run = move || SysCommands.run("nft", &["-f".to_owned(), "-".to_owned()], Some(&ruleset));
    let output = spawn_blocking(run).await.map_err(io::Error::other)??;
    if output.success {
        return Ok(());
    }
    Err(io::Error::other(format!("nft: {}", output.stderr.trim())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ruleset_drops_everything_but_this_devices_own_address() {
        let text = ruleset("groupn_direct1", "groupn-d1", Ipv4Addr::new(10, 67, 0, 22));

        assert_eq!(
            text,
            "\
table inet groupn_direct1
delete table inet groupn_direct1
table inet groupn_direct1 {
    chain incoming {
        type filter hook prerouting priority raw; policy accept;
        iifname \"groupn-d1\" ip daddr != 10.67.0.22 drop
        iifname \"groupn-d1\" meta nfproto ipv6 drop
        iifname \"groupn-d1\" udp dport 9 udp length 9 drop
    }
}
"
        );
    }

    #[test]
    fn test_only_a_missing_nft_is_named_as_such() {
        assert!(matches!(
            unguarded(io::ErrorKind::NotFound.into()),
            Error::NoNftables
        ));
        assert!(matches!(
            unguarded(io::Error::other("nft: syntax error")),
            Error::Kernel { .. }
        ));
    }

    #[test]
    fn test_counters_need_a_key_and_a_finished_handshake() {
        let key = WireguardPeerAttribute::PublicKey([7; 32]);
        let peer = WireguardPeer(vec![key, WireguardPeerAttribute::RxBytes(148)]);

        assert_eq!(
            counters(&peer),
            Some(PeerStats {
                public_key: WgPublicKey::from_bytes([7; 32]),
                received_bytes: 148,
                shook_hands: false,
            })
        );
        assert_eq!(counters(&WireguardPeer(Vec::new())), None);
    }
}
