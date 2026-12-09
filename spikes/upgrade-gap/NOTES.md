# Spike M0.1 (v0.2): the upgrade gap

How long each installer's upgrade cuts the overlay today, what survives it, and which levers can
shorten it. Throwaway code; the verdict and Mehran's decisions are in `plan/PROGRESS.md`.

## Layout

| Path | What |
|---|---|
| `probe/` | `upgrade-probe`: `serve` (UDP and TCP echo on the device), `watch` (a UDP probe every 50 ms and one held TCP session, with UTC stamps; gaps by loss and by silence) |
| `adapter-keep/` | Windows: creates or opens a Wintun or WireGuardNT adapter, holds it, exits with or without closing |
| `fdstore-tun/` | Linux: a `Type=notify` service that stores its TUN fd in systemd's fdstore, takes it back after a restart, and answers pings sent into the TUN |
| `lab/lab.sh` | royalmac: throwaway keys, the hub's `server.json` and `hub.conf`, one bundle per test device, Parallels port forwards |
| `lab/hub.sh` | in a Linux VM: a lab hub (kernel WireGuard 10.66.0.1, `wgframe server`, sing-box REALITY on 443), `observe`, `cut`, `rdp` |
| `lab/cut-run.sh` | a forced transport gap: the hub drops its own 443 for N seconds |
| `windows/m01.ps1` | the Windows VM's side: timed MSI steps, service stop-start, probe, firewall, events, RDP settings |
| `windows/run.sh`, `windows/rdp-run.sh` | one observed Windows run; the RDP cases |
| `windows/adapters.ps1` | adapter lifetime cases with `adapter-keep` |
| `windows/msi-variant.ps1` | a copy of an MSI with a new product code and version, optionally `RemoveExistingProducts` after `InstallExecute` and a failing deferred action |
| `windows/restart-timing.ps1` | the agent's start, from its own log, over several restarts |
| `linux/m01.sh`, `linux/run.sh` | the Linux device's side and one observed run |
| `linux/fdstore.sh` | the fdstore cases (restart, stop then start, with and without `FileDescriptorStorePreserve=yes`) |
| `linux/fail-packages.sh` | deb and rpm copies of a release with a failing postinst, or an agent that exits at start |
| `macos/mac-step.sh` | royalmac, run by hand: the pkg reinstall or `kickstart -k` with a 5 Hz ping to the hub |
| `macos/launchd-group.sh` | whether `kickstart -k` ends a job's child, with and without `AbandonProcessGroup` |

## Running

1. `HUB_ADDRESS=<royalmac LAN address> lab/lab.sh setup`, then `lab/lab.sh push <hub-vm>` and
   `sudo ./hub.sh start` there; `lab/lab.sh forward add <hub-vm-name>`.
2. Import the device's `lab-<name>.groupn`, connect, start the probe on the device.
3. `windows/run.sh <name> <secs> msi <msi> <log>` or `linux/run.sh <name> <secs> <ip> <overlay>
   install <pkgs>`; results land in `~/Files/groupn-m0.1/results/`.

`SSH_CONTROL_PATH` points the scripts at one SSH master per VM (one key approval each).

## Headline numbers (2026-12-09, lab hub in a VM, RTT 1-2 ms)

| | Upgrade gap | A held TCP session |
|---|---|---|
| deb (Ubuntu 26.04) | 0.7-1.0 s | survives |
| rpm (Fedora 45) | 0.65-1.0 s | survives |
| pkg (royalmac) | 2.85 s; `kickstart -k` alone 0.76 s | not measured |
| MSI today (ARM64 VM) | 4.8-8.2 s | lost |
| MSI, old product removed after the install | 3.4-3.6 s | lost |

- Wintun 0.14.1 and WireGuardNT 1.1 adapters die with the process that created them, an open
  handle elsewhere notwithstanding; Windows then aborts every connection on the address.
- RDP over the overlay (Windows App): transport cuts of 2, 5 and 10 s with the adapters kept are
  ridden out; every gap that removes the adapter drops the connection, and the client got back
  into the session by itself once in four.
- systemd's fdstore keeps a TUN across `systemctl restart` (no packet lost), not across a stop
  then start (systemd 259, `FileDescriptorStorePreserve=yes` included).
- A failed MSI upgrade with today's schedule leaves no GrouPN installed; with the removal after
  `InstallExecute` it rolls back to the old version, connected again.
- Slow starts trace to the hub rejecting the agent's first REALITY handshake ("processed invalid
  connection", about 9% of handshakes) and to saved domain rules applied before connecting.
