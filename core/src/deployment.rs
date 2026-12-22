use std::collections::HashSet;

use shared::{
    CdnEndpoint, CdnKeys, CdnSettings, ClientKeys, ClientProfile, DeviceKind, HostNumber,
    Ipv4Network, Overlay, Peer, RuleLists, ServerEndpoint, ServerSettings, ServerState,
};

use crate::{
    client,
    error::Error,
    file::{FileMode, GeneratedFile},
    hub, server,
};

/// The overlay as gen.py sees it: the edit block's settings, its `CLIENTS` list in order, and
/// `state.json` holding a key for every peer.
#[derive(Debug, Clone)]
pub struct Deployment {
    settings: ServerSettings,
    peers: Vec<Peer>,
    state: ServerState,
}

impl Deployment {
    /// Checks that the peers are distinct and that `state` has every key the files need. Run
    /// [`crate::ensure_keys`] first to add missing ones, as gen.py does.
    ///
    /// # Errors
    /// [`Error::DuplicatePeer`] or [`Error::DuplicateHost`] for a repeated peer;
    /// [`Error::MissingKeys`] for a peer without keys; [`Error::MissingCdnKeys`] when the CDN is
    /// on and `state` has no key and certificate for its domain.
    pub fn new(
        settings: ServerSettings,
        peers: Vec<Peer>,
        state: ServerState,
    ) -> Result<Self, Error> {
        let mut names = HashSet::new();
        let mut hosts = HashSet::new();
        for peer in &peers {
            if !names.insert(peer.name()) {
                return Err(Error::DuplicatePeer(peer.name().clone()));
            }
            if !hosts.insert(peer.host()) {
                return Err(Error::DuplicateHost(peer.host()));
            }
            if state.client(peer.name()).is_none() {
                return Err(Error::MissingKeys(peer.name().clone()));
            }
        }
        if let Some(cdn) = &settings.cdn {
            let matches = state
                .server
                .cdn
                .as_ref()
                .is_some_and(|keys| keys.domain == cdn.domain);
            if !matches {
                return Err(Error::MissingCdnKeys(cdn.domain.clone()));
            }
        }
        Ok(Self {
            settings,
            peers,
            state,
        })
    }

    /// Returns the server-wide settings (gen.py's edit block).
    pub fn settings(&self) -> &ServerSettings {
        &self.settings
    }

    /// Returns the peers in gen.py's `CLIENTS` order.
    pub fn peers(&self) -> &[Peer] {
        &self.peers
    }

    /// Returns the keys, as `state.json` holds them.
    pub fn state(&self) -> &ServerState {
        &self.state
    }

    fn client_keys(&self, peer: &Peer) -> Result<&ClientKeys, Error> {
        self.state
            .client(peer.name())
            .ok_or_else(|| Error::MissingKeys(peer.name().clone()))
    }

    /// Everything `peer` needs to run the method, as gen.py derives it.
    ///
    /// # Errors
    /// [`Error::MissingKeys`] when `peer` is not one of this deployment's peers.
    pub fn client_profile(&self, peer: &Peer) -> Result<ClientProfile, Error> {
        let keys = self.client_keys(peer)?;
        let server = &self.state.server;
        let routes = overlay_routes(self.settings.overlay, peer, &self.peers);
        Ok(ClientProfile {
            peer: peer.clone(),
            wg_private_key: keys.wg_private_key.clone(),
            vless_uuid: keys.vless_uuid.clone(),
            server: ServerEndpoint {
                address: self.settings.server_address,
                reality_sni: self.settings.reality_sni.clone(),
                reality_public_key: server.reality_public_key,
                short_id: server.short_id.clone(),
                wg_public_key: server.wg_public_key,
                reality_port: self.settings.reality_port,
            },
            cdn: self
                .settings
                .cdn
                .as_ref()
                .zip(server.cdn.as_ref())
                .map(|(cdn, keys)| CdnEndpoint {
                    domain: cdn.domain.clone(),
                    edge: cdn.edge.clone(),
                    path: keys.path.clone(),
                }),
            lan_routes: routes.lan_routes,
            app_hosts: routes.app_hosts,
            node_mtu: self.settings.node_mtu,
            app_mtu: self.settings.app_mtu,
            overlay: self.settings.overlay,
        })
    }

    /// Renders gen.py's whole `out/` tree: `server/`, every device's `clients/<name>/` with no
    /// routing rules, and `state.json` written back.
    ///
    /// # Errors
    /// [`Error::Json`] or [`Error::State`] if a file cannot be encoded.
    pub fn files(&self) -> Result<Vec<GeneratedFile>, Error> {
        let mut files = server::server_files(
            &self.settings,
            &self.state.server,
            self.cdn_keys(),
            &self.peer_keys()?,
        )?;
        let no_rules = RuleLists::new();
        for peer in &self.peers {
            files.extend(client::client_files(
                &self.client_profile(peer)?,
                &no_rules,
            )?);
        }
        files.push(GeneratedFile::new(
            "state.json",
            self.state.to_json()?.as_str(),
            FileMode::Secret,
        ));
        Ok(files)
    }

    /// Renders the hub server's own files, `server/hub.json` and `server/groupn-hub.service`,
    /// which take sing-box's place on the hub (v0.2). They are not in [`Deployment::files`].
    /// The unit runs `hub_binary`, an absolute path.
    ///
    /// # Errors
    /// [`Error::Json`] if the config cannot be encoded.
    pub fn hub_files(&self, hub_binary: &str) -> Result<Vec<GeneratedFile>, Error> {
        hub::hub_files(
            &self.settings,
            &self.state.server,
            self.cdn_keys(),
            &self.peer_keys()?,
            hub_binary,
        )
    }

    /// Renders every `server/` file of a hub that runs `groupn-hub` in sing-box's place:
    /// `wg0.conf`, `hub.json` and its unit, and with the CDN on its certificate, key, firewall
    /// script and firewall unit (gen.py's, ordered before `groupn-hub.service`). It has no
    /// `sing-box.json`, `sing-box.service` or `wgframe.service`. The hub's unit runs
    /// `hub_binary`, an absolute path.
    ///
    /// # Errors
    /// [`Error::Json`] if a config cannot be encoded.
    pub fn hub_server_files(&self, hub_binary: &str) -> Result<Vec<GeneratedFile>, Error> {
        hub::hub_server_files(
            &self.settings,
            &self.state.server,
            self.cdn_keys(),
            &self.peer_keys()?,
            hub_binary,
        )
    }

    /// Each peer with its keys, in the peers' order.
    fn peer_keys(&self) -> Result<Vec<(&Peer, &ClientKeys)>, Error> {
        self.peers
            .iter()
            .map(|peer| Ok((peer, self.client_keys(peer)?)))
            .collect()
    }

    /// The CDN's settings and keys, when it is on.
    fn cdn_keys(&self) -> Option<(&CdnSettings, &CdnKeys)> {
        self.settings
            .cdn
            .as_ref()
            .zip(self.state.server.cdn.as_ref())
    }
}

/// The routes into the overlay one device takes, as [`ClientProfile`] holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayRoutes {
    pub lan_routes: Vec<Ipv4Network>,
    pub app_hosts: Vec<HostNumber>,
}

/// The routes `peer` takes among `peers`, as gen.py derives them: the hub's `overlay`, then
/// every subnet the peers publish except `peer`'s own, and every phone, all in `peers`' order.
/// The server and the agent both use it, so a peer list kept current gives the same routes as
/// a new bundle.
pub fn overlay_routes(overlay: Overlay, peer: &Peer, peers: &[Peer]) -> OverlayRoutes {
    let all_routes = std::iter::once(overlay.network()).chain(
        peers
            .iter()
            .flat_map(|other| other.subnets().iter().cloned()),
    );
    OverlayRoutes {
        lan_routes: all_routes
            .filter(|route| !peer.subnets().contains(route))
            .collect(),
        app_hosts: peers
            .iter()
            .filter(|other| other.kind() == DeviceKind::App)
            .map(Peer::host)
            .collect(),
    }
}
