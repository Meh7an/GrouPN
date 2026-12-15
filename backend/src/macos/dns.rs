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
const GLOBAL_IPV4: &str = "State:/Network/Global/IPv4";
const GLOBAL_DNS: &str = "State:/Network/Global/DNS";
const DNS_PORT: u16 = 53;

enum Request {
    /// Sends `names` (or none, when empty) to `server`.
    Capture {
        names: Vec<String>,
        server: Ipv4Addr,
        reply: oneshot::Sender<io::Result<()>>,
    },
    Resolvers {
        reply: oneshot::Sender<Vec<SocketAddr>>,
    },
}

/// The thread that holds the dynamic store session. Dropping it ends the session, and configd
/// removes the key with it.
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

    /// Sends `names` and their subdomains to `server`; none when `names` is empty.
    ///
    /// # Errors
    /// Returns why configd refused the key.
    pub async fn capture(&self, names: Vec<String>, server: Ipv4Addr) -> io::Result<()> {
        let (reply, answer) = oneshot::channel();
        self.send(Request::Capture {
            names,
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
                names,
                server,
                reply,
            } => {
                let _ = reply.send(capture(store, &names, server));
            }
            Request::Resolvers { reply } => {
                let _ = reply.send(resolvers(store));
            }
        }
    }
}

fn capture(store: &SCDynamicStore, names: &[String], server: Ipv4Addr) -> io::Result<()> {
    if names.is_empty() {
        // A key that is already gone is no error.
        store.remove(DNS_KEY);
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
        // Keeps the names out of the primary resolver's search list.
        (
            CFString::from_static_string("SupplementalMatchDomainsNoSearch"),
            CFNumber::from(1).as_CFType(),
        ),
    ]);
    if store.set(DNS_KEY, service.to_untyped()) {
        Ok(())
    } else {
        Err(io::Error::other(format!("configd refused {DNS_KEY}")))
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
