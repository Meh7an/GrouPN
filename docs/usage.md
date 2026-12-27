# Using GrouPN

## First run

Your admin makes a bundle for this device: a `.groupn` file that holds its keys, its address
and the hub's settings. Keep it private, like a password. Open GrouPN, choose
**Import bundle**, pick the file, and choose **Import and connect** or **Import only**. A
bundle made for a phone is refused here; it belongs in GrouPN on an Android phone
([android.md](android.md)) or in the sing-box app on an iPhone.

On Windows the app lives in the notification area, on macOS in the menu bar, and on Linux in the
tray where the desktop has one. Every tray action is also in the main window.

These pages write buttons and menus as the Windows app does. The macOS and Linux apps start most words
with a capital letter, as in **Import Bundle**.

## Connecting

The main window shows whether GrouPN is connected, with which profile and exit route, and since
when. Connect and disconnect from there or from the tray.

**Profiles** choose what goes through the VPN:

- **LAN:** your other devices only; the internet stays direct.
- **Internet:** all internet traffic, through the hub; your other devices are not reachable.
- **Full:** both.

**Exit routes** choose how the agent reaches the hub: **REALITY**, the default, or the **CDN
fallback** when the hub has one set up. Changing either while connected applies at once.

Service levels, routing rules for domains, addresses and applications, and the choice of network
adapter refine what the profile does: see [routing.md](routing.md).

## Several hubs

A device can join more than one hub. **More**, **Hubs** lists them, on Android too
([android.md](android.md#several-hubs)).

- **Add hub…** takes a bundle from another hub's admin. The review says whether it adds a hub or
  replaces the keys and address of one you have.
- **The selected hub** sets the profile, the exit route and the services you see. Pick another one
  on the page or in the tray. **Peers** lists the devices of every connected hub.
- **Other connected hubs** carry their own LAN and the rules that name them
  ([routing.md](routing.md#rules-for-one-hub)). Connect and disconnect each on its own.
- Two hubs on the same network range cannot be connected at once; the page says which to
  disconnect first.
- **Rename** changes the name on this device only. **Remove** deletes the hub's keys here; its
  rules stay and do nothing until you add the hub again. Select another hub before you remove the
  selected one.

With one hub, everything looks and works as it does without this page.

## Peers and services

**Peers** lists every device on the network, phones included, with whether it is online now,
its address and any subnets it publishes. Choose a peer to see its details and services.

With several hubs connected, the list holds the devices of all of them:

- A device that is on more than one of your hubs is one entry with all its addresses, each with its
  hub, also when the hubs call it by different names. Its page has a **Copy** for each address. This
  needs GrouPN 0.3.3 or later on the device and on both hubs; a phone with the sing-box app stays one
  entry per hub.
- The first address is the one the tray copies: the selected hub's, unless the device is online on
  another hub only.
- When a hub stops answering, the page says so and its peers show as **Unknown** until it answers.
  When you disconnect a hub, its peers leave the list.
- Search finds a device by any of its names or addresses, and by a hub's name.

**Services** lists what the peers offer, such as file shares or SSH, with the port, the
protocol, whether the hub could reach it, and its level: how far it stays reachable when the
profile changes or GrouPN is off ([routing.md](routing.md#service-levels)). Copy an address or
open a service from there. The services are the selected hub's.

Peers, changing your address, announcing your own services and admin mode ask the hub, so they
work only while connected in the LAN or Full profile. In the Internet profile they say the profile
does not reach the network, and while GrouPN is off they say you are not connected; nothing is
sent to the network meanwhile. The service list is the exception: in the Internet profile and
while off, it is the list saved at the last sync. **Peers** still lists the devices of your other
connected hubs then.

## Reaching a peer by its name

A peer answers to the name **Peers** shows for it, wherever you would type its address:
`ssh royalmac`, `http://nas:8080` or `\\nas\files`. This device's own name works too. The admin sets
the names on the hub, and can give a peer more names than its own
([admin.md](admin.md#what-an-admin-can-do)); there is nothing to set up here. This needs a GrouPN newer than
0.3.4 on the device. The hub needs nothing for a peer's own name, and a version newer than 0.3.4 for
names set by hand.

| Name | Leads to |
| --- | --- |
| `nas` | The selected hub's `nas`, else the first other connected hub that has one |
| `nas.groupn.internal` | The same device |
| `nas.home.groupn.internal` | The `nas` of the hub this device calls `home` |

- A device that is on several of your hubs is reached where it is online, as **Peers** shows it.
- Names answer while a connected hub carries its peers: in LAN and Full, and for every other
  connected hub. In the Internet profile and while off, the selected hub's peers answer only when they
  have a service that is kept there ([routing.md](routing.md#service-levels)).
- `localhost`, `wpad` and `isatap` never lead to a peer by their short name.
- The agent answers these names itself and never passes them on to another DNS server, also when
  nobody has the name.

What each system does with a short name:

| System | Short names |
| --- | --- |
| Windows | Work, also when the home network has a device of the same name |
| Linux with systemd 259 or later (Ubuntu 26.04, Fedora) | The same |
| macOS | Work. The Mac asks the network it is on, or another VPN such as Tailscale, first: that one sees the name, and wins when it has a device of the same name. Use `nas.groupn.internal` there |
| Android | Work, unless **Private DNS** is set to one provider: then no peer has a name |
| Debian 13 | Only names with `.groupn.internal` work, and only with the `systemd-resolved` package installed |

A program that does its own DNS, such as a browser with secure DNS set to one provider, may not ask
the system and then finds no peer.

On Windows, macOS and Linux the app shows the names that work now:

- **Peers** has the names set by hand under each device, and finds a device by any of them.
- A peer's page lists all its names under **Names**, each with a **Copy**. A short name that leads to
  another device shows as the full name instead, with the reason.
- **Copy peer name** in the tray or menu bar menu copies the name of a peer, and **Copy my name** in
  the menu on **Status** the name others reach this device by.

Where only names with `.groupn.internal` work, the app shows and copies those. Where none works, it
shows addresses only.

`groupn names` lists every device's names with the address they lead to, and marks those set by hand.

## Local network

Devices on the same network reach each other without the hub, which is faster; the traffic stays
encrypted. A peer reached that way says **Local network** after **Online**, and its page shows it
under **Path**. When the network between the two goes away, their traffic goes through the hub again
within seconds. Both devices and the hub need 0.3.2 or later.

**Settings**, **Local network** (**Preferences** on Linux) turns this off for all hubs. Traffic between
the devices can then pause for a few seconds. The same place says why it is not used: a hub that has it
turned off or needs a newer version, or something on this device. It is on by default, except on a
Linux device that updated from 0.3.1 or older. There, look at your firewall rules first: those that name
`groupn` do not cover this link ([admin.md](admin.md#devices-on-one-lan)).

## My address and my services

**Change my address…**, in the menu beside the address on **Status**, moves this device to another free
address of the selected hub's network, such as `10.66.0.0/24`. The tunnel restarts on the new address.

**This device's services** lists the services this device offers. Add one with its protocol, port,
name and the access peers get, and choose whether the other peers see it (announced) or not
(hidden).

## Routing rules

**Rules** holds two lists, **Always via VPN** and **Never via VPN**, of domains, addresses,
applications and ports. How they work, what each OS can enforce, adapter rules and rules files are in
[routing.md](routing.md).

## Updates

GrouPN installs new releases by itself and keeps the connection through an upgrade; turn that off
in **Settings** (**Preferences** on Linux), **Updates**. See [updates.md](updates.md).

## Diagnostics

**Diagnostics** shows the agent's health checks: the tunnel, the stream to the hub, the exit
route, and whether a part keeps restarting. **Export diagnostics** saves a report to share when asking for
help: status, health, recent events and logs, with keys, IDs, tokens, the server's address and
the names of the sites traffic went to taken out. The events and logs it holds begin at the
agent's last start.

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
| `groupn import FILE [--profile P] [--connect] [--name NAME]` | Imports a bundle: adds its hub under this name, or replaces the keys and address of one you have |
| `groupn profiles [list [--json]]` | The hubs this device has joined, the selected one first |
| `groupn profiles connect\|disconnect\|select\|remove HUB` | Connects, disconnects, selects or removes one hub, by its name |
| `groupn profiles rename HUB NAME` | Renames a hub on this device |
| `groupn peers [--json]` | The peers of every connected hub with their presence, a device on several hubs once with each address; with `--json`, the selected hub's peers (LAN or Full) |
| `groupn names [--json]` | The names this device and its hubs' peers are reached by, with their addresses |
| `groupn services [--json]` | The services the peers announce, with levels; the saved list while off or in Internet |
| `groupn services level PEER tcp/22 lan\|internet\|full\|default [--via HUB]` | Sets or clears your own level for a peer's service, for every hub or for one |
| `groupn services local` | This device's own services |
| `groupn services add tcp/445=Files[@full] [--hidden]` | Adds a service on this device, with the level peers get |
| `groupn services remove\|announce\|hide tcp/445` | Removes, shows or hides a service |
| `groupn address free` | The free host numbers |
| `groupn address request N [--yes]` | Moves this device to host number N of the hub's network, as in `10.66.0.N` |
| `groupn rules list` | Both rule lists; an application rule says how far this device enforces it |
| `groupn rules add always\|never VALUE [--exact] [--via HUB]` | Adds a rule; `app:PATH` adds an application, `tcp/443` ports; `--via` sends an always rule through one hub |
| `groupn rules update RULE [--to VALUE] [--list L] [--exact] [--via HUB\|--via-selected]` | Changes a rule's value, list or hub |
| `groupn rules remove RULE` | Removes a rule |
| `groupn rules import FILE [--dry-run]` | Adds the rules from a rules file, and sets its adapter rules and the adapters applications prefer |
| `groupn rules export [FILE]` | Writes both lists, the adapter rules and the adapters applications prefer, as a rules file |
| `groupn adapters list [--json]` | The adapters with each one's rule and state, and whether this device enforces the rules |
| `groupn adapters prefer ADAPTER N` | Tries the adapter first, lower N before higher |
| `groupn adapters never ADAPTER` | Never uses the adapter for the tunnel or direct traffic |
| `groupn adapters auto ADAPTER` | Takes the adapter's rule away |
| `groupn adapters app list` | The applications that prefer adapters of their own, and which one each uses now |
| `groupn adapters app set app:NAME ADAPTER...` | Has one application use the first of these adapters that works ([routing.md](routing.md#adapters-for-one-application)) |
| `groupn adapters app clear app:NAME` | Has the application follow the device's order again |
| `groupn run [--via-vpn\|--via HUB\|--direct] -- APP [ARGS]` | Linux: starts an application in the group of its application rule's list, or of the flag's |
| `groupn lan-direct on\|off` | Lets this device and others on the same local network reach each other without the hub, or not; `status` shows who is direct. See [admin.md](admin.md#devices-on-one-lan) for firewall rules |
| `groupn update [on\|off\|check]` | How automatic updates stand; turns them on or off; checks now |
| `groupn diagnostics [--out FILE]` | Saves a diagnostics report; `-` prints it |
| `groupn admin ...` | Admin actions; see [admin.md](admin.md) |
| `groupn hub survey HOST` | Looks at a server over SSH and changes nothing; see [new-hub.md](new-hub.md#look-first) |
| `groupn hub setup HOST` | Sets up a hub on a server over SSH, or upgrades one; see [new-hub.md](new-hub.md#set-it-up) and [runbook.md](runbook.md#upgrading-the-hub) |

The `hub` commands use your own `ssh` and need neither the agent nor these rights.

`--endpoint` points `groupn` at another agent pipe or socket. `groupn help <command>` describes
each command.
