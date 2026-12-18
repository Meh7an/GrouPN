## Downloads

| For | Files |
| --- | --- |
| Windows, x64 (Intel and AMD) | `GrouPN-{version}-x64.msi` |
| Windows, ARM64 | `GrouPN-{version}-arm64.msi` |
| macOS 15 or later, Apple silicon | `GrouPN-{version}.pkg` |
| Ubuntu 26.04 and Debian 13 | `groupn_{version}-1_amd64.deb` or `_arm64.deb`, plus `groupn-desktop` for the app |
| Fedora 44 and 45 | `groupn-{version}-1.x86_64.rpm` or `.aarch64.rpm`, plus `groupn-desktop` for the app |
| Android 10 or later, 64-bit ARM phones | `GrouPN-{version}-arm64.apk`: open it on the phone; [the Android guide](https://github.com/meh7an/GrouPN/blob/{tag}/docs/android.md) |
| A new hub, Ubuntu 26.04 and Debian 13 | `groupn-server_{version}-1_amd64.deb` or `_arm64.deb`: install, then `sudo groupn-server init` |
| A new hub, Fedora 44 and 45 | `groupn-server-{version}-1.x86_64.rpm` or `.aarch64.rpm`: install, then `sudo groupn-server init` |
| The server binaries, Linux x86_64 and aarch64 | `groupn-server-{version}-x86_64-linux-musl.tar.gz`, `groupn-hub-{version}-x86_64-linux-musl.tar.gz` and `wgframe-{version}-x86_64-linux-musl.tar.gz`; the same three with `aarch64` in place of `x86_64` |

The installers are not signed by a publisher, so Windows and macOS ask once before they run.
Each installer's README gives that step and how to upgrade, uninstall and purge:
[Windows](https://github.com/meh7an/GrouPN/blob/{tag}/packaging/windows/README.md),
[macOS](https://github.com/meh7an/GrouPN/blob/{tag}/packaging/macos/README.md),
[Linux](https://github.com/meh7an/GrouPN/blob/{tag}/packaging/linux/README.md).

## Checking a download

`SHA256SUMS` lists every file's SHA-256. In the folder holding the downloads:

```sh
sha256sum -c --ignore-missing SHA256SUMS            # Linux
shasum -a 256 -c --ignore-missing SHA256SUMS        # macOS
```

On Windows, compare `Get-FileHash <file>` with its line in `SHA256SUMS`. `SHA256SUMS.minisig`
signs `SHA256SUMS` with the GrouPN release key, the one devices check before they install a
release by themselves; with [minisign](https://jedisct1.github.io/minisign/) and
[the public key](https://github.com/meh7an/GrouPN/blob/{tag}/packaging/release/minisign.pub):

```sh
minisign -V -p minisign.pub -m SHA256SUMS
```

The APK is signed with the GrouPN Android key; Android installs an update only when it carries
the same key. Its certificate's SHA-256 is in
[signing-cert.sha256](https://github.com/meh7an/GrouPN/blob/{tag}/packaging/android/signing-cert.sha256);
`apksigner verify --print-certs GrouPN-{version}-arm64.apk` from the Android SDK prints it.

Every file also has a build provenance attestation from this repository's release workflow:

```sh
gh attestation verify <file> --repo meh7an/GrouPN
```
