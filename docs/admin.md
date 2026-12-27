# Admin mode and the hub

## Admin mode

Admin mode changes the network for everyone: peers, their bundles and services, and the hub's
settings. Every change needs a fresh signature from an SSH key on the hub's admin list, and the
hub writes every change to an audit log.

### Admin keys

An admin key is an `ssh-ed25519` key or a hardware-backed `sk-ssh-ed25519@openssh.com` key. Keys
are added on the hub only, as root:

```sh
sudo groupn-server admin-key add ~/.ssh/id_ed25519.pub
sudo groupn-server admin-key list
sudo groupn-server admin-key remove SHA256:...
```

### Unlocking

In the app, open **Admin** and choose **Unlock admin**. The app asks your SSH agent to sign a
single-use challenge from the hub, bound to that action and to this device:

- Windows: the OpenSSH Authentication Agent service.
- macOS and Linux: the agent in `SSH_AUTH_SOCK`, or the socket given with
  `--ssh-agent-socket PATH`.

Unlocking proves the key and changes nothing. Each change after that asks the key to sign again.
Admin locks after 15 minutes, and when the profile leaves LAN or Full.

### What an admin can do

| Action | In the app | On the command line |
| --- | --- | --- |
| Add a peer, a computer (node) or a phone (app), with new keys | Admin > Peers | `groupn admin peer add NAME --kind node\|app [--app sing-box\|groupn] [--host N] [--subnet CIDR]...` |
| Revoke a peer for good | Admin > Peers | `groupn admin peer revoke NAME` |
| Move a peer to another address | Admin > Peers | `groupn admin peer readdress NAME N` |
| Switch a phone between the sing-box app and GrouPN, keeping its keys and address | Command line only | `groupn admin peer app NAME groupn\|sing-box` |
| Export a peer's bundle: a node's or a GrouPN phone's `.groupn` file, or a sing-box phone's profiles | Admin > Bundles | `groupn admin bundle NAME [--out DIR]` |
| Show a GrouPN phone's bundle as a code for its app to scan, saving nothing | Admin > Bundles, Show Code | `groupn admin bundle NAME --qr` |
| Replace the services a peer announces | Admin > Services | `groupn admin services NAME tcp/22=SSH@internet ...` (no `@` is the LAN level) |
| Change the names a peer has besides its own | Admin > Peers, **Names…** in the peer's menu (Windows, macOS and Linux) | `groupn admin names NAME bank files ...`, the whole list (none removes them all) |
| Change the site REALITY presents | Admin > Server settings | `groupn admin sni DOMAIN` |
| Set up, change or remove the CDN fallback | Admin > Server settings | `groupn admin cdn set DOMAIN --port P [--edge HOST]`, `groupn admin cdn off` |
| Read the audit log | Admin > Audit log | `groupn admin unlock`, then `groupn admin audit [--limit N]` |

With several hubs, all of this is about the selected one, and it must accept your key. The app names it
in the title, as in "Admin for home". To change another hub, select it first (`groupn profiles select HUB`).

Peer names are one lowercase DNS label, such as `laptop-02`. Addresses are host numbers 2 to 254
in the hub's network, such as `10.66.0.0/24`. Only computers may publish subnets, and a subnet may not overlap the overlay.
A revoked peer's keys cannot be restored; it needs a new bundle.

A peer can have up to 8 more names, set by hand, and is
[reached by them](usage.md#reaching-a-peer-by-its-name) as by its own. A name belongs to one peer of
the hub: one that a peer has, as its own or set by hand, is refused for any other, also for a new
peer. Revoking a peer frees its names. `localhost`, `wpad` and `isatap` are refused, since programs
look them up by themselves. The hub needs a `groupn-server` newer than 0.3.4; the app and `groupn` say so
when it is older. The other devices learn a change within a minute or so. Read
[Going back](runbook.md#going-back) before you put such a hub back to an older version.

In the app, **Names…** lists the names a peer has besides its own. Add and remove as many as you
like, then choose **Save names**: the key signs once for all of them. When another peer got one of the
names meanwhile, nothing is saved; remove that name in the list and save the others.

The audit log keeps every change, those of names too. GrouPN up to 0.3.4 cannot read these, so the
hub leaves them out of the log it shows such a device.

Changing the REALITY site or the CDN fallback changes every device's profile, so every device
needs a new bundle afterwards. The CDN origin port is one Cloudflare proxies: 2053, 2083, 2087,
2096 or 8443.

On the command line, `--key FILE` names the admin key: a `.pub` file signs through ssh-agent, a
private key file signs directly. `GROUPN_ADMIN_KEY` sets a default. `groupn` shows each change
and asks before signing; `--yes` skips the question.

## Running the hub

The hub is a Linux server with WireGuard (`wg-quick@wg0`), GrouPN's server `groupn-hub`, and
the companion, `groupn-server`, as systemd units. A hub taken over from the earlier generator
runs sing-box and wgframe instead of `groupn-hub` until it is switched (below). Only TCP 443 is
open to the internet, plus the CDN origin port to Cloudflare's addresses when the CDN fallback
is on.

This page writes the defaults: `wg0`, `10.66.0.1` and port 443. A hub set up over SSH has a network of
its own, `10.67.0.0/24` or a later one, and its interface may be `groupn0` and its port another one
([new-hub.md](new-hub.md#when-something-else-runs-there)).

### The companion

The server package installs it with its unit, and `groupn hub setup` or `groupn-server init` sets it up on
a new hub ([new-hub.md](new-hub.md)). On a hub taken over by hand, install the binary as
`/usr/local/bin/groupn-server` and the unit from
[server/dist/groupn-server.service](../server/dist/groupn-server.service), then:

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now groupn-server.service
```

It listens on `10.66.0.1:8066`, which exists only once WireGuard is up, and keeps its database
in `/var/lib/groupn/server.db`, readable by root alone. It runs as root with only the rights it
needs: writing `/etc/wireguard` and `/etc/groupn`, changing WireGuard and routes, and reloading
the hub's server.

The companion owns these files and rewrites them when the network changes:

- `/etc/wireguard/wg0.conf`
- with `groupn-hub`: `/etc/groupn/hub.json` and `/etc/systemd/system/groupn-hub.service`;
  `groupn-hub` reloads on `SIGHUP`, keeping live connections
- with sing-box: `/etc/groupn/sing-box.json` and the sing-box and wgframe units in
  `/etc/systemd/system/`
- with the CDN fallback on: `/etc/groupn/cdn.crt`, `cdn.key` and `cdn-firewall.sh`

The CDN fallback also needs a firewall unit, which the companion cannot install itself. After
turning the CDN fallback on:

```sh
sudo groupn-server install-cdn-unit
sudo systemctl daemon-reload
sudo systemctl enable --now cdn-firewall.service
```

### Devices on one LAN

Two devices on the same LAN talk directly instead of through the hub while both have **Use the local
network between devices** on, in the app's settings or with `groupn lan-direct on`. It is on by
default, except on a Linux device that updated from 0.3.1 or older, where it stays off until its user
turns it on, because of the firewall rules named below. The hub needs 0.3.2 or later, and names such
devices to each other by default. To keep all traffic between devices on the hub, turn that off:

```sh
sudo groupn-server lan-direct off
```

`lan-direct on` turns it back on. The running companion follows without a restart, and devices
follow within about 20 seconds, or within 10 minutes while they cannot reach the hub. The app's
settings and `groupn status` on a device then say that the hub has it turned off. A hub that does not
forward between its devices names nobody either way.

On the devices themselves, while this is on:

- The two devices talk over UDP ports 51830 (the first hub) to 51837. A firewall that keeps track of
  connections needs no rule for this, because both sides send first.
- A Linux device needs `nft` (the nftables package). Without it, its traffic stays on the hub.
- **Your own firewall rules that name GrouPN's interface do not cover the direct link**, which is an
  interface of its own: `groupn-d0` beside `groupn` on Linux, a second utun on a Mac. A rule that
  denies something on `groupn` does not deny it there, and one that allows a service does not allow
  it there. Write the rule for both (`groupn*` in nftables), or by the overlay's addresses. On
  Windows both paths use the one `GrouPN` adapter, so a rule covers both.
- A Windows device keeps its traffic on the hub while it publishes subnets, or while forwarding or
  "weak host receive" is on for the `GrouPN` adapter.
- An Android phone goes direct on Wi-Fi or Ethernet, never on mobile data, and only until a minute
  after its screen goes off, to save battery. From Android 17 on it also needs Android's permission
  for the local network; without it the phone does not announce itself, and its settings say so.

### Taking over a hub

A new hub is set up as [new-hub.md](new-hub.md) shows. The companion also takes over a hub made by the earlier generator
that already runs the sing-box layout, once, into an empty database:

```sh
sudo groupn-server import --state state.json --input input.json
```

`--state` is the earlier generator's state file, with the hub's and every device's keys;
`--input` is its settings and device list. Nothing is kept unless the companion's rendering of
every hub file equals the installed one. After that, check the hub at any time:

```sh
sudo groupn-server check
```

It compares the installed files with the database's rendering, prints the names of any that
differ, and exits with 1 when one does.

### Switching from sing-box to groupn-hub

A hub that runs sing-box and `wgframe` can run GrouPN's own server instead. The companion keeps
the engine in `/etc/groupn/engine` (`sing-box` when the file is absent, `hub` after a switch),
and `check` and every change follow it. Install `groupn-hub` (the package, or the tarball into
`/usr/local/bin`), take a backup ([runbook.md](runbook.md)), stop the companion, then:

```sh
sudo groupn-server switch --to hub --plan
sudo groupn-server switch --to hub
```

The switch checks the hub's configuration before it stops anything, starts the hub on TCP 443
(devices redial within about a second), and stops and disables sing-box and `wgframe`, leaving
their files. If a step fails before it finishes, it puts sing-box back and says what state the
hub is in. `sudo groupn-server switch --to sing-box` goes back at any time; it renders
sing-box's files from the database first.

Backups, upgrades and recovery are in [runbook.md](runbook.md).
