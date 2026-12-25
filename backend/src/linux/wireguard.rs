//! A hub's WireGuard link as a kernel WireGuard link set up over netlink: the link, its key and
//! peer, address, MTU and routes, then what gen.py's PostUp did (app peers' MTU routes, IP
//! forwarding). The key goes straight to the kernel, never to disk. The link outlives the process,
//! so a crash leaves it up until [`WireGuard::sweep`] or the next `up`, and an agent restarted for
//! an upgrade keeps it ([`WireGuard::adopt`]), with the TCP sessions on its address.
//!
//! Each connected hub has a link of its own, named by its slot (v0.3 M2.1): slot 0 keeps 0.2.x's
//! `groupn`, slot n is `groupn<n>`.

use std::{
    fs, io,
    net::{IpAddr, SocketAddr},
    num::NonZeroU32,
};

use futures_util::StreamExt;
use genetlink::GenetlinkHandle;
use netlink_packet_generic::GenlMessage;
use netlink_packet_wireguard::{
    WireguardAddressFamily, WireguardAllowedIp, WireguardAllowedIpAttr, WireguardAttribute,
    WireguardCmd, WireguardDeviceFlags, WireguardMessage, WireguardPeer, WireguardPeerAttribute,
    WireguardPeerFlags,
};
use router::Network;
use rtnetlink::packet_core::{
    NLM_F_ACK, NLM_F_DUMP, NLM_F_REQUEST, NetlinkMessage, NetlinkPayload,
};
use shared::{
    Ipv4Network, Overlay, Timestamp,
    tunnel::{LinkSpec, PeerSpec, Slot},
};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::sync::Mutex;

use super::netlink::Netlink;
use crate::{
    kernel_routes::Route,
    overlay::{RoutePolicy, subnet_routes},
};

/// The first slot's link name. Never `wg0`: the old setup's wg-quick link has that name.
pub const LINK_NAME: &str = "groupn";
/// What a LAN direct link's name starts with, before its slot's number.
const DIRECT_PREFIX: &str = "groupn-d";
/// The metric of a phone's route on the hub's link, so that a direct link's route to the same
/// phone, at metric 0, wins over it and falls back to it.
const PHONE_METRIC: u32 = 10;
const IP_FORWARD: &str = "/proc/sys/net/ipv4/ip_forward";
/// The discard port: the hub drops the datagram after its WireGuard has seen it.
const DISCARD_PORT: u16 = 9;

/// The name of `slot`'s link: [`LINK_NAME`], then `groupn1` and on.
pub fn link_name(slot: Slot) -> String {
    match slot.index() {
        0 => LINK_NAME.to_owned(),
        index => format!("{LINK_NAME}{index}"),
    }
}

/// The name of `slot`'s LAN direct link (v0.3 M3.2): `groupn-d0` and on.
pub fn direct_link_name(slot: Slot) -> String {
    format!("{DIRECT_PREFIX}{slot}")
}

/// Whether `name` is a LAN direct link's. It holds the same overlay address as its hub's link, so
/// a search for the hub's link by that address passes over it.
pub fn is_direct_link(name: &str) -> bool {
    name.starts_with(DIRECT_PREFIX)
}

/// The names of every slot's links, which are this agent's and never the physical path.
pub fn link_names() -> Vec<String> {
    Slot::all()
        .flat_map(|slot| [link_name(slot), direct_link_name(slot)])
        .collect()
}

/// Why a link could not be brought up or read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("{what} failed")]
    Kernel {
        what: &'static str,
        #[source]
        source: io::Error,
    },
    /// Another link has this device's overlay address, such as the old setup's `wg0`.
    #[error("{address} is already on {link}")]
    AddressTaken { address: IpAddr, link: String },
    /// A direct link is only opened behind its guard, which `nft` loads.
    #[error("nft is not installed; going direct on the LAN needs nftables")]
    NoNftables,
}

impl Error {
    pub(super) fn kernel(what: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Kernel { what, source }
    }
}

/// A link's state and counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub up: bool,
    pub mtu: Option<u16>,
    pub latest_handshake: Option<Timestamp>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// One slot's link on Linux, run on the tokio runtime it is called on.
#[derive(Debug)]
pub struct WireGuard {
    slot: Slot,
    name: String,
    // One change at a time: `up` replaces the link that `down` removes.
    changing: Mutex<()>,
}

impl Default for WireGuard {
    fn default() -> Self {
        Self::for_slot(Slot::FIRST)
    }
}

impl WireGuard {
    /// The first slot's link.
    pub fn new() -> Self {
        Self::default()
    }

    /// The link of `slot`.
    pub fn for_slot(slot: Slot) -> Self {
        Self {
            slot,
            name: link_name(slot),
            changing: Mutex::new(()),
        }
    }

    /// The slot the link belongs to.
    pub fn slot(&self) -> Slot {
        self.slot
    }

    /// The link's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Brings the link up as `link` says with every route, replacing the one that is up.
    ///
    /// # Errors
    /// Returns why the link could not be made or set up; nothing of it is left then.
    pub async fn up(&self, link: &LinkSpec) -> Result<(), Error> {
        self.up_with(link, RoutePolicy::Full).await
    }

    /// Brings the link up as `link` and `routes` say, replacing the one that is up: the link is
    /// removed and made again, which is also how a change of policy is made. With
    /// [`RoutePolicy::PinnedOnly`] the link holds the overlay address as a `/32` and the kernel
    /// has no route on it; the kernel's connected route comes from the address' prefix, and the
    /// peer's allowed IPs (`wg set`) make none. The routes the link had go with it when it is
    /// removed, so `down` and `sweep` leave nothing of either policy.
    ///
    /// # Errors
    /// Returns why the link could not be made or set up; nothing of it is left then.
    pub async fn up_with(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<(), Error> {
        let _changing = self.changing.lock().await;
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        netlink
            .delete_link(&self.name)
            .await
            .map_err(Error::kernel("removing the link up before"))?;
        let address = IpAddr::V4(link.address);
        if let Some(index) = netlink
            .holder_of(address)
            .await
            .map_err(Error::kernel("reading this machine's addresses"))?
        {
            let names = netlink.link_names().await.unwrap_or_default();
            return Err(Error::AddressTaken {
                address,
                link: names
                    .get(&index)
                    .cloned()
                    .unwrap_or_else(|| format!("link {index}")),
            });
        }
        let index = netlink
            .add_wireguard(&self.name)
            .await
            .map_err(Error::kernel("making the WireGuard link"))?;
        let set_up = self.set_up(&netlink, index, link, routes).await;
        if set_up.is_err()
            && let Err(error) = netlink.delete_link(&self.name).await
        {
            tracing::warn!(%error, link = %self.name, "removing the half-made link failed");
        }
        set_up
    }

    /// Keeps the link an earlier run of the agent handed over, with its key, peer session, address
    /// and routes, when it is up and set as `link` says. Returns whether it was kept; `up` makes
    /// one otherwise.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn adopt(&self, link: &LinkSpec) -> Result<bool, Error> {
        self.adopt_with(link, RoutePolicy::Full).await
    }

    /// As [`adopt`](Self::adopt), for a link made with `routes`: one made with the other policy
    /// is not kept, as its address has another prefix length.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn adopt_with(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<bool, Error> {
        let _changing = self.changing.lock().await;
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        let Some(found) = netlink
            .link(&self.name)
            .await
            .map_err(Error::kernel("reading the link"))?
        else {
            return Ok(false);
        };
        let holder = netlink
            .holder_with_prefix(IpAddr::V4(link.address))
            .await
            .map_err(Error::kernel("reading this machine's addresses"))?;
        let made_with = holder.and_then(|(_, prefix)| RoutePolicy::from_address_prefix_len(prefix));
        if !found.up
            || holder.map(|(index, _)| index) != Some(found.index)
            || made_with != Some(routes)
        {
            return Ok(false);
        }
        let messages = request(
            WireguardCmd::GetDevice,
            vec![WireguardAttribute::IfName(self.name.clone())],
            NLM_F_REQUEST | NLM_F_DUMP,
        )
        .await
        .map_err(Error::kernel("reading WireGuard's device"))?;
        let attributes: Vec<WireguardAttribute> = messages
            .into_iter()
            .flat_map(|message| message.attributes)
            .collect();
        let kept = set_for(link, &attributes);
        if kept {
            tracing::info!(
                link = %self.name,
                "kept the WireGuard link the last run handed over"
            );
        }
        Ok(kept)
    }

    /// Takes the link down; nothing to take down is no error.
    ///
    /// # Errors
    /// Returns why the link could not be removed.
    pub async fn down(&self) -> Result<(), Error> {
        let _changing = self.changing.lock().await;
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        netlink
            .delete_link(&self.name)
            .await
            .map(drop)
            .map_err(Error::kernel("removing the link"))
    }

    /// Removes the link a crashed run left up, with its key.
    ///
    /// # Errors
    /// Returns why the link could not be removed.
    pub async fn sweep(&self) -> Result<(), Error> {
        let _changing = self.changing.lock().await;
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        if netlink
            .delete_link(&self.name)
            .await
            .map_err(Error::kernel("removing the link"))?
        {
            tracing::info!(link = %self.name, "swept the WireGuard link a crash left");
        }
        Ok(())
    }

    /// Sends the hub one datagram through the link, to its discard port. wgframe's stream was
    /// just replaced, and the hub's WireGuard keeps sending to the old stream's endpoint until a
    /// packet from this device shows it the new one (M0.4 measured 15 s of silence without it).
    ///
    /// # Errors
    /// Returns why the link or the socket failed; a missing link is [`io::ErrorKind::NotFound`].
    pub async fn nudge(&self, overlay: Overlay) -> io::Result<()> {
        let netlink = Netlink::connect()?;
        let link = netlink.link(&self.name).await?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("{} is not up", self.name))
        })?;
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        socket.bind_device_by_index_v4(NonZeroU32::new(link.index))?;
        let hub = SocketAddr::from((overlay.server_address(), DISCARD_PORT));
        socket.send_to(&[0], &hub.into())?;
        Ok(())
    }

    /// Reads the link's state and counters.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn stats(&self) -> Result<Stats, Error> {
        let netlink = Netlink::connect().map_err(Error::kernel("opening netlink"))?;
        let Some(link) = netlink
            .link(&self.name)
            .await
            .map_err(Error::kernel("reading the link"))?
        else {
            return Ok(Stats::default());
        };
        let peer = peer_counters(&self.name)
            .await
            .map_err(Error::kernel("reading WireGuard's peer"))?;
        Ok(Stats {
            up: link.up,
            mtu: link.mtu.and_then(|mtu| u16::try_from(mtu).ok()),
            ..peer
        })
    }

    async fn set_up(
        &self,
        netlink: &Netlink,
        index: u32,
        link: &LinkSpec,
        policy: RoutePolicy,
    ) -> Result<(), Error> {
        configure(&self.name, link)
            .await
            .map_err(Error::kernel("configuring WireGuard"))?;
        netlink
            .add_address(index, IpAddr::V4(link.address), policy.address_prefix_len())
            .await
            .map_err(Error::kernel("setting the link's address"))?;
        netlink
            .set_up(index, u32::from(link.mtu))
            .await
            .map_err(Error::kernel("bringing the link up"))?;
        for route in routes(&self.name, link, policy) {
            netlink
                .add_route(&route)
                .await
                .map_err(Error::kernel("adding a route"))?;
        }
        // Not a route: it lets the kernel forward what the hub sends to this node's published
        // subnets, which holds whatever this device's own traffic is routed through.
        if link.forwards {
            forward_ip().map_err(Error::kernel("turning IP forwarding on"))?;
        }
        Ok(())
    }
}

/// The routes on the link: the published subnets (the address covers the overlay), then each
/// phone's route at the app MTU, as gen.py's PostUp has them. None under
/// [`RoutePolicy::PinnedOnly`].
fn routes(name: &str, link: &LinkSpec, policy: RoutePolicy) -> Vec<Route> {
    if !policy.installs_routes() {
        return Vec::new();
    }
    let subnets = subnet_routes(link, policy)
        .into_iter()
        .map(|network| Route::on_link(network_of(&network), name));
    let phones = link.capped.iter().map(|&address| Route {
        mtu: Some(u32::from(link.capped_mtu)),
        metric: Some(PHONE_METRIC),
        ..Route::on_link(
            Network {
                address: IpAddr::V4(address),
                prefix_len: 32,
            },
            name,
        )
    });
    subnets.chain(phones).collect()
}

fn network_of(network: &Ipv4Network) -> Network {
    Network {
        address: IpAddr::V4(network.network()),
        prefix_len: network.prefix_len(),
    }
}

/// Turns IPv4 forwarding on for the published subnets, as gen.py's PostUp did. It stays on after
/// the link goes: other things on the machine may rely on it by then.
fn forward_ip() -> io::Result<()> {
    if fs::read_to_string(IP_FORWARD)?.trim() == "1" {
        return Ok(());
    }
    fs::write(IP_FORWARD, "1")?;
    tracing::info!("turned IPv4 forwarding on for the published subnets; it stays on");
    Ok(())
}

/// One peer's configuration, at its endpoint.
pub(super) fn peer_message(peer: &PeerSpec) -> WireguardPeer {
    let allowed_ips = peer
        .allowed
        .iter()
        .map(|network| {
            WireguardAllowedIp(vec![
                WireguardAllowedIpAttr::Family(WireguardAddressFamily::Ipv4),
                WireguardAllowedIpAttr::IpAddr(IpAddr::V4(network.network())),
                WireguardAllowedIpAttr::Cidr(network.prefix_len()),
            ])
        })
        .collect();
    let mut attributes = vec![
        WireguardPeerAttribute::PublicKey(*peer.public_key.as_bytes()),
        WireguardPeerAttribute::Flags(WireguardPeerFlags::ReplaceAllowedIps),
        WireguardPeerAttribute::Endpoint(SocketAddr::V4(peer.endpoint)),
    ];
    if let Some(seconds) = peer.keepalive_secs {
        attributes.push(WireguardPeerAttribute::PersistentKeepalive(seconds));
    }
    attributes.push(WireguardPeerAttribute::AllowedIps(allowed_ips));
    WireguardPeer(attributes)
}

/// The device's configuration: its key, and its peers at their endpoints.
pub(super) fn device(name: &str, link: &LinkSpec) -> Vec<WireguardAttribute> {
    let peers = link.peers.iter().map(peer_message).collect();
    vec![
        WireguardAttribute::IfName(name.to_owned()),
        WireguardAttribute::PrivateKey(*link.private_key.expose_bytes()),
        WireguardAttribute::Flags(WireguardDeviceFlags::ReplacePeers),
        WireguardAttribute::Peers(peers),
    ]
}

/// Whether a device read from the kernel has `link`'s key and its first peer at that peer's
/// endpoint.
fn set_for(link: &LinkSpec, attributes: &[WireguardAttribute]) -> bool {
    let key = attributes.iter().any(|attribute| {
        matches!(attribute, WireguardAttribute::PrivateKey(key)
            if key == link.private_key.expose_bytes())
    });
    let Some(first) = link.first_peer() else {
        return false;
    };
    let peer = attributes.iter().any(|attribute| {
        let WireguardAttribute::Peers(peers) = attribute else {
            return false;
        };
        peers.iter().any(|peer| {
            peer.0.contains(&WireguardPeerAttribute::PublicKey(
                *first.public_key.as_bytes(),
            )) && peer
                .0
                .contains(&WireguardPeerAttribute::Endpoint(SocketAddr::V4(
                    first.endpoint,
                )))
        })
    });
    key && peer
}

async fn configure(name: &str, link: &LinkSpec) -> io::Result<()> {
    request(
        WireguardCmd::SetDevice,
        device(name, link),
        NLM_F_REQUEST | NLM_F_ACK,
    )
    .await
    .map(drop)
}

/// The first peer's counters.
async fn peer_counters(name: &str) -> io::Result<Stats> {
    let messages = request(
        WireguardCmd::GetDevice,
        vec![WireguardAttribute::IfName(name.to_owned())],
        NLM_F_REQUEST | NLM_F_DUMP,
    )
    .await?;
    let peer = messages
        .into_iter()
        .flat_map(|message| message.attributes)
        .find_map(|attribute| match attribute {
            WireguardAttribute::Peers(peers) => peers.into_iter().next(),
            _ => None,
        });
    let mut stats = Stats::default();
    for attribute in peer.map(|peer| peer.0).unwrap_or_default() {
        match attribute {
            WireguardPeerAttribute::LastHandshake(time) if time.seconds != 0 => {
                stats.latest_handshake = Some(Timestamp::from_unix_seconds(time.seconds));
            }
            WireguardPeerAttribute::RxBytes(bytes) => stats.received_bytes = bytes,
            WireguardPeerAttribute::TxBytes(bytes) => stats.sent_bytes = bytes,
            _ => {}
        }
    }
    Ok(stats)
}

/// Sends one WireGuard request over a connection of its own and gathers the replies.
pub(super) async fn request(
    cmd: WireguardCmd,
    attributes: Vec<WireguardAttribute>,
    flags: u16,
) -> io::Result<Vec<WireguardMessage>> {
    let (connection, mut handle, _) = genetlink::new_connection()?;
    tokio::spawn(connection);
    let mut message = NetlinkMessage::from(GenlMessage::from_payload(WireguardMessage {
        cmd,
        attributes,
    }));
    message.header.flags = flags;
    let mut replies = send(&mut handle, message).await?;
    let mut found = Vec::new();
    while let Some(reply) = replies.next().await {
        match reply.map_err(io::Error::other)?.payload {
            NetlinkPayload::InnerMessage(message) => found.push(message.payload),
            NetlinkPayload::Error(error) if error.code.is_some() => return Err(error.to_io()),
            _ => {}
        }
    }
    Ok(found)
}

async fn send(
    handle: &mut GenetlinkHandle,
    message: NetlinkMessage<GenlMessage<WireguardMessage>>,
) -> io::Result<
    impl futures_util::Stream<
        Item = Result<
            NetlinkMessage<GenlMessage<WireguardMessage>>,
            rtnetlink::packet_core::DecodeError,
        >,
    >,
> {
    handle.request(message).await.map_err(|error| match error {
        genetlink::GenetlinkError::NetlinkError(error) => error,
        error => io::Error::other(error),
    })
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use shared::{
        ClientProfile, DeviceKind, HostNumber, Peer, RealityPublicKey, ServerEndpoint, ShortId,
        VlessUuid, WgPrivateKey, WgPublicKey,
    };

    use super::*;

    fn profile(subnets: Vec<Ipv4Network>) -> ClientProfile {
        ClientProfile {
            peer: Peer::new(
                "pc".parse().unwrap(),
                DeviceKind::Node,
                HostNumber::new(5).unwrap(),
                subnets,
            )
            .unwrap(),
            wg_private_key: WgPrivateKey::from_bytes([7; 32]),
            vless_uuid: VlessUuid::from_bytes([1; 16]),
            server: ServerEndpoint {
                address: Ipv4Addr::new(203, 0, 113, 10),
                reality_sni: "example.com".parse().unwrap(),
                reality_public_key: RealityPublicKey::from_bytes([3; 32]),
                short_id: ShortId::from_bytes([2; 8]),
                wg_public_key: WgPublicKey::from_bytes([9; 32]),
                reality_port: 443,
            },
            cdn: None,
            lan_routes: vec![
                "10.66.0.0/24".parse().unwrap(),
                "192.168.40.0/24".parse().unwrap(),
            ],
            app_hosts: vec![HostNumber::new(30).unwrap(), HostNumber::new(31).unwrap()],
            node_mtu: 60000,
            app_mtu: 9000,
            overlay: Overlay::DEFAULT,
        }
    }

    fn link(subnets: Vec<Ipv4Network>) -> LinkSpec {
        LinkSpec::hub(&profile(subnets), Slot::FIRST)
    }

    #[test]
    fn test_slots_name_their_links_from_groupn() {
        assert_eq!(link_name(Slot::FIRST), "groupn");
        assert_eq!(link_name(Slot::new(3).unwrap()), "groupn3");
        assert_eq!(WireGuard::for_slot(Slot::new(1).unwrap()).name(), "groupn1");
        assert_eq!(link_names().len(), 2 * usize::from(Slot::COUNT));
    }

    #[test]
    fn test_only_direct_links_are_taken_for_one() {
        let direct = direct_link_name(Slot::new(7).unwrap());
        assert_eq!(direct, "groupn-d7");
        assert!(is_direct_link(&direct));
        for other in Slot::all().map(link_name) {
            assert!(!is_direct_link(&other), "{other}");
        }
        assert!(!is_direct_link("groupn-router"));
    }

    #[test]
    fn test_routes_are_the_subnets_then_the_phones_at_their_mtu() {
        let lines: Vec<String> = routes(LINK_NAME, &link(Vec::new()), RoutePolicy::Full)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            lines,
            [
                "192.168.40.0/24 dev groupn",
                "10.66.0.30/32 dev groupn metric 10 mtu 9000",
                "10.66.0.31/32 dev groupn metric 10 mtu 9000",
            ]
        );
    }

    #[test]
    fn test_pinned_only_link_has_no_routes_and_keeps_the_peers_allowed_ips() {
        let link = link(vec!["192.168.50.0/24".parse().unwrap()]);

        assert!(routes(LINK_NAME, &link, RoutePolicy::PinnedOnly).is_empty());
        assert_eq!(RoutePolicy::PinnedOnly.address_prefix_len(), 32);
        assert!(link.forwards);
        let full = device(LINK_NAME, &link);
        let Some(WireguardAttribute::Peers(peers)) = full.last() else {
            panic!("no peers in {full:?}");
        };
        let Some(WireguardPeerAttribute::AllowedIps(allowed)) = peers[0].0.last() else {
            panic!("no allowed IPs");
        };
        assert_eq!(allowed.len(), link.peers[0].allowed.len());
    }

    #[test]
    fn test_device_has_the_hub_at_its_slots_wgframe_port() {
        let link = LinkSpec::hub(&profile(Vec::new()), Slot::new(2).unwrap());
        let attributes = device("groupn2", &link);
        let Some(WireguardAttribute::Peers(peers)) = attributes.last() else {
            panic!("no peers in {attributes:?}");
        };
        let hub = &peers[0].0;
        assert!(hub.contains(&WireguardPeerAttribute::Endpoint(
            "127.0.0.1:51823".parse().unwrap()
        )));
        assert!(hub.contains(&WireguardPeerAttribute::PersistentKeepalive(25)));
        let Some(WireguardPeerAttribute::AllowedIps(allowed)) = hub.last() else {
            panic!("no allowed IPs in {hub:?}");
        };
        assert_eq!(allowed.len(), 2);
        assert!(attributes.contains(&WireguardAttribute::IfName("groupn2".to_owned())));
        assert!(attributes.contains(&WireguardAttribute::Flags(
            WireguardDeviceFlags::ReplacePeers
        )));
    }

    #[test]
    fn test_set_for_needs_the_key_and_the_hub_at_its_wgframe_port() {
        let link = link(Vec::new());
        let read = device(LINK_NAME, &link);
        assert!(set_for(&link, &read));

        let mut other = link.clone();
        other.private_key = WgPrivateKey::from_bytes([8; 32]);
        assert!(!set_for(&other, &read));
        let mut other = link.clone();
        other.peers[0].public_key = WgPublicKey::from_bytes([4; 32]);
        assert!(!set_for(&other, &read));
        let other = LinkSpec::hub(&profile(Vec::new()), Slot::new(1).unwrap());
        assert!(!set_for(&other, &read));
        assert!(!set_for(&link, &read[..2]));
    }
}
