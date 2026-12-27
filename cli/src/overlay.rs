//! `groupn peers`, `services` and `address`: the overlay as the server companion sees it,
//! through the agent (M3.4). They need the overlay, so the `internet` profile refuses them.

use std::{
    io::{self, BufRead, Write},
    net::Ipv4Addr,
    num::NonZeroU16,
};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use contract::{ServiceLevelChange, ServiceView, v1};
use shared::{
    AccessLevel, AddressLease, HostNumber, LocalService, Protocol, ServiceSpec, Timestamp,
    api::{FreeAddresses, PeerList},
    device_list::{DeviceList, HubListing},
    peer_names::NameList,
};
use tonic::Code;

use crate::{Client, hub_overlay, refused, show};

#[derive(Debug, Args)]
pub struct ServicesArgs {
    /// Print JSON instead of a table.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<ServicesCommand>,
}

#[derive(Debug, Subcommand)]
enum ServicesCommand {
    /// This device's services, announced or hidden.
    Local,
    /// Sets how far a peer's service reaches on this device: `lan` follows the profile,
    /// `internet` also in the internet profile, `full` also while GrouPN is off; `default`
    /// goes back to the level the peer announced.
    Level {
        /// The peer that announces the service.
        peer: String,
        /// The service, as `tcp/22`.
        service: String,
        level: LevelArg,
        /// The hub profile the level is for, by name or id: it acts while that profile is the
        /// selected one, before a level set without this. Every profile when left out.
        #[arg(long, value_name = "PROFILE")]
        via: Option<String>,
    },
    /// Adds a service on this device, as `tcp/445=Files` or `tcp/445=Files@full` (the level
    /// peers get by default: lan, internet or full); announced unless `--hidden`.
    Add {
        service: String,
        #[arg(long)]
        hidden: bool,
    },
    /// Removes a service from this device, as `tcp/445`.
    Remove { service: String },
    /// Shows a hidden service to the peers, as `tcp/445`.
    Announce { service: String },
    /// Hides a service from the peers and keeps it here, as `tcp/445`.
    Hide { service: String },
}

/// A level for `services level`; `default` clears this device's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum LevelArg {
    Lan,
    Internet,
    Full,
    Default,
}

impl LevelArg {
    /// The level to set, or `None` to clear the override.
    fn level(self) -> Option<AccessLevel> {
        match self {
            Self::Lan => Some(AccessLevel::Lan),
            Self::Internet => Some(AccessLevel::Internet),
            Self::Full => Some(AccessLevel::Full),
            Self::Default => None,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum AddressCommand {
    /// The host numbers still free on the server.
    Free,
    /// Moves this device to a free host number; the tunnel restarts on it.
    Request {
        /// The host number, 2 to 254, as in 10.66.0.N.
        host: u8,
        /// Moves without asking first.
        #[arg(long)]
        yes: bool,
    },
}

/// Every peer of the connected hubs with its presence, phones included. As JSON, or from an agent
/// that lists one hub alone, it is the selected hub's peers.
///
/// # Errors
/// A refusal, or an answer this build cannot read.
pub async fn peers(client: &mut Client, json: bool) -> Result<()> {
    if !json
        && let Some(devices) = devices(client).await?
        // With no LAN to list, the call below says why.
        && devices.hubs.iter().any(|hub| hub.listing != HubListing::Unused)
    {
        print!("{}", show::devices(&devices, Timestamp::now()));
        return Ok(());
    }
    let answer = client.list_peers(v1::ListPeersRequest {}).await?;
    let peers = match answer.into_inner().result {
        Some(v1::list_peers_response::Result::Peers(peers)) => {
            PeerList::try_from(peers).context("the agent sent peers this build cannot read")?
        }
        Some(v1::list_peers_response::Result::Error(error)) => return Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    };
    if json {
        println!("{}", serde_json::to_string(&peers)?);
    } else {
        let overlay = hub_overlay(client).await?;
        print!("{}", show::peers(&peers, overlay, Timestamp::now()));
    }
    Ok(())
}

/// The devices on every connected hub; `None` from an agent before contract revision 27.
async fn devices(client: &mut Client) -> Result<Option<DeviceList>> {
    let answer = match client.list_devices(v1::ListDevicesRequest {}).await {
        Ok(answer) => answer,
        Err(status) if status.code() == Code::Unimplemented => return Ok(None),
        Err(status) => return Err(status.into()),
    };
    match answer.into_inner().result {
        Some(v1::list_devices_response::Result::Devices(devices)) => DeviceList::try_from(devices)
            .map(Some)
            .context("the agent sent devices this build cannot read"),
        Some(v1::list_devices_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// The names this device and its hubs' peers are reached by. No hub is asked.
///
/// # Errors
/// An agent before contract revision 29, a refusal, or an answer this build cannot read.
pub async fn names(client: &mut Client, json: bool) -> Result<()> {
    let answer = match client.list_peer_names(v1::ListPeerNamesRequest {}).await {
        Ok(answer) => answer,
        Err(status) if status.code() == Code::Unimplemented => {
            bail!("this agent is older and gives peers no names; update GrouPN")
        }
        Err(status) => return Err(status.into()),
    };
    let names = match answer.into_inner().result {
        Some(v1::list_peer_names_response::Result::Names(names)) => {
            NameList::try_from(names).context("the agent sent names this build cannot read")?
        }
        Some(v1::list_peer_names_response::Result::Error(error)) => return Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    };
    if json {
        println!("{}", show::names_json(&names));
    } else {
        print!("{}", show::names(&names));
    }
    Ok(())
}

/// Every announced service, or this device's own and changes to them.
///
/// # Errors
/// A value that does not parse, a refusal, or an answer this build cannot read.
pub async fn services(client: &mut Client, args: ServicesArgs) -> Result<()> {
    let ServicesArgs { json, command } = args;
    let Some(command) = command else {
        let (services, as_of) = announced(client).await?;
        let now = Timestamp::now();
        if json {
            println!("{}", show::services_json(&services, as_of)?);
        } else {
            print!("{}", show::services(&services, now));
            if let Some(as_of) = as_of {
                print!("{}", show::saved_list_note(as_of, now));
            }
        }
        return Ok(());
    };
    // A level is for a peer's service, so this device's own list is not read for it.
    let mut local = if matches!(command, ServicesCommand::Level { .. }) {
        Vec::new()
    } else {
        local_services(client).await?
    };
    match command {
        ServicesCommand::Level {
            peer,
            service,
            level,
            via,
        } => return set_level(client, &peer, &service, level, via).await,
        ServicesCommand::Local => {
            if json {
                println!("{}", serde_json::to_string(&local)?);
            } else {
                print!("{}", show::local_services(&local));
            }
            return Ok(());
        }
        ServicesCommand::Add { service, hidden } => {
            let spec = parse_service(&service)?;
            if position(&local, spec.protocol, spec.port).is_some() {
                bail!(
                    "{} is listed already; remove it first",
                    show::service_key(spec.protocol, spec.port)
                );
            }
            local.push(LocalService {
                service: spec,
                announced: !hidden,
            });
        }
        ServicesCommand::Remove { service } => {
            let index = find(&local, &service)?;
            local.remove(index);
        }
        ServicesCommand::Announce { service } => {
            let index = find(&local, &service)?;
            local[index].announced = true;
        }
        ServicesCommand::Hide { service } => {
            let index = find(&local, &service)?;
            local[index].announced = false;
        }
    }
    let saved = set_local_services(client, local).await?;
    print!("{}", show::local_services(&saved));
    Ok(())
}

/// Lists the free host numbers, or moves this device to one.
///
/// # Errors
/// A value that does not parse, a refusal, or an answer this build cannot read.
pub async fn address(client: &mut Client, command: AddressCommand) -> Result<()> {
    match command {
        AddressCommand::Free => {
            let hosts = free_hosts(client).await?;
            let hosts: Vec<String> = hosts.iter().map(ToString::to_string).collect();
            println!("{}", hosts.join(" "));
            Ok(())
        }
        AddressCommand::Request { host, yes } => {
            let host = HostNumber::new(host)?;
            let overlay = hub_overlay(client).await?;
            if !yes && !confirm_move(host.address(overlay))? {
                bail!("not moved");
            }
            let request = v1::RequestAddressRequest {
                host: u32::from(host.get()),
            };
            let answer = client.request_address(request).await?;
            match answer.into_inner().result {
                Some(v1::request_address_response::Result::Lease(lease)) => {
                    let lease = AddressLease::try_from(lease)
                        .context("the agent sent a lease this build cannot read")?;
                    println!("{} now has {}", lease.peer, lease.address(overlay));
                    Ok(())
                }
                Some(v1::request_address_response::Result::Error(error)) => Err(refused(error)),
                None => bail!("the agent sent an empty answer"),
            }
        }
    }
}

/// The host numbers still free in the server's pool, lowest first.
///
/// # Errors
/// A refusal, or an answer this build cannot read.
pub async fn free_hosts(client: &mut Client) -> Result<Vec<HostNumber>> {
    let answer = client
        .list_free_addresses(v1::ListFreeAddressesRequest {})
        .await?;
    match answer.into_inner().result {
        Some(v1::list_free_addresses_response::Result::Free(free)) => {
            Ok(FreeAddresses::try_from(free)
                .context("the agent sent addresses this build cannot read")?
                .hosts)
        }
        Some(v1::list_free_addresses_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// Reads a service as `tcp/22=SSH`, or `tcp/22=SSH@full` with the level it is announced at. The
/// level is what follows the last `@`, and only when that is exactly `lan`, `internet` or
/// `full`; otherwise the whole text after `=` is the name.
///
/// # Errors
/// A text not in that form, or a name that is not valid.
pub fn parse_service(text: &str) -> Result<ServiceSpec> {
    let (key, rest) = text
        .split_once('=')
        .with_context(|| format!("{text}: write a service as tcp/22=SSH"))?;
    let (protocol, port) =
        parse_key(key).with_context(|| format!("{text}: write a service as tcp/22=SSH"))?;
    let (name, level) = match rest.rsplit_once('@') {
        Some((name, word)) => match word.parse::<AccessLevel>() {
            Ok(level) => (name, level),
            Err(_) => (rest, AccessLevel::default()),
        },
        None => (rest, AccessLevel::default()),
    };
    Ok(ServiceSpec {
        name: name.parse()?,
        protocol,
        port,
        level,
    })
}

/// Sets, or with `default` clears, this device's level for a peer's service, under the hub
/// profile `via` names or under every one.
async fn set_level(
    client: &mut Client,
    peer: &str,
    service: &str,
    level: LevelArg,
    via: Option<String>,
) -> Result<()> {
    let under = via
        .as_ref()
        .map(|profile| format!(" while {profile} is selected"))
        .unwrap_or_default();
    let (protocol, port) =
        parse_key(service).with_context(|| format!("{service}: name a service as tcp/22"))?;
    let change = ServiceLevelChange {
        peer: peer.parse()?,
        protocol,
        port,
        level: level.level(),
        profile: via,
    };
    let answer = client
        .set_service_level(v1::SetServiceLevelRequest::from(change))
        .await?;
    match answer.into_inner().result {
        Some(v1::set_service_level_response::Result::Done(_)) => {
            match level.level() {
                Some(level) => println!(
                    "{peer} {} is {level} on this device{under}",
                    show::service_key(protocol, port)
                ),
                None if !under.is_empty() => println!(
                    "{peer} {} has no level of its own{under}",
                    show::service_key(protocol, port)
                ),
                None => println!(
                    "{peer} {} has the level its peer announced",
                    show::service_key(protocol, port)
                ),
            }
            Ok(())
        }
        Some(v1::set_service_level_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// Reads a protocol and port as `tcp/22`.
fn parse_key(text: &str) -> Option<(Protocol, NonZeroU16)> {
    let (protocol, port) = text.split_once('/')?;
    let protocol = match protocol {
        "tcp" => Protocol::Tcp,
        "udp" => Protocol::Udp,
        _ => return None,
    };
    Some((protocol, port.parse().ok()?))
}

fn position(local: &[LocalService], protocol: Protocol, port: NonZeroU16) -> Option<usize> {
    local
        .iter()
        .position(|local| local.service.protocol == protocol && local.service.port == port)
}

/// Finds a service of this device by its `tcp/445` key.
fn find(local: &[LocalService], key: &str) -> Result<usize> {
    let (protocol, port) =
        parse_key(key).with_context(|| format!("{key}: name a service as tcp/445"))?;
    position(local, protocol, port)
        .with_context(|| format!("{key} is not listed; `groupn services local` shows them"))
}

/// The announced services, and when the list is the saved one from the last sync, not a live one.
async fn announced(client: &mut Client) -> Result<(Vec<ServiceView>, Option<Timestamp>)> {
    let answer = client.list_services(v1::ListServicesRequest {}).await?;
    match answer.into_inner().result {
        Some(v1::list_services_response::Result::Services(services)) => {
            let unreadable = "the agent sent services this build cannot read";
            let as_of = contract::service_list_as_of(&services).context(unreadable)?;
            let views = Vec::<ServiceView>::try_from(services).context(unreadable)?;
            Ok((views, as_of))
        }
        Some(v1::list_services_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

async fn local_services(client: &mut Client) -> Result<Vec<LocalService>> {
    let answer = client
        .list_local_services(v1::ListLocalServicesRequest {})
        .await?;
    match answer.into_inner().result {
        Some(v1::list_local_services_response::Result::Services(services)) => {
            Vec::<LocalService>::try_from(services)
                .context("the agent sent services this build cannot read")
        }
        Some(v1::list_local_services_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

async fn set_local_services(
    client: &mut Client,
    services: Vec<LocalService>,
) -> Result<Vec<LocalService>> {
    let request = v1::SetLocalServicesRequest {
        services: services.into_iter().map(Into::into).collect(),
    };
    let answer = client.set_local_services(request).await?;
    match answer.into_inner().result {
        Some(v1::set_local_services_response::Result::Services(services)) => {
            Vec::<LocalService>::try_from(services)
                .context("the agent sent services this build cannot read")
        }
        Some(v1::set_local_services_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

fn confirm_move(address: Ipv4Addr) -> Result<bool> {
    eprint!("Move this device to {address}? The tunnel restarts on the new address. [y/N] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(key: &str, name: &str, announced: bool) -> LocalService {
        LocalService {
            service: parse_service(&format!("{key}={name}")).unwrap(),
            announced,
        }
    }

    #[test]
    fn test_parse_service_reads_protocol_port_and_name() {
        let spec = parse_service("udp/51820=Game server").unwrap();
        assert_eq!(spec.protocol, Protocol::Udp);
        assert_eq!(spec.port.get(), 51820);
        assert_eq!(spec.name.as_str(), "Game server");
        for bad in [
            "tcp22=SSH",
            "tcp/22",
            "sctp/22=SSH",
            "tcp/0=SSH",
            "tcp/ssh=SSH",
            "tcp/22=",
        ] {
            assert!(parse_service(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn test_parse_service_takes_the_level_after_the_last_at() {
        for (text, name, level) in [
            ("tcp/22=SSH", "SSH", AccessLevel::Lan),
            ("tcp/22=SSH@lan", "SSH", AccessLevel::Lan),
            ("tcp/22=SSH@internet", "SSH", AccessLevel::Internet),
            ("tcp/22=SSH@full", "SSH", AccessLevel::Full),
            ("udp/53=DNS @ home@full", "DNS @ home", AccessLevel::Full),
        ] {
            let spec = parse_service(text).unwrap();
            assert_eq!((spec.name.as_str(), spec.level), (name, level), "{text}");
        }
    }

    #[test]
    fn test_parse_service_keeps_an_at_that_is_not_a_level_in_the_name() {
        for name in [
            "me@home",
            "SSH@Full",
            "SSH@FULL",
            "SSH@ full",
            "SSH@fullest",
            "SSH@",
            "a@b@wan",
        ] {
            let spec = parse_service(&format!("tcp/22={name}")).unwrap();
            assert_eq!(spec.name.as_str(), name);
            assert_eq!(spec.level, AccessLevel::Lan, "{name}");
        }
    }

    #[test]
    fn test_parse_service_with_a_level_and_no_name_is_refused() {
        assert!(parse_service("tcp/22=@full").is_err());
        assert!(parse_service("tcp/22@full").is_err());
        assert!(parse_service("tcp/22=SSH@full@").is_ok());
    }

    #[test]
    fn test_level_word_default_clears_and_the_others_set() {
        assert_eq!(LevelArg::Default.level(), None);
        assert_eq!(LevelArg::Lan.level(), Some(AccessLevel::Lan));
        assert_eq!(LevelArg::Internet.level(), Some(AccessLevel::Internet));
        assert_eq!(LevelArg::Full.level(), Some(AccessLevel::Full));
    }

    #[test]
    fn test_find_matches_protocol_and_port() {
        let services = [
            local("tcp/445", "Files", true),
            local("udp/445", "Echo", false),
        ];
        assert_eq!(find(&services, "udp/445").unwrap(), 1);
        assert!(find(&services, "tcp/80").is_err());
        assert!(find(&services, "445").is_err());
    }
}
