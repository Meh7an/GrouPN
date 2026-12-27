//! configd's dynamic store, on a thread of its own since its session is not `Send`: the split DNS
//! that sends names to the router's resolver, as a session key that configd removes when the
//! agent dies, and the physical network's own DNS servers.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::mpsc as std_mpsc,
    thread,
};

use system_configuration::{
    core_foundation::{
        array::CFArray,
        base::{CFType, TCFType},
        dictionary::CFDictionary,
        number::CFNumber,
        propertylist::CFPropertyList,
        string::CFString,
    },
    dynamic_store::{SCDynamicStore, SCDynamicStoreBuilder},
};
use tokio::sync::oneshot;

const SESSION: &str = "groupn-agent";
const DNS_KEY: &str = "State:/Network/Service/groupn-router/DNS";
/// A key of its own for the zone of the peers' names, since its domain is to be searched and those
/// of [`DNS_KEY`] are not.
const ZONE_KEY: &str = "State:/Network/Service/groupn-names/DNS";
const GLOBAL_IPV4: &str = "State:/Network/Global/IPv4";
const GLOBAL_DNS: &str = "State:/Network/Global/DNS";
const DNS_PORT: u16 = 53;

/// The names configd sends to the router.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    /// These and their subdomains; an empty one stands for every name.
    pub names: Vec<String>,
    /// A zone that a bare name is looked up in too, after the search domains of the physical
    /// network.
    pub searched: Option<&'static str>,
}

enum Request {
    /// Sends `captured` to `server`.
    Capture {
        captured: Captured,
        server: Ipv4Addr,
        reply: oneshot::Sender<io::Result<()>>,
    },
    Resolvers {
        reply: oneshot::Sender<Vec<SocketAddr>>,
    },
}

/// The thread that holds the dynamic store session. Dropping it ends the session, and configd
/// removes the keys with it.
#[derive(Debug)]
pub struct Store {
    requests: std_mpsc::Sender<Request>,
}

impl Store {
    /// Opens a session on its own thread.
    ///
    /// # Errors
    /// Returns why configd refused the session or the thread could not start.
    pub fn open() -> io::Result<Self> {
        let (requests, received) = std_mpsc::channel();
        let (opened, open) = std_mpsc::channel();
        thread::Builder::new()
            .name("groupn-configd".to_owned())
            .spawn(move || {
                let Some(store) = SCDynamicStoreBuilder::new(SESSION)
                    .session_keys(true)
                    .build()
                else {
                    let _ = opened.send(false);
                    return;
                };
                let _ = opened.send(true);
                serve(&store, &received);
            })?;
        if open.recv().unwrap_or(false) {
            Ok(Self { requests })
        } else {
            Err(io::Error::other("configd refused a dynamic store session"))
        }
    }

    /// Sends the names of `captured` to `server`, and no others.
    ///
    /// # Errors
    /// Returns why configd refused a key.
    pub async fn capture(&self, captured: Captured, server: Ipv4Addr) -> io::Result<()> {
        let (reply, answer) = oneshot::channel();
        self.send(Request::Capture {
            captured,
            server,
            reply,
        })?;
        answer.await.map_err(io::Error::other)?
    }

    /// The physical network's DNS servers: the primary service's, or the global ones without it.
    ///
    /// # Errors
    /// Returns why the store's thread is gone.
    pub async fn resolvers(&self) -> io::Result<Vec<SocketAddr>> {
        let (reply, answer) = oneshot::channel();
        self.send(Request::Resolvers { reply })?;
        answer.await.map_err(io::Error::other)
    }

    fn send(&self, request: Request) -> io::Result<()> {
        self.requests
            .send(request)
            .map_err(|_| io::Error::other("the configd thread is gone"))
    }
}

fn serve(store: &SCDynamicStore, requests: &std_mpsc::Receiver<Request>) {
    while let Ok(request) = requests.recv() {
        match request {
            Request::Capture {
                captured,
                server,
                reply,
            } => {
                let zone: Vec<String> = captured.searched.map(str::to_owned).into_iter().collect();
                let set = capture(store, DNS_KEY, &captured.names, false, server)
                    .and_then(|()| capture(store, ZONE_KEY, &zone, true, server));
                let _ = reply.send(set);
            }
            Request::Resolvers { reply } => {
                let _ = reply.send(resolvers(store));
            }
        }
    }
}

/// Sends `names` to `server` with the key `key`; `searched` says whether a bare name is looked up
/// in them too.
fn capture(
    store: &SCDynamicStore,
    key: &str,
    names: &[String],
    searched: bool,
    server: Ipv4Addr,
) -> io::Result<()> {
    if names.is_empty() {
        // A key that is already gone is no error.
        store.remove(key);
        return Ok(());
    }
    let servers = CFArray::from_CFTypes(&[CFString::new(&server.to_string())]);
    let domains: Vec<CFString> = names.iter().map(|name| CFString::new(name)).collect();
    let service = CFDictionary::from_CFType_pairs(&[
        (
            CFString::from_static_string("ServerAddresses"),
            servers.as_CFType(),
        ),
        (
            CFString::from_static_string("SupplementalMatchDomains"),
            CFArray::from_CFTypes(&domains).as_CFType(),
        ),
        // Keeps names that are not searched out of the primary resolver's search list.
        (
            CFString::from_static_string("SupplementalMatchDomainsNoSearch"),
            CFNumber::from(i32::from(!searched)).as_CFType(),
        ),
    ]);
    if store.set(key, service.to_untyped()) {
        Ok(())
    } else {
        Err(io::Error::other(format!("configd refused {key}")))
    }
}

fn resolvers(store: &SCDynamicStore) -> Vec<SocketAddr> {
    let primary = dictionary(store, GLOBAL_IPV4)
        .and_then(|global| string(&global, "PrimaryService"))
        .and_then(|service| dictionary(store, &format!("State:/Network/Service/{service}/DNS")));
    let dns = primary.or_else(|| dictionary(store, GLOBAL_DNS));
    let Some(addresses) = dns.and_then(|dns| strings(&dns, "ServerAddresses")) else {
        return Vec::new();
    };
    addresses
        .iter()
        .filter_map(|text| text.split('%').next()?.parse::<IpAddr>().ok())
        .map(|address| SocketAddr::new(address, DNS_PORT))
        .collect()
}

pub(super) fn dictionary(
    store: &SCDynamicStore,
    key: &str,
) -> Option<CFDictionary<CFString, CFType>> {
    let value: CFPropertyList = store.get(key)?;
    value.downcast_into::<CFDictionary>().map(|dictionary| {
        // SAFETY: the dynamic store's dictionaries are keyed by strings.
        unsafe {
            CFDictionary::<CFString, CFType>::wrap_under_get_rule(dictionary.as_concrete_TypeRef())
        }
    })
}

pub(super) fn string(
    dictionary: &CFDictionary<CFString, CFType>,
    key: &'static str,
) -> Option<String> {
    dictionary
        .find(CFString::from_static_string(key))?
        .downcast::<CFString>()
        .map(|text| text.to_string())
}

pub(super) fn strings(
    dictionary: &CFDictionary<CFString, CFType>,
    key: &'static str,
) -> Option<Vec<String>> {
    let array = dictionary
        .find(CFString::from_static_string(key))?
        .downcast::<CFArray>()?;
    Some(
        array
            .iter()
            .filter_map(|item| {
                // SAFETY: the item pointer comes from a live CFArray and is retained by wrapping.
                let item = unsafe { CFType::wrap_under_get_rule(*item) };
                item.downcast::<CFString>().map(|text| text.to_string())
            })
            .collect(),
    )
}
