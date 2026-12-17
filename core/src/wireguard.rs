//! WireGuard configs: the hub's `wg0.conf`, and each node's `wg0.conf` and `wg0-linux.conf`.

use shared::{
    ClientProfile, DeviceKind, GROUPN_PHONE_MTU, HostNumber, Peer, WgPrivateKey, WgPublicKey,
    method::{
        FRAME_PORT, LOCAL_FRAME_UDP_PORT, OVERLAY_PREFIX_LEN, SERVER_OVERLAY_ADDRESS, WG_PORT,
    },
};

/// Caps the routes toward phones at the app MTU, since their sing-box path cannot take the
/// node MTU (gen.py's `app_route_mtu`). `None` when there is no phone.
fn app_route_mtu(app_hosts: impl IntoIterator<Item = HostNumber>, app_mtu: u16) -> Option<String> {
    let commands: Vec<String> = app_hosts
        .into_iter()
        .map(|host| {
            format!(
                "ip route replace {}/32 dev %i mtu {app_mtu}",
                host.address()
            )
        })
        .collect();
    (!commands.is_empty()).then(|| commands.join("; "))
}

/// The hub's `wg0.conf`: the firewall in PostUp and PostDown, then one peer per device.
pub(crate) fn server_conf(
    private_key: &WgPrivateKey,
    node_mtu: u16,
    app_mtu: u16,
    peers: &[(&Peer, &WgPublicKey)],
) -> String {
    let mut post_up = vec![
        "sysctl -w net.ipv4.ip_forward=1".to_owned(),
        "iptables -A FORWARD -i %i -o %i -j ACCEPT".to_owned(),
        format!("iptables -I INPUT -p udp --dport {WG_PORT} ! -i lo -j DROP"),
        format!("iptables -I INPUT -p tcp --dport {FRAME_PORT} ! -i lo -j DROP"),
    ];
    let phones = |groupn: bool| {
        peers
            .iter()
            .filter(move |(peer, _)| {
                peer.kind() == DeviceKind::App && peer.is_groupn_phone() == groupn
            })
            .map(|(peer, _)| peer.host())
    };
    post_up.extend(app_route_mtu(phones(false), app_mtu));
    post_up.extend(app_route_mtu(phones(true), app_mtu.min(GROUPN_PHONE_MTU)));

    let mut lines = vec![
        "[Interface]".to_owned(),
        format!("Address = {SERVER_OVERLAY_ADDRESS}/{OVERLAY_PREFIX_LEN}"),
        format!("ListenPort = {WG_PORT}"),
        format!("PrivateKey = {}", *private_key.expose_text()),
        format!("MTU = {node_mtu}"),
        "# WG and wgframe ports are loopback-only; only REALITY :443 is public".to_owned(),
        format!("PostUp = {}", post_up.join("; ")),
        format!(
            "PostDown = iptables -D FORWARD -i %i -o %i -j ACCEPT; \
             iptables -D INPUT -p udp --dport {WG_PORT} ! -i lo -j DROP; \
             iptables -D INPUT -p tcp --dport {FRAME_PORT} ! -i lo -j DROP"
        ),
        String::new(),
    ];
    for (peer, public_key) in peers {
        let allowed_ips: Vec<String> = std::iter::once(format!("{}/32", peer.address()))
            .chain(peer.subnets().iter().map(ToString::to_string))
            .collect();
        lines.extend([
            format!("[Peer]  # {} ({})", peer.name(), peer.kind()),
            format!("PublicKey = {public_key}"),
            format!("AllowedIPs = {}", allowed_ips.join(", ")),
            String::new(),
        ]);
    }
    lines.join("\n")
}

/// A node's two WireGuard configs: `wg0.conf` with no PostUp, for the Windows and macOS apps,
/// and `wg0-linux.conf` with PostUp, for wg-quick.
pub(crate) fn node_confs(profile: &ClientProfile) -> (String, String) {
    let head = [
        "[Interface]".to_owned(),
        format!("Address = {}/{OVERLAY_PREFIX_LEN}", profile.peer.address()),
        format!("PrivateKey = {}", *profile.wg_private_key.expose_text()),
        format!("MTU = {}", profile.node_mtu),
    ];
    let allowed_ips: Vec<String> = profile.lan_routes.iter().map(ToString::to_string).collect();
    let peer = [
        String::new(),
        "[Peer]".to_owned(),
        format!("PublicKey = {}", profile.server.wg_public_key),
        format!("Endpoint = 127.0.0.1:{LOCAL_FRAME_UDP_PORT}"),
        format!("AllowedIPs = {}", allowed_ips.join(", ")),
        "PersistentKeepalive = 25".to_owned(),
        String::new(),
    ];

    let mut up = Vec::new();
    if !profile.peer.subnets().is_empty() {
        up.push("sysctl -w net.ipv4.ip_forward=1".to_owned());
    }
    up.extend(app_route_mtu(
        profile.app_hosts.iter().copied(),
        profile.app_mtu,
    ));
    let post_up = (!up.is_empty()).then(|| format!("PostUp = {}", up.join("; ")));

    let plain = head.iter().chain(&peer).cloned().collect::<Vec<_>>();
    let linux = head
        .iter()
        .cloned()
        .chain(post_up)
        .chain(peer.iter().cloned())
        .collect::<Vec<_>>();
    (plain.join("\n"), linux.join("\n"))
}

#[cfg(test)]
mod tests {
    use shared::PhoneApp;

    use super::*;

    fn phone(name: &str, host: u8, app: PhoneApp) -> Peer {
        Peer::new(
            name.parse().unwrap(),
            DeviceKind::App,
            HostNumber::new(host).unwrap(),
            Vec::new(),
        )
        .unwrap()
        .with_phone_app(app)
    }

    #[test]
    fn test_hub_caps_groupn_phones_at_the_gotatun_mtu() {
        let sing_box = phone("phone-03", 23, PhoneApp::SingBox);
        let groupn = phone("phone-04", 24, PhoneApp::Groupn);
        let key = WgPublicKey::from_bytes([1; 32]);
        let conf = server_conf(
            &WgPrivateKey::from_bytes([2; 32]),
            60000,
            9000,
            &[(&sing_box, &key), (&groupn, &key)],
        );
        assert!(conf.contains("ip route replace 10.66.0.23/32 dev %i mtu 9000"));
        assert!(conf.contains("ip route replace 10.66.0.24/32 dev %i mtu 4064"));
    }
}
