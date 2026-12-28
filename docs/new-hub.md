# Setting up a new hub

A hub is one Linux server that every device connects to. There are two ways to set one up from a
release:

- **[Over SSH, from your own computer](#over-ssh-from-your-own-computer):** `groupn hub setup` looks at
  the server, shows a plan, and applies it when you say yes. It also works on a server that already runs
  other things, such as websites behind nginx. Start here.
- **[By hand, on the server](#by-hand-on-the-server):** install the package and run
  `groupn-server init` yourself.

To take over a hub made by the earlier generator instead, see
[admin.md](admin.md#taking-over-a-hub).

## What you need

- A Linux server with systemd and WireGuard in its kernel, on x86_64 or arm64: Debian 13,
  Ubuntu 26.04, Fedora 44 or 45. Root access. Over SSH, Arch Linux and its relatives work too.
- A public IPv4 address, and one TCP port that is reachable from the internet: 443, unless something
  else on the server holds it. Only this one port needs to be open.
- Outgoing access to the site REALITY borrows (default `www.microsoft.com`, port 443). It must
  be a site that speaks TLS 1.3; the hub connects to it for every probe and every new device.
  From the server, `curl -sI --tlsv1.3 https://www.microsoft.com` should answer every time you
  run it; if it sometimes times out, choose another site with `--sni`.
- A device to be the first member, such as your laptop, and an SSH key (`ssh-ed25519`, or a
  hardware key) to administer the network with. The key stays on that device; only its public half
  (`~/.ssh/id_ed25519.pub`) is given to the hub.

**More than one hub.** Each hub needs a network of its own, or a device cannot be connected to both. Over
SSH a new hub gets one from `10.67.0.0/24` on by itself. By hand the default is `10.66.0.0/24`; give a
second hub another one with `--overlay`.

## Over SSH, from your own computer

Your computer needs GrouPN ([install.md](install.md)), `ssh` and `curl`. It does not have to be joined to
a hub, and its agent is not used. The server is named as `ssh` takes it: `user@host`, or an alias from
your SSH config, whose keys and settings apply. For anything else `ssh` needs, repeat `-o`, as in
`-o Port=2222`. This was tested from a Mac, with servers that run Ubuntu, Fedora and Arch Linux.

### Look first

```sh
groupn hub survey user@203.0.113.10
```

This only reads. It needs no root and changes nothing: a script goes over the SSH connection, and only a
temporary folder is made, and removed at the end. The report says what the server is, who holds ports
443 and 80 and the hub's own ports, which web servers, containers and other VPNs run, whether GrouPN is
there already, what the firewalls let in, whether you can use `sudo`, and whether the site REALITY
borrows answers from there. `--target SITE` tries another site, and `--json` prints everything.

### Set it up

```sh
groupn hub setup user@203.0.113.10 \
    --peer laptop-02:node:12 \
    --admin-key ~/.ssh/id_ed25519.pub --plan
```

`--plan` prints the plan and changes nothing. It ends with `nothing was changed`. On a fresh Ubuntu
server the plan reads like this, with a few `note:` lines about the server after it:

```text
plan for user@203.0.113.10 (release <version>):
  1. back up the hub's files, database, units and the firewall's files to /var/backups/groupn
  2. install groupn-server_<version>-1_amd64.deb with apt
  3. set up a new hub with groupn-server init: 203.0.113.10 on TCP 443, overlay 10.67.0.0/24, interface wg0, REALITY target www.microsoft.com, 1 peer(s), 1 admin key(s)
  4. wait for the hub, then record the setup in /etc/groupn/setup.json; any failure rolls back to the backup
  you: If the provider filters traffic before it reaches this server, allow inbound TCP 443 there
```

Run the same command without `--plan`. It shows the plan again and asks. After your yes:

1. The server downloads the release's files from GitHub with `curl` or `wget`. Your computer has checked
   the release's signature, and every file must match it before anything runs as root.
2. `sudo` runs once on the server and may ask for your password.
3. The steps run. If one fails, everything goes back to how it was.
4. The devices' bundles are saved on your computer, in a new folder `groupn-bundles-` with the server's
   name, which only you can read. `--bundles DIR` puts it elsewhere.
5. It waits while you do the steps marked `you:`, such as opening the port in the provider's console. It
   cannot do those for you.
6. Your computer connects to the hub as a device would, and the result is printed.

Then import the first bundle as in [step 4](#4-join-the-first-device) below, and delete the copies. The
server keeps one more copy, which only root can read, in the backup folder that the output names, under
`bundles/`.

| Option | Meaning |
| --- | --- |
| `--peer NAME:node\|app\|phone:HOST` | A device to create, as for `init` [below](#2-set-up-the-hub). Repeat for more. A new hub needs at least one. |
| `--admin-key FILE` | An SSH public key that may sign admin changes. Repeat for more. |
| `--address IPV4` | The hub's public address, when the name you give `ssh` does not lead to it. |
| `--target SITE` | The site REALITY borrows (default `www.microsoft.com`). |
| `--port PORT` | The port devices dial. Leaves nginx alone. |
| `--overlay NETWORK` | The hub's own network, a private `/24`. By default the first of `10.67.0.0/24` to `10.74.0.0/24` that the server does not use. |
| `--release X.Y.Z` | The release to install. By default the version of `groupn` on your computer. |
| `--bundles DIR` | Where the bundles' folder goes (default: here). |
| `--plan` | Prints the plan and changes nothing. |
| `--yes` | Applies the plan without asking, and does not wait for your own steps. |

### When something else runs there

- **nginx holds 443.** The sites and the hub share the port. nginx's `stream` module looks at the site
  name of each connection and passes the hub's on; every other name goes to your sites as before, with
  the visitor's address kept. The plan lists what changes in nginx's files. They are backed up, checked with
  `nginx -t` and reloaded once.
  - **From then on the hub depends on nginx.** If nginx stops, devices lose the hub.
  - A site you add later must listen the way the others do now:
    `listen 127.0.0.1:4443 ssl proxy_protocol;`, with the port the plan names, and never `listen 443`.
  - Without the module the setup stops and names the package to install. It also stops when nginx already
    has a `stream` block, sets the visitor's address itself, or listens on 443 in a way it does not know.
    `--port 8443` leaves nginx alone and puts the hub on that port.
- **Another program holds 443.** It keeps it. The hub takes the first free port of 8443, 2053, 2083,
  2087, 2096 and 9443, and the bundles carry it.
- **Another WireGuard is `wg0`.** It stays. The hub's interface is then `groupn0`; commands on this page
  and in [runbook.md](runbook.md) that say `wg0` mean that one.
- **A firewall runs on the server** (ufw, firewalld, or saved iptables rules that block the rest). The
  plan opens the hub's one port in it.

Devices need GrouPN 0.2.7 or later for a hub with its own network or port.

### Afterwards

The same command upgrades the hub later, and `--rollback` puts back what was there before:
[runbook.md](runbook.md#upgrading-the-hub). To take a new hub away again, roll back its first setup.

## By hand, on the server

The steps below need TCP 443 to be free, unless you give another port.

### 1. Install the package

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

### 2. Set up the hub

`groupn-server init` makes the keys and the database, writes the configuration and units, and
starts the hub. Name at least one device to join first: a computer (`node`), a phone with the
sing-box app (`app`) or a phone with GrouPN (`phone`; hubs before 0.3.6 call it `android`), with
the host number it gets on the overlay (2 to 254; the hub is 1).

```sh
sudo groupn-server init --address 203.0.113.10 \
    --peer laptop-02:node:12 \
    --admin-key id_ed25519.pub \
    --bundles /root/groupn-bundles --plan
```

Copy the public half of your SSH key to the server first; here it is `id_ed25519.pub`. `--plan`
checks the options and the state of the hub, prints the numbered steps and changes nothing. Run the
same command without `--plan` when it reads right. The other options:

| Option | Meaning |
| --- | --- |
| `--address IPV4` | The hub's public address; devices dial it. Required. |
| `--peer NAME:node\|app\|phone:HOST` | A device to create now, with its keys and bundle. Repeat for more. At least one is required, so a device can join. |
| `--admin-key FILE` | An SSH public key for the admin list. Repeat for more. Add one later with `groupn-server admin-key add FILE`. |
| `--bundles DIR` | Where the devices' bundles go (root-only; default `./groupn-bundles`). |
| `--sni DOMAIN` | The site REALITY borrows (default `www.microsoft.com`). |
| `--overlay NETWORK` | The hub's own network, a private `/24` (default `10.66.0.0/24`). Two hubs that one device joins need different ones. |
| `--interface NAME` | The hub's WireGuard interface (default `wg0`). |
| `--port PORT` | The TCP port devices dial (default 443). |
| `--listen ADDRESS:PORT` | Where the hub listens when something in front of it, such as nginx's `stream` module, holds the public port: a loopback address such as `127.0.0.1:8443`. |
| `--node-mtu`, `--app-mtu` | The WireGuard MTUs (60000 and 9000). A GrouPN Android phone's route stays at 4064 or less. |
| `--no-start` | Write everything and start nothing. |

`init` refuses to run on a hub that already has a database with keys, `/etc/wireguard/wg0.conf`,
`/etc/groupn/hub.json`, an engine marker or the bundle directory, and lists every one it found.
It changes no firewall.

If a step fails, the error names the step, what exists now and what to remove before running
`init` again. Nothing is rolled back for you: a new hub has nothing to protect.

### 3. Open TCP 443

If the server has a firewall, open the port. `init` warns when it sees firewalld or ufw:

```sh
sudo firewall-cmd --permanent --add-port=443/tcp && sudo firewall-cmd --reload   # Fedora
sudo ufw allow 443/tcp                                                           # Ubuntu
```

Check that nothing else holds the port: `sudo ss -ltnp 'sport = :443'` should show
`groupn-hub`.

### 4. Join the first device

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

### 5. Check the hub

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
