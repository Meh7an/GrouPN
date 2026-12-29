# Building from source

## Rust

The toolchain is pinned in `rust-toolchain.toml`, and rustup picks it up automatically. Building
the transport needs a C compiler for aws-lc; on Windows ARM64 that is `clang-cl` from the Visual
Studio C++ Clang tools. On Linux, the desktop app needs the GTK 4 and libadwaita development
files (GTK 4.18 and libadwaita 1.7 or later), for example `libgtk-4-dev` and `libadwaita-1-dev`.

The checks CI runs on Windows, Linux and macOS:

```sh
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Before a push, run the tests of what you changed and of everything that depends on it:

```sh
sh scripts/test-changed.sh --list   # what it would run
sh scripts/test-changed.sh
```

It compares with where your branch left `origin/main`, uncommitted files included, and adds the Swift,
C# and Android tests when their folders or the agent API changed. It names what it could not run because a
tool is missing. It runs no clippy, and nothing for another system than yours; CI does both.

Formatting uses options that are still nightly-only, so it runs on a dated nightly. The date is
`FMT_TOOLCHAIN` in `.github/workflows/ci.yml`:

```sh
rustup toolchain install nightly-2026-11-25 --profile minimal --component rustfmt
cargo +nightly-2026-11-25 fmt --all --check
```

The hub binaries are static musl builds. The release workflow builds them on Linux with the
musl C tools (`musl-tools` on Ubuntu) installed:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --locked --target x86_64-unknown-linux-musl \
    -p server --bin groupn-server -p wgframe --bin wgframe -p hub --bin groupn-hub
```

The release also builds the `groupn-server` `.deb` and `.rpm` (the companion, the hub and the
unit) for x86_64 and aarch64. On Linux of the architecture you package for, with the musl tools,
the musl target and [nFPM](https://nfpm.goreleaser.com) 2.49 or newer:

```sh
CC_x86_64_unknown_linux_musl=musl-gcc sh packaging/linux/build-server.sh
```

It builds the two static binaries, checks them, and writes the packages to `target/packages`.
`--no-build` packages binaries already built, `--bin-dir DIR` packages a set built elsewhere (a
cross build, say), and `--out DIR` puts the packages elsewhere. On aarch64 the variable is
`CC_aarch64_unknown_linux_musl`.

The companion's schema lives in `server/migrations/`. CI checks that `server/src/db/schema.rs`
is exactly what `diesel_cli` generates from them.

## The apps

Each desktop app is an unprivileged client of the agent. To work on one without a tunnel, run the
fake agent (below) and point the app at it. The Android app has no agent: it runs the core itself
(below).

### Windows

The WinUI 3 app, its view models with their tests, and the C# agent client are in
`apps/windows/GrouPN.slnx`. It needs the .NET SDK that `apps/windows/global.json` names (10.0.4xx).
The app is unpackaged and self-contained, so it runs from its build folder.

```powershell
cd apps/windows
dotnet build GrouPN.slnx -warnaserror
dotnet test GrouPN.slnx
```

It finds the agent through `--agent-pipe NAME`, then `GROUPN_AGENT_PIPE`, then the agent
service's pipe.

### macOS

The menu-bar app is a Swift package in `apps/macos/GrouPN`, and the Swift agent client is
`apps/macos/AgentContract`. They need Xcode 26 or later, and run on macOS 15 or later.

```sh
swift build --package-path apps/macos/GrouPN
swift test --package-path apps/macos/GrouPN
sh apps/macos/GrouPN/make-app.sh
```

`make-app.sh` wraps the build in an ad-hoc signed `target/groupn-app/GrouPN.app`. The app finds
the agent through `--agent-socket PATH`, then `GROUPN_AGENT_SOCKET`, then the agent's socket;
`--agent-socket fake` means the fake agent's.

### Linux

The GTK app is two crates in the workspace: `apps/linux/core` (no GTK, tested on every OS) and
`apps/linux/app`. `install-local.sh` installs a build for the current user, with its menu entry
and icons:

```sh
cargo build -p groupn-linux
sh apps/linux/install-local.sh target/debug/groupn-linux --agent-socket fake
```

It finds the agent the same way as the macOS app.

### Android

The Gradle project is `apps/android`; the `mobile-core` crate it builds is `apps/mobile-core`. It
needs JDK 21 (Android Studio's own works), the Android SDK, NDK 28.2.13676358, the Rust targets
`aarch64-linux-android` and `x86_64-linux-android`, and cargo-ndk 4.1.2. Gradle builds the core's
`libmobile_core.so`, its Kotlin bindings and the notices itself:

```sh
cd apps/android
sh gradlew :app:assembleApkDebug :app:testApkDebugUnitTest :app:lintApkDebug
sh gradlew :app:connectedApkDebugAndroidTest   # with an emulator or a phone attached
```

There are two builds of the one source, with the same application id and version code:

- `apk` is the one releases carry. It has the permissions to install updates and, in the core, the
  code that finds a release (`mobile-core`'s `updater` feature).
- `play` is an app bundle for Google Play (`:app:bundlePlayRelease`), which updates its apps
  itself, so it has neither. It is not published yet, and stays an unsigned artifact of the release
  workflow's run.

`packaging/android/channel.sh` looks for both in a built file, and CI fails when the `play` bundle
has either:

```sh
sh packaging/android/channel.sh apk FILE.apk
sh packaging/android/channel.sh play FILE.aab
```

Debug builds carry both ABIs and install as **GrouPN dev** (`tech.mehran.groupn.debug`), beside
a release install. The release APK is arm64 only; the release workflow signs it with the GrouPN
Android key, and checks the certificate against `packaging/android/signing-cert.sha256`.

### iOS

The app is not released yet. `apps/ios/GrouPN` is the Xcode project, with the app and its VPN
extension; both are made of the Swift package `apps/ios/GrouPNKit`, which runs the `mobile-core`
crate. It needs Xcode 27 and the Rust targets `aarch64-apple-ios` and `aarch64-apple-ios-sim`. Build
the core first, and again after a change of it; what the script makes is not in git:

```sh
cd apps/ios
bash build-core.sh sim            # or: sim device
xcodebuild build -project GrouPN/GrouPN.xcodeproj -scheme GrouPN \
  -destination 'generic/platform=iOS Simulator' ARCHS=arm64 CODE_SIGNING_ALLOWED=NO
cd GrouPNKit
xcodebuild test -scheme GrouPNKit -destination 'platform=iOS Simulator,name=iPhone 17' ARCHS=arm64
```

The simulator runs no VPN extension, so there the app opens and gets no answer; the package's tests
run the extension's code with the real core. For an iPhone, put `DEVELOPMENT_TEAM = ` and your
team's id into `apps/ios/Local.xcconfig`, which git ignores, and pass it with `-xcconfig`. The
identifiers in the project belong to GrouPN: another team needs its own.

## The fake agent

`fake-agent` serves the agent's API on the same kind of endpoint, plays scripted states, and
touches no network, WireGuard or system settings. Its bundles hold no real keys.

```sh
cargo run -p fake-agent -- --scenario ready
```

- `--scenario`: `first-run` (the default), `ready`, `rules`, `connected`, `flaky`,
  `crash-loop`, `stale-stream`, `kept` or `hubs` (three hubs, for the Hubs page).
- `--connect-fails`: every connect ends down.
- `--admin-key FILE.pub`: the key its admin mode accepts.
- `--endpoint NAME`: another pipe name or socket path.

Its console changes the state while an app watches: type `help` for the commands. The sample
bundles are in `fake-agent/fixtures/`.

## The agent API

`proto/groupn/agent/v1/agent.proto` is the one contract between the apps and the agent. Rust
and C# generate their code from it at build time. Swift's generated code is checked in, and
`apps/macos/AgentContract/generate.sh` regenerates it; nothing needs `protoc` installed. Changes
within `v1` are additive only; raise `contract::CONTRACT_REVISION` with each one, then copy the
file into the Swift package and regenerate as [proto/README.md](../proto/README.md) describes.

## Interop tests

Some tests need outside binaries and are ignored by default:

```sh
SING_BOX_BIN=/path/to/sing-box cargo test -p transport -- --ignored
SING_BOX_BIN=/path/to/sing-box cargo test -p hub -- --ignored
WGFRAME_GO_BIN=/path/to/go/wgframe cargo test -p wgframe --test relay -- --ignored
```

The transport's tests run against sing-box 1.14, with keys and certificates they make
themselves; the REALITY ones reach a public site for the handshake. The hub's run sing-box 1.14.4
as a client against `groupn-hub`, over REALITY and the CDN origin, TCP and XUDP. The wgframe tests run
against the original Go implementation, and two of them idle past its 5-minute timeout.

## Installers

Each installer builds on its own system, with the steps in its README:
[Windows](../packaging/windows/README.md), [macOS](../packaging/macos/README.md),
[Linux](../packaging/linux/README.md). The release workflow,
`.github/workflows/release.yml`, builds all of them from a version tag.

Every installer carries `THIRD-PARTY-NOTICES.txt`. Its Rust part, `packaging/notices/rust.txt`,
is generated by cargo-about 0.9.3 from `Cargo.lock`, and CI fails once a dependency change makes
it stale. After changing dependencies, regenerate it:

```sh
cargo install cargo-about --version 0.9.3 --locked --features cli
sh packaging/notices/notices.sh generate
```

The installers' build scripts add the rest: the Swift packages and wireguard-go for macOS, and
WireGuardNT, wintun, the NuGet packages and the .NET runtime for Windows. The Android app's
notices are `notices.sh android`: the shared part, `packaging/notices/android.txt` (every library
of the version catalog, which `notices.sh check` enforces) and the license texts.

## Contributing

Bug reports and pull requests are welcome. For anything larger than a fix, open an issue first
to talk it through. Pull requests need the checks above to pass.
