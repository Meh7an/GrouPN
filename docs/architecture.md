# Architecture

GrouPN connects a small group of devices through a hub. The hub runs Linux with WireGuard,
GrouPN's own server (`groupn-hub`) and the GrouPN companion. Computers run the GrouPN agent and
app. Android phones run the GrouPN app, with the same core; iPhones run the sing-box app. A device
can join several hubs, each a network of its own ([below](#several-hubs)).

```
Computer
  app (per user) --gRPC--> agent (service)
    LAN traffic:       WireGuard (MTU 60000) -> wgframe client --+
    internet traffic:  TUN router ----------------------------+--> transport --> TCP 443
                                                                   (REALITY, or the CDN exit)
Hub
  TCP 443 -> groupn-hub -> wgframe (in-process) -> WireGuard (10.66.0.1/24)
                       \-> internet
  groupn-server (the companion) on 10.66.0.1, inside WireGuard only
```

## The pieces

| Piece | Runs on | Does |
| --- | --- | --- |
| App | Each computer, per user | Shows state and sends intents to the agent; never touches the network |
| Agent (`groupn-agent`) | Each computer, as a service | Owns WireGuard, the transport, the TUN router, the rules and the updates; supervises and health-checks them |
| Keeper (`groupn-keeper`) | Windows computers, as a service | Holds the WireGuard and Wintun adapters, so an upgrade of the agent keeps them |
| `groupn` | Each computer | The command line, on the same API as the apps |
| `groupn-hub` | The hub | REALITY, VLESS and Vision on TCP 443, the CDN origin, and the hub end of wgframe |
| Companion (`groupn-server`) | The hub | Keeps peers, keys, addresses, services and settings in SQLite; renders and applies the hub's WireGuard and server configs; sets up a new hub |
| GrouPN for Android | Android phones | The agent's core (`mobile-core`, with a userspace WireGuard) in Android's VPN, and a Compose app |
| sing-box | iPhones | The whole client on iPhones (and the hub's server on hubs that have not switched yet) |

## The path a packet takes

WireGuard carries the private LAN, `10.66.0.0/24` on this page; each hub has a network of its own
([new-hub.md](new-hub.md#what-you-need)). On a computer, WireGuard sends its UDP to
the agent's wgframe client on `127.0.0.1:51821`. wgframe puts each packet on one TCP stream,
prefixed with its length, and the agent's transport carries that stream to the hub inside a
VLESS connection over REALITY with Vision, on TCP 443. The TLS ClientHello has the same shape
as current Chrome's. On the hub, `groupn-hub` checks the client, takes the stream, and hands
each packet to WireGuard on UDP 51820 from inside its own process. A connection that is not a
known client is relayed to the real site the hub poses as, unchanged, so a probe sees that site.
The hub's firewall drops the WireGuard port unless traffic comes from the hub itself, so only
TCP 443 is open to the internet.

This keeps WireGuard's MTU at 60000 on computers, which is much faster than WireGuard over UDP
relayed through a proxy. Phones run WireGuard inside the sing-box app at MTU 9000, and send its
UDP to the hub as XUDP over the same REALITY connection; the wire is the one sing-box's own
server speaks, so phones and older agents need no change. The Android app speaks wgframe as
computers do, at MTU 4064, the most its userspace WireGuard takes; the hub caps its routes
toward those phones to match.

When the hub has a CDN fallback set up, the transport can instead reach it as VLESS over a
WebSocket and TLS through Cloudflare, to an origin port that the hub opens to Cloudflare's
addresses only.

`groupn-hub` keeps the site it poses as healthy in mind: it tries every address the site's name
resolves to, and while the site cannot be reached it answers known clients from a recent
handshake it saw, so a site outage does not cut the network off.

## Several hubs

A device holds up to 8 hubs, each known by its WireGuard key. Each connected hub has a WireGuard
link, a wgframe stream and an exit of its own, so one that fails leaves the others alone. On a
computer each link is an interface, and its wgframe client listens on a loopback port from 51821
to 51828; an Android phone has one interface, which all its hubs share. The selected hub sets the
profile and the exit route; each other connected hub carries its own overlay network, its
published subnets and the rules that name it. Two hubs on the same range cannot be connected at
once. The hubs know nothing of each other.

The agent asks each connected hub for its peers and makes one list of devices from the answers. A
hub gives a device a WireGuard key, an address and a name of its own, so the device proves to each
hub, with a key it makes itself, which device it is ([security.md](security.md#between-a-device-and-the-hub)).
Peers whose proofs name the same device are one entry with several addresses. Peers without a proof
stay apart, also when they share a name: devices on an older version, phones with the sing-box app,
and everyone on a hub older than this. A hub that stops answering keeps its last list, without
saying who is online. Its lists are kept in memory only.

## Profiles

| Profile | LAN (`10.66.0.0/24` and published subnets) | Internet |
| --- | --- | --- |
| LAN | Through WireGuard | Direct |
| Internet | Not reachable | Through the hub |
| Full | Through WireGuard | Through the hub |

Internet traffic never goes through WireGuard. The agent's TUN router captures it and sends
each connection to the hub through the transport. DNS goes to a DNS-over-HTTPS resolver through
the same path and answers with IPv4 addresses only. Private address ranges always go direct.
Switching profile or exit route reconfigures the agent in place.

**Peers' names** are answered on the device. The agent makes them from what each hub's companion last
listed, which it saves, under the private zone `groupn.internal`; the router answers every query for
that zone, and for a known peer's bare name, before any rule and any resolver. A peer has its own name
and those an admin gave it by hand, which the companion keeps apart and lists with the peers. How the
OS is made to ask differs:

- **Windows:** a name resolution (NRPT) rule for the zone, and the zone first in Windows' DNS suffix
  search list, before the suffixes of the adapters or the user's own list. That is a setting for all of
  Windows; the agent keeps what was there in `search-list` beside its other state, and puts it back when
  names stop. A suffix on the TUN's adapter alone does not do: it counts only with a DNS server there,
  and Windows then asks the physical network as well.
- **Linux:** a hook that systemd-resolved (259 or later) asks before any DNS server, on
  `/run/systemd/resolve.hook/tech.mehran.groupn`, which only resolved's group may open. It needs no TUN.
  Fedora's SELinux policy keeps resolved from an ordinary service's socket, so the agent gives this one
  the label of a user's program, which the policy allows; the policy itself is not changed. At its start
  the agent checks that resolved comes to the hook. Where it does not, or with an older resolved, a
  routing domain on the TUN's link takes the zone, so only full names work. A search domain there would
  not do: resolved asks every link at once and takes the first answer.
- **macOS:** a DNS entry of its own in the dynamic store whose match domain is also searched, after
  the search domains of the network the Mac is on.
- **Android:** the zone as the VPN's search domain.

Except on Linux with the hook, the LAN profile therefore opens the router's TUN for DNS alone, with no
routes into it. When that fails, the agent connects without names. On Android a VPN cannot take only
some names, so in LAN too every lookup passes through the router, which sends the others to the
network's own resolvers.

In the Internet profile there is no WireGuard path to the companion, so peers, services and
admin mode show as unavailable rather than failing.

## Routing

Users' view of routing is in [routing.md](routing.md). Underneath, one ordered list decides each
connection: pinned services, then application rules, then domain and address rules (the more
specific first), then port rules (the narrower first), then the profile. Adapter rules then decide
where it leaves.

- **Pinned services.** A service at the Internet or Full level is a pinned `/32` and port. While
  the profile would not reach it (Internet, or off), the agent keeps WireGuard up without its
  routes, with only the device's own overlay address, and carries just those addresses and
  ports through the router's TUN to it; anything else to that address is refused. With Full
  pins while off, WireGuard, the exit stream and the TUN stay up ("off, N services kept").
- **Domain and address rules.** While connected, *never* entries go direct. While GrouPN is off,
  the agent keeps a capture-only TUN that takes only the *always* entries and sends them through
  the hub. In the LAN profile, *always* entries go through the hub and the rest of the internet
  stays direct. When the hub cannot be reached, *always* entries go direct until it is back.
  With both lists empty, GrouPN behaves as if rules did not exist.
- **Matching domains.** The router answers DNS for the domains on the lists with addresses from
  a private FakeIP range, and reads the name from the traffic itself: the TLS server name, the
  HTTP Host header, or the QUIC handshake. Protocols that carry none of these need an address or
  range entry.
- **Rules for a hub profile.** An *always* rule may name one of the hubs the device has joined, by
  its WireGuard key. The agent then keeps that hub's exit up beside the selected one, without its
  WireGuard link when the user has it disconnected, and the router sends the rule's flows to that
  exit. While the exit is down the evaluator leaves the rule out, so the flow goes to the next
  entry that matches; an *always* entry that names no hub goes direct instead. The rules are saved
  in a field of their own that 0.2.x keeps and ignores, so a rollback loses none.
- **Port rules.** An *always* port entry makes the TUN take all traffic whatever the profile, as
  no route can select a port; what no entry claims goes straight back out.
- **Application rules.** On Linux the agent keeps one cgroup per list (`groupn-always`,
  `groupn-never`), and one per hub that an application rule names, and marks their packets with
  nftables (`socket cgroupv2`), with `ip` rules that send each mark its own way; an *always* group's table ends in a blackhole, so it fails
  closed. `groupn run` and the app's menu entries start programs in a group. On Windows and
  macOS, while an *always* application rule exists, the TUN takes all traffic and the router
  asks the OS which process owns each new connection (IP Helper's tables on Windows, the process
  descriptors through libproc on macOS), retrying for up to 250 ms; what no rule claims goes
  straight back out. This is best-effort, and labelled so.
- **Adapters.** The agent keeps a table of the device's adapters with stable IDs (the GUID on
  Windows, else the MAC address, else the name; Wi-Fi by its name), watches them (netlink, IP Helper notices,
  SystemConfiguration and a route socket), and binds the tunnel's outer connection, the dial to
  the hub and the router's direct connections to the adapter chosen (`SO_BINDTOIFINDEX`,
  `IP_UNICAST_IF`, `IP_BOUND_IF`). A link event moves them at once; while another adapter could
  take over, a probe through the exit every 5 seconds catches a path that is up but dead (with
  one adapter there is nowhere to move, so nothing is probed); an adapter that returns takes
  over again after 10 seconds and a probe of its own. GrouPN's own tunnels and other VPN or virtual
  adapters are never chosen automatically.
- **Adapters for one application.** An application's exception lists adapters that come before the
  device-wide one, for its connections to public addresses only. The agent tells the router which of
  them can be used now, and the router makes that application's direct connections, and its
  connections to a hub (each is a connection of its own; only the overlay shares one stream), on
  sockets bound to them. No probe is sent: a connection that fails through one adapter and then
  works through the next has the first passed over for that application, apart for direct traffic and
  for each hub. To see the application's flows in every profile, the TUN takes all traffic on
  Windows and macOS, as for an *always* application rule. On Linux the application has a cgroup and a
  mark of its own, whose table leads into the TUN and has no blackhole.

## The agent

The agent is one Rust process (Tokio) running as a Windows service, a launchd daemon or a
systemd unit. It embeds the wgframe client, the transport and the router, and drives WireGuard
through the OS: WireGuardNT on Windows, the kernel module on Linux, and `wireguard-go` with
`utun` on macOS.

A state machine drives the connection and streams its state to the apps. A supervisor restarts
parts with backoff, detects crash loops, and keeps rotated logs. Its health checks cover the TUN
device, the frame port, the WireGuard handshake age, failed exit handshakes, and a stream that
sends but receives nothing, which it replaces. It reconnects after network changes and sleep.

The agent saves the imported profile, the selection, the rules, the adapter rules, the adapters
applications prefer, this device's service levels and its own services, the peers and services last read from the hub, and whether
it was connected, and connects again at start if it was. It keeps fields of that file that a
newer version wrote and it does not know.

| OS | State | Logs |
| --- | --- | --- |
| Windows | `C:\ProgramData\GrouPN\agent.json` | `C:\ProgramData\GrouPN\logs\` |
| macOS | `/Library/Application Support/GrouPN/state/` | `/Library/Logs/GrouPN/` |
| Linux | `/var/lib/groupn/agent.json` | The systemd journal |

## Upgrades

An upgrade restarts the agent without taking the tunnel down ([updates.md](updates.md)). The
installer writes a hand-over marker in the agent's run folder just before the restart; the old
agent then stops without removing the tunnel, and the new one takes it over:

- **Linux:** systemd keeps the kernel WireGuard link and the router's TUN in the unit's file
  descriptor store across the restart.
- **macOS:** `wireguard-go` keeps running and its utun with it; the new agent takes it over
  through its control socket.
- **Windows:** the keeper service made the adapters and holds them; the agent asks it to keep
  them over a pipe only SYSTEM may open, and the new agent opens them by name. The MSI replaces
  the old product after copying the files, moves the running agent's file aside and restarts it
  at once.

The package scripts keep the old agent and wait for the new one to mark itself ready (and, for an
automatic update of a connected device, to reach the hub): up to 60 seconds while its `progress`
file shows a finished step at least every 20 seconds. Otherwise, or as soon as it exits, they put
the old one back. Automatic updates read the latest release's `SHA256SUMS` and its minisign
signature, check them against the key built into the agent, and run the same installers.

## The app-to-agent API

The apps and `groupn` talk to the agent over gRPC on a local endpoint. The contract is
`proto/groupn/agent/v1/agent.proto`, generated at build time for Rust and C#, and checked in
for Swift.

| OS | Endpoint | Who may call |
| --- | --- | --- |
| Windows | `\\.\pipe\ProtectedPrefix\Administrators\GrouPN\agent` | SYSTEM, Administrators, interactive users |
| macOS | `/var/run/groupn/agent.sock` | root and the `_groupn` group |
| Linux | `/run/groupn/agent.sock` | root and the `groupn` group |

Only an elevated process can create a pipe under `ProtectedPrefix\Administrators`, so no user
program can take the name first. On macOS and Linux, the socket's mode and the agent's own
check of the caller's credentials both apply.

## The agent and the hub

The companion listens on `10.66.0.1:8066`, inside WireGuard only. A caller is the peer whose own
overlay address matches the connection's source; subnets a node publishes never count as
identity. The agent polls it with backoff for peers, presence, services and exit routes,
announces this device's services, and relays address changes and signed admin actions. It does
so only in the LAN and Full profiles; in Internet and while off it answers from the list saved at
the last sync. The shared request and response types live in the `shared` crate.

Presence comes from WireGuard's handshake times on the hub. Each announced service gets a TCP
reachability check from the hub.

The companion owns the hub's state. It renders WireGuard's `wg0.conf`, `groupn-hub`'s
`/etc/groupn/hub.json` and its unit from its database, and applies changes with `wg syncconf`,
which keeps the other tunnels up. It reloads `groupn-hub` with `SIGHUP` only when its config or
the CDN certificate changed; a reload keeps live connections and closes only those of removed
peers.

### Setting up a hub over SSH

`groupn hub setup` runs on the admin's computer and uses the system's `ssh`; it needs no agent
([new-hub.md](new-hub.md#over-ssh-from-your-own-computer)).

1. **Survey.** A POSIX `sh` script goes to the server on standard input, so nothing is installed. It
   prints records, which the computer turns into a report. It uses no root and changes nothing.
2. **Plan.** The computer makes the plan from the report alone, or refuses with the reason. It fetches the
   release's `SHA256SUMS` and checks the signature with the release key built into `groupn`.
3. **Apply.** The server downloads the files into a private folder and checks them against those sums as
   the SSH user. Then one `sudo` runs the new `groupn-server setup` with the plan. It backs up first, and
   any failure restores the backup. Files that a run added are moved into the backup's folder, not deleted.
4. **Check.** The computer dials the hub over REALITY as one of its devices would.

Where nginx holds port 443, its `stream` module reads the site name of each connection. The name REALITY
borrows goes to the hub on a loopback port, every other name to the sites on another, with the PROXY
protocol carrying the visitor's address.

### Devices on one LAN

Two devices on the same LAN can send each other their traffic directly, on Linux, macOS, Windows and
Android. Each device has one switch for this, for all its hubs, which the agent keeps in its state;
the apps call it the local network. A new device starts with it on. In a state file from before the
switch it is absent, which counts as on, and on Linux as off, since the owner's firewall rules may
name `groupn`. While it is off, the agent announces nothing, and all traffic between devices goes through the hub. Turning
it off withdraws what was announced and moves every direct peer back to its hub at once.

While it is on, an agent tells each connected hub's companion, every 20 seconds and whenever its
network changes, the private IPv4 addresses of its wired and Wi-Fi adapters (four at most) and the
UDP port of its direct link for that hub: 51830 for the first hub, up to 51837. No other port is
accepted, on the hub or by a peer. The companion keeps this in memory for three minutes and answers
with the peers whose subnets match, with their keys and what the hub lets the pair send each other.
A shared subnet is only a hint, since many homes use the same range; the WireGuard handshake with
the peer's key is the proof.

The answer also says when the hub's own switch is off. A hub older than this feature has no such
call; it is asked again every 60 seconds. The agent's status has, for each hub, which of these holds,
why this device cannot open its direct link if that failed, and which peers are direct now.

The hub's answer is a lease. A peer that is revoked, or that the hub no longer names, is dropped at
the next round. While the hub cannot be reached, its last answer holds for 10 minutes, time asleep
included, and a restarted agent has none until the hub answers.

For each hub that names peers, the agent on Linux and macOS opens a second WireGuard link beside the
hub's, with the same key and overlay address and an MTU of 1420. On Linux it is a kernel link,
`groupn-d0` for the first hub; on macOS a utun whose WireGuard (GotaTun) runs inside the agent. Each
named peer is on it with its own overlay address and nothing else, so published subnets and exits
stay on the hub. What moves a peer's traffic is one `/32` route to that link; without it, the hub's
routes carry the traffic as before.

On Windows the named peers join the hub's own adapter, which then listens on the direct port as
well. What moves a peer's traffic is its `/32` in WireGuard's allowed addresses, from the hub's peer
to the LAN peer and back. WireGuard takes a packet only from the peer that holds its source address,
so when the two devices switch a moment apart, what one of them sends meanwhile is lost and TCP
sends it again. While any peer of a hub is direct, that adapter's MTU is 1420 instead of 60000, also
for the other traffic through the hub.

On Android a second GotaTun runs beside the hub's on the VPN's one interface, on a socket that
Android keeps out of the VPN. The app reads every packet itself, so it hands those for a direct
peer's address to that link and the rest to the hub's. The interface keeps the hub path's MTU, so a
packet over 1420 bytes for a direct peer is answered with ICMP "fragmentation needed", and the
sender makes it smaller. A phone is direct only while it is in use: a minute after its screen goes
off it tells the hubs that it has no LAN address and uses the hub path until the screen is on. It
does the same from Android 17 on while the app lacks the permission for the local network, without
which Android drops the packets and reports no error.

- **Going direct.** The agent sends each peer a one-byte datagram every 2 seconds, through the
  direct link whichever way the traffic goes, and reads WireGuard's counters every second. Two
  growths of a peer's received bytes and a finished handshake move it to the direct link.
- **Going back.** Six seconds without a received byte move it back to the hub. So do a changed
  network and a wake from sleep, at once, and so does a hub that stops naming the peer. The peer is
  then tried again.
- **Giving up.** A peer that does not answer is tried for 10 seconds at each address, then left
  alone for 30 seconds, then 1, 2 and at most 5 minutes. One that was direct is tried for 2 more
  minutes first. Anything received from it ends the pause.
- **An address inside a subnet that a hub routes to this device is not tried**, since the packets
  could take the way through that hub.

The direct links are not handed over when the agent restarts for an update. The other device
notices within 6 to 8 seconds and uses the hub. An open TCP connection goes on at its next retry,
which can take it to about 13 seconds. One case is not noticed that fast: when only one of the two
hears the other, that one stays direct until WireGuard's session runs out, a few minutes.

## Compatibility

The hub layout, the framing, the ports, the keys and the phone profiles are compatible with the
setup GrouPN grew out of, so phones from that setup work unchanged. The companion takes such a
hub over once with `groupn-server import`, and then owns its files. Such a hub keeps sing-box
until it is switched to `groupn-hub` with `groupn-server switch --to hub`, and can switch back
with `--to sing-box` while sing-box is still installed ([admin.md](admin.md)). A new hub is set
up with `groupn-hub` from the start ([new-hub.md](new-hub.md)).
