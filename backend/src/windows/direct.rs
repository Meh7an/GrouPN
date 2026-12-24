//! A LAN direct link on Windows (v0.3 M3.2b): the LAN peers join the hub's WireGuardNT adapter,
//! which then listens on the slot's direct port, and a peer's traffic moves with its `/32`
//! ([`LanPeers`]).
//!
//! WireGuard takes a peer's packets only from the one that holds its `/32`, so what is on the way
//! while the two sides switch is lost; TCP sends it again.
//!
//! The adapter's MTU is for the hub's stream, where a packet may be large. While a peer is direct
//! it is the LAN's: a Mac or a phone drops a larger one.
//!
//! The adapter cannot tell a LAN peer's packets from the hub's, so nothing here can hold a peer to
//! this device's overlay address. Windows does, unless the adapter forwards or takes packets for
//! the machine's other addresses ("weak host receive"): then there is no direct link.

use std::{
    io,
    net::{IpAddr, Ipv4Addr},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use keeper::Adapter as Kept;
use shared::{
    WgPublicKey,
    tunnel::{LinkSpec, PeerSpec, Slot},
};
use tokio::task::spawn_blocking;

use super::{
    network::{self, AdapterSetup, Family},
    wireguard::{Adapter, Api, Error, send_to_discard},
};
use crate::{
    lan_peers::{LanPeerStats, LanPeers},
    wg_config::{self, Config, PeerChange, PeerRow},
};

/// Has the driver choose the port, as it does for a hub's link.
const ANY_PORT: u16 = 0;

/// An open direct link. The peers stay on the adapter when it is only dropped, until the hub's
/// link is made again or adopted.
#[derive(Debug)]
pub struct DirectLink {
    /// `None` once it is closed.
    state: Arc<Mutex<Option<State>>>,
}

#[derive(Debug)]
struct State {
    dll: PathBuf,
    kept: Kept,
    adapter: Adapter,
    port: u16,
    link: LinkSpec,
    /// The adapter's MTU while no peer is direct.
    hub_mtu: u32,
    peers: LanPeers,
}

impl DirectLink {
    /// Puts the peers of `link` on the adapter `kept` of the hub in `slot`, which is up with the
    /// link's address. No traffic goes to them yet.
    pub(super) async fn open(
        dll: PathBuf,
        kept: Kept,
        slot: Slot,
        link: &LinkSpec,
    ) -> Result<Self, Error> {
        let link = link.clone();
        let port = slot.direct_port().get();
        let state = spawn_blocking(move || State::open(dll, kept, port, link))
            .await
            .map_err(|_| Error::Stopped)??;
        Ok(Self {
            state: Arc::new(Mutex::new(Some(state))),
        })
    }

    /// Adds `peer`, or points it at another endpoint and keeps its session.
    ///
    /// # Errors
    /// Returns why the driver refused.
    pub async fn set_peer(&self, peer: &PeerSpec) -> Result<(), Error> {
        let peer = peer.clone();
        self.with(move |state| {
            let change = state.peers.set(&peer);
            state.change(change.as_slice())
        })
        .await
    }

    /// Forgets the peer with `key`; an unknown one is no error.
    ///
    /// # Errors
    /// Returns why the driver refused.
    pub async fn remove_peer(&self, key: &WgPublicKey) -> Result<(), Error> {
        let key = *key;
        self.with(move |state| {
            let change = state.peers.remove(&key);
            state.change(&[change])
        })
        .await
    }

    /// Reads every peer's counters.
    ///
    /// # Errors
    /// Returns why the driver could not be asked.
    pub async fn stats(&self) -> Result<Vec<LanPeerStats>, Error> {
        self.with(|state| {
            let rows = state.rows()?;
            Ok(state.peers.count(&rows))
        })
        .await
    }

    /// Sends the peer at the overlay `address` one datagram when it is direct, and otherwise
    /// starts a handshake with it. One that fails is made up for by the next.
    pub fn probe(&self, address: Ipv4Addr) {
        let state = Arc::clone(&self.state);
        spawn_blocking(move || {
            if let Err(error) = locked(&state, |state| state.probe(address)) {
                tracing::debug!(error = %error, "a probe was not sent");
            }
        });
    }

    /// Gives the LAN peer its overlay `address`, which the hub's network has until then.
    ///
    /// # Errors
    /// Returns why Windows or the driver refused; the address stays with the hub then.
    pub async fn go_direct(&self, address: Ipv4Addr) -> Result<(), Error> {
        self.with(move |state| {
            // First, so that no packet for the peer is larger than it takes.
            state.set_mtu(true)?;
            let moved = state.move_to(address, true);
            if moved.is_err() {
                state.settle_mtu();
            }
            moved
        })
        .await
    }

    /// Takes the overlay `address` from the LAN peer, so the hub has it again.
    ///
    /// # Errors
    /// Returns why the driver refused.
    pub async fn go_hub(&self, address: Ipv4Addr) -> Result<(), Error> {
        self.with(move |state| {
            // An adapter that is gone took the peer with it.
            if state.is_gone()? {
                state.peers.moved(address, false);
                return Ok(());
            }
            state.move_to(address, false)?;
            state.settle_mtu();
            Ok(())
        })
        .await
    }

    /// Checks that the adapter still takes packets for its own address only, and puts the peers
    /// back when the hub's link was made anew. While it is away there is nothing to check.
    ///
    /// # Errors
    /// Returns what is wrong; the link must be closed then.
    pub async fn check(&self) -> Result<(), Error> {
        self.with(State::check).await
    }

    /// Takes the peers off the adapter, which goes on as the hub's alone.
    ///
    /// # Errors
    /// Returns why the driver refused.
    pub async fn close(self) -> Result<(), Error> {
        let state = Arc::clone(&self.state);
        spawn_blocking(move || {
            let state = state.lock().unwrap_or_else(PoisonError::into_inner).take();
            state.map_or(Ok(()), State::close)
        })
        .await
        .map_err(|_| Error::Stopped)?
    }

    /// Runs `work` on the blocking pool, one at a time.
    async fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut State) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let state = Arc::clone(&self.state);
        spawn_blocking(move || locked(&state, work))
            .await
            .map_err(|_| Error::Stopped)?
    }
}

fn locked<T>(
    state: &Mutex<Option<State>>,
    work: impl FnOnce(&mut State) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    work(state.as_mut().ok_or(Error::Stopped)?)
}

impl State {
    fn open(dll: PathBuf, kept: Kept, port: u16, link: LinkSpec) -> Result<Self, Error> {
        let luid = holder(link.address)?
            .ok_or_else(|| Error::windows("finding the hub's adapter")(not_found()))?;
        refuse_others_packets(luid)?;
        let adapter = Adapter::open(Arc::new(Api::load(&dll)?), luid, kept)?;
        let hub_mtu =
            network::interface_mtu(luid).map_err(Error::windows("reading the adapter's MTU"))?;
        let mut peers = LanPeers::default();
        for peer in &link.peers {
            peers.set(peer);
        }
        let state = Self {
            dll,
            kept,
            adapter,
            port,
            link,
            hub_mtu,
            peers,
        };
        if let Err(error) = state.put_peers(state.port, &state.peers.all()) {
            state.close().unwrap_or_else(|error| {
                tracing::warn!(%error, "taking the LAN peers off again failed");
            });
            return Err(error);
        }
        Ok(state)
    }

    fn rows(&self) -> Result<Vec<PeerRow>, Error> {
        Ok(wg_config::peers(self.adapter.configuration()?.as_bytes()))
    }

    fn change(&self, peers: &[PeerChange]) -> Result<(), Error> {
        self.adapter.configure(&Config::change(None, peers))
    }

    /// Sets `peers` and the port, which gives wgframe's stream another source: the nudge shows it
    /// the new one, as after a replaced stream.
    fn put_peers(&self, port: u16, peers: &[PeerChange]) -> Result<(), Error> {
        self.adapter.configure(&Config::change(Some(port), peers))?;
        if let Err(error) = send_to_discard(self.adapter.luid(), self.link.overlay.server_address())
        {
            tracing::warn!(%error, "nudging the hub after a changed port failed");
        }
        Ok(())
    }

    fn probe(&mut self, address: Ipv4Addr) -> Result<(), Error> {
        if self.peers.is_direct(address) {
            return send_to_discard(self.adapter.luid(), address)
                .map_err(Error::windows("sending a probe"));
        }
        let rows = self.rows()?;
        match self.peers.renew(address, &rows) {
            Some(changes) => self.change(&changes),
            None => Ok(()),
        }
    }

    fn move_to(&mut self, address: Ipv4Addr, direct: bool) -> Result<(), Error> {
        if let Some(change) = self.peers.move_to(address, direct) {
            self.change(&[change])?;
        }
        self.peers.moved(address, direct);
        Ok(())
    }

    fn set_mtu(&self, direct: bool) -> Result<(), Error> {
        let wanted = if direct {
            u32::from(self.link.mtu).min(self.hub_mtu)
        } else {
            self.hub_mtu
        };
        let luid = self.adapter.luid();
        let failed = Error::windows("setting the adapter's MTU");
        match network::interface_mtu(luid) {
            Ok(mtu) if mtu == wanted => Ok(()),
            _ => network::set_up_interface(AdapterSetup {
                luid,
                family: Family::V4,
                mtu: Some(wanted),
            })
            .map_err(failed),
        }
    }

    /// Gives the adapter the MTU its peers need now. One that stays small only slows the hub path.
    fn settle_mtu(&self) {
        if let Err(error) = self.set_mtu(self.peers.any_direct()) {
            tracing::warn!(%error, "the adapter keeps its MTU");
        }
    }

    fn is_gone(&self) -> Result<bool, Error> {
        Ok(holder(self.link.address)?.is_none())
    }

    fn check(&mut self) -> Result<(), Error> {
        let Some(luid) = holder(self.link.address)? else {
            return Ok(());
        };
        refuse_others_packets(luid)?;
        let config = match self.adapter.configuration() {
            Ok(config) if self.adapter.luid() == luid => config,
            _ => {
                self.adapter = Adapter::open(Arc::new(Api::load(&self.dll)?), luid, self.kept)?;
                self.adapter.configuration()?
            }
        };
        let rows = wg_config::peers(config.as_bytes());
        let has_port = wg_config::listen_port(config.as_bytes()) == Some(self.port);
        if !has_port || self.peers.is_missing_any(&rows) {
            tracing::info!("the hub's adapter was made anew; putting the LAN peers back");
            let mtu = network::interface_mtu(luid)
                .map_err(Error::windows("reading the adapter's MTU"))?;
            if mtu > u32::from(self.link.mtu) {
                self.hub_mtu = mtu;
            }
            self.put_peers(self.port, &self.peers.all())?;
        }
        self.set_mtu(self.peers.any_direct())
    }

    fn close(self) -> Result<(), Error> {
        if self.is_gone()? {
            return Ok(());
        }
        self.put_peers(ANY_PORT, &self.peers.none())?;
        self.set_mtu(false)
    }
}

/// The adapter that holds the overlay `address`, by LUID.
fn holder(address: Ipv4Addr) -> Result<Option<u64>, Error> {
    network::holder_of(IpAddr::V4(address), None)
        .map_err(Error::windows("reading this machine's addresses"))
}

fn refuse_others_packets(luid: u64) -> Result<(), Error> {
    let what = "checking what the adapter takes";
    if network::takes_others_packets(luid).map_err(Error::windows(what))? {
        return Err(Error::windows(what)(io::Error::other(
            "forwarding or weak host receive is on, so a LAN peer could reach past this device",
        )));
    }
    Ok(())
}

fn not_found() -> io::Error {
    io::ErrorKind::NotFound.into()
}
