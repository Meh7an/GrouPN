# Updates

A computer with GrouPN installs new releases by itself, and an upgrade, by itself or by hand,
keeps the connection: remote sessions over the VPN (SSH, RDP) stay up through it. This page covers
computers. A hub is upgraded by hand ([runbook.md](runbook.md#upgrading-the-hub)). The Android
app updates when its new APK is installed by hand ([android.md](android.md#updates)), and
iPhones use the sing-box app, which updates through its own store.

## Automatic updates

Automatic updates are on unless you turn them off. The agent looks for a new release 2 minutes
after it starts, then every 6 hours (plus up to half an hour, so devices do not all ask at once),
and after the computer wakes. A check that fails waits an hour or more before the next one. When
it finds a newer release, it installs it at once.

It reads only the latest published release on the project's
[Releases](https://github.com/meh7an/GrouPN/releases) page: its `SHA256SUMS` file and that file's
signature. Drafts and prereleases are never the latest, so they are never installed. Nothing is
installed when:

- the signature is missing, or made with another key than the release key built into the agent;
- a downloaded file's SHA-256 differs from the one in `SHA256SUMS`;
- the release is not newer than the installed version;
- the version was given up on this device (below).

The files are downloaded straight from GitHub, and through the VPN's exit route if that fails, to
the agent's own folder, which only root or SYSTEM can read. Then the agent hands them to the
system's installer: `dpkg` or `dnf` on Linux (the same packages as a manual install, with
`groupn-desktop` when it is installed), `installer` on macOS and `msiexec` on Windows.

**Turning them off.** In the app: **Settings** (**Preferences** on Linux), **Updates**, then
**Install updates automatically**. On the command line: `groupn update off`, and `groupn update on`
to turn them back on. The setting is per device and needs the same rights as the other settings
(an administrator on Windows, the `groupn` group on Linux, `_groupn` on macOS). With updates off,
the agent still checks, and the app says when a newer release is out.

**Checking.** **Check now** in the same place, or `groupn update check`, checks at once and
installs a newer release when updates are on. `groupn update` shows how they stand:

```text
automatic updates  on
installed          0.2.2
newest release     0.2.2
last check         12m 0s ago: GrouPN 0.2.2 is the newest release
last install       none yet
```

On Linux the installer's own output goes to the journal (`journalctl -u groupn-update`).

## What an upgrade keeps

An upgrade, whether automatic or by hand, hands the running tunnel over to the new agent instead
of tearing it down:

- **Linux:** the kernel WireGuard link and the router's TUN are kept across the restart (systemd's
  file descriptor store), so the overlay is silent for about half a second. On Fedora with SELinux
  enforcing, systemd drops the stored TUN, so it is made again; the gap is the same, and sessions
  are kept by the WireGuard link.
- **macOS:** wireguard-go and its utun keep running, and the new agent takes them over; the gap was
  about 0.7 seconds. The router's utun is made again on each start.
- **Windows:** a small service, **GrouPN Keeper** (`GrouPNKeeper`), holds the WireGuard and Wintun
  adapters, so they survive the agent's restart; the installer moves the running agent aside and
  restarts it right after copying the new files. The gap was 0.7 to 1 second, and RDP over the VPN
  stayed connected. The app is opened again for each user who had it open. A release that changes
  the keeper itself restarts it once, with about 15 seconds of silence; its release notes say so.

In the labs, held SSH and TCP sessions over the VPN survived every good upgrade. The first upgrade
from a 0.1 version has the old gap of about 10 seconds once, since the 0.1 agent does not hand
over.

## When an upgrade fails

The installer gives the new agent 10 seconds to come up. When the device was connected and the
upgrade is automatic, the new agent must also reach the hub in that time. If it does not, the
installer puts the previous agent back, which takes over the tunnel again, and the install fails;
in the labs the device was back within 10 to 14 seconds. Open TCP sessions over the VPN were
kept on Linux; on Windows a 14-second rollback can be long enough for Windows to reset them, and
programs such as RDP then reconnect.

The agent that runs next judges what happened:

- If the previous agent reaches the hub, the new version was at fault and is given up on this
  device: it is not tried again. A later release is installed as usual.
- If the previous agent cannot reach the hub either, the hub or the network was at fault, and the
  version is tried again at a later check, up to 3 times.

An upgrade from 0.2.2 or older that is rolled back after the new agent saved its state leaves the
previous agent a file it cannot read, as in [Installing by hand](#installing-by-hand): the bundle
has to be imported again. From 0.2.3 on, a rollback keeps everything.

`groupn update` shows the last install and how it ended. After a failed upgrade the package manager
may list the new version while the previous agent runs (dpkg's `iF` state on Linux); installing a
fixed release over it puts it right.

## Installing by hand

Installing a newer package by hand ([install.md](install.md)) hands the tunnel over the same way,
and rolls back the same way if the new agent does not come up within 10 seconds (without the hub
check).

Installing an older version by hand over a newer one works, but the older agent may not read
everything the newer one saved. Version 0.2.2 and older cannot read the newer saved state at all:
they set it aside as `agent.json.bad` in the agent's folder and start empty, so the bundle has to
be imported again and the rules added again. Later versions keep what they do not know and leave
it in place for the newer agent.

## The release key

Every release's `SHA256SUMS` is signed by the release workflow with a minisign key (Ed25519) held as
a secret of the repository. Its public half is built into the agent, so the agent trusts only
releases signed with it, and the same file is in the repository as
`packaging/release/minisign.pub`. To check a download yourself, see
[install.md](install.md#checking-a-download).

The Android app does not use this key. Android checks the APK's own signature: an update
installs only when its certificate is the one in `packaging/android/signing-cert.sha256`, which
the release notes link ([android.md](android.md#updates)).
