# GrouPN for macOS: the installer

One unsigned `.pkg` for Apple silicon Macs (arm64) on macOS 15 or later. It installs:

| What | Where |
| --- | --- |
| The agent, `wireguard-go`, the CLI and `uninstall.sh` | `/Library/Application Support/GrouPN/` |
| `LICENSE-MIT`, `LICENSE-APACHE` and `THIRD-PARTY-NOTICES.txt` | `/Library/Application Support/GrouPN/` |
| The agent's launchd daemon `groupn.agent` (starts at boot) | `/Library/LaunchDaemons/groupn.agent.plist` |
| The menu-bar app | `/Applications/GrouPN.app` |
| Start at login for every user (`groupn.app`) | `/Library/LaunchAgents/groupn.app.plist` |
| The CLI in the PATH | `/usr/local/bin/groupn`, a symlink |

The postinstall creates the `_groupn` group (a free system id below 500), adds the logged-in
user to it so the app may talk to the agent, starts the agent, and starts the app. The agent
keeps its saved profile in `/Library/Application Support/GrouPN/state` and its logs in
`/Library/Logs/GrouPN/`.

## Building

On an Apple silicon Mac with Rust, Xcode 26 or later, and the M2.5 `wireguard-go` build:

```sh
sh packaging/macos/build-pkg.sh
```

The pkg lands in `target/groupn-pkg/GrouPN-<version>.pkg`; the version comes from
`agent/Cargo.toml` and must match the app's `Info.plist`. The script refuses a `wireguard-go`
whose sha256 is not one of its two pins: the M2.5 build (Xcode 27.2) and the release workflow's
build (Xcode 26.6). wireguard-go links with cgo, so the Xcode that links it changes its bytes. It
reads `~/Files/groupn-m2.5/src/wireguard-go/wireguard-go` unless `WIREGUARD_GO` names another
path. `CARGO` overrides the cargo command.

The agent, the CLI and the app are ad-hoc signed during the build; `wireguard-go` is already
ad-hoc signed. The pkg is unsigned: a pkg takes only a Developer ID Installer signature.

## Installing

Double-click the pkg. A pkg downloaded through a browser is unsigned, so Gatekeeper blocks it
the first time:

1. Open the pkg. macOS says it cannot verify the developer. Choose **Done**.
2. Open **System Settings > Privacy & Security**. Under Security, a line says the pkg was
   blocked. Choose **Open Anyway**.
3. Choose **Open Anyway** again in the dialog, then enter your password.
4. The installer opens. Follow it.

macOS 15 and later no longer offer Control-click > Open for this. The files the installer writes
carry no quarantine, so the app and the agent then start with no further prompt. macOS shows a
"Background item added" notice for the agent.

From Terminal, with no Gatekeeper step:

```sh
sudo installer -pkg GrouPN-0.1.0.pkg -target /
```

## Upgrading

Install the newer pkg over the old one. The agent keeps running while the files are copied; the
preinstall only quits the app. The postinstall then restarts the agent, whose old run leaves
wireguard-go and its utun up for the new one, and starts the app again. If the new agent is not
ready in time (up to 60 seconds while its start makes progress, at once when it exits), the
postinstall puts the previous agent, wireguard-go and launchd plist
back, starts them, and the install fails. The saved profile and the logs stay.

## Uninstalling

```sh
sudo "/Library/Application Support/GrouPN/uninstall.sh"
```

It quits the app, stops the agent (its tunnel, routes and DNS go with it), and removes the
binaries, the app, both plists, the `/usr/local/bin/groupn` link and the pkg receipt. The saved
profile with the device's keys stays in `/Library/Application Support/GrouPN/state`, and the logs
in `/Library/Logs/GrouPN/`, so a reinstall keeps the device's identity and address. The
`_groupn` group stays too.

## Purging

```sh
sudo "/Library/Application Support/GrouPN/uninstall.sh" --purge
```

The same as uninstalling, and before the agent binary goes it runs `groupn-agent purge`, which
deletes the saved profile and the logs. It then deletes `/var/run/groupn` and the `_groupn`
group. If purge fails, nothing is deleted; fix the error it prints and run the line again.

A plain uninstall removes `uninstall.sh` itself. To purge after that, install the pkg again and
run the purge line.
