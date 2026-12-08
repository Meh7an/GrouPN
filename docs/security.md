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

Anyone who may use the endpoint can connect and disconnect, change the profile, exit route and
rules, and import a bundle. Admin changes need more than that; see below.

## Between a device and the hub

- **WireGuard** encrypts the LAN and proves each device by its key. Its traffic reaches the hub
  only as a framed stream inside the transport; the hub drops WireGuard's own ports from the
  internet.
- **The transport** is VLESS over REALITY with Vision, on TCP 443. Each device has its own VLESS
  ID, and REALITY authenticates the hub with its public key and a short ID from the bundle. The
  CDN fallback uses VLESS over a WebSocket in ordinary TLS to Cloudflare, with the certificate
  checked.
- **The companion** listens only on the hub's overlay address, inside WireGuard. It identifies
  a caller by the source address, which WireGuard ties to that device's key. Subnets that a
  computer publishes never count as identity. The API is plain HTTP, because WireGuard already
  encrypts it and proves the caller.

## Admin changes

An ordinary peer can read peers and services and change only its own address and services.
Changes to anyone else, or to the hub, need an admin signature:

- The hub issues a single-use challenge bound to one action and one caller. The admin signs it
  with SSHSIG in the namespace `groupn-admin-v1`, using an `ssh-ed25519` or
  `sk-ssh-ed25519@openssh.com` key. Stale, replayed and wrong-namespace signatures are refused.
- Admin keys are added and removed only on the hub, as root, with `groupn-server admin-key`.
- Each change gets its own signature; unlocking alone changes nothing. Admin locks after 15
  minutes.
- The hub writes every admin action to an audit log, including actions by keys removed later.

## Secrets

- **On the device:** `agent.json` holds the device's WireGuard key and VLESS ID. On macOS and
  Linux it is mode 0600 in a root-only folder; on Windows its folder admits only SYSTEM and
  Administrators. On macOS and Linux, the apps save exported bundles readable by their owner
  only.
- **On the hub:** the companion's database holds every key, in `/var/lib/groupn`, readable by
  root alone.
- **In memory and logs:** keys, IDs and certificates have their own types, which print as
  `[redacted]` and are wiped when dropped. The diagnostics export removes keys, IDs, tokens and
  the server's address.
- **Bundles** hold a device's private keys. Move them like passwords, and revoke a device whose
  bundle leaked.

## Releases

Releases are built by GitHub Actions from version tags, with every action pinned by commit. Each
release lists the SHA-256 of every file in `SHA256SUMS`, and each file has a build provenance
attestation ([install.md](install.md#checking-a-download)).

The installers are not signed by a publisher yet. Windows SmartScreen and macOS Gatekeeper warn
before the first install, and the Linux packages carry no signature. Check the checksums and the
attestation before installing.

## Limits

- Secrets on disk are protected by file permissions only, not encrypted at rest.
- Anyone in the `groupn` group, or any interactive user on Windows, can change the device's
  connection and rules.
- When the hub cannot be reached, *always via VPN* rules go direct until it is back. There is no
  kill switch yet.
- The hub holds every key. Whoever controls the hub controls the network.
