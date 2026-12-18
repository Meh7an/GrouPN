# Runbook

Day-to-day tasks for whoever runs a GrouPN network: checking the hub, backups, upgrades, adding
devices, the CDN fallback, and recovering from the usual failures. It builds on
[admin.md](admin.md) (admin mode, the companion's files), [new-hub.md](new-hub.md) (a new hub),
[install.md](install.md) (installers and checking downloads), [usage.md](usage.md) (the apps and
the `groupn` command) and [updates.md](updates.md) (how computers update).

Commands marked `sudo` run on the hub as root. `groupn admin` commands run on any device that is
connected with the LAN or Full profile and holds an admin key.

A hub is one of two kinds, and some steps differ:

- **Packaged:** set up with the server package and `groupn-server init` ([new-hub.md](new-hub.md)).
  The binaries are in `/usr/bin`, and the package manager upgrades them.
- **Taken over:** a hub from the earlier generator that the companion took over
  ([admin.md](admin.md#taking-over-a-hub)), with the binaries installed by hand in
  `/usr/local/bin`. It runs sing-box and `wgframe` until it is switched to `groupn-hub`
  ([admin.md](admin.md#switching-from-sing-box-to-groupn-hub)).

`cat /etc/groupn/engine` says which server the hub runs: `hub` for `groupn-hub`; `sing-box`, or no
file, for sing-box.

## Checking the hub

```sh
systemctl is-active wg-quick@wg0 groupn-hub groupn-server          # groupn-hub
systemctl is-active wg-quick@wg0 wgframe sing-box groupn-server    # sing-box
sudo wg show wg0 latest-handshakes
sudo groupn-server check
sudo journalctl -u groupn-hub.service -n 50 --no-pager
sudo journalctl -u groupn-server.service -n 50 --no-pager
```

Every unit is active on a healthy hub, and `check` reports the files equal and exits with 0. From
a device, `groupn peers` lists every peer with its last handshake, phones included.

`groupn-hub` logs each refused client with the peer's name and the reason, never a key. When the
site REALITY borrows cannot be reached from the hub, it logs one warning, keeps serving known
devices from the last handshake it saw, and logs once more when the site is back. A hub that
started during such an outage has nothing saved yet, so devices wait until the site answers.

## Backing up

The companion's database holds every device's keys; together with the files it renders it is
the whole hub. Stop the companion while copying, so the database is not mid-write. Tunnels stay
up; only admin changes and the peer list wait.

```sh
sudo systemctl stop groupn-server.service
sudo install -d -m 0700 /root/groupn-backup-YYYY-MM-DD
sudo tar -C / -cpzf /root/groupn-backup-YYYY-MM-DD/hub.tgz \
    var/lib/groupn etc/wireguard etc/groupn etc/systemd/system/groupn-hub.service
sudo systemctl start groupn-server.service
sudo tar -tvzf /root/groupn-backup-YYYY-MM-DD/hub.tgz
```

Add to the list what the hub has, since `tar` stops at a path that does not exist:

- a taken-over hub: `etc/systemd/system/groupn-server.service` and the binaries,
  `usr/local/bin/groupn-server` and `usr/local/bin/groupn-hub`;
- a hub that has sing-box: `etc/systemd/system/sing-box.service`,
  `etc/systemd/system/wgframe.service` and `usr/local/bin/wgframe`;
- with the CDN fallback on: `etc/systemd/system/cdn-firewall.service`.

Keep a copy off the hub, as carefully as a password: it holds every private key of the network.

## Upgrading the hub

Computers update themselves ([updates.md](updates.md)); the hub is upgraded by hand. Download the
files from the release and check them ([install.md](install.md#checking-a-download)). Read the
release notes first: a release that changes the hub's files or units says so there. Upgrade the
hub before the computers when the notes ask for it.

**A packaged hub.** Install the newer package over the old one:

```sh
sudo apt install ./groupn-server_<version>-1_amd64.deb          # Debian, Ubuntu
sudo dnf install ./groupn-server-<version>-1.x86_64.rpm         # Fedora
sudo groupn-server check
```

The package restarts the companion and `groupn-hub` if they were running. Devices redial within
about a second, and their WireGuard sessions, SSH over the VPN included, carry on.

**A taken-over hub.** Upgrade the companion first, keeping the old binary for a rollback:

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

Then `groupn-hub`. Restarting it drops each device's stream for about a second; they redial on
their own.

```sh
tar -xzf groupn-hub-<version>-x86_64-linux-musl.tar.gz
sudo cp -p /usr/local/bin/groupn-hub /root/groupn-hub.before
sudo install -m 0755 groupn-hub /usr/local/bin/groupn-hub.new
sudo mv /usr/local/bin/groupn-hub.new /usr/local/bin/groupn-hub
sudo groupn-hub check
sudo systemctl restart groupn-hub.service
```

A hub that still runs sing-box upgrades `wgframe` instead, the same way, with
`wgframe-<version>-x86_64-linux-musl.tar.gz` and `sudo systemctl restart wgframe.service`. The
computers and the GrouPN Android phones use it; phones on the sing-box app do not.

## Removing sing-box after the switch

A hub switched to `groupn-hub` keeps sing-box and `wgframe` installed but stopped, so
`groupn-server switch --to sing-box` can go back. Once the hub has run well on `groupn-hub` for a
while (a week, say), remove them:

```sh
cat /etc/groupn/engine                       # must say hub
sudo systemctl disable --now sing-box.service wgframe.service
sudo rm /etc/systemd/system/sing-box.service /etc/systemd/system/wgframe.service \
    /usr/local/bin/wgframe /etc/groupn/sing-box.json
sudo systemctl daemon-reload
sudo groupn-server check
```

Remove sing-box itself the way it was installed (its package, or its binary). Take a backup
first. Afterwards, going back to sing-box needs it installed again before `switch --to sing-box`,
which renders its files from the database.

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

An Android phone is added with `--kind app --app groupn` and runs the GrouPN app: show its code
with `groupn admin bundle NAME --qr` and scan it in the app ([android.md](android.md)). An
iPhone is added with `--kind app` alone. Its export is a set of sing-box profiles, one per
profile and exit route; import them into the sing-box app and delete the files.

To move an Android phone from the sing-box app to GrouPN, `groupn admin peer app NAME groupn`
keeps its keys and address; the steps are in [android.md](android.md#switching-a-phone-from-the-sing-box-app).
The hub's companion must be the release that has the command (it refuses it otherwise).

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
   import again on computers, scan the new code on GrouPN phones (`groupn admin bundle NAME
   --qr`), and replace the profiles on sing-box phones.
5. Test it from a computer: `groupn connect full cdn`, check `groupn status` and reach a peer,
   then `groupn exit reality`.

To turn it off: `groupn admin cdn off`, then `sudo systemctl disable --now cdn-firewall.service`
on the hub, and new bundles again.

## Recovery

**A device does not connect.** Read `groupn status`, and export the diagnostics from the app
([usage.md](usage.md#diagnostics)). Check that no other device or older setup runs the same
bundle, and that the hub's units are active.

**A device lost its connection after an update.** The update rolls back by itself when the new
version cannot reach the hub; `groupn update` says how the last install ended
([updates.md](updates.md#when-an-upgrade-fails)). A device whose saved state was set aside
(`agent.json.bad` in the agent's folder, after installing an older version by hand) needs its
bundle imported again.

**The companion is down.** Tunnels keep working: WireGuard and `groupn-hub` (or sing-box and
`wgframe`) do not depend on it. Only the peer list, services and admin mode are unavailable. Read
its journal and start it again. It listens on `10.66.0.1`, which exists only once
`wg-quick@wg0` is up, so after a reboot it starts after WireGuard. A first start may log one
`database is locked` error and recover within a second.

**`check` lists files.** A hub file no longer matches the database, usually after a hand edit.
The companion refuses changes to the hub until they match again. Undo the edit, or restore that
file from the last backup, and run `check` again.

**A device is lost or stolen.** Revoke it: `groupn admin peer revoke NAME`. Its keys are wiped,
it leaves WireGuard at once, and the hub closes its open connections. Its name and address are
free again, so the same name can be added back later with new keys and a new bundle.

**An admin key is lost.** On the hub, add a new key and remove the old one with
`groupn-server admin-key` ([admin.md](admin.md#admin-keys)).

**The hub is lost.** Restore the last backup onto a new Linux server with the same public IPv4
address: the address is part of every bundle and phone profile, and this version has no action
to change it. Install the server package first ([new-hub.md](new-hub.md#1-install-the-package)),
or for a taken-over hub WireGuard's tools and the binaries from the backup, then:

```sh
sudo tar -C / -xpzf hub.tgz
sudo systemctl daemon-reload
sudo systemctl enable --now wg-quick@wg0 groupn-hub.service groupn-server.service
sudo groupn-server check
```

A hub that still ran sing-box enables `wgframe.service` and `sing-box.service` instead of
`groupn-hub.service`, with sing-box 1.14 installed. With no backup, set up a new hub
([new-hub.md](new-hub.md)) and give every device a new bundle.
