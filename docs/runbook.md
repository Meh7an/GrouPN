# Runbook

Day-to-day tasks for whoever runs a GrouPN network: checking the hub, backups, upgrades, adding
devices, the CDN fallback, and recovering from the usual failures. It builds on
[admin.md](admin.md) (admin mode, the companion's files), [install.md](install.md) (installers
and checking downloads) and [usage.md](usage.md) (the apps and the `groupn` command).

Commands marked `sudo` run on the hub as root. `groupn admin` commands run on any device that is
connected with the LAN or Full profile and holds an admin key.

## Checking the hub

```sh
systemctl is-active wg-quick@wg0 wgframe sing-box groupn-server
sudo wg show wg0 latest-handshakes
sudo groupn-server check
sudo journalctl -u groupn-server.service -n 50 --no-pager
```

All four units are active on a healthy hub, and `check` prints nothing and exits with 0. From a
device, `groupn peers` lists every peer with its last handshake, phones included.

## Backing up

The companion's database holds every device's keys; together with the files it renders it is
the whole hub. Stop the companion while copying, so the database is not mid-write. Tunnels stay
up; only admin changes and the peer list wait.

```sh
sudo systemctl stop groupn-server.service
sudo install -d -m 0700 /root/groupn-backup-YYYY-MM-DD
sudo tar -C / -cpzf /root/groupn-backup-YYYY-MM-DD/hub.tgz \
    var/lib/groupn etc/wireguard etc/groupn \
    etc/systemd/system/sing-box.service etc/systemd/system/wgframe.service \
    etc/systemd/system/groupn-server.service \
    usr/local/bin/groupn-server usr/local/bin/wgframe
sudo systemctl start groupn-server.service
sudo tar -tvzf /root/groupn-backup-YYYY-MM-DD/hub.tgz
```

With the CDN fallback on, add `etc/systemd/system/cdn-firewall.service` to the list. Keep a
copy off the hub, as carefully as a password: it holds every private key of the network.

## Upgrading the companion or wgframe

Download `groupn-server-<version>-x86_64-linux-musl.tar.gz` or
`wgframe-<version>-x86_64-linux-musl.tar.gz` from the release and check it
([install.md](install.md#checking-a-download)). Read the release notes first: a release that
changes the hub's files or units says so there.

The companion, keeping the old binary for a rollback:

```sh
tar -xzf groupn-server-<version>-x86_64-linux-musl.tar.gz
sudo cp -p /usr/local/bin/groupn-server /root/groupn-server.before
sudo systemctl stop groupn-server.service
sudo install -m 0755 groupn-server /usr/local/bin/groupn-server
sudo groupn-server check
sudo systemctl start groupn-server.service
```

If `check` lists a file or the service does not stay up, put the old binary back the same way
from `/root/groupn-server.before` and start it again.

wgframe carries every computer's WireGuard stream, so restarting it drops each computer for a
few seconds; they reconnect on their own. Phones do not use it.

```sh
tar -xzf wgframe-<version>-x86_64-linux-musl.tar.gz
sudo cp -p /usr/local/bin/wgframe /root/wgframe.before
sudo install -m 0755 wgframe /usr/local/bin/wgframe.new
sudo mv /usr/local/bin/wgframe.new /usr/local/bin/wgframe
sudo systemctl restart wgframe.service
```

## Adding a device

A computer:

1. Add it: `groupn admin peer add laptop-02 --kind node`, or **Admin > Peers** in the app. Give
   `--host N` to pick its address.
2. Export its bundle: `groupn admin bundle laptop-02 --out DIR`, or **Admin > Bundles**. The
   `.groupn` file holds the device's keys: move it privately and delete the other copies once
   it is imported.
3. On the device, install GrouPN ([install.md](install.md)) and import the bundle: **Import
   bundle** in the app, or `groupn import laptop-02.groupn --connect`.
4. Check that it shows as online under **Peers** on another device, or in `groupn peers`.

A phone is added with `--kind app`. Its export is a set of sing-box profiles, one per profile and
exit route; import them into the sing-box app and delete the files.

To move a device that is already on the network to a new install or a new computer, export its
existing bundle again: it keeps the same keys and address, so nothing changes on the hub. Two
devices must never run the same bundle at once, and the same goes for an older hand-installed
setup of the same peer: stop it before importing, or the hub keeps switching between the two.

## The CDN fallback

The CDN fallback reaches the hub through Cloudflare when REALITY on TCP 443 is blocked. It needs
a domain on Cloudflare.

1. In Cloudflare, add a proxied A record, such as `cdn.example.com`, pointing at the hub's
   public IPv4 address, and set the zone's SSL/TLS mode to **Full**: the hub's origin
   certificate is self-signed. WebSockets must stay on (the default).
2. Turn it on: `groupn admin cdn set cdn.example.com --port 8443`, or **Admin > Server
   settings**. The port is one Cloudflare proxies: 2053, 2083, 2087, 2096 or 8443.
   `--edge HOST` names a Cloudflare address for devices to dial instead of the domain, for
   networks where the domain itself is blocked.
3. On the hub, install the firewall unit that opens the origin port to Cloudflare only, as
   [admin.md](admin.md#the-companion) shows (`install-cdn-unit`, then enable
   `cdn-firewall.service`).
4. Every device needs a new bundle, since the fallback is part of each profile: export and
   import again on computers, and replace the profiles on phones.
5. Test it from a computer: `groupn connect full cdn`, check `groupn status` and reach a peer,
   then `groupn exit reality`.

To turn it off: `groupn admin cdn off`, then `sudo systemctl disable --now cdn-firewall.service`
on the hub, and new bundles again.

## Recovery

**A device does not connect.** Read `groupn status`, and export the diagnostics from the app
([usage.md](usage.md#diagnostics)). Check that no other device or older setup runs the same
bundle, and that the hub's units are active.

**The companion is down.** Tunnels keep working: WireGuard, sing-box and wgframe do not depend on
it. Only the peer list, services and admin mode are unavailable. Read its journal and start it
again. It listens on `10.66.0.1`, which exists only once `wg-quick@wg0` is up, so after a reboot
it starts after WireGuard.

**`check` lists files.** A hub file no longer matches the database, usually after a hand edit.
The companion refuses changes to the hub until they match again. Undo the edit, or restore that
file from the last backup, and run `check` again.

**A device is lost or stolen.** Revoke it: `groupn admin peer revoke NAME`. Its keys are wiped
and it leaves WireGuard and sing-box at once. Its name and address are free again, so the same
name can be added back later with new keys and a new bundle.

**An admin key is lost.** On the hub, add a new key and remove the old one with
`groupn-server admin-key` ([admin.md](admin.md#admin-keys)).

**The hub is lost.** Restore the last backup onto a new Linux server with WireGuard's tools and
sing-box 1.14, then enable the units:

```sh
sudo tar -C / -xpzf hub.tgz
sudo systemctl daemon-reload
sudo systemctl enable --now wg-quick@wg0 wgframe.service sing-box.service groupn-server.service
sudo groupn-server check
```

The hub's public IPv4 address is part of every bundle and phone profile, and this version has
no action to change it, so the new server needs the old address. Setting up a hub from nothing
is not supported yet ([admin.md](admin.md#taking-over-a-hub)).
