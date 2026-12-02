# M0.7: routing rules in the agent's Rust router

Question: do *always via VPN* and *never via VPN* rules for domains and IPs work in a router
inside the agent, on the agent's own TUN, in every state, including while the app is off
(decision 9)?

## Setup

- Machine: royalmac, macOS 27 (Darwin 27.0.0) arm64, Rust 1.100.0. Physical path en11 via
  10.153.2.1; en0 and Tailscale (utun7, 100.100.100.100 resolver) up beside it, untouched.
- `routing-spike` (this folder): tun-rs 2.8.18 (utun, `associate_route(false)`), smoltcp 0.14.0
  (M0.10's stack with any-ip, plus UDP parsed by hand), simple-dns 0.13.1, hand-written
  sniffers for TLS SNI, HTTP Host and QUIC v1/v2 Initials (RFC 9001 and 9369 test vectors).
  - TUN 198.19.0.0/30: OS .1, stack and DNS .2. FakeIP 198.18.0.0/16, TTL 60, empty AAAA for
    FakeIP names.
  - Routes go in through `route(8)`: the FakeIP range and *always* IPs via the utun; in
    `internet`/`full`, the `--capture` ranges or the default halves via the utun and *never*
    IPs via the gateway. Enter removes everything in reverse order.
  - Split DNS for *always* domains: `--resolver files` (`/etc/resolver/<domain>`, marked) or
    `--resolver dynamic-store` (configd key `State:/Network/Service/groupn-routing-spike/DNS`,
    a session key, through system-configuration 0.8.0).
  - Direct dials bind to the physical interface (`IP_BOUND_IF`); VPN flows go to SOCKS5.
  - `--when-down wait|direct`: what unmatched traffic in `internet`/`full` does while the
    tunnel is down. A refused or failed SOCKS dial marks it down; a probe every 2 s brings it
    back.
- `lab/`: shoes (the M0.11 build, Chrome 158 hello) with SOCKS5 on 127.0.0.1:1080 and a port
  forward on 127.0.0.1:7000, both over REALITY + Vision to a loopback sing-box 1.14.4 on
  127.0.0.1:8443 (M0.8's throwaway keys). The server binds its direct outbound, DNS and REALITY
  handshake to en11, so nothing loops into the TUN. "Down" is `lab.sh server-down`.
- Test rules: *always* ifconfig.me (and 1.0.0.1 in runs 1-2), *never* ipinfo.io (and 1.1.1.1
  in runs 3-5). Mehran ran each state with sudo in his terminal; checks were curl,
  dscacheutil, `scutil --dns`, Safari and Chrome 158, and the router and server logs.

## Checklist (macOS, 2026-12-01)

| Run | State | Checks | Result |
|---|---|---|---|
| 1 | off, files | ifconfig.me by FakeIP over HTTPS, HTTP, nc, Safari and Chrome (TCP and QUIC) -> vpn; https://1.0.0.1 by IP -> vpn; ipinfo.io and example.com untouched | pass |
| 1 | off, down | server stopped: "tunnel down" on SOCKS reply 5, the *always* flow direct in 28 ms; "tunnel up" within the 2 s probe after restart | pass |
| 2 | lan | 20 s frame stream through shoes' port forward (7.77 Gbit/s) while 10 rounds of curls went vpn for *always* and direct for *never*, all 200 | pass |
| 3 | internet, slice, wait | 1/8 and 34.117/16 captured: 1.0.0.1 unmatched -> vpn; 1.1.1.1 *never* -> gateway route; ipinfo.io by SNI and by Host -> direct; Chrome QUIC to ipinfo.io sniffed -> direct, to one.one.one.one -> vpn over SOCKS UDP | pass |
| 3 | internet, down, wait | unmatched 1.0.0.1 reset in 15-18 ms (curl exit 35); *always* and *never* direct; back to vpn within 2 s | pass |
| 4 | full, slice, direct | as run 3; while down, unmatched 1.0.0.1 direct in 13-15 ms, all 200 | pass |
| 5 | full, default halves | first try: every bound dial failed with ENETUNREACH (see Findings); retry with a scoped default route: all IPv4 traffic captured, the machine's own apps (claude.ai over QUIC, push services) routed by sniffed name, test hosts 200 | pass after fix |
| 6 | off, dynamic-store | the same split DNS as run 1 in `scutil --dns`, dscacheutil, curl, Safari and Chrome (both QUIC to the FakeIP) | pass |

Cleanup: after every Enter stop the utun, every route and the resolver file or key were gone
and ifconfig.me resolved to its real address again. Run 5's first try was stopped with Ctrl+C;
see Findings.

## Findings

- Split DNS: a `/etc/resolver` file and the dynamic-store key give the same supplemental
  resolver (order 105400) and the same answers in all four clients. The dynamic-store key also
  adds the domain to the primary resolver's search list (`search domain[2] : ifconfig.me`), so
  a bare name could be tried under it; `SupplementalMatchDomainsNoSearch = 1` should stop that
  (not tested). A session key needs no file and no cleanup after a crash, so it suits the agent.
- Default-route capture needs a scoped default route for the physical interface. With 0/1 and
  128/1 via the utun, every socket bound to en11 (`IP_BOUND_IF`) got ENETUNREACH, in the router
  and in sing-box alike; shoes answered SOCKS reply 1, the router fell back to direct, which
  failed too, and apps retried tens of times a second. `route add -ifscope en11 default
  10.153.2.1` before the halves fixed it. The primary default route is unscoped, which is the
  likely cause; why run 4's 1.0.0.0/8 slice did not hit it is not explained.
- An *always* IP catches whatever the system sends there: macOS' own DNS-over-TLS to
  1.0.0.1:853 (SNI one.one.one.one) went through the VPN in runs 1 and 2.
- macOS sends mDNS and other link-local multicast out of the utun too; the router now drops
  multicast and broadcast UDP (run 1 forwarded 224.0.0.251:5353 before that fix).
- Sniffing costs up to the sniff window on connections that send nothing first: Chrome's
  preconnects to 1.0.0.1:80 and one Google connection waited 310-317 ms. TLS, HTTP and QUIC
  were all identified live; FakeIP names need no sniffing.
- Fail-open: the tunnel is marked down on the first refused SOCKS dial (15-28 ms after the
  connection), and the 2 s probe brings it back. `wait` resets the flow after the TCP handshake,
  so apps see a reset rather than a refused connection; `direct` is invisible to them.
- Ctrl+C skips the cleanup: the utun and its routes go with the process, but gateway routes
  (1.1.1.1 via 10.153.2.1) and `/etc/resolver` files stay until the undo line runs. The agent
  needs a sweep at start for what a crash left.
- Not covered: IPv6 (no v6 routes, AAAA kept for real names), a live server, many flows,
  `benchmark_exclusive` numbers, the dynamic-store key after a crash.

## Setup (Windows 11 ARM64, Parallels VM, 2026-12-02)

- Machine: the `Windows 11` VM on royalmac (Parallels Desktop 26.4.0), Windows 11 25H2 build
  26200.9711 arm64, 8 vCPU, 16 GB, Rust 1.100.0 for `aarch64-pc-windows-msvc`. Network
  **bridged** (virtio) on royalmac's LAN: `Ethernet` 10.153.3.17/23 via 10.153.2.1, one
  adapter and one default route.
- Driven from royalmac with `prlctl exec`: the router ran as SYSTEM (what the agent service
  will be), checks and the lab ran as the logged-in user. prlctl waits for every process it
  started, `Start-Process` children included, so the router ran in a background prlctl on the
  Mac and stopped itself through `--stop-file` or `--max-secs`; the lab starts its processes
  through WMI (`Win32_Process.Create`), which leaves prlctl's process tree.
- `windows.rs`: wintun 0.14.1 (arm64 DLL, Authenticode-signed by WireGuard LLC) through tun-rs
  with a fixed GUID and no destination (tun-rs turns a destination into a default route);
  routes through `CreateIpForwardEntry2` and `DeleteIpForwardEntry2` in the active store; the
  physical interface from the lowest-metric default route, direct sockets bound with
  `IP_UNICAST_IF`; split DNS as one NRPT rule in the registry (`--resolver nrpt`, refreshed by
  `SERVICE_CONTROL_PARAMCHANGE` to Dnscache, or `nrpt+ipconfig`). Every route is also written
  to `C:\ProgramData\groupn-routing-spike\routes`, and the next start sweeps it and the rule.
- `lab/lab.ps1`: the same lab as `lab.sh`, run as the user, with shoes built natively for ARM64
  (aws-lc-sys needs clang-cl, which VS Build Tools 2026 had), sing-box 1.14.4 windows-arm64,
  new throwaway keys, and ports 7100/7101 instead of 7000/7001; `frame` uses tun-windows'
  `blast` (no ESnet iperf3 for Windows).
- Test rules as on macOS: *always* ifconfig.me (and 1.0.0.1 in runs 1-2), *never* ipinfo.io
  (and 1.1.1.1 in runs 3-5). Checks: curl, `Resolve-DnsName`, `nslookup`, Edge (Mehran), the
  router and server logs.

## Checklist (Windows 11 ARM64, Parallels VM, 2026-12-02)

| Run | State | Checks | Result |
|---|---|---|---|
| 1 | off, nrpt | ifconfig.me and www.ifconfig.me -> FakeIP (`.ifconfig.me` covers the bare name), ipinfo.io real, `nslookup` real (bypasses NRPT); HTTPS, HTTP and https://1.0.0.1 -> vpn | pass |
| 1 | off, down | "tunnel down" on SOCKS reply 5; the first *always* flow direct after 2130 ms, the next in 55 ms; "tunnel up" 2.2 s after restart | pass, slow first flow |
| 2 | lan | 20 s frame stream through shoes' 7100 forward (5.21 Gbit/s) while 10 rounds of curls went vpn for *always* and untouched for *never*, all 200 | pass |
| 3 | internet, slice, wait | 1/8 and 34.117/16 captured: 1.0.0.1 unmatched -> vpn; 1.1.1.1 *never* -> gateway route; ipinfo.io by SNI and by Host -> direct on an `IP_UNICAST_IF` socket (1-5 ms) | pass |
| 3 | internet, down, wait | unmatched 1.0.0.1 reset (curl exit 35), the first after 2053 ms, the next in 4 ms; *always* and *never* direct; back to vpn within 2 s | pass |
| 4 | full, slice, direct | as run 3; while down, unmatched 1.0.0.1 direct (2071 ms, then 3 ms), all 200 | pass |
| 5 | full, default halves | all IPv4 captured with no scoped route; Windows' own traffic (Update, WNS, Defender) routed by sniffed name; test hosts 200; the DNS Client still resolved through the physical adapter (see Findings) | pass |
| crash | full, slice, `taskkill /F` | adapter and its on-link routes gone with the process; the 1.1.1.1 gateway route, the NRPT rule and the state file left; the next start's sweep removed all three | pass |
| 6 | off, nrpt+ipconfig | the rule in place 3.2 s after start (PARAMCHANGE: about 10 ms); Edge loaded ifconfig.me through the FakeIP over TCP and QUIC -> vpn; Edge's secure DNS is greyed out in this VM, so not tested | pass, DoH untested |

Cleanup: after every stop (stop file or time limit) the adapter, every route and the NRPT rule
were gone, checked with `route print`, `reg query` and `netsh interface show interface`.

## Findings (Windows)

- `IP_UNICAST_IF` holds where macOS' `IP_BOUND_IF` needed a scoped route: with 0/1 and 128/1 in
  the adapter, the router's direct dials and sing-box's `bind_interface` both worked, because
  the physical 0.0.0.0/0 stays and only gets outranked. `scoped_via_gateway` adds nothing on
  Windows.
- Full capture does not catch system DNS: Windows' route lookup sends the DNS server
  (10.150.0.11) through the adapter, and `nslookup` to it got the router's FakeIP, but the DNS
  Client service still resolved through the physical adapter (real answers). For the agent to be
  the default resolver on Windows, DNS must be pointed at it (a catch-all NRPT rule or DNS on
  the TUN); not tested here. Sniffing still routes those flows by name.
- NRPT through the registry works without PowerShell: a `.domain` rule covers the bare name and
  every subdomain. `SERVICE_CONTROL_PARAMCHANGE` applies it at once; `ipconfig /registerdns`
  plus `/flushdns` works too but takes about 3 s.
- The first flow after the transport goes down waits about 2 s: shoes' dial to the closed
  server port took that long to be refused (macOS: 15-28 ms). Windows retrying a refused
  connect is the likely cause (not checked); later flows go direct or reset in 3-55 ms.
- Windows sends NetBIOS to the TUN's /30 broadcast (198.19.0.3:137); the router now drops it
  as it drops multicast and limited broadcast.
- A crash leaves the gateway routes, the NRPT rule and the state file; wintun removes the
  adapter and its on-link routes with the process. While the stale rule stays, the *always*
  domains do not resolve at all (12 s timeout), so the agent must sweep at start.
- wintun names the interface after `name` (`groupn-routing`), not `<description> Tunnel`.
- Not covered: Edge's secure DNS (greyed out by the VM's settings), Chrome (not installed),
  x86_64 hardware (ROYAL-PC), IPv6, a live server, Group Policy NRPT rules (none here).

## Rule kinds per OS

| Rule kind | How it reaches the router | macOS | Windows | Linux |
|---|---|---|---|---|
| Domain, exact or with subdomains | FakeIP through split DNS, any protocol | works (files or dynamic store) | works (NRPT rule) | open |
| Domain, traffic arriving by IP | sniffed TLS SNI, HTTP Host, QUIC Initial | works (`internet`/`full`, captured ranges) | works (TLS and HTTP checked; QUIC sniffing not run on Windows) | open |
| IP or CIDR, *always* | route via the TUN | works | works | open |
| IP or CIDR, *never* | route via the gateway (`internet`/`full`) | works | works | open |

Other protocols to a domain need its FakeIP (any port works); to an address, an IP entry. No new
rule kind came out of the macOS or the Windows half, so the contract and CI are unchanged.

## Verdict

macOS: pass. Both rule lists work for domains and IPs in off, lan, internet and full, through
the Rust transport and direct, with fail-open both ways; the full state needs the scoped default
route.

Windows 11 ARM64 (Parallels VM, bridged): pass. The same, run as SYSTEM, with NRPT for split DNS
and `IP_UNICAST_IF` for direct sockets; the full state needs no extra route, but system DNS
stays on the physical adapter unless the agent points it at itself. The first flow after the
transport goes down waits about 2 s. Not rechecked on x86_64 (ROYAL-PC); Linux waits for a
machine.
