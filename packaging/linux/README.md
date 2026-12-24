# Linux packages

Two packages for devices, each as a `.deb` (Ubuntu 26.04, Debian 13) and an `.rpm` (Fedora 44
and 45); the one for hubs, `groupn-server`, is [below](#server-packages):

| Package          | Holds                                                                     |
| ---------------- | ------------------------------------------------------------------------- |
| `groupn`         | `/usr/bin/groupn-agent`, `/usr/bin/groupn`, the `groupn-agent.service`     |
|                  | unit, and the `groupn` group (`/usr/lib/sysusers.d/groupn.conf`)           |
| `groupn-desktop` | `/usr/bin/groupn-linux`, its menu entry, its icons, and its login start    |
|                  | (`/etc/xdg/autostart/groupn.app.desktop`); needs `groupn` of the same     |
|                  | version, GTK 4.18 and libadwaita 1.7 or newer                              |

Each package also carries `LICENSE-MIT`, `LICENSE-APACHE` and `THIRD-PARTY-NOTICES.txt` in
`/usr/share/doc/<package>/`. A headless node needs only `groupn`. Members of the `groupn` group may use the agent's socket
(`/run/groupn/agent.sock`), so they run `groupn` and the app without `sudo`.

## Build

On the architecture you package for (arm64 or amd64), with Rust, the GTK 4 and libadwaita
development files, `binutils` and [nFPM](https://nfpm.goreleaser.com) 2.49 or newer:

```sh
sh packaging/linux/build.sh
```

It builds the three release binaries, reads the version from `agent/Cargo.toml`, takes the glibc
floor from the binaries' symbol versions, and writes the four packages to `target/packages`,
printing their sha256. `--no-build` packages binaries already in `target/release`; `--out DIR`
puts the packages elsewhere; `NFPM=/path/to/nfpm` names an nfpm that is not on `PATH`.

The packages are not signed. apt installs a local `.deb` without a signature check, and dnf
installs a local `.rpm` with the warning "skipped OpenPGP checks for 2 packages from repository:
@commandline", so there is no extra step. A plain `rpm -i` on Fedora 45 (rpm 6 checks
signatures) refuses them; use dnf. A repository with signed metadata comes later.

## Install

Ubuntu and Debian:

```sh
sudo apt install ./groupn_0.1.0-1_arm64.deb ./groupn-desktop_0.1.0-1_arm64.deb
```

Fedora:

```sh
sudo dnf install ./groupn-0.1.0-1.aarch64.rpm ./groupn-desktop-0.1.0-1.aarch64.rpm
```

The install creates the `groupn` group, enables and starts `groupn-agent.service`, and adds the
user who ran `sudo` to the group. Group membership is read at login: log out and back in (all
sessions, SSH included) before using `groupn` or the app. Run as root without `sudo`, the install
prints the line to add a user instead:

```sh
sudo usermod -aG groupn <user>
```

The app's tray icon needs a StatusNotifierItem host. KDE Plasma and Ubuntu's GNOME session have
one. Stock GNOME, as on Fedora Workstation, needs the AppIndicator extension; without it the app
runs as a window only, and closing the window quits it:

```sh
sudo dnf install gnome-shell-extension-appindicator
gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com   # as the user, then log in again
```

The app starts at every user's login, in the tray without its window (`--tray`); with no tray
host the window shows. To stop that for one user, copy
`/etc/xdg/autostart/groupn.app.desktop` to `~/.config/autostart/` and add `Hidden=true`.

On KDE Plasma the menu reads its own per-user cache. If it shows an old GrouPN icon after an
install or upgrade, rebuild the cache as that user:

```sh
kbuildsycoca6 --noincremental
```

## Upgrade

Install the newer packages the same way. The agent restarts on the new binary and keeps its
saved profile, rules and keys. The old agent leaves the WireGuard link and the router's TUN up
for the new one, so connections over the overlay ride through the restart. If the new agent is
not ready in time (up to 60 seconds while its start makes progress, at once when it exits), the
install puts the previous agent binary back, starts it, and fails: apt leaves `groupn`
half-configured and dnf reports the transaction failed, with the new version's files installed and
the previous agent running; install a fixed package over it. A running app keeps the old binary
until it is quit (tray menu, Quit) and opened again.
Reinstalling the same version works the same way, with `sudo apt reinstall` or
`sudo dnf reinstall` and the same file names.

## Uninstall

The agent is stopped and disabled first, so its tunnel, routes and DNS settings go with it.

```sh
sudo apt remove groupn-desktop groupn     # Ubuntu, Debian
sudo dnf remove groupn-desktop groupn     # Fedora
```

This removes the binaries, the unit, the menu entry, the icons and the login start. It keeps
`/var/lib/groupn/agent.json` (the device's profile, keys and rules) so that installing again
picks up the same identity and address, and it keeps the `groupn` group. The agent logs to the
journal. An app still open keeps running until it is quit.

## Purge

Purge also deletes the saved profile with the device's keys, and the `groupn` group.

Ubuntu and Debian, installed or already removed:

```sh
sudo apt purge groupn-desktop groupn
```

rpm has no purge, so on Fedora run the agent's own purge before removing the packages (it
refuses while the agent runs):

```sh
sudo systemctl stop groupn-agent
sudo groupn-agent purge
sudo dnf remove groupn-desktop groupn
sudo groupdel groupn
```

`/run/groupn`, the agent's runtime folder, goes at the next boot.

## Server packages

`groupn-server` is a third package, for a hub: `/usr/bin/groupn-server` (the companion),
`/usr/bin/groupn-hub`, and the `groupn-server.service` unit. It is a static build with no libc
dependency; it needs `wireguard-tools`, `iproute2` and `iptables` (Fedora: `iproute` and
`iptables-nft`), which the package manager pulls in. `sh packaging/linux/build-server.sh` builds
it (see [docs/building.md](../../docs/building.md)).

```sh
sudo apt install ./groupn-server_<version>-1_amd64.deb    # Ubuntu, Debian
sudo dnf install ./groupn-server-<version>-1.x86_64.rpm   # Fedora
sudo groupn-server init ...                               # sets the hub up and starts it
```

The install enables and starts nothing: `groupn-server init` does, on a new hub. Installing a
newer version over an old one restarts `groupn-server` and `groupn-hub` if they run. The hub's
streams redial in about a second and the WireGuard sessions survive.

`apt remove groupn-server` (or `dnf remove`) stops `groupn-server` and `groupn-hub` and removes
the binaries and the unit. It keeps `/etc/groupn`, `/etc/wireguard` and `/var/lib/groupn`, which
hold the hub's keys and database, and it leaves `wg-quick@wg0` and any enabled unit links as they
are. `apt purge` does not delete them either. To retire a hub for good, by hand and only once
nothing needs its keys, disable the units before removing the package:

```sh
sudo systemctl disable --now groupn-server groupn-hub wg-quick@wg0
sudo rm -r /etc/groupn /var/lib/groupn /etc/wireguard/wg0.conf /etc/systemd/system/groupn-hub.service
sudo systemctl daemon-reload
```

`groupn-hub.service` is written by `groupn-server init`, not by the package, so removing the
package leaves it.
