# Windows installer

`build.ps1` builds one MSI per architecture, `GrouPN-<version>-x64.msi` or
`GrouPN-<version>-arm64.msi`, with WiX 7 (`WixToolset.Sdk` through NuGet). The version comes from
`agent/Cargo.toml`. The MSI installs, per machine:

- `C:\Program Files\GrouPN\`: `groupn-agent.exe`, `groupn-keeper.exe`, `groupn.exe`,
  `wireguard.dll` (WireGuardNT 1.1) and `wintun.dll` (0.14.1), with `LICENSE-MIT`,
  `LICENSE-APACHE` and `THIRD-PARTY-NOTICES.txt`. The folder goes on the system `PATH`.
- `C:\Program Files\GrouPN\app\<version>\`: the app, self-contained (.NET and the Windows App SDK
  inside). Each version gets a fresh folder, since an upgrade would keep installed files whose
  version is not older and mix two trimmed builds.
- The `GrouPNAgent` service: LocalSystem, automatic start, restarted 5 s after a failure (three
  times, counted over a day), as `groupn-agent install` registers it.
- The `GrouPNKeeper` service, set up the same way: it creates and holds the "GrouPN" and
  "GrouPN Router" adapters for the agent, so they outlive the agent's restart in an upgrade.
  Only the agent may talk to it, over a pipe only SYSTEM can open.
- A Start menu entry, and the app starting at sign-in for every user (HKLM `Run`), in the tray
  without its window (`--tray`).

The DLLs install drivers, so the MSI must match the machine: x64 for Intel and AMD, arm64 for
ARM.

## Building

On Windows (x64 or ARM64), from the repository:

- Visual Studio Build Tools with the C++ tools for the target (x64 or ARM64) and, for ARM64,
  the C++ Clang tools (aws-lc needs `clang-cl`). The script finds them through `vswhere`.
- Rust from `rust-toolchain.toml`, with the target added:
  `rustup target add x86_64-pc-windows-msvc` or `aarch64-pc-windows-msvc`.
- The .NET SDK that `apps/windows/global.json` names, on `PATH` or in
  `%LOCALAPPDATA%\Microsoft\dotnet`.
- The two official zips, unpacked as they come into one folder, so that
  `wireguard-nt\bin\<amd64|arm64>\wireguard.dll` and `wintun\bin\<amd64|arm64>\wintun.dll` are
  inside it:
  - `wireguard-nt-1.1.zip` from download.wireguard.com/wireguard-nt/, SHA-256
    `dceb30a9bc4be48cce0f74160fc88a585a2c2627366e8f846fc6658f9038dace`;
  - `wintun-0.14.1.zip` from www.wintun.net, SHA-256
    `07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51`.

```powershell
.\packaging\windows\build.ps1 -Arch arm64 -DllFolder C:\path\to\dlls
```

The script checks each DLL against its pinned SHA-256 and stops on a mismatch; it downloads
nothing but the NuGet packages that `dotnet` restores. The MSI and a `stage-<arch>` folder go to
`packaging\windows\out\`, and the script prints the MSI's SHA-256.

WiX 7 is under the Open Source Maintenance Fee EULA, accepted in `GrouPN.wixproj`
(`AcceptEula`). The fee applies to revenue-generating use by organisations with US$10,000 or
more a year in revenue; see docs.firegiant.com/wix/osmf/.

## Installing

Double-click the MSI, choose Next and Install, and answer the UAC prompt. It shows "unknown
publisher", since the MSI is not signed. The last page's "Launch GrouPN" box starts the app.

A downloaded MSI carries no signature, so Windows asks first:

- SmartScreen's "Windows protected your PC": choose **More info**, then **Run anyway**.
- Where SmartScreen does not check the file, "Open File - Security Warning" with "Unknown
  Publisher" instead: choose **Run**.

Unattended, from an elevated terminal:

```powershell
msiexec /i GrouPN-0.1.0-x64.msi /qn /norestart /l*v install.log
```

Always pass `/norestart` to a quiet install: without it, Windows Installer restarts the machine
by itself when it finds files in use.

## Upgrading

Run the newer MSI the same way. It replaces the installed version in place, including a rebuild
of the same version; `agent.json` and the logs stay. The connection stays too (M1.2):

- The old agent keeps running while the files are copied: its program file is moved aside to
  `groupn-agent.exe.old` first (Windows lets a running program's file be renamed), and deleted
  once the install commits. Restart Manager is off for the package, so it does not stop the
  agent for its file. Once the files are in and the keeper runs, `groupn-agent restart` (the new
  program) writes a marker in `C:\ProgramData\GrouPN\run`, stops the old agent and starts the
  new one, waiting in 50 ms steps. The marker tells the old agent to hand over: it leaves both adapters,
  their addresses, routes and name rules with the keeper, and the new agent takes them over, so
  TCP sessions over the overlay (RDP among them) ride out a gap of a second or two.
- The new agent must mark itself ready (`groupn-agent await-ready`: up to 60 s while its start
  makes progress, given up at once when it exits), or the install fails and Windows Installer
  rolls back to the old version, which takes the adapters back. The old product is removed only
  after the new one is in (`MajorUpgrade` after `InstallExecute`), so a failure at any point
  leaves the old version installed and connected.
- A running app is closed for its files; the new agent starts it again in the tray, in each
  signed-in session that had it, once the installer is done.
- The keeper is not restarted: `groupn-keeper.exe` carries its own file version
  (`keeper/Cargo.toml`), and Windows Installer replaces it only when that version rises. Raise
  it with any change to the keeper or to the DLLs. That upgrade stops the keeper first, so it has
  the old gap once (TCP sessions over the overlay drop), and its release notes say so.

An upgrade from 0.1.x has the old gap once as well: those agents know no hand-over.

## Uninstalling

Settings > Apps > Installed apps > GrouPN > Uninstall, or elevated:

```powershell
msiexec /x GrouPN-0.1.0-x64.msi /qn /norestart
```

A running app is ended first. The services are stopped and removed, then the files, the Start menu
entry, the `Run` value and the `PATH` entry. `C:\ProgramData\GrouPN` stays: `agent.json` (this device's keys, address,
rules and services) and the logs, so a reinstall keeps the device as it was. The WireGuardNT and
wintun drivers stay in the driver store, which the WireGuard app shares.

## Purging

To delete the kept folder as well, uninstall with `PURGE=1` (elevated):

```powershell
msiexec /x GrouPN-0.1.0-x64.msi PURGE=1 /qn /norestart
```

It runs `groupn-agent purge` after the service stops and before the files go. Apps > Installed
apps cannot pass it. Without the MSI file, purge first, then uninstall from Settings:

```powershell
sc.exe stop GrouPNAgent
sc.exe stop GrouPNKeeper
& 'C:\Program Files\GrouPN\groupn-agent.exe' purge
```
