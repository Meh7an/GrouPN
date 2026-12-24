//! The adapters, read from the kernel: links, IPv4 addresses and IPv4 routes over rtnetlink, and
//! sysfs for what is behind each link. What the records mean is decided in `crate::adapters`.
//! The notices that say something changed are [`Notices`](super::Notices), which cover the link,
//! address and route groups.

use std::{
    io,
    net::{IpAddr, Ipv4Addr},
    path::Path,
};

use futures_util::TryStreamExt;
use rtnetlink::{
    RouteMessageBuilder,
    packet_route::{
        AddressFamily,
        address::{AddressAttribute, AddressMessage},
        link::{LinkAttribute, LinkFlags, LinkInfo, LinkMessage},
        route::{RouteAddress, RouteAttribute, RouteMessage, RouteType},
    },
};

use super::netlink::{Netlink, io_error, table};
use crate::adapters::{AddressRecord, Found, LinkRecord, Records, RouteRecord, assemble};

const SYS_CLASS_NET: &str = "/sys/class/net";

/// Every link the kernel lists as an adapter, in the order of their indexes. Needs no privilege.
///
/// # Errors
/// Returns why the kernel could not be asked.
pub async fn read_adapters() -> io::Result<Vec<Found>> {
    let netlink = Netlink::connect()?;
    let records = netlink.adapter_records(Path::new(SYS_CLASS_NET)).await?;
    Ok(assemble(records))
}

impl Netlink {
    async fn adapter_records(&self, sysfs: &Path) -> io::Result<Records> {
        let links: Vec<LinkMessage> = self
            .handle
            .link()
            .get()
            .execute()
            .try_collect()
            .await
            .map_err(io_error)?;
        let addresses: Vec<AddressMessage> = self
            .handle
            .address()
            .get()
            .execute()
            .try_collect()
            .await
            .map_err(io_error)?;
        let routes: Vec<RouteMessage> = self
            .handle
            .route()
            .get(RouteMessageBuilder::<Ipv4Addr>::new().build())
            .execute()
            .try_collect()
            .await
            .map_err(io_error)?;
        Ok(Records {
            links: links
                .iter()
                .filter_map(|message| link_record(message, sysfs))
                .collect(),
            addresses: addresses.iter().filter_map(address_record).collect(),
            routes: routes.iter().flat_map(route_records).collect(),
        })
    }
}

fn link_record(message: &LinkMessage, sysfs: &Path) -> Option<LinkRecord> {
    let mut name = None;
    let mut mac = None;
    let mut info_kind = None;
    for attribute in &message.attributes {
        match attribute {
            LinkAttribute::IfName(found) => name = Some(found.clone()),
            LinkAttribute::Address(bytes) => mac = <[u8; 6]>::try_from(bytes.as_slice()).ok(),
            LinkAttribute::LinkInfo(infos) => {
                info_kind = infos.iter().find_map(|info| match info {
                    LinkInfo::Kind(kind) => Some(kind.to_string()),
                    _ => None,
                });
            }
            _ => {}
        }
    }
    let name = name?;
    let (has_device, wireless) = behind(sysfs, &name);
    Some(LinkRecord {
        index: message.header.index,
        mac,
        link_type: u16::from(message.header.link_layer_type),
        info_kind,
        up: message
            .header
            .flags
            .contains(LinkFlags::Up | LinkFlags::Running),
        has_device,
        wireless,
        mobile_data: is_mobile_data(sysfs, &name),
        name,
    })
}

/// Whether the link is a mobile data modem's, as its driver tells udev.
fn is_mobile_data(sysfs: &Path, name: &str) -> bool {
    std::fs::read_to_string(sysfs.join(name).join("uevent"))
        .is_ok_and(|uevent| uevent.lines().any(|line| line == "DEVTYPE=wwan"))
}

/// Whether a device is behind the link, and whether it is a wireless one.
fn behind(sysfs: &Path, name: &str) -> (bool, bool) {
    let class = sysfs.join(name);
    let wireless = class.join("wireless").exists() || class.join("phy80211").exists();
    (class.join("device").exists(), wireless)
}

/// The address a link holds: `IFA_LOCAL`, which on a point-to-point link is this end, else
/// `IFA_ADDRESS`.
fn address_record(message: &AddressMessage) -> Option<AddressRecord> {
    if message.header.family != AddressFamily::Inet {
        return None;
    }
    let local = message
        .attributes
        .iter()
        .find_map(|attribute| match attribute {
            AddressAttribute::Local(IpAddr::V4(address)) => Some(*address),
            _ => None,
        });
    let address = local.or_else(|| {
        message
            .attributes
            .iter()
            .find_map(|attribute| match attribute {
                AddressAttribute::Address(IpAddr::V4(address)) => Some(*address),
                _ => None,
            })
    })?;
    Some(AddressRecord {
        index: message.header.index,
        address,
        prefix_len: message.header.prefix_len,
    })
}

/// The routes a message holds: one for its outgoing link, or one for each next hop of a
/// multipath route. IPv6 routes hold none.
fn route_records(message: &RouteMessage) -> Vec<RouteRecord> {
    if message.header.address_family != AddressFamily::Inet {
        return Vec::new();
    }
    let mut metric = 0;
    let mut gateway = None;
    let mut index = None;
    let mut hops = Vec::new();
    for attribute in &message.attributes {
        match attribute {
            RouteAttribute::Priority(priority) => metric = *priority,
            RouteAttribute::Gateway(RouteAddress::Inet(address)) => gateway = Some(*address),
            RouteAttribute::Oif(oif) => index = Some(*oif),
            RouteAttribute::MultiPath(found) => {
                hops = found
                    .iter()
                    .map(|hop| (hop.interface_index, gateway_of(&hop.attributes)))
                    .collect();
            }
            _ => {}
        }
    }
    let record = |index: u32, gateway: Option<Ipv4Addr>| RouteRecord {
        table: table(message),
        destination_len: message.header.destination_prefix_length,
        unicast: message.header.kind == RouteType::Unicast,
        index,
        gateway,
        metric,
    };
    index
        .map(|index| record(index, gateway))
        .into_iter()
        .chain(
            hops.into_iter()
                .map(|(index, gateway)| record(index, gateway)),
        )
        .collect()
}

fn gateway_of(attributes: &[RouteAttribute]) -> Option<Ipv4Addr> {
    attributes.iter().find_map(|attribute| match attribute {
        RouteAttribute::Gateway(RouteAddress::Inet(address)) => Some(*address),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rtnetlink::packet_route::{
        link::LinkLayerType,
        route::{RouteHeader, RouteNextHop},
    };

    use super::*;
    use crate::adapters::MAIN_TABLE;

    fn link_message(index: u32, name: &str) -> LinkMessage {
        let mut message = LinkMessage::default();
        message.header.index = index;
        message.header.link_layer_type = LinkLayerType::Ether;
        message.header.flags = LinkFlags::Up | LinkFlags::Running;
        message.attributes = vec![LinkAttribute::IfName(name.to_owned())];
        message
    }

    fn route_message(destination_len: u8, attributes: Vec<RouteAttribute>) -> RouteMessage {
        let mut message = RouteMessage::default();
        message.header.address_family = AddressFamily::Inet;
        message.header.destination_prefix_length = destination_len;
        message.header.table = RouteHeader::RT_TABLE_MAIN;
        message.header.kind = RouteType::Unicast;
        message.attributes = attributes;
        message
    }

    #[test]
    fn test_a_link_message_gives_its_name_index_mac_kind_and_state() {
        let mut message = link_message(7, "veth1");
        message.attributes.extend([
            LinkAttribute::Address(vec![0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]),
            LinkAttribute::LinkInfo(vec![LinkInfo::Kind(
                rtnetlink::packet_route::link::InfoKind::Veth,
            )]),
        ]);

        let record = link_record(&message, Path::new("/nonexistent")).unwrap();

        assert_eq!(record.index, 7);
        assert_eq!(record.name, "veth1");
        assert_eq!(record.mac, Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]));
        assert_eq!(record.info_kind.as_deref(), Some("veth"));
        assert_eq!(record.link_type, 1);
        assert!(record.up);
        assert!(!record.has_device && !record.wireless);
    }

    #[test]
    fn test_a_link_that_is_up_but_has_no_carrier_is_not_up_and_one_with_no_name_is_skipped() {
        let mut no_carrier = link_message(2, "eth0");
        no_carrier.header.flags = LinkFlags::Up;
        let mut nameless = link_message(3, "x");
        nameless.attributes.clear();

        assert!(
            !link_record(&no_carrier, Path::new("/nonexistent"))
                .unwrap()
                .up
        );
        assert_eq!(link_record(&nameless, Path::new("/nonexistent")), None);
    }

    #[test]
    fn test_a_hardware_address_that_is_not_six_bytes_is_no_mac() {
        let mut message = link_message(4, "ipip0");
        message
            .attributes
            .push(LinkAttribute::Address(vec![10, 0, 0, 1]));

        let record = link_record(&message, Path::new("/nonexistent")).unwrap();

        assert_eq!(record.mac, None);
    }

    #[test]
    fn test_sysfs_says_what_is_behind_a_link() {
        let root = std::env::temp_dir().join(format!("groupn-sysfs-{}", std::process::id()));
        fs::create_dir_all(root.join("wlan0/phy80211")).unwrap();
        fs::create_dir_all(root.join("wlan0/device")).unwrap();
        fs::create_dir_all(root.join("br0")).unwrap();
        fs::create_dir_all(root.join("wwan0")).unwrap();
        fs::write(
            root.join("wwan0/uevent"),
            "DEVTYPE=wwan\nINTERFACE=wwan0\nIFINDEX=5\n",
        )
        .unwrap();
        fs::write(root.join("wlan0/uevent"), "DEVTYPE=wlan\n").unwrap();
        let mobile = ["wwan0", "wlan0", "br0"].map(|name| is_mobile_data(&root, name));

        let wlan0 = behind(&root, "wlan0");
        let bridge = behind(&root, "br0");
        let missing = behind(&root, "gone0");

        fs::remove_dir_all(&root).unwrap();
        assert_eq!(wlan0, (true, true));
        assert_eq!(bridge, (false, false));
        assert_eq!(missing, (false, false));
        assert_eq!(mobile, [true, false, false]);
    }

    #[test]
    fn test_an_ipv4_address_is_the_local_one_and_an_ipv6_one_is_skipped() {
        let mut message = AddressMessage::default();
        message.header.family = AddressFamily::Inet;
        message.header.index = 3;
        message.header.prefix_len = 24;
        message.attributes = vec![
            AddressAttribute::Address(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2))),
            AddressAttribute::Local(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))),
        ];
        let mut v6 = AddressMessage::default();
        v6.header.family = AddressFamily::Inet6;

        let record = address_record(&message).unwrap();

        assert_eq!(record.index, 3);
        assert_eq!(record.address, Ipv4Addr::new(10, 0, 0, 1));
        assert_eq!(record.prefix_len, 24);
        assert_eq!(address_record(&v6), None);
    }

    #[test]
    fn test_a_default_route_gives_its_table_link_gateway_and_metric() {
        let message = route_message(
            0,
            vec![
                RouteAttribute::Oif(2),
                RouteAttribute::Gateway(RouteAddress::Inet(Ipv4Addr::new(192, 168, 1, 1))),
                RouteAttribute::Priority(100),
            ],
        );

        let records = route_records(&message);

        assert_eq!(
            records,
            [RouteRecord {
                table: MAIN_TABLE,
                destination_len: 0,
                unicast: true,
                index: 2,
                gateway: Some(Ipv4Addr::new(192, 168, 1, 1)),
                metric: 100,
            }]
        );
    }

    #[test]
    fn test_a_route_of_a_table_above_255_takes_its_table_from_the_attribute() {
        let mut message =
            route_message(0, vec![RouteAttribute::Oif(2), RouteAttribute::Table(4751)]);
        message.header.table = 252;

        assert_eq!(route_records(&message)[0].table, 4751);
    }

    #[test]
    fn test_a_multipath_route_gives_one_record_per_next_hop() {
        let mut first = RouteNextHop::default();
        first.interface_index = 2;
        first.attributes = vec![RouteAttribute::Gateway(RouteAddress::Inet(Ipv4Addr::new(
            10, 0, 0, 1,
        )))];
        let mut second = RouteNextHop::default();
        second.interface_index = 3;
        let message = route_message(
            0,
            vec![
                RouteAttribute::Priority(20),
                RouteAttribute::MultiPath(vec![first, second]),
            ],
        );

        let records = route_records(&message);

        assert_eq!(records.len(), 2);
        assert_eq!(
            (records[0].index, records[0].gateway),
            (2, Some(Ipv4Addr::new(10, 0, 0, 1)))
        );
        assert_eq!((records[1].index, records[1].gateway), (3, None));
        assert!(records.iter().all(|record| record.metric == 20));
    }

    #[test]
    fn test_an_ipv6_route_gives_no_record() {
        let mut message = route_message(0, vec![RouteAttribute::Oif(2)]);
        message.header.address_family = AddressFamily::Inet6;

        assert!(route_records(&message).is_empty());
    }

    #[test]
    fn test_the_kernel_lists_the_loopback_with_its_address() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let found = match runtime.block_on(read_adapters()) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return,
            Err(error) => panic!("reading the adapters failed: {error}"),
        };

        let lo = found
            .iter()
            .find(|adapter| adapter.name == "lo")
            .expect("the loopback is listed");
        assert_eq!(lo.kind, shared::AdapterKind::Loopback);
        assert!(lo.ipv4.contains(&Ipv4Addr::LOCALHOST));
        assert!(found.windows(2).all(|pair| pair[0].index < pair[1].index));
    }
}
