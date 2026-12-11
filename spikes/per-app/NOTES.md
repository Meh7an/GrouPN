# Spike M0.3 (v0.2): per-app lookup

How reliably each OS can tell which app owns a flow the router has just seen on its TUN, and
what sending a captured flow out direct (a *never via VPN* app's flow) costs. Throwaway code;
the verdict and Mehran's decisions are in `plan/PROGRESS.md`.

## Layout

| Path | What |
|---|---|
| `src/tap.rs` | `tap`: the production `router` crate on its own TUN (198.19.200.1/30, off the agent's 198.19.0.0/30) through the backend's platform, mode off so every flow goes direct; each flow's first packet is looked up at once and again at 2, 10, 50 and 250 ms, every flow waiting at that moment sharing one table read; a CSV row per flow and a summary per class |
| `src/platform.rs` | the backend platform wrapped: the spike's TUN addresses, `sweep` a no-op (the live agent's state is not ours), a device that reports each flow's first packet without blocking the stack thread |
| `src/flow.rs` | the first packet of a flow: a TCP SYN, or a UDP 4-tuple quiet for 30 s |
| `src/lookup/` | one table read per call, no process spawned: `windows.rs` (`GetExtendedTcpTable`/`UdpTable` with pids), `macos.rs` (`net.inet.*.pcblist_n` with `so_last_pid`, and the libproc walk of every process's descriptors), `linux.rs` (`sock_diag` with each socket's cgroup id) |
| `src/tools.rs` | `flows` (short TCP, UDP, DNS; parallel threads; fire-and-forget UDP; names through the OS resolver), `echo` (the far side), `blast` (one bulk TCP stream either way) |
| `lab/linux-cgroup.sh` | in a Linux VM: a *never* cgroup, the nftables mark and masquerade, `ip rule`; launch, move, rule reloads, cgroup recreation, a systemd user slice |
| `lab/never*.nft` | the rules: the top-level cgroup, its atomic reload, the user-slice variant |
| `lab/throughput.sh` | in a Linux VM: physical against through-the-tap, each way |
| `lab/macos-run.sh` | royalmac, run by Mehran with sudo: `lookups`, `browsers`, `throughput`; the routing table must match the one before |
| `lab/windows-throughput.sh` | royalmac driving the Windows VM through prlctl: every tap blast first, then the physical ones |

## Running

- Build: `cargo build --release -p per-app-spike`; for the ARM64 Linux VMs
  `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld cargo build --release -p per-app-spike
  --target aarch64-unknown-linux-musl` (static, nothing to install in the VM); on Windows in the
  VM with `wintun.dll` next to the executable.
- Far side: `per-app-spike echo --tcp 47001 --udp 47002 --blast 47003`, reached through the
  physical interface (the router's direct dials are bound to it).
- `sudo per-app-spike tap --routes <far>/32 --seconds N --out run.csv [--lookup M]`, then
  `per-app-spike flows --target <far> --tcp 47001 --udp 47002 ...` as a normal user.
- `per-app-spike bench [--lookup M]`: the cost of one table read and the descriptors it holds.

## Gotchas

- macOS `pcblist_n` returns only the caller's own sockets unless the caller is root; not every
  pcb carries every record kind, so group on each `XSO_SOCKET` record.
- macOS `so_last_pid` is the last process to touch the socket, which is often the TUN's owner
  once it has written a reply into the utun: never an owner.
- A flow found only as TCP TIME_WAIT has ended; count it as a miss.
- Linux: a marked socket still picked its source address from the unmarked routes (the TUN's);
  masquerade marked packets that leave another link. `socket cgroupv2` resolves the path when
  the rule loads: reload after the cgroup is made again, in one transaction. systemd reads a dash
  in a slice name as nesting.
- Windows: new connections to an address used on the physical path seconds before kept leaving
  that path despite a /32 into Wintun; flushing the destination cache did not help.
- `pgrep -f "per-app-spike tap"` inside a shell whose own command line holds that text matches
  itself; anchor it (`^/path/per-app-spike tap`).
