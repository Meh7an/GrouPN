# Architecture

GrouPN connects a small group of devices through one hub. The hub runs Linux with WireGuard,
sing-box and the GrouPN companion. Computers run the GrouPN agent and app. Phones run the
sing-box app.

```
Computer
  app (per user) --gRPC--> agent (service)
    LAN traffic:       WireGuard (MTU 60000) -> wgframe client --+
    internet traffic:  TUN router ----------------------------+--> transport --> TCP 443
                                                                   (REALITY, or the CDN exit)
Hub
  TCP 443 -> sing-box -> wgframe server -> WireGuard (10.66.0.1/24)
                     \-> internet
  groupn-server (the companion) on 10.66.0.1, inside WireGuard only
```

## The pieces

| Piece | Runs on | Does |
| --- | --- | --- |
| App | Each computer, per user | Shows state and sends intents to the agent; never touches the network |
| Agent (`groupn-agent`) | Each computer, as a service | Owns WireGuard, the transport, the TUN router and the rules; supervises and health-checks them |
| `groupn` | Each computer | The command line, on the same API as the apps |
| Companion (`groupn-server`) | The hub | Keeps peers, keys, addresses, services and settings in SQLite; renders and applies the hub's WireGuard and sing-box configs |
| `wgframe` | The hub | Turns the framed TCP stream back into WireGuard UDP |
| sing-box | The hub and phones | REALITY server on the hub; the whole client on phones |

## The path a packet takes

WireGuard carries the private LAN, `10.66.0.0/24`. On a computer, WireGuard sends its UDP to
the agent's wgframe client on `127.0.0.1:51821`. wgframe puts each packet on one TCP stream,
prefixed with its length, and the agent's transport carries that stream to the hub inside a
VLESS connection over REALITY with Vision, on TCP 443. The TLS ClientHello has the same shape
as current Chrome's. On the hub, sing-box passes the stream to the wgframe server on
`127.0.0.1:7001`, which hands each packet to WireGuard on UDP 51820. The hub's firewall drops
the WireGuard and wgframe ports unless they come from the hub itself, so only TCP 443 is open
to the internet.

This keeps WireGuard's MTU at 60000 on computers, which is much faster than WireGuard over UDP
relayed through a proxy. Phones run WireGuard inside the sing-box app at MTU 9000.

When the hub has a CDN fallback set up, the transport can instead reach it as VLESS over a
WebSocket and TLS through Cloudflare, to an origin port that the hub opens to Cloudflare's
addresses only.

## Profiles

| Profile | LAN (`10.66.0.0/24` and published subnets) | Internet |
| --- | --- | --- |
| LAN | Through WireGuard | Direct |
| Internet | Not reachable | Through the hub |
| Full | Through WireGuard | Through the hub |

Internet traffic never goes through WireGuard. The agent's TUN router captures it and sends
each connection to the hub through the transport. DNS goes to a DNS-over-HTTPS resolver through
the same path and answers with IPv4 addresses only. Private address ranges always go direct. Switching profile or exit route reconfigures the agent in place.

In the Internet profile there is no WireGuard path to the companion, so peers, services and
admin mode show as unavailable rather than failing.

## Routing rules

Each device keeps two lists: *always via VPN* and *never via VPN*. An entry is a domain (with
its subdomains, or exactly that name), an IPv4 address, or an IPv4 range.

- While connected, *never* entries go direct.
- While GrouPN is off, the agent keeps a capture-only TUN. It takes only the *always* entries
  and sends them through the hub; everything else is untouched.
- In the LAN profile, *always* entries go through the hub and the rest of the internet stays
  direct.
- When the hub cannot be reached, *always* entries go direct until it is back. The status says
  so ("VPN down, rules bypassed").
- When entries overlap, the more specific one wins. The same entry in both lists is refused.
- With both lists empty, GrouPN behaves as if rules did not exist.

To match domains, the router answers DNS for *always* domains with addresses from a private
FakeIP range, and reads the name from the traffic itself: the TLS server name, the HTTP Host
header, or the QUIC handshake. Protocols that carry none of these need an address or range
entry.

## The agent

The agent is one Rust process (Tokio) running as a Windows service, a launchd daemon or a
systemd unit. It embeds the wgframe client, the transport and the router, and drives WireGuard
through the OS: WireGuardNT on Windows, the kernel module on Linux, and `wireguard-go` with
`utun` on macOS.

A state machine drives the connection and streams its state to the apps. A supervisor restarts
parts with backoff, detects crash loops, and keeps rotated logs. Its health checks cover the TUN
device, the frame port, the WireGuard handshake age, failed exit handshakes, and a stream that
sends but receives nothing, which it replaces. It reconnects after network changes and sleep.

The agent saves the imported profile, the selection, the rules and whether it was connected,
and connects again at start if it was:

| OS | State | Logs |
| --- | --- | --- |
| Windows | `C:\ProgramData\GrouPN\agent.json` | `C:\ProgramData\GrouPN\logs\` |
| macOS | `/Library/Application Support/GrouPN/state/` | `/Library/Logs/GrouPN/` |
| Linux | `/var/lib/groupn/agent.json` | The systemd journal |

## The app-to-agent API

The apps and `groupn` talk to the agent over gRPC on a local endpoint. The contract is
`proto/groupn/agent/v1/agent.proto`, generated at build time for Rust, C# and Swift.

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
announces this device's services, and relays address changes and signed admin actions. The
shared request and response types live in the `shared` crate.

Presence comes from WireGuard's handshake times on the hub. Each announced service gets a TCP
reachability check from the hub.

The companion owns the hub's state. It renders WireGuard's `wg0.conf` and sing-box's config from
its database and applies changes with `wg syncconf`, which keeps the other tunnels up. sing-box
reloads only when its own config changed, since a reload drops its live connections.

## Compatibility

The hub layout, the framing, the ports, the keys and the phone profiles are compatible with the
setup GrouPN grew out of, so a hub and phones from that setup work unchanged. The companion
takes such a hub over once with `groupn-server import`, and then owns its files.
