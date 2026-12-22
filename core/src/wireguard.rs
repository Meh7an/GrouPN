//! WireGuard configs: the hub's `wg0.conf`, and each node's `wg0.conf` and `wg0-linux.conf`.

use shared::{
    ClientProfile, DeviceKind, GROUPN_PHONE_MTU, HostNumber, Overlay, Peer, ServerSettings,
    WgPrivateKey, WgPublicKey,
    method::{FRAME_PORT, LOCAL_FRAME_UDP_PORT, WG_PORT},
};

/// Caps the routes toward phones at the app MTU, since their sing-box path cannot take the
/// node MTU (gen.py's `app_route_mtu`). `None` when there is no phone.
fn app_route_mtu(
    overlay: Overlay,
    app_hosts: impl IntoIterator<Item = HostNumber>,
    app_mtu: u16,
) -> Option<String> {
    let commands: Vec<String> = app_hosts
        .into_iter()
        .map(|host| {
            format!(
                "ip route replace {}/32 dev %i mtu {app_mtu}",
                host.address(overlay)
            )
        })
        .collect();
    (!commands.is_empty()).then(|| commands.join("; "))
}

/// The hub's `wg0.conf`: the firewall in PostUp and PostDown, then one peer per device.
pub(crate) fn server_conf(
    private_key: &WgPrivateKey,
    settings: &ServerSettings,
    peers: &[(&Peer, &WgPublicKey)],
) -> String {
    let ServerSettings {
        node_mtu,
        app_mtu,
        overlay,
        reality_port,
        ..
    } = *settings;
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
    post_up.extend(app_route_mtu(overlay, phones(false), app_mtu));
    post_up.extend(app_route_mtu(
        overlay,
        phones(true),
        app_mtu.min(GROUPN_PHONE_MTU),
    ));

    let mut lines = vec![
        "[Interface]".to_owned(),
        format!(
            "Address = {}/{}",
            overlay.server_address(),
            Overlay::PREFIX_LEN
        ),
        format!("ListenPort = {WG_PORT}"),
        format!("PrivateKey = {}", *private_key.expose_text()),
        format!("MTU = {node_mtu}"),
        format!("# WG and wgframe ports are loopback-only; only REALITY :{reality_port} is public"),
        format!("PostUp = {}", post_up.join("; ")),
        format!(
            "PostDown = iptables -D FORWARD -i %i -o %i -j ACCEPT; \
             iptables -D INPUT -p udp --dport {WG_PORT} ! -i lo -j DROP; \
             iptables -D INPUT -p tcp --dport {FRAME_PORT} ! -i lo -j DROP"
        ),
        String::new(),
    ];
    for (peer, public_key) in peers {
        let allowed_ips: Vec<String> = std::iter::once(format!("{}/32", peer.address(overlay)))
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
        format!("Address = {}/{}", profile.address(), Overlay::PREFIX_LEN),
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
        profile.overlay,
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

    fn settings(overlay: Overlay, reality_port: u16) -> ServerSettings {
        ServerSettings {
            server_address: "198.51.100.10".parse().unwrap(),
            reality_sni: "www.example.com".parse().unwrap(),
            node_mtu: 60000,
            app_mtu: 9000,
            cdn: None,
            overlay,
            reality_port,
            hub_listen: None,
        }
    }

    #[test]
    fn test_hub_caps_groupn_phones_at_the_gotatun_mtu() {
        let sing_box = phone("phone-03", 23, PhoneApp::SingBox);
        let groupn = phone("phone-04", 24, PhoneApp::Groupn);
        let key = WgPublicKey::from_bytes([1; 32]);
        let conf = server_conf(
            &WgPrivateKey::from_bytes([2; 32]),
            &settings(Overlay::DEFAULT, 443),
            &[(&sing_box, &key), (&groupn, &key)],
        );
        assert!(conf.contains("ip route replace 10.66.0.23/32 dev %i mtu 9000"));
        assert!(conf.contains("ip route replace 10.66.0.24/32 dev %i mtu 4064"));
    }

    #[test]
    fn test_hub_with_its_own_overlay_and_port_uses_them() {
        let phone = phone("phone-03", 23, PhoneApp::Groupn);
        let key = WgPublicKey::from_bytes([1; 32]);
        let conf = server_conf(
            &WgPrivateKey::from_bytes([2; 32]),
            &settings("10.67.0.0/24".parse().unwrap(), 8443),
            &[(&phone, &key)],
        );
        assert!(conf.contains("Address = 10.67.0.1/24\n"), "{conf}");
        assert!(conf.contains("AllowedIPs = 10.67.0.23/32\n"), "{conf}");
        assert!(conf.contains("ip route replace 10.67.0.23/32 dev %i mtu 4064"));
        assert!(conf.contains("only REALITY :8443 is public"));
        assert!(!conf.contains("10.66."), "{conf}");
    }
}
