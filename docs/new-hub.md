# Setting up a new hub

A hub is one Linux server that every device connects to. This page builds one from a release,
with no other tools. To take over a hub made by the earlier generator instead, see
[admin.md](admin.md#taking-over-a-hub).

## What you need

- A Linux server with systemd and WireGuard in its kernel, on x86_64 or arm64: Debian 13,
  Ubuntu 26.04, Fedora 44 or 45. Root access.
- A public IPv4 address, with TCP 443 free and reachable from the internet. Only this one port
  needs to be open.
- Outgoing access to the site REALITY borrows (default `www.microsoft.com`, port 443). It must
  be a site that speaks TLS 1.3; the hub connects to it for every probe and every new device.
  From the server, `curl -sI --tlsv1.3 https://www.microsoft.com` should answer every time you
  run it; if it sometimes times out, choose another site with `--sni`.
- A device to be the first member, such as your laptop, and an SSH key (`ssh-ed25519`, or a
  hardware key) to administer the network with. The key stays on that device; copy its public
  half (`~/.ssh/id_ed25519.pub`) to the server for `--admin-key`.

## 1. Install the package

Download the package for your system from the
[Releases](https://github.com/meh7an/GrouPN/releases) page and check it as in
[install.md](install.md#checking-a-download):

| System | File |
| --- | --- |
| Debian, Ubuntu | `groupn-server_<version>-1_<amd64 or arm64>.deb` |
| Fedora | `groupn-server-<version>-1.<x86_64 or aarch64>.rpm` |

```sh
sudo apt install ./groupn-server_<version>-1_amd64.deb          # Debian, Ubuntu
sudo dnf install ./groupn-server-<version>-1.x86_64.rpm         # Fedora
```

The package installs `groupn-server` (the companion that owns the hub's database and files)
and `groupn-hub` (the server devices connect to) in `/usr/bin`, the companion's systemd unit,
and the tools they need (`wireguard-tools`, `iproute2`, `iptables`). It starts nothing.

## 2. Set up the hub

`groupn-server init` makes the keys and the database, writes the configuration and units, and
starts the hub. Name at least one device to join first: a computer (`node`), a phone with the
sing-box app (`app`) or a phone with GrouPN's Android app (`android`), with the host number it
gets on the overlay (2 to 254; the hub is 1).

```sh
sudo groupn-server init --address 203.0.113.10 \
    --peer laptop-02:node:12 \
    --admin-key ~/.ssh/id_ed25519.pub \
    --bundles /root/groupn-bundles --plan
```

`--plan` checks the options and the state of the hub, prints the numbered steps and changes
nothing. Run the same command without `--plan` when it reads right. The other options:

| Option | Meaning |
| --- | --- |
| `--address IPV4` | The hub's public address; devices dial it. Required. |
| `--peer NAME:node\|app\|android:HOST` | A device to create now, with its keys and bundle. Repeat for more. At least one is required, so a device can join. |
| `--admin-key FILE` | An SSH public key for the admin list. Repeat for more. Add one later with `groupn-server admin-key add FILE`. |
| `--bundles DIR` | Where the devices' bundles go (root-only; default `./groupn-bundles`). |
| `--sni DOMAIN` | The site REALITY borrows (default `www.microsoft.com`). |
| `--node-mtu`, `--app-mtu` | The WireGuard MTUs (60000 and 9000). A GrouPN Android phone's route stays at 4064 or less. |
| `--no-start` | Write everything and start nothing. |

`init` refuses to run on a hub that already has a database with keys, `/etc/wireguard/wg0.conf`,
`/etc/groupn/hub.json`, an engine marker or the bundle directory, and lists every one it found.
It changes no firewall.

If a step fails, the error names the step, what exists now and what to remove before running
`init` again. Nothing is rolled back for you: a new hub has nothing to protect.

## 3. Open TCP 443

If the server has a firewall, open the port. `init` warns when it sees firewalld or ufw:

```sh
sudo firewall-cmd --permanent --add-port=443/tcp && sudo firewall-cmd --reload   # Fedora
sudo ufw allow 443/tcp                                                           # Ubuntu
```

Check that nothing else holds the port: `sudo ss -ltnp 'sport = :443'` should show
`groupn-hub`.

## 4. Join the first device

Each bundle holds its device's private keys. Copy it over a route you trust, and delete the
copies afterwards.

On a computer: install GrouPN from the release ([install.md](install.md)), then

```sh
groupn import laptop-02.groupn --connect
```

On a phone with the sing-box app, import the `sing-box-*.json` profiles from the peer's folder
in the bundle directory into the sing-box app. On a phone with GrouPN, open its `.groupn` file
in the app, or show its code with `groupn admin bundle NAME --qr` from a connected computer and
scan it.

Once the first computer is connected with the LAN or Full profile, add more devices from it
with `groupn admin peer add` and unlock admin with your SSH key ([admin.md](admin.md)).

## 5. Check the hub

```sh
systemctl is-active wg-quick@wg0 groupn-hub groupn-server
sudo groupn-server check
sudo wg show wg0 latest-handshakes
sudo journalctl -u groupn-hub.service -n 30 --no-pager
```

All three units are active, `check` says the installed files equal the database's rendering,
and the first device shows a recent handshake.

## What `init` wrote

- `/var/lib/groupn/server.db`: the database, with every key. Back it up as in
  [runbook.md](runbook.md).
- `/etc/wireguard/wg0.conf` and `/etc/groupn/hub.json` (root-only), and
  `/etc/systemd/system/groupn-hub.service`. The companion rewrites them when the network
  changes; do not edit them.
- `/etc/groupn/engine`, which says the hub runs `groupn-hub`.
- The bundles, in the directory you named.

## Upgrading and removing

Install the newer package over the old one. The companion and the hub restart; devices
reconnect within about a second and their WireGuard sessions carry on.

Removing the package stops the companion and the hub and keeps `/etc/groupn`,
`/etc/wireguard`, `/var/lib/groupn` and the units, because they hold the network's keys. It
also leaves the tools it installed with it, but the package manager may count them as no longer
needed: `apt autoremove` and `dnf remove` can then take `wireguard-tools` away, and the hub's
`wg-quick@wg0` fails at its next start. Mark them as wanted before you remove the package:

```sh
sudo apt-mark manual wireguard-tools iproute2 iptables           # Debian, Ubuntu
sudo dnf mark install wireguard-tools iproute iptables-nft       # Fedora
```

To erase a hub completely, after removing the package:

```sh
sudo systemctl disable --now wg-quick@wg0.service
sudo rm -r /etc/groupn /etc/wireguard/wg0.conf /var/lib/groupn \
    /etc/systemd/system/groupn-hub.service
sudo systemctl daemon-reload
```

Keep a backup of the database first if the network may come back.
