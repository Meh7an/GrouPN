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

Peers, services and admin mode need the LAN path, so they are unavailable in the Internet
profile.

## My address and my services

**Change address** moves this device to another free address on `10.66.0.0/24`. The tunnel
restarts on the new address.

**This device's services** lists the services this device offers. Add one with its protocol, port and
name, and choose whether the other peers see it (announced) or not (hidden).

## Routing rules

**Rules** holds two lists:

- **Always via VPN:** these go through the hub even while GrouPN is off, and in the LAN profile.
- **Never via VPN:** these go direct even while connected.

A rule is a domain, an IPv4 address such as `203.0.113.7`, or an IPv4 range such as
`203.0.113.0/24`. A domain covers its subdomains too, unless you mark it exact. When two rules
overlap, the more specific one wins, and the same rule cannot be in both lists.

When GrouPN is off but has always rules, it says so ("Off · 3 rules active"). When the hub cannot
be reached, always rules go direct until it is back ("VPN down, rules bypassed").

Rules can be exported to a file and imported on another device. The file is plain text:

```text
groupn-rules/1
[always]
example.com
=intranet.example.org
203.0.113.0/24
[never]
198.51.100.7
```

`=` before a domain makes it exact. `#` starts a comment, and blank lines are ignored. An import
adds new rules to the end of their lists and shows the lines it skips.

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
| `groupn disconnect` | Disconnects; always rules keep working |
| `groupn profile lan\|internet\|full` | Changes the profile |
| `groupn exit reality\|cdn` | Changes the exit route |
| `groupn preview FILE` | Describes a bundle without importing it |
| `groupn import FILE [--profile P] [--connect]` | Imports a bundle as this device's profile |
| `groupn peers [--json]` | Every peer with its presence |
| `groupn services [--json]` | The services the peers announce |
| `groupn services local` | This device's own services |
| `groupn services add tcp/445=Files [--hidden]` | Adds a service on this device |
| `groupn services remove\|announce\|hide tcp/445` | Removes, shows or hides a service |
| `groupn address free` | The free host numbers |
| `groupn address request N [--yes]` | Moves this device to `10.66.0.N` |
| `groupn rules list` | Both rule lists |
| `groupn rules add always\|never VALUE [--exact]` | Adds a rule |
| `groupn rules update RULE [--to VALUE] [--list L] [--exact]` | Changes a rule's value or list |
| `groupn rules remove RULE` | Removes a rule |
| `groupn rules import FILE [--dry-run]` | Adds the rules from a rules file |
| `groupn rules export [FILE]` | Writes both lists as a rules file |
| `groupn diagnostics [--out FILE]` | Saves a diagnostics report; `-` prints it |
| `groupn admin ...` | Admin actions; see [admin.md](admin.md) |

`--endpoint` points `groupn` at another agent pipe or socket. `groupn help <command>` describes
each command.
