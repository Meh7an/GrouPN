//! The kernel's links, addresses and routes over rtnetlink, and its notices when they change.

use std::{
    collections::HashMap,
    fmt, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use futures_util::{FutureExt, StreamExt, TryStreamExt, stream::BoxStream};
use rtnetlink::{
    Error, Handle, LinkUnspec, LinkWireguard, MulticastGroup, RouteMessageBuilder, new_connection,
    new_multicast_connection,
    packet_core::NetlinkMessage,
    packet_route::{
        AddressFamily, RouteNetlinkMessage,
        link::{LinkAttribute, LinkFlags},
        route::{
            RouteAddress, RouteAttribute, RouteHeader, RouteMessage, RouteMetric, RouteProtocol,
            RouteType,
        },
    },
    proto::sys::SocketAddr,
};

use super::wireguard::is_direct_link;
use crate::kernel_routes::{Candidate, Route};

/// The protocol the agent's routes carry (`ip route show proto 154`), so a sweep can tell them
/// from other programs' routes. iproute2's `rt_protos` gives 154 no name.
const PROTOCOL: u8 = 154;

/// The errno values that mean the thing asked about is not there.
const ENOENT: i32 = 2;
const ESRCH: i32 = 3;
const ENODEV: i32 = 19;
const EADDRNOTAVAIL: i32 = 99;

/// The notices that can move the physical paths or their DNS servers.
const GROUPS: [MulticastGroup; 5] = [
    MulticastGroup::Link,
    MulticastGroup::Ipv4Ifaddr,
    MulticastGroup::Ipv4Route,
    MulticastGroup::Ipv6Ifaddr,
    MulticastGroup::Ipv6Route,
];

/// A link as the kernel reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkState {
    pub index: u32,
    pub up: bool,
    pub mtu: Option<u32>,
}

/// The kernel's default routes in the main table, per family.
#[derive(Debug, Default)]
pub struct Defaults {
    pub v4: Vec<Candidate>,
    pub v6: Vec<Candidate>,
}

/// One rtnetlink connection, served on the runtime it was made on. It closes when dropped.
#[derive(Debug, Clone)]
pub struct Netlink {
    pub(super) handle: Handle,
}

impl Netlink {
    /// # Errors
    /// Returns why the netlink socket could not be opened.
    pub fn connect() -> io::Result<Self> {
        let (connection, handle, _) = new_connection()?;
        tokio::spawn(connection);
        Ok(Self { handle })
    }

    /// The link called `name`, if there is one.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn link(&self, name: &str) -> io::Result<Option<LinkState>> {
        let mut links = self
            .handle
            .link()
            .get()
            .match_name(name.to_owned())
            .execute();
        let link = match links.try_next().await {
            Ok(Some(link)) => link,
            Ok(None) => return Ok(None),
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(io_error(error)),
        };
        let mtu = link
            .attributes
            .iter()
            .find_map(|attribute| match attribute {
                LinkAttribute::Mtu(mtu) => Some(*mtu),
                _ => None,
            });
        Ok(Some(LinkState {
            index: link.header.index,
            up: link.header.flags.contains(LinkFlags::Up),
            mtu,
        }))
    }

    /// Every link's name by its index.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn link_names(&self) -> io::Result<HashMap<u32, String>> {
        let links: Vec<_> = self
            .handle
            .link()
            .get()
            .execute()
            .try_collect()
            .await
            .map_err(io_error)?;
        Ok(links
            .into_iter()
            .filter_map(|link| {
                let name = link
                    .attributes
                    .into_iter()
                    .find_map(|attribute| match attribute {
                        LinkAttribute::IfName(name) => Some(name),
                        _ => None,
                    })?;
                Some((link.header.index, name))
            })
            .collect())
    }

    /// Makes a WireGuard link called `name` and returns its index.
    ///
    /// # Errors
    /// Returns why the kernel refused, such as a missing `wireguard` module.
    pub async fn add_wireguard(&self, name: &str) -> io::Result<u32> {
        self.handle
            .link()
            .add(LinkWireguard::new(name).build())
            .execute()
            .await
            .map_err(io_error)?;
        self.link(name)
            .await?
            .map(|link| link.index)
            .ok_or_else(|| io::Error::other(format!("{name} went away as it was made")))
    }

    /// Sets the link's MTU and brings it up.
    ///
    /// # Errors
    /// Returns why the kernel refused.
    pub async fn set_up(&self, index: u32, mtu: u32) -> io::Result<()> {
        let message = LinkUnspec::new_with_index(index).mtu(mtu).up().build();
        self.handle
            .link()
            .set(message)
            .execute()
            .await
            .map_err(io_error)
    }

    /// Removes the link called `name`; `false` when there was none.
    ///
    /// # Errors
    /// Returns why the kernel refused.
    pub async fn delete_link(&self, name: &str) -> io::Result<bool> {
        let Some(link) = self.link(name).await? else {
            return Ok(false);
        };
        match self.handle.link().del(link.index).execute().await {
            Ok(()) => Ok(true),
            Err(error) if is_missing(&error) => Ok(false),
            Err(error) => Err(io_error(error)),
        }
    }

    /// # Errors
    /// Returns why the kernel refused.
    pub async fn add_address(&self, index: u32, address: IpAddr, prefix_len: u8) -> io::Result<()> {
        self.handle
            .address()
            .add(index, address, prefix_len)
            .execute()
            .await
            .map_err(io_error)
    }

    /// The index of a link that holds `address`, if any. This agent's LAN direct links do not
    /// count: each holds its hub link's address beside it.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn holder_of(&self, address: IpAddr) -> io::Result<Option<u32>> {
        Ok(self
            .holder_with_prefix(address)
            .await?
            .map(|(index, _)| index))
    }

    /// As [`holder_of`](Self::holder_of), with the prefix length the address has on that link.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn holder_with_prefix(&self, address: IpAddr) -> io::Result<Option<(u32, u8)>> {
        let found: Vec<_> = self
            .handle
            .address()
            .get()
            .set_address_filter(address)
            .execute()
            .try_collect()
            .await
            .map_err(io_error)?;
        if found.is_empty() {
            return Ok(None);
        }
        let names = self.link_names().await?;
        Ok(found
            .into_iter()
            .map(|message| (message.header.index, message.header.prefix_len))
            .find(|(index, _)| !names.get(index).is_some_and(|name| is_direct_link(name))))
    }

    /// Adds `route`, marked as the agent's. A route to the same network with the same metric is
    /// never replaced: it may be another program's.
    ///
    /// # Errors
    /// Returns why the kernel refused (`AlreadyExists` for such a route), or that the route's link
    /// is gone.
    pub async fn add_route(&self, route: &Route) -> io::Result<()> {
        let message = self.route_message(route).await?;
        self.handle
            .route()
            .add(message)
            .execute()
            .await
            .map_err(|error| {
                let error = io_error(error);
                io::Error::new(error.kind(), format!("{route}: {error}"))
            })
    }

    /// Removes `route`; a route that is gone already, or whose link is, is no error.
    ///
    /// # Errors
    /// Returns why the kernel refused.
    pub async fn delete_route(&self, route: &Route) -> io::Result<()> {
        let message = match self.route_message(route).await {
            Ok(message) => message,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        self.delete(message).await
    }

    /// Removes every route of the main table the agent marked, as a crashed run may have left,
    /// except those on the links `keep`; returns how many.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked or refused.
    pub async fn delete_marked_routes(&self, keep: &[u32]) -> io::Result<usize> {
        let mut deleted = 0;
        for route in self.main_routes().await? {
            let kept = route.attributes.iter().any(
                |attribute| matches!(attribute, RouteAttribute::Oif(index) if keep.contains(index)),
            );
            if route.header.protocol == RouteProtocol::Other(PROTOCOL) && !kept {
                self.delete(route).await?;
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    /// The default routes of the main table, with their links' names.
    ///
    /// # Errors
    /// Returns why the kernel could not be asked.
    pub async fn defaults(&self) -> io::Result<Defaults> {
        let names = self.link_names().await?;
        let mut defaults = Defaults::default();
        for route in self.main_routes().await? {
            if route.header.destination_prefix_length != 0
                || route.header.kind != RouteType::Unicast
            {
                continue;
            }
            let v6 = route.header.address_family == AddressFamily::Inet6;
            if let Some(candidate) = candidate(&route, &names) {
                if v6 {
                    defaults.v6.push(candidate);
                } else {
                    defaults.v4.push(candidate);
                }
            }
        }
        Ok(defaults)
    }

    async fn main_routes(&self) -> io::Result<Vec<RouteMessage>> {
        let mut routes = Vec::new();
        for message in [
            RouteMessageBuilder::<Ipv4Addr>::new().build(),
            RouteMessageBuilder::<Ipv6Addr>::new().build(),
        ] {
            let found: Vec<RouteMessage> = self
                .handle
                .route()
                .get(message)
                .execute()
                .try_collect()
                .await
                .map_err(io_error)?;
            routes.extend(
                found
                    .into_iter()
                    .filter(|route| table(route) == u32::from(RouteHeader::RT_TABLE_MAIN)),
            );
        }
        Ok(routes)
    }

    async fn route_message(&self, route: &Route) -> io::Result<RouteMessage> {
        let index = self
            .link(&route.link)
            .await?
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("link {} is gone", route.link),
                )
            })?
            .index;
        let mut builder = RouteMessageBuilder::<IpAddr>::new()
            .destination_prefix(route.network.address, route.network.prefix_len)
            .map_err(io::Error::other)?
            .output_interface(index)
            .protocol(RouteProtocol::Other(PROTOCOL));
        if let Some(gateway) = route.gateway {
            builder = builder.gateway(gateway).map_err(io::Error::other)?;
        }
        let mut message = builder.build();
        if let Some(metric) = route.metric {
            message.attributes.push(RouteAttribute::Priority(metric));
        }
        if let Some(mtu) = route.mtu {
            message
                .attributes
                .push(RouteAttribute::Metrics(vec![RouteMetric::Mtu(mtu)]));
        }
        Ok(message)
    }

    async fn delete(&self, message: RouteMessage) -> io::Result<()> {
        match self.handle.route().del(message).execute().await {
            Ok(()) => Ok(()),
            Err(error) if is_missing(&error) => Ok(()),
            Err(error) => Err(io_error(error)),
        }
    }
}

/// A route's table: the header holds only tables below 256.
pub(super) fn table(route: &RouteMessage) -> u32 {
    route
        .attributes
        .iter()
        .find_map(|attribute| match attribute {
            RouteAttribute::Table(table) => Some(*table),
            _ => None,
        })
        .unwrap_or(u32::from(route.header.table))
}

fn candidate(route: &RouteMessage, names: &HashMap<u32, String>) -> Option<Candidate> {
    let mut index = None;
    let mut gateway = None;
    let mut metric = 0;
    for attribute in &route.attributes {
        match attribute {
            RouteAttribute::Oif(oif) => index = Some(*oif),
            RouteAttribute::Gateway(RouteAddress::Inet(address)) => {
                gateway = Some(IpAddr::V4(*address));
            }
            RouteAttribute::Gateway(RouteAddress::Inet6(address)) => {
                gateway = Some(IpAddr::V6(*address));
            }
            RouteAttribute::Priority(priority) => metric = *priority,
            _ => {}
        }
    }
    let index = index?;
    Some(Candidate {
        link: names.get(&index)?.clone(),
        index,
        gateway,
        metric,
    })
}

type Notice = (NetlinkMessage<RouteNetlinkMessage>, SocketAddr);

/// The receiving end of the kernel's link, address and route notices.
pub struct Notices {
    // Kept so the connection keeps running.
    _handle: Handle,
    notices: BoxStream<'static, Notice>,
}

impl fmt::Debug for Notices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Notices").finish_non_exhaustive()
    }
}

impl Notices {
    /// Starts listening.
    ///
    /// # Errors
    /// Returns why the netlink socket could not be opened or joined to its groups.
    pub fn listen() -> io::Result<Self> {
        let (connection, handle, notices) = new_multicast_connection(&GROUPS)?;
        tokio::spawn(connection);
        Ok(Self {
            _handle: handle,
            notices: notices.boxed(),
        })
    }

    /// Waits for the next notice; `false` once the connection is closed.
    pub async fn next(&mut self) -> bool {
        self.notices.next().await.is_some()
    }

    /// Drops the notices already waiting.
    pub fn drain(&mut self) {
        while let Some(Some(_)) = self.notices.next().now_or_never() {}
    }
}

fn is_missing(error: &Error) -> bool {
    matches!(
        error,
        Error::NetlinkError(message)
            if [ENOENT, ESRCH, ENODEV, EADDRNOTAVAIL].contains(&message.raw_code().abs())
    )
}

pub(super) fn io_error(error: Error) -> io::Error {
    match error {
        Error::NetlinkError(message) => message.to_io(),
        error => io::Error::other(error),
    }
}
