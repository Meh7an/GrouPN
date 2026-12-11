# Spike M0.4 (v0.2): adapters and pinned services

Whether the tunnel's outer socket can follow a chosen adapter and fail over without dropping
WireGuard's session, and whether a pinned service (an overlay address and port) stays reachable
through WireGuard while the profile excludes the overlay or GrouPN is off. Throwaway code; the
verdict and Mehran's decisions are in `plan/PROGRESS.md`.

## Layout

| Path | What |
|---|---|
| `src/adapters/` | every adapter with a stable id (GUID on Windows, else MAC, else name), its kind, link state, IPv4, default gateway and metric; whose tunnel it is (GrouPN's, Tailscale's); the choice (the first preferred usable adapter, else the lowest metric, a tie broken by id); a wake-up on each change: rtnetlink groups (Linux), the routing socket (macOS), the IP Helper notices (Windows) |
| `src/bind.rs` | an IPv4 socket kept on one adapter: `SO_BINDTOIFINDEX`, `IP_BOUND_IF`, `IP_UNICAST_IF` (network byte order, or host order to show the mistake); `bind`, the check that a connect left from it |
| `src/run.rs` | `run` (Linux, Windows): WireGuard from a lab bundle through the backend (its routes kept or stripped), the transport bound by `transport::Client::set_bind`, wgframe, failover on adapter events, dial failures and an optional exit probe; a datagram through WireGuard after each new stream (`--nudge yes`); the router with a control file's profile (internet or off) and pins |
| `src/pin.rs` | the router's plan as the agent makes it plus one entry per pinned address first; the backend platform with every direct socket bound to WireGuard, and a TUN that drops any other overlay address or port |
| `src/vpn.rs` | the transport as the router's exit and wgframe's upstream, copied from the agent |
| `lab/linux-failover.sh` | royalmac: one run on "GrouPN Linux"; the hub probes the device while royalmac pulls a cable, or (`ACTION=blackhole`) the device drops one adapter's 443 |
| `lab/linux-pinned.sh` | royalmac: the pinned service through Internet, off, Internet, then withdrawn |
| `lab/windows.ps1`, `lab/windows-run.sh` | the same on "Windows 11", driven through prlctl exec |

## Running

- Build: `cargo build -p adapter-spike`; for the ARM64 Linux VMs `cargo-zigbuild zigbuild -p
  adapter-spike --target aarch64-unknown-linux-musl` (aws-lc needs a C cross compiler); on
  Windows in the VM (`windows.ps1 copy`, `build`), with `wireguard.dll` and `wintun.dll` beside it.
- `adapter-spike adapters [--watch <s>] [--prefer a,b]`; `bind --adapter <id|name> --to <ip:port>
  [--order host]`.
- `sudo adapter-spike run --bundle <lab bundle> --control <file> [--routes strip|keep] [--nudge
  yes] [--probe-secs <s>] [--seconds <s>] [--stop-file <file>]`; the control file holds
  `profile internet|off`, `prefer <id|name>,...` and `pin <address> <port>` lines, read every
  500 ms.
- The lab hub is M0.1's (`spikes/upgrade-gap/lab/hub.sh`) with M0.2's server
  (`spikes/reality-server` `serve`, `GROUPN_FRAME=loopback`) in place of sing-box.

## Gotchas

- Every replaced wgframe stream leaves the hub's WireGuard sending to the old stream's UDP
  endpoint until the device sends a packet; send one through WireGuard right after the stream
  opens.
- A path that is up but carries nothing raises no adapter event, and wgframe's stall check waits
  for a WireGuard handshake (2 minutes): probe the exit.
- Linux `nc -s <address>` sets only the source: the route still picks the interface. Bind the
  device (`bind --adapter`).
- macOS scoped defaults (flag `I`, `link#` gateway) black-hole a bound connect instead of failing;
  only an adapter with a real gateway is usable.
- `nc -z` through the router reports "open" for any port the router admits: its own stack accepts
  the connection before dialing on. Hold a session end to end instead.
- `pgrep -f '<text>'` over SSH matches the remote shell's own command line; check the listening
  port instead.
