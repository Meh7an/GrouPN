//! `groupn peers`, `services` and `address`: the overlay as the server companion sees it,
//! through the agent (M3.4). They need the overlay, so the `internet` profile refuses them.

use std::{
    io::{self, BufRead, Write},
    num::NonZeroU16,
};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use contract::v1;
use shared::{
    AddressLease, HostNumber, LocalService, Protocol, ServiceSpec, Timestamp,
    api::{FreeAddresses, PeerList, ServiceList},
};

use crate::{Client, refused, show};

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
    /// Adds a service on this device, as `tcp/445=Files`; announced unless `--hidden`.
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

/// Every peer with its presence, phones included.
///
/// # Errors
/// A refusal, or an answer this build cannot read.
pub async fn peers(client: &mut Client, json: bool) -> Result<()> {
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
        print!("{}", show::peers(&peers, Timestamp::now()));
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
        let services = announced(client).await?;
        if json {
            println!("{}", serde_json::to_string(&services)?);
        } else {
            print!("{}", show::services(&services, Timestamp::now()));
        }
        return Ok(());
    };
    let mut local = local_services(client).await?;
    match command {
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
            if !yes && !confirm_move(host)? {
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
                    println!("{} now has {}", lease.peer, lease.address());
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

/// Reads a service as `tcp/22=SSH`.
///
/// # Errors
/// A text not in that form, or a name that is not valid.
pub fn parse_service(text: &str) -> Result<ServiceSpec> {
    let (key, name) = text
        .split_once('=')
        .with_context(|| format!("{text}: write a service as tcp/22=SSH"))?;
    let (protocol, port) =
        parse_key(key).with_context(|| format!("{text}: write a service as tcp/22=SSH"))?;
    Ok(ServiceSpec {
        name: name.parse()?,
        protocol,
        port,
    })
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

async fn announced(client: &mut Client) -> Result<ServiceList> {
    let answer = client.list_services(v1::ListServicesRequest {}).await?;
    match answer.into_inner().result {
        Some(v1::list_services_response::Result::Services(services)) => {
            ServiceList::try_from(services)
                .context("the agent sent services this build cannot read")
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

fn confirm_move(host: HostNumber) -> Result<bool> {
    eprint!(
        "Move this device to {}? The tunnel restarts on the new address. [y/N] ",
        host.address()
    );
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
