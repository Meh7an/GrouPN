# Security model

GrouPN has three boundaries: between a user and the agent on one device, between a device and
the hub, and between an ordinary peer and an admin. This page describes what guards each one,
how secrets are kept, and what GrouPN does not protect against. To report a vulnerability, see
[SECURITY.md](../SECURITY.md).

## On the device: who may drive the agent

The agent runs as SYSTEM or root. The apps and `groupn` run as the user and reach the agent only
through its local endpoint:

- **Windows:** a named pipe under `ProtectedPrefix\Administrators`, which only an elevated
  process can create. Its access list admits SYSTEM, Administrators and interactive users;
  interactive users may read and write but not create another instance of the pipe.
- **macOS and Linux:** a Unix socket with mode 0660, owned by root and the `_groupn` or `groupn`
  group. The agent also checks each caller's credentials and admits only root and members of
  that group.

Anyone who may use the endpoint can connect and disconnect, change the profile, exit route,
rules, service levels and adapter rules, import a bundle, and turn automatic updates on or off.
Admin changes need more than that; see below.

On Linux, `groupn run` asks the agent to place its own process in a rule's control group before
it starts the program. The agent takes the process from the socket's peer credentials, so a
caller can place only itself.

## Between a device and the hub

- **WireGuard** encrypts the LAN and proves each device by its key. Its traffic reaches the hub
  only as a framed stream inside the transport; the hub drops WireGuard's own ports from the
  internet.
- **The transport** is VLESS over REALITY with Vision, on TCP 443. Each device has its own VLESS
  ID, and REALITY authenticates the hub with its public key and a short ID from the bundle. The
  CDN fallback uses VLESS over a WebSocket in ordinary TLS to Cloudflare, with the certificate
  checked.
- **The hub server** (`groupn-hub`) answers only clients whose REALITY handshake carries a known
  short ID and whose VLESS ID is a current peer's. Any other connection is relayed unchanged to
  the site the hub poses as, so a probe sees that site. It refuses to connect clients to loopback
  or unspecified addresses on the hub. Its logs name peers,
  never keys, short IDs or VLESS IDs.
- **The companion** listens only on the hub's overlay address, inside WireGuard. It identifies
  a caller by the source address, which WireGuard ties to that device's key. Subnets that a
  computer publishes never count as identity. The API is plain HTTP, because WireGuard already
  encrypts it and proves the caller.
- **LAN addresses** are for a direct path between devices on one LAN, which the user of a device can
  turn off; the device then sends none. It is on by default, except on a Linux device that updated
  from before it, whose firewall rules may name `groupn`. While it is on, a device tells its hub
  the private addresses it has, and the hub shows them only to peers of the same network whose own
  subnet matches. The hub keeps them in memory for three minutes, never in its database, and logs
  print them as `[redacted]`. Turning it off withdraws them. A peer revoked on the hub is dropped
  within about 20 seconds, or within 10 minutes by a device that cannot reach the hub. An admin can
  turn the direct path off for the whole hub ([admin.md](admin.md#devices-on-one-lan)).
- **A direct link gives a peer no more than the hub does.** WireGuard proves who sends a packet but
  not where it may go, so the agent drops everything from a direct link that is not for the
  device's own overlay address: other addresses of the device, networks behind it, and IPv6. On
  Linux this is an nftables table (`groupn_direct0` for the first hub) that is loaded before the
  link opens and checked every 5 seconds; without `nft` the device does not go direct. On macOS and
  Android the agent drops such packets itself, before they reach the system. On Windows the system
  does it, unless the adapter forwards or takes packets for the computer's other addresses ("weak
  host receive"). The agent checks both every 5 seconds and does not go direct while either is on,
  or while the device publishes subnets.
- **Which device it is.** A device with two or more hubs makes an Ed25519 key of its own and signs,
  for each hub, that it is the one with that hub's WireGuard key for it. The hub keeps the signature
  and lists it with its peers, and every device that reads two hubs' lists checks both signatures
  itself. A signature names one hub and one WireGuard key, so a device that copies it, or a hub that
  repeats one from another hub, links nothing. What it reveals: whoever sees two hubs' lists, which
  is their admins together and every device on both, can tell which entries are one device, whatever
  the hubs call it. A device with one hub sends nothing. Back at one hub, it withdraws its signature
  from that hub and forgets the key.

## Admin changes

An ordinary peer can read peers and services and change only its own address and services.
Changes to anyone else, or to the hub, need an admin signature:

- The hub issues a single-use challenge bound to one action and one caller. The admin signs it
  with SSHSIG in the namespace `groupn-admin-v1`, using an `ssh-ed25519` or
  `sk-ssh-ed25519@openssh.com` key. Stale, replayed and wrong-namespace signatures are refused.
- Admin keys are added and removed only on the hub, as root, with `groupn-server admin-key`.
- Each change gets its own signature; unlocking alone changes nothing. Admin locks after 15
  minutes.
- Names set by hand need an admin signature too: a device that could name itself could take `bank` for
  everyone.
- The hub writes every admin action to an audit log, including actions by keys removed later.

## Setting up a hub over SSH

`groupn hub setup` has only the rights that your own `ssh` and `sudo` give it, and stores no password.

- The survey before it uses no root. It reads the server's configuration, and the report stays on your
  computer. `--json` and `--raw` can hold names of sites and users: look before you share them.
- Your computer checks the release's signature with the key built into `groupn`, and the server checks each
  file against the signed sums before `sudo` runs anything from it.
- A new hub's bundles come to your computer over SSH, into a folder only you can read (on Windows, with
  the rights of the folder you choose). They hold the devices' private keys. A copy stays in the backup
  folder on the server, readable by root.
- The record in `/etc/groupn/setup.json` holds no secrets. The backups in `/var/backups/groupn/` hold every
  key of the hub, and only root can read them.

## Secrets

- **On the device:** `agent.json` holds the device's WireGuard key and VLESS ID, and with several
  hubs the key it proves itself with, which no hub ever has. On macOS and
  Linux it is mode 0600 in a root-only folder; on Windows its folder admits only SYSTEM and
  Administrators. On macOS and Linux, the apps save exported bundles readable by their owner
  only.
- **On an Android phone:** the GrouPN app keeps the phone's WireGuard key and VLESS ID in its
  private storage, and leaves them out of Android's cloud backup and its transfer to a new
  phone ([android.md](android.md#a-new-phone)).
- **On an iPhone** (the app is not released yet): only the VPN extension opens the phone's state, which
  holds the keys. The file is encrypted (XChaCha20-Poly1305) and lies in the app group's folder, which
  iOS keeps closed until the first unlock after a restart. Its key is in the Keychain, for this device
  only, so a backup put on another iPhone cannot open the file. A state that does not open is never
  replaced by the app itself: only **Start Over** puts it aside. The app asks the extension for every
  change and never sees a key, except in a bundle that it hands over.
- **On the hub:** the companion's database holds every key, in `/var/lib/groupn`, readable by
  root alone.
- **In memory and logs:** keys, IDs and certificates have their own types, which print as
  `[redacted]` and are wiped when dropped. The diagnostics export removes keys, IDs, tokens,
  the server's address and the names of the sites traffic went to. The agent's log on the
  device keeps those names.
- **Bundles** hold a device's private keys. Move them like passwords, and revoke a device whose
  bundle leaked.

## Releases

Releases are built by GitHub Actions from version tags, with every action pinned by commit. Each
release lists the SHA-256 of every file in `SHA256SUMS`, and each file has a build provenance
attestation ([install.md](install.md#checking-a-download)).

The release workflow signs `SHA256SUMS` with the release key, a minisign Ed25519 key kept as a
secret of the repository. The agent has the public half built in, and installs an update only
when the signature verifies with it and every file's checksum matches; it never installs an
older or equal version, a draft or a prerelease ([updates.md](updates.md)). Updates are
downloaded into the agent's root-only folder and installed by the system's installer, as root or
SYSTEM.

The release workflow signs the Android app with the Android key, an RSA key kept as secrets of
the repository and written to the runner only while it signs. The workflow refuses an APK whose
certificate is not the one in `packaging/android/signing-cert.sha256`. Android installs an update
only when it carries the same certificate as the installed app, so a different APK cannot replace
GrouPN ([android.md](android.md#installing)).

The Android app checks a release as the agent does: the signature over `SHA256SUMS`, the APK's
checksum, and that it is newer. It then compares the APK's application id and certificate with its
own before it hands the file to Android. The download stays in the app's private folder. The app
uses Android's permission to install apps only for this, and only after the user allows it. The
build for Google Play has neither the updater nor the permission, and CI fails if it does.

The desktop installers are not signed by a publisher yet. Windows SmartScreen and macOS
Gatekeeper warn before the first install, and the Linux packages carry no signature. Check the
checksums, the signature and the attestation before installing
([install.md](install.md#checking-a-download)).

## Limits

- Secrets on disk are protected by file permissions only, not encrypted at rest, except on an iPhone.
- After a restart, an iPhone's traffic goes without GrouPN until the first unlock, *always* rules
  included: the keys cannot be read before.
- Anyone in the `groupn` group, or any interactive user on Windows, can change the device's
  connection and rules.
- When the hub cannot be reached, *always via VPN* rules go direct until it is back. There is no
  kill switch yet. The exception is an *always* application on Linux: if the agent crashes, that
  application's traffic is dropped, not sent direct.
- Application rules on Windows and macOS are best-effort: a connection whose program the agent
  cannot find in time follows the other rules, and if the agent crashes, all traffic goes direct
  until it is back. Do not rely on them to keep an application's traffic off the physical
  network ([routing.md](routing.md#what-each-os-does)).
- Whoever holds the release key can publish an update that every device with automatic updates
  on installs as root or SYSTEM. A lost key means no further update can be signed with a key the
  installed agents trust; each device then needs one release installed by hand.
- The hub holds every WireGuard key. Whoever controls the hub controls the network, and what it says
  of its own peers is taken as it is. For a device that joined both hubs, that includes which address
  it has here. It cannot make a peer pass for a device that never joined it.
- The agent never passes a peer's name on to another DNS server, but it does not see every lookup. macOS
  asks the network it is on, or another VPN, for a short name first, so that network's DNS server sees
  it. While no name answers (off with no kept service and no other hub), the system looks a peer's name
  up like any other, also one that ends in `.groupn.internal`. A program that does its own DNS asks
  whom it likes ([usage.md](usage.md#reaching-a-peer-by-its-name)).
- On Windows, `groupn.internal` stays in the system's DNS search list if the agent crashes, until it
  starts again. Peers' names then go to the network's DNS server.
- Every program and user of the device can look peers' names up, as with any DNS name.
- A computer cloned with its `agent.json`, then joined to another hub, looks like the original to
  devices on both hubs. Two entries of one hub with the same device key are never merged with
  another hub's.
