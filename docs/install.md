# Installing GrouPN

Each release on the [Releases](https://github.com/meh7an/GrouPN/releases) page carries an
installer for every supported system, the hub's server binaries, and a `SHA256SUMS` file.
Releases are tagged `vX.Y.Z`.

| System | File |
| --- | --- |
| Windows 11, x64 (Intel and AMD) | `GrouPN-<version>-x64.msi` |
| Windows 11, ARM64 | `GrouPN-<version>-arm64.msi` |
| macOS 15 or later, Apple silicon | `GrouPN-<version>.pkg` |
| Ubuntu 26.04, Debian 13 | `groupn_<version>-1_<amd64 or arm64>.deb`, plus `groupn-desktop` for the app |
| Fedora 44 and 45 | `groupn-<version>-1.<x86_64 or aarch64>.rpm`, plus `groupn-desktop` for the app |
| Android 10 or later, 64-bit ARM | `GrouPN-<version>-arm64.apk` ([android.md](android.md)) |
| A new hub, Debian and Ubuntu | `groupn-server_<version>-1_<amd64 or arm64>.deb` ([new-hub.md](new-hub.md)) |
| A new hub, Fedora | `groupn-server-<version>-1.<x86_64 or aarch64>.rpm` ([new-hub.md](new-hub.md)) |
| The hub's binaries, Linux | `groupn-server-<version>-<x86_64 or aarch64>-linux-musl.tar.gz`, `groupn-hub-<version>-<x86_64 or aarch64>-linux-musl.tar.gz`, `wgframe-<version>-<x86_64 or aarch64>-linux-musl.tar.gz` |

Every desktop installer puts the agent service, the `groupn` command and the app on the device. After
installing, import the bundle your admin made for this device ([usage.md](usage.md)). From then
on, GrouPN installs new releases by itself, and an upgrade keeps the connection
([updates.md](updates.md)). The Android app is installed by hand and then updates itself
([android.md](android.md#updates)).

## Checking a download

`SHA256SUMS` lists the SHA-256 of every file. In the folder that holds the downloads:

```sh
sha256sum -c --ignore-missing SHA256SUMS        # Linux
shasum -a 256 -c --ignore-missing SHA256SUMS    # macOS
```

On Windows, compare the output of `Get-FileHash <file>` with the file's line in `SHA256SUMS`.

`SHA256SUMS` is signed with the release key, the same key the agent checks before it installs an
update. With [minisign](https://jedisct1.github.io/minisign/) (`apt install minisign`,
`dnf install minisign` or `brew install minisign`), the release's `SHA256SUMS.minisig` beside
it, and the public key from this repository
([`packaging/release/minisign.pub`](https://raw.githubusercontent.com/meh7an/GrouPN/main/packaging/release/minisign.pub)):

```sh
curl -fsSLO https://raw.githubusercontent.com/meh7an/GrouPN/main/packaging/release/minisign.pub
minisign -V -p minisign.pub -m SHA256SUMS
```

It prints "Signature and comment signature verified" and the release's version. Check the
signature before the hashes: only a verified `SHA256SUMS` vouches for them.

Each file also has a build provenance attestation from this repository's release workflow:

```sh
gh attestation verify <file> --repo meh7an/GrouPN
```

## Windows

Double-click the MSI, choose **Next** and **Install**, and accept the administrator prompt.
The MSI is not signed by a publisher yet, so Windows asks first:

- SmartScreen's "Windows protected your PC": choose **More info**, then **Run anyway**.
- Or "Open File - Security Warning" with "Unknown Publisher": choose **Run**.

The MSI installs the agent as the `GrouPNAgent` service, the `GrouPNKeeper` service that holds
the tunnel's adapters across upgrades, the app, and `groupn` on the system `PATH`. The app
starts at sign-in and sits in the notification area. Install the MSI that matches the machine,
x64 or ARM64: it installs the WireGuardNT and wintun drivers for that architecture.

- **Upgrade:** GrouPN updates itself; or run the newer MSI. Settings and keys stay, and the
  connection stays up through the upgrade, RDP over the VPN included.
- **Uninstall:** Settings > Apps > Installed apps > GrouPN > Uninstall. This device's profile,
  keys and logs stay in `C:\ProgramData\GrouPN`, so a reinstall keeps its identity and address.
- **Purge:** to delete those too, uninstall with `msiexec /x <file>.msi PURGE=1` from an
  administrator terminal.

Unattended installs and the full details: [packaging/windows/README.md](../packaging/windows/README.md).

## macOS

The pkg is not signed with a Developer ID, so Gatekeeper blocks the first open:

1. Open the pkg. macOS says it cannot verify the developer. Choose **Done**.
2. Open **System Settings > Privacy & Security**. Under Security, choose **Open Anyway** next to
   the line about the pkg.
3. Choose **Open Anyway** again, enter your password, and follow the installer.

Or from Terminal, with no Gatekeeper step:

```sh
sudo installer -pkg GrouPN-<version>.pkg -target /
```

The pkg installs the menu-bar app in Applications, the agent as a launchd daemon, and `groupn`
in `/usr/local/bin`. It adds the signed-in user to the `_groupn` group, which may use the agent.
macOS shows a "Background item added" notice for the agent.

- **Upgrade:** GrouPN updates itself; or install the newer pkg over the old one. Settings and
  keys stay, and the connection stays up through the upgrade.
- **Uninstall:** `sudo "/Library/Application Support/GrouPN/uninstall.sh"`. The device's
  profile and keys stay for a reinstall.
- **Purge:** add `--purge` to delete them too.

Full details: [packaging/macos/README.md](../packaging/macos/README.md).

## Linux

Two packages: `groupn` holds the agent, the `groupn` command and the systemd unit, and is all a
headless machine needs; `groupn-desktop` adds the app, its menu entry and its login start.

```sh
sudo apt install ./groupn_<version>-1_amd64.deb ./groupn-desktop_<version>-1_amd64.deb   # Ubuntu, Debian
sudo dnf install ./groupn-<version>-1.x86_64.rpm ./groupn-desktop-<version>-1.x86_64.rpm # Fedora
```

The packages are not signed yet. apt installs a local package without a check; dnf prints a
warning that it skipped the OpenPGP check. Use dnf rather than `rpm -i`, which refuses them.

The install starts `groupn-agent.service` and adds the user who ran `sudo` to the `groupn`
group. Log out and back in before using the app or `groupn`, since group membership is read at
login. To add another user:

```sh
sudo usermod -aG groupn <user>
```

The tray icon needs a StatusNotifierItem host. KDE Plasma and Ubuntu's GNOME have one. Stock
GNOME, as on Fedora Workstation, needs the AppIndicator extension; without it the app runs as a
window only.

- **Upgrade:** GrouPN updates itself; or install the newer packages the same way. The agent
  restarts on the new version and keeps the connection up; a running app keeps the old version
  until you quit and reopen it.
- **Uninstall:** `sudo apt remove groupn-desktop groupn` or `sudo dnf remove groupn-desktop
  groupn`. The device's profile and keys stay in `/var/lib/groupn`.
- **Purge:** `sudo apt purge groupn-desktop groupn` on Ubuntu and Debian. Fedora steps are in
  the full details.

Full details: [packaging/linux/README.md](../packaging/linux/README.md).

## The hub

The hub runs Linux with WireGuard and two GrouPN binaries: `groupn-server`, the companion, and
`groupn-hub`, the server devices connect to. Both are static builds for x86_64 and arm64, and
the server package installs them. [new-hub.md](new-hub.md) sets up a new hub, most easily over SSH from your
own computer, without downloading anything by hand; hubs made earlier
that still run sing-box and `wgframe` switch with `groupn-server switch --to hub`
([admin.md](admin.md)).
