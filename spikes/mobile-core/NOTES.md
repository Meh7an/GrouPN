# Spike M0.5 (v0.2): the Rust core on Android

Whether the Rust transport, router, wgframe and a userspace WireGuard (GotaTun) run inside
Android's `VpnService` through UniFFI, with every outgoing socket protected, at a usable speed and
memory. Throwaway code; the verdict and Mehran's decisions are in `plan/PROGRESS.md`.

## Layout

| Path | What |
|---|---|
| `src/lib.rs` | the UniFFI surface: `Host` (the app's `protect`, `open_tun`, `log`), `Tunnel` (`start`, `stop`, `stats`, `bench`, `connect_time`, `lookup`), `TunRequest`, `Stats`, `CoreError` |
| `src/session.rs` | one run: the transport with `transport::Bind` calling `protect`, wgframe on loopback, GotaTun on the overlay's packets, the router (Internet profile, no rules) on everything else |
| `src/tun.rs` | the VpnService descriptor as the router's `Device`; IPv4 packets to the overlay's networks are split off to GotaTun before the router, and GotaTun writes its packets back into the same descriptor |
| `src/platform.rs` | the router's `Platform` on Android: the TUN established once with the plan's routes and both addresses, `bind` as `protect`, the physical network's resolvers from the app |
| `src/vpn.rs` | the transport as the router's exit and wgframe's upstream, copied from the agent |
| `src/bench.rs` | checks run from inside the app, so their sockets enter the VPN: TCP throughput, connect time, a lookup |
| `android/` | Android Studio's Empty Activity template (Compose, AGP 9.3.3), renamed to `tech.mehran.groupn.spike`, minSdk 29; `SpikeVpnService`, `Core`, and a `MainActivity` with buttons and `am start --es cmd` commands |
| `build-android.sh` | `cargo ndk` for arm64-v8a (API 29) into `jniLibs`, the Kotlin bindings, `./gradlew assembleDebug` |
| `lab/hub.sh`, `lab/bench_peer.py` | the lab hub in "GrouPN Fedora": kernel WireGuard from M0.1's `hub.conf`, M0.2's `serve` with wgframe in-process, and the throughput peer on 10.66.0.1:5201 |

## Design

- One TUN: the device's overlay address (10.66.0.202/24) first, then the router's 198.19.0.1/30,
  the router's routes (0.0.0.0/1, 128.0.0.0/1) and the overlay's. The kernel takes the first
  address as every route's source, so WireGuard's packets pass the hub's AllowedIPs; the router
  answers whatever source a flow has. With the router's address first, every overlay packet was
  dropped at the hub.
- TUN MTU 4064: GotaTun's device reads into 4096-byte buffers, so a WireGuard datagram above
  4096 bytes (MTU + 32) is cut; at the router's 9000 pings passed and bulk TCP stalled.
- Android 17 (target SDK 37) blocks an app's own sockets to its local networks until the user
  grants `ACCESS_LOCAL_NETWORK` (runtime): the transport's dial to a hub on the Wi-Fi's subnet
  timed out, and the app's own TCP to overlay peers (the TUN's subnet) never left. Connect asks
  for it first.
- Android fixes addresses and routes at `establish()`, so the plan is made before the TUN opens
  and `Platform::configure` only checks that the wanted routes were established.
- `protect` covers every socket the core opens to the outside: the transport's TCP (through
  `transport::Bind`) and the router's direct and DNS sockets (through `Platform::bind`). GotaTun's
  UDP goes to wgframe on 127.0.0.1 and needs none. The server's /32 is not excluded from the TUN.
- Results go to logcat as `RESULT name=value` lines (tag `GroupnSpike`).

## Results (2026-12-11, lab hub in "GrouPN Fedora" through a Parallels forward)

| | Emulator (API 37, arm64, 3 GB) | Samsung SM-S948B (Android 17, Wi-Fi) |
|---|---|---|
| Connect (start intent to router up) | 0.7-0.9 s | about 0.7 s |
| Overlay ping 10.66.0.1 | 1.5-7 ms | 8-42 ms |
| Overlay TCP, hub's rate, 3 x | down 96-97, up 96-97 Mbps | down 95-98, up 512-557 Mbps |
| App CPU during a download | 24% of a core | 44% (61% during an upload) |
| App PSS: UI only / connected / service only | 67.4 / 72.9 / 56 MB | - / 76.7 / 41-46 MB |
| `protect` refused | 0 | 0 (37 accepted in one session) |
| Routing loop | none | none: every socket to the hub leaves from 192.168.1.177 (wlan0) |
| Always-on at boot | starts; needs a wait for the network and a retry | starts and connects |
| Process killed | not restarted (START_STICKY, always-on) | not tested |

- The 96 Mbps ceiling (emulator both ways, the phone's download) is in the lab path, not
  traced: the emulator's QEMU user network, and on the hub side the Parallels NAT forward or the
  VM. The phone's 540 Mbps upload through the same stack shows the core's headroom.
- Plain HTTP through the exit works on both; TLS through the exit fails on this lab hub (above).
- fd lifecycle: three disconnect/connect cycles kept the process at 141/135 descriptors with the
  TUN descriptor 1/0/1; a killed process takes tun0 with it.

## Running

- `bash spikes/mobile-core/build-android.sh` (NDK r28.2, JBR from Android Studio), then
  `adb install -r android/app/build/outputs/apk/debug/app-debug.apk`.
- The lab bundle goes into the app's private files: `adb exec-in run-as tech.mehran.groupn.spike
  sh -c 'cat > files/lab.groupn'` with the bundle on stdin.
- Commands: `adb shell am start -n tech.mehran.groupn.spike/.MainActivity --es cmd
  connect|disconnect|stats|bench|lookup|connect_time` (`--es peer`, `--ez upload`, `--ei
  seconds`, `--es name`, `--es target`); read `adb logcat -s GroupnSpike`.
- Hub: copy `lab/hub.sh`, `lab/bench_peer.py`, M0.2's `serve` (linux-arm64 musl), `hub.conf`
  and a `serve.env` into the VM, then `hub.sh start|status|stop` as root.
- Throughput: `lab/bench-device.sh <serial> [runs] [seconds] [MB]` from royalmac, from the
  device's shell (an ordinary uid inside the VPN); the hub's `run/bench.log` has each
  connection's bytes, seconds and rate, which is the number to take.
- The app's own sockets need `ACCESS_LOCAL_NETWORK` to reach the overlay's subnet, so its own
  `bench` command is only for a device where that is granted.
- M0.2's server refuses Vision's raw switch, so TLS through the exit (the router's DoH, HTTPS)
  fails with this lab hub; plain TCP through the exit and everything over the overlay work.
