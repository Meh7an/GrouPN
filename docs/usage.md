# Using GrouPN

## First run

Your admin makes a bundle for this device: a `.groupn` file that holds its keys, its address
and the hub's settings. Keep it private, like a password. Open GrouPN, choose
**Import bundle**, pick the file, and choose **Import and connect** or **Import only**. A
bundle made for a phone is refused here; it belongs in the sing-box app on that phone.

On Windows the app lives in the notification area, on macOS in the menu bar, and on Linux in the
tray where the desktop has one. Every tray action is also in the main window.

## Connecting

The main window shows whether GrouPN is connected, with which profile and exit route, and since
when. Connect and disconnect from there or from the tray.

**Profiles** choose what goes through the VPN:

- **LAN:** your other devices only; the internet stays direct.
- **Internet:** all internet traffic, through the hub; your other devices are not reachable.
- **Full:** both.

**Exit routes** choose how the agent reaches the hub: **REALITY**, the default, or the **CDN
fallback** when the hub has one set up. Changing either while connected applies at once.

## Peers and services

**Peers** lists every device on the network, phones included, with whether it is online now,
its address and any subnets it publishes. Choose a peer to see its details and services.

**Services** lists what the peers offer, such as file shares or SSH, with the port, the
protocol and whether the hub could reach it. Copy an address or open a service from there.

Peers, changing your address, announcing your own services and admin mode ask the hub, so they
work only while connected in the LAN or Full profile. In the Internet profile they say the profile
does not reach the network, and while GrouPN is off they say you are not connected; nothing is
sent to the network meanwhile. The service list is the exception: in the Internet profile and
while off, `groupn services` shows the list saved at the last sync, with a note under it
(`saved list, as of 5m 0s ago`), and you can still change levels (below). A device that never
synced shows no services.

### Service levels

Each service has a level that says how far it stays reachable. **LAN** follows the profile: it is
reachable in LAN and Full while connected, not in Internet, and not while off. **Internet** is also
reachable in the Internet profile. **Full** is also reachable while GrouPN is off. The device that
offers a service sets the level it announces (`groupn services add tcp/445=Files@full`); you can
override it for yourself with `groupn services level PEER tcp/22 lan|internet|full`, and `default`
goes back to the announced one. The table shows the level that applies, and marks your own.

While off, services at the Full level stay reachable, and status says "off, 2 services kept".
Only those services' own addresses and ports are carried, through the tunnel; other addresses on
the network are not reachable while off, and the same holds for the Internet profile with
Internet-level services. The agent also keeps its own line to the hub's companion open for that,
which is not a service and not counted.

## My address and my services

**Change address** moves this device to another free address on `10.66.0.0/24`. The tunnel
restarts on the new address.

**This device's services** lists the services this device offers. Add one with its protocol, port and
name, and choose whether the other peers see it (announced) or not (hidden).

## Routing rules

**Rules** holds two lists:

- **Always via VPN:** these go through the hub even while GrouPN is off, and in the LAN profile.
- **Never via VPN:** these go direct even while connected.

A rule is a domain, an IPv4 address such as `203.0.113.7`, an IPv4 range such as
`203.0.113.0/24`, or an application (see below). A domain covers its subdomains too, unless you
mark it exact. When two domain or address rules overlap, the more specific one wins, and the same
rule cannot be in both lists.

When GrouPN is off but has always rules, it says so ("Off · 3 rules active"). When the hub cannot
be reached, always rules go direct until it is back ("VPN down, rules bypassed").

### Application rules

An application rule sends everything one application does through the VPN (always) or keeps it
direct (never). Write it as `app:` and the application's identifier, which is how the OS names the
program:

| OS | Identifier | Example |
| --- | --- | --- |
| Linux | The executable's path | `app:/usr/bin/firefox` |
| Windows | The executable's path | `app:C:\Program Files\Mozilla Firefox\firefox.exe` |
| macOS | The bundle ID, or the executable's path | `app:org.mozilla.firefox` |

```text
groupn rules add always app:/usr/bin/firefox
groupn rules add never app:com.apple.Safari
```

An identifier is 1 to 1024 characters, with no control characters and no space at either end. It
is compared as it is written: exactly on Linux and macOS, and on Windows without regard to case,
and with `/` and `\` taken as the same. So `C:\Apps\Foo.exe` and `c:/apps/foo.exe` are one rule
on any device, and the same application cannot be in both lists. Nothing else is kept about the
application: no name, no icon.

Application rules decide in this order, first match wins:

1. Pinned services (services kept at the Internet or Full level).
2. Application rules.
3. Domain and address rules, the more specific first.
4. The profile.

So an application set to *never* stays direct even when it visits a domain on the *always* list,
and an *always* application goes through the VPN in the LAN profile and while GrouPN is off. A
flow whose application cannot be found gets no application rule: the domain and address rules and
the profile decide for it.

On Windows and macOS the agent can only tell applications apart inside its own router. While at
least one *always* application rule exists, it therefore takes all of this device's traffic, even
while GrouPN is off or in the LAN profile, and sends everything no rule claims straight back out.
IPv6 is not used meanwhile, as in the Internet and Full profiles. The status says what it does:
"off, 2 app rules active". macOS has no way to find every application's flows without a network
extension, so there the setting is best-effort and the apps say so next to it. On Linux, the
agent marks an application's traffic by control group instead, and takes nothing else.

In this version the agent stores and lists application rules on every OS, but does not enforce
them yet: `groupn status` shows "app rules 2 stored, not enforced on this device yet", and
`groupn rules list` marks each one "(app, not enforced on this device yet)". The agent leaves them
out of what it routes until an update turns enforcement on for the OS, so they change nothing
now.

### Rules files

Rules can be exported to a file and imported on another device. The file is plain text:

```text
# GrouPN routing rules (groupn-rules/2)
[always]
example.com
=intranet.example.org
203.0.113.0/24
app:/usr/bin/firefox
[never]
198.51.100.7
app:C:\Program Files\Foo\foo.exe
```

`=` before a domain makes it exact. `app:` before a value makes it an application. `#` starts a
comment, and blank lines are ignored. An application line has no comment at its end, because a
path may hold `#`; put a comment on a line of its own. An import adds new rules to the end of
their lists and shows the lines it skips, each with its reason. A CRLF line end and a byte-order
mark are accepted.

`groupn-rules/2` is `groupn-rules/1` with the `app:` lines added, so a version 1 file imports as
it always did, and an import reads both alike. A device that only knows version 1 skips the `app:`
lines as invalid values and imports the rest.

A header may carry a profile for later versions, as in `[always profile=work]`. This version has
one profile: a header with no profile, or an empty one, is for it, and a section for a named
profile is skipped.

## Diagnostics

**Diagnostics** shows the agent's health checks: the tunnel, the stream to the hub, the exit
route, and whether a part keeps restarting. **Export diagnostics** saves a report to share when asking for
help: status, health, recent events and logs, with keys, IDs, tokens and the server's address
taken out.

## The command line

`groupn` drives the agent on this device. It needs the same rights as the app: an administrator
on Windows, or membership in the `groupn` group (`_groupn` on macOS).

| Command | Does |
| --- | --- |
| `groupn info` | The agent's version and API revision |
| `groupn status [--watch] [--json]` | The current status; `--watch` follows every change |
| `groupn connect [lan\|internet\|full] [reality\|cdn]` | Connects, with this profile and exit route or the stored ones |
| `groupn disconnect` | Disconnects; always rules and Full-level services keep working |
| `groupn profile lan\|internet\|full` | Changes the profile |
| `groupn exit reality\|cdn` | Changes the exit route |
| `groupn preview FILE` | Describes a bundle without importing it |
| `groupn import FILE [--profile P] [--connect]` | Imports a bundle as this device's profile |
| `groupn peers [--json]` | Every peer with its presence (LAN or Full) |
| `groupn services [--json]` | The services the peers announce, with levels; the saved list while off or in Internet |
| `groupn services level PEER tcp/22 lan\|internet\|full\|default` | Sets or clears your own level for a peer's service |
| `groupn services local` | This device's own services |
| `groupn services add tcp/445=Files[@full] [--hidden]` | Adds a service on this device, with the level peers get |
| `groupn services remove\|announce\|hide tcp/445` | Removes, shows or hides a service |
| `groupn address free` | The free host numbers |
| `groupn address request N [--yes]` | Moves this device to `10.66.0.N` |
| `groupn rules list` | Both rule lists; an application rule says how far this device enforces it |
| `groupn rules add always\|never VALUE [--exact]` | Adds a rule; `app:PATH` adds an application |
| `groupn rules update RULE [--to VALUE] [--list L] [--exact]` | Changes a rule's value or list |
| `groupn rules remove RULE` | Removes a rule |
| `groupn rules import FILE [--dry-run]` | Adds the rules from a rules file |
| `groupn rules export [FILE]` | Writes both lists as a rules file |
| `groupn diagnostics [--out FILE]` | Saves a diagnostics report; `-` prints it |
| `groupn admin ...` | Admin actions; see [admin.md](admin.md) |

`--endpoint` points `groupn` at another agent pipe or socket. `groupn help <command>` describes
each command.
