# Routing

The profile decides what goes through the VPN by default ([usage.md](usage.md#connecting)). On top
of it, GrouPN has these kinds of settings, which decide in this order, first match wins:

1. **Service levels:** a peer's service stays reachable in the Internet profile or while GrouPN is
   off ([below](#service-levels)).
2. **Application rules:** everything one application does goes through the VPN or stays direct
   ([below](#application-rules)).
3. **Domain and address rules,** the more specific first ([below](#domain-and-address-rules)).
4. **Port rules,** the narrower range first ([below](#port-rules)).
5. **The profile.**

On a device that has joined several hubs, an *always* rule may name the hub it goes through
([below](#rules-for-one-hub)); that changes where its traffic leaves, not the order above.

**Adapter rules** then decide which network adapter the result leaves by, the tunnel's included
([below](#network-adapters)). One application may prefer adapters of its own over them
([below](#adapters-for-one-application)).

## What each OS does

Some of this cannot be done fully without parts GrouPN does not have (a driver on Windows, a network
extension on macOS). Where a setting is best-effort, the app says so next to it, and so do
`groupn status`, `groupn rules list` and `groupn adapters list`.

| Setting | Linux | Windows | macOS |
| --- | --- | --- | --- |
| Service levels | Exact | Exact | Exact |
| Application rules | Exact, for programs started through `groupn run` or the app menu | Best-effort: some short or send-and-forget connections miss their rule | Best-effort, as Windows; Safari and other web views cannot have a rule of their own |
| Adapter rules | Enforced | Enforced | Best-effort: another VPN set to take all traffic can override them |
| Adapters for one application | Exact, for programs started through `groupn run` or the app menu | Best-effort: a connection that application rules would miss uses the device's order | Best-effort, as Windows; not for Safari and other web views |

Where an agent cannot act on a setting at all, it keeps the setting and says so: `groupn status`
shows "app rules 2 stored, not enforced on this device yet", and the app shows "App rules are
saved, but this device does not apply them yet." The setting is not lost, and takes effect on a
device or a version that can enforce it.

## Service levels

Each service has a level that says how far it stays reachable:

- **LAN** follows the profile: reachable in LAN and Full while connected, not in Internet, and not
  while off. Every service starts at this level.
- **Internet** is also reachable in the Internet profile.
- **Full** is also reachable while GrouPN is off.

The device that offers a service sets the level it announces; each device can override it for
itself, and its own choice wins.

- **In the app:** on Services, a peer's service has a menu with the levels for this device ("Follows
  the profile", "Also in the Internet profile", "Always, even while GrouPN is off") and the
  announced default. This device's own service dialog sets **Access for peers**, the level it
  announces.
- **On the command line:** `groupn services add tcp/445=Files@full` announces a level;
  `groupn services level PEER tcp/22 lan|internet|full` overrides it here, and `default` goes back
  to the announced one. `groupn services` shows the level that applies and marks your own.

While off, services at the Full level stay reachable, and the status says "off, 2 services kept".
Only those services' own addresses and ports are carried, through the tunnel; other addresses on
the network are not reachable while off, and the same holds for the Internet profile with
Internet-level services. The agent also keeps its own line to the hub's companion open for that,
which is not a service and not counted.

In the Internet profile and while off, the service list is the one saved at the last sync, with a
note under it (`saved list, as of 5m 0s ago`), and levels can still be changed. A device that
never synced shows no services. A service the peer withdraws, or a peer that is revoked, loses its
level at the next sync.

On a device with several hubs, a level is for every hub unless you name one:
`groupn services level PEER tcp/22 full --via work` acts while `work` is the selected hub, and
comes before a level set without `--via`. The two are kept apart, so `default --via work` clears
only that one. A level for a hub that is not selected is taken as you type it, since its services
are not known then. In the apps, a service's menu has **Only while work is selected**: ticking it moves
the level to that hub, and unticking it moves it back to every hub.

## Domain and address rules

**Rules** holds two lists:

- **Always via VPN:** these go through the hub even while GrouPN is off, and in the LAN profile.
- **Never via VPN:** these go direct even while connected.

A rule is a domain, an IPv4 address such as `203.0.113.7`, an IPv4 range such as
`203.0.113.0/24`, or an application ([below](#application-rules)). A domain covers its subdomains
too, unless you mark it exact. When two domain or address rules overlap, the more specific one
wins, and the same rule cannot be in both lists.

When GrouPN is off but has always rules, it says so ("Off · 3 rules active"). When the hub cannot
be reached, always rules go direct until it is back ("VPN down, rules bypassed"). One connection
through the hub that fails or takes over 5 seconds is not enough for that: the agent first asks
the hub for a handshake of its own, and the hub counts as unreachable only if that fails too.
Connections that fail meanwhile share that one check.

## Port rules

A port rule matches everything sent to a port, or to a range of ports, on the internet: `tcp/443`
or `udp/50000-65535`. It decides after every other rule, so a domain, an address or an application
on the other list wins over it, and of two port rules that overlap the narrower one wins. Private
addresses are left out: a port rule never touches your own network or a hub's.

```text
groupn rules add always udp/50000-65535
```

Unlike a domain or an address, a port says nothing about where a connection goes, so the agent has
to see them all. While an *always* port rule exists it takes all of this device's traffic, on every
OS and even while GrouPN is off, and sends what no rule claims straight back out.

## Rules for one hub

An *always* rule goes through whichever hub is selected. On a device that has joined several, it may
name one instead, and then goes through that hub whichever is selected:

```text
groupn rules add always app:com.hnc.Discord --via work
groupn rules update app:com.hnc.Discord --via home
groupn rules update app:com.hnc.Discord --via-selected
```

`groupn rules list` shows the hub after the rule (`via work`). Any always rule can name one:
applications, domains, addresses and ports. A *never* rule goes direct, so it cannot.

**In the app:** with several hubs, the rule forms have a **Through** field: the selected hub, or one
hub by name. Each row on Rules says which hub its rule uses, and why the rule is skipped or does
nothing. On Android, application rules have no hub: Android gives a VPN one application list.

- **The hub is not connected.** The rule needs only the hub's exit, so the agent holds that open and
  leaves the hub's network off. The hub still shows as off, and its peers are not reachable.
- **The hub cannot be reached.** The rule is skipped until it can, and its traffic goes as if the
  rule did not exist: through another rule that matches, or as the profile says. This is unlike a
  rule that names no hub, which goes direct while the selected hub is down.
- **The hub is renamed.** Nothing changes: the rule holds the hub itself, not its name.
- **The hub is removed.** The rule stays on its list, marked INACTIVE, and does nothing until that
  hub's bundle is imported again.

An application's name lookups are made by the OS, not by the application, so an application rule
does not cover them. An application that must not have its names looked up through the selected hub
needs a domain rule for them too.

## Application rules

An application rule sends everything one application does through the VPN (always) or keeps it
direct (never). So an application set to *never* stays direct even when it visits a domain on the
*always* list, and an *always* application goes through the VPN in the LAN profile and while
GrouPN is off. A connection whose application cannot be found gets no application rule: the
domain and address rules and the profile decide for it.

**In the app:** on Rules, **Add rule** offers **App…**, which lists the applications on this
device and those running now, with a search, and **Browse…** for a program that is not listed. The
list shows each application with its icon and name, and its path or bundle ID below. The **Apps**
filter shows only application rules. A note on Rules says how far this device enforces them.

**On the command line,** write the rule as `app:` and the application's identifier, which is how
the OS names the program:

| OS | Identifier | Example |
| --- | --- | --- |
| Linux | The executable's path | `app:/usr/bin/firefox` |
| Windows | The executable's path | `app:C:\Program Files\Mozilla Firefox\firefox.exe` |
| macOS | The bundle ID, the application's path, or an executable's path | `app:org.mozilla.firefox` |

```text
groupn rules add always app:/usr/bin/firefox
groupn rules add never app:com.apple.Safari
```

An identifier is 1 to 1024 characters, with no control characters and no space at either end. It
is compared as it is written: exactly on Linux and macOS, and on Windows without regard to case,
and with `/` and `\` taken as the same. So `C:\Apps\Foo.exe` and `c:/apps/foo.exe` are one rule
on any device, and the same application cannot be in both lists. Nothing else is kept about the
application: no name, no icon.

On Windows and macOS the agent can only tell applications apart inside its own router. While at
least one *always* application rule exists, it therefore takes all of this device's traffic, even
while GrouPN is off or in the LAN profile, and sends everything no rule claims straight back out.
IPv6 is not used meanwhile, as in the Internet and Full profiles. The status says what it does:
"off, 2 app rules active". On Linux, the agent marks an application's traffic by control group
instead, and takes nothing else.

Where an agent cannot enforce a rule at all, `groupn rules list` marks it "NOT ENFORCEABLE" and
`groupn status` counts it ("1 cannot be enforced here"); it stays stored and shared, and changes
nothing on that device (a rule for Safari on macOS, see below).

### On Linux: start the application with `groupn run`

Linux cannot tell which program opened a connection after the fact, so the agent keeps two
control groups (cgroups), one for each list, and one more for each hub that an application rule
names, and marks every packet of a group. A program is in a group because it was started in it,
and `groupn run` does that:

```text
groupn run -- firefox                  # the rule for firefox picks the list
groupn run --via-vpn -- firefox        # always, whatever the profile says
groupn run --direct -- curl https://example.com
groupn run --via work -- curl https://example.com     # always, through that hub
```

Each hub that an application rule names has a group of its own beside the two. A program stays in
the group it was started in, so after you change which hub its rule names, quit it and start it
again.

`groupn run` finds the program on `PATH` the way a shell does, follows symlinks, and looks for
an `app:` rule that names it (by the path it was found at, or the path that points to). Without
a flag the rule chooses the list; a program with no rule is refused and the message says how to
add one. A flag chooses the list itself, but it must not contradict the program's own rule
(change the rule first), and the list must hold at least one application rule: the rules are
what the agent marks traffic for. The agent needs a profile imported, since the rules act only
with one.

What to know:

- The program keeps its group for as long as it lives, and so do the programs it starts. A group
  belongs to a list, not to one application: while any application rule is in the list, all of
  the group's traffic is marked, whatever the program. Changing or removing one rule does not
  move a program that is running; restart it to change its group. Once a list's last application
  rule is gone, its group is no longer marked, and what still runs in it follows the profile.
- A program that is already running is not moved. Quit it and start it again, from the app menu
  or with `groupn run`; the app's Rules view says "Running now" while it runs outside its group.
- Apps opened from the app menu, the dock or a file follow their rule too. For each app rule
  whose program an app menu entry starts, the GrouPN app writes a copy of that entry to
  `~/.local/share/applications/` under the same name, so it takes the original's place. Each
  command in the copy runs the program through `groupn run --from-desktop`, D-Bus activation is
  off (it would skip the command), and the key `X-GrouPN-Rule` marks the file as GrouPN's. The
  app writes, updates and removes these copies as the rules change, each time it reads them (at
  start and after every change), and never touches a file without that key. Only the user who
  runs the app gets them. With `--from-desktop`, an *always* app that cannot be placed (the
  agent is stopped, or its rule is gone) does not open, and a *never* app, or one with only
  [adapters of its own](#adapters-for-one-application), opens outside the group; the reason goes
  to the journal (`journalctl --user`). It also waits up to half a second for the desktop to move
  the new process into its own unit (GNOME Shell does that just after a start), so the agent's
  placement comes last.
- A program with no app menu entry shows "Start it with groupn run -- NAME" in the picker, with
  a button to copy the command.
- A program started some other way (a shortcut file of its own, another program) is in no group
  and follows the domain and address rules and the profile, as before.
- Snap apps are not held by a rule yet: snapd moves a Snap app into its own group as it starts.
  The app says so on the rule's row and writes no copy for it.
- Rules are matched by the executable's path, exactly. A rule for `/usr/bin/firefox` does not
  match a copy at another path, and a program that starts another through a different path
  keeps the group of its parent anyway.
- An *always* application keeps the tunnel and the exit up while GrouPN is off or in the LAN
  profile ("off, 1 app rule active"), and everything it sends goes through the VPN, IPv6
  included, which the VPN does not carry: such connections are refused so the program uses
  IPv4. A *never* application keeps to the physical network whatever the profile says.
- Names on the rule lists are answered with stand-in addresses that lead into the router, even
  for a *never* application. The router finds the application's group for such a connection and
  sends it by the same rule, so a name on the *always* list does not pull a *never* application
  into the VPN.
- The agent needs `nft` (nftables), `ip` (iproute2) and cgroup v2, which every current
  distribution has. It makes `/sys/fs/cgroup/groupn-never` and `groupn-always`, a
  `groupn-always-` group with the start of the hub's key (16 hex digits) for each hub a rule
  names, a table named `groupn_apps`, and `ip` rules with priorities 4750 to 4752 and tables 4752
  and 4753. If it
  cannot (no `nft` or `ip`, no cgroup v2), the change that needed them is refused, and the
  rules and the tunnel stay as they were (see below).
- An *always* group fails closed. Its table holds a blackhole default route behind the route
  into the tunnel, so when the tunnel is gone, because the agent was killed or crashed, the
  group's traffic is dropped, never sent past the VPN. After a crash those programs have no
  network until the agent starts again (systemd restarts it within seconds; the new start takes
  over the marks and brings the tunnel back, and if it stays down the group stays blocked).
  An orderly stop is different: `systemctl stop groupn-agent`, or removing the last *always*
  application rule, takes the table, the rules, the routes and the blackhole away, and the
  group's programs follow the profile again (a group that still holds a running program stays
  as an empty, unmarked directory until it ends). A *never* group has nothing to hold: after a
  crash it keeps using the physical network, as it always does. To clear a crash by hand, start
  the agent once and stop it, or delete the rule with `ip rule del priority 4752`. While the
  agent is running and only the exit is down, nothing changes: the agent sends the group's flows
  direct until the exit is back ("VPN down, rules bypassed"), as it does for any *always* rule.
  A restart of the service (`systemctl restart groupn-agent`) keeps the marks working with at
  most a short gap, and an upgrade keeps them without one ([updates.md](updates.md)).
- A change of the rules (`rules add`, `update`, `remove`, `import`) takes effect only once the
  system has applied it. When it cannot, nothing changes: the agent puts the previous rules back,
  applies them again, and the command fails with the reason, for example `groupn: refused: could
  not apply the rules: setting the TUN's routes and DNS failed: nft is not installed; the
  previous rules are back`. If putting the old rules back fails too, the message says so, and
  the status shows what the agent still holds. Install the missing tool, then repeat the change.
- When the system cannot apply the rules the agent holds, whether after such a double failure or
  for any later change (the tool vanished, the TUN could not be set up), `groupn status` says so
  while it stays connected: `router tun  down` and `router      not applied: <the reason>`. The
  agent does not wait for you: it applies the current rules and plan again after 3 seconds, then
  6, 12, 24 and every 30 seconds, until it works (install the tool and it repairs itself within
  the next try, at most about 30 seconds later). The connection stays up meanwhile. A change of
  the rules, or of the profile, starts the schedule over, and disconnecting ends it. The reason
  is logged once, and so is the repair.
- If the TUN is lost while the agent runs (`ip link del groupn-router`, or the TUN fails), the
  agent opens it again within a moment. Meanwhile the marks, the `ip` rules and the *always*
  blackhole stay, so an *always* program is blocked until the TUN is back and a *never* program
  keeps its marks; nothing leaks in that gap, and nothing is removed and added again.
- An application's name lookups go to systemd-resolved over loopback, and resolved asks the
  physical network's DNS from a socket bound to the physical link, so they are not marked and
  never reach the TUN by route. A *never* application's lookups are answered on the physical
  network, as it should be; an *always* application's lookups are too (its connections go
  through the VPN, the lookups do not), except for the names on the rule lists, which the
  router answers.
- With reverse-path filtering in strict mode (`net.ipv4.conf.all.rp_filter=1`), the replies to
  an *always* application may be dropped while GrouPN is off or in the LAN profile. The agent
  already logs a warning for strict mode; loose mode (`2`) is the setting it needs.

### On Windows: name the program by its path

Windows has no way to mark one program's traffic, so the agent looks each new connection up:
the router asks the system which process holds the socket the connection came from, reads that
process' executable path, and decides by the rule that names it. `groupn run` is for Linux only
(the agent refuses it on Windows); start the program as usual.

```text
groupn rules add always "app:C:\Program Files\Foo\foo.exe"
groupn rules add never "app:C:\Tools\sync.exe"
```

The rule names the executable's full path, in the form Windows gives it (`C:\...`, the DOS
path). Case does not matter and `/` is the same as `\`, so `c:/program files/foo/foo.exe` is the
same rule. A different copy of the program is a different application, and a program that
starts helpers from its own file (a browser) has them all matched by the one path. Services
that share `svchost.exe` share one rule.

The app's picker lists the Start menu's applications (a shortcut is followed to its program),
the programs running now, and **Browse…** for any `.exe`. Store apps are listed only while they
run, and their path changes when the Store updates them, so a rule for one stops matching after
an update: the rule's row says so, and the rule has to be added again.

What to know:

- It is best-effort, and says so: `groupn status` shows "app rules 2 stored, 2 active
  (best-effort)" and `groupn rules list` marks each application rule "(app, best-effort)". A
  connection whose program the agent cannot find follows the domain and address rules and the
  profile, as if no application rule existed. Expect these misses: UDP that a program sends and
  forgets without waiting for an answer, which no table shows; very short TCP connections, most
  of all from many threads at once, that close before the lookup (about one in four in a burst
  of 16 threads in an early lab, not seen in a later one); and programs the agent is not allowed
  to open (the System process, and, with the agent started by hand rather than as the service,
  other users' and protected ones). The program is looked up at once and again 2, 10, 50 and
  250 ms later, so a connection that is not found waits up to a quarter of a second before it
  goes on.
- While an *always* application rule exists the agent takes all of the device's traffic into its
  router, also while GrouPN is off or in the LAN profile, and sends everything no rule claims
  straight back out on the physical network. All of that traffic passes the agent's userspace
  router, which costs some speed (the lab kept 0.45 to 0.80 of the physical rate on a Windows
  VM, above 1 Gbps). The router carries only TCP and UDP: `ping` and other protocols do not work
  meanwhile, as in the Internet and Full profiles, and IPv6 is not used, so programs fall back
  to IPv4. A *never* rule alone takes nothing while GrouPN is off or in the LAN profile, since
  nothing goes through the VPN there anyway.
- Connections that were open before the capture started (the first *always* rule) may be reset
  once; the program connects again. Removing the last *always* application rule, turning
  enforcement off or disconnecting gives back the routes and name resolution the device had. If
  the agent crashes on Windows, its adapter goes with it and so do the routes into it: all
  traffic, the *always* applications' too, goes straight out on the physical network until the
  next start of the agent, which removes what is left or takes it over.
- Windows keeps using the physical path for a new connection to an address it used on the
  physical path a few seconds before, even when a route into the agent's adapter was added for
  it (seen in an early lab with `/32` routes, and not seen again with the capture routes of
  application rules). A rule can therefore fail to take hold for the first
  connections to an address that was in use just before the capture began or the rule changed. A
  fresh address takes the route at once.
- The agent's own traffic (the tunnel to the hub, the updater, the companion) does not loop into
  the router: the exit's address stays on the physical path, and every connection the router
  makes itself is bound to the physical interface.

### On macOS: name the application by its bundle ID or path

macOS has no way to mark one program's traffic either, and GrouPN has no Network Extension, so the
agent looks each new connection up as on Windows: the router asks which process holds the socket
the connection came from, by walking the descriptors of every process, names the process as an
application, and decides by the rule that names it. Only root can read other users' processes,
which the agent is as the launchd daemon; started as anyone else it would find no owner for the
others' connections. `groupn run` is for Linux only (the agent refuses it on macOS); start the
program as usual.

```text
groupn rules add always app:org.mozilla.firefox
groupn rules add never app:/Applications/Syncthing.app
groupn rules add never app:/usr/bin/curl
```

A rule names an application three ways, and a connection is decided by whichever form has a rule:

- the bundle ID (`org.mozilla.firefox`), the name the system gives the application;
- the application's path (`/Applications/Firefox.app`) or the path of its main executable
  (`/Applications/Firefox.app/Contents/MacOS/firefox`);
- for a program that is in no application (`curl`), the executable's path (`/usr/bin/curl`).

They are compared exactly, case included. The app's picker lists `/Applications`,
`/System/Applications`, `~/Applications` and the applications running now, with **Browse…** for
any other, and stores the bundle ID where there is one, else the path; so every copy of an
application with that bundle ID matches. The agent reads the bundle ID from the application's
`Contents/Info.plist`, as XML. An application whose property list is in the binary form (about
one in twenty installed here) has no bundle ID for the agent: a rule by bundle ID does not match
it, and it is known by the path of the program that makes the connection, so name it by that
path. Helpers are part of their application: a browser makes its connections in a helper inside
its bundle (Chrome's `Google Chrome Helper`), and any process under an application's outermost
`.app` is that application, whichever helper it is.

What to know:

- It is best-effort, and says so: `groupn status` shows "app rules 2 stored, 2 active
  (best-effort)" and `groupn rules list` marks each application rule "(app, best-effort)". A
  connection whose program the agent cannot find follows the domain and address rules and the
  profile, as if no application rule existed. Expect these misses: UDP that a program sends and
  forgets without waiting for an answer, which no descriptor shows, and about one in a hundred of
  the UDP flows that do wait for an answer, in the lab; connections that close before the lookup;
  and programs the agent is not allowed to read. A lookup costs 3 to 4 ms (8 at worst), done
  once for all the connections that are waiting, and repeated 2, 10, 50 and 250 ms later for a
  connection that is not found, so a connection nobody owns waits up to a quarter of a second
  before it goes on.
- Applications that share a network process cannot be told apart, and a rule for one of them is
  NOT ENFORCEABLE. Safari is one: WebKit makes all web connections in one process,
  `com.apple.WebKit.Networking`, for Safari and for every other WebKit program, so a rule for
  `com.apple.Safari` (or for the process itself) would take them all or none, and the agent
  keeps it stored, lists it as not enforceable, and does nothing for it. The app's picker lists
  Safari as not applicable on this Mac and still lets you add it, for other devices. Other
  programs that show web content through WebKit have the same limit for that content, though the
  agent can only recognise Safari and WebKit's own process by name: a rule for such a program is
  accepted, and holds for the connections the program makes itself, not for what WebKit makes for
  it. Firefox and Chrome make their own connections and are not affected. Use a domain rule for
  what a WebKit program visits.
- While an *always* application rule that can be enforced exists, the agent takes all of the
  Mac's traffic into its router, also while GrouPN is off or in the LAN profile, and sends
  everything no rule claims straight back out on the physical network. The Mac's name resolution
  goes through the router too (it asks the physical network's DNS servers itself). All of that
  passes the agent's userspace router, which costs speed (the lab kept 0.30 of the physical rate
  uploading and 0.91 downloading). The router carries only TCP and UDP: `ping` and other
  protocols do not work meanwhile, and IPv6 is not used, so programs fall back to IPv4. A *never*
  rule alone takes nothing while GrouPN is off or in the LAN profile.
- Connections that were open before the capture started (the first *always* rule) may keep the
  path they had until the program connects again; this was not measured. Removing the last
  *always* application rule, turning enforcement off or disconnecting gives back the routes and
  name resolution the Mac had. If the agent crashes, its utun goes with it and so do the routes
  into it, and the name resolution it set is dropped by the system, so traffic goes straight out
  on the physical network until the next start of the agent, which removes the rest (the routes
  it listed in its state file).
- The agent's own traffic (the tunnel to the hub, the updater, the companion) does not loop into
  the router: the exit's address stays on the physical path, and every connection the router
  makes itself is bound to the physical interface. Another VPN's utun (Tailscale, say) is never
  taken for the physical path, since the agent looks for a default route through a gateway
  address; running two VPNs at once was not measured.

## Network adapters

A device with more than one network adapter (a cable and Wi-Fi, say) can say which one GrouPN
uses. Each adapter has one rule:

- **Automatic**, which every adapter has until it is given another: the OS's own metric decides,
  and a tie goes to the lower ID.
- **Preferred** (on the command line, **prefer N**, N from 1 to 65535): this adapter is tried
  before every adapter with a higher number and before every automatic one. Two adapters with the
  same number are tried in ID order.
- **Never**: GrouPN uses the adapter for neither the tunnel nor direct traffic.

There is no per-adapter capture: a rule picks the adapter the agent's traffic leaves from, not
which traffic. The tunnel's own connection, the router's direct connections and the dial to the
hub move together to the adapter chosen.

**In the app:** Status has a **Network** row that names the adapter carrying the tunnel and direct
traffic. **Adapters** on that row, or **Network adapters** in **More**, opens the list of adapters
in the order they are tried, with what each carries or why it is skipped, and the adapters a rule
names that are not connected now. Each adapter's menu sets Automatic, Preferred or Never.
Preferred adapters are put in order with **Move up** and **Move down** (also Alt+Up and Alt+Down on
Windows, Option-Up and Option-Down on macOS); the app numbers them 10, 20, 30 and so on. A line at
the top says how far this device enforces the rules.

**On the command line:**

```text
$ groupn adapters list
adapter rules: enforced on this device
eth0   wired     priority 1  aa:bb:cc:dd:ee:01  in use: tunnel and direct traffic
Wi-Fi  wireless  automatic   {3F2504E0-...}     ready
$ groupn adapters prefer Wi-Fi 1
$ groupn adapters never docker0
$ groupn adapters auto eth0
```

An adapter can be given by name when no other adapter has the same name; otherwise the command
lists the IDs to choose from.

GrouPN's own tunnel and any VPN or virtual adapter it detects (Tailscale, another WireGuard,
Docker, a VM's bridge) are never chosen automatically, so the tunnel cannot be carried by itself or
by another VPN. A **Preferred** rule can still name another VPN or a virtual adapter; one that names
GrouPN's own tunnel is kept but never followed. The status says why an adapter is skipped.

An adapter is named by its ID, which survives a reboot and a rename: the GUID on Windows, else the
MAC address, else its name. On Linux an adapter whose MAC address another adapter shares (a VLAN,
a bridge over its port, a bond and its members) is named by its name instead. Wi-Fi (and cellular
on macOS) is named by its name on Linux and macOS (`wlp2s0`, `en0`), since it often uses a private
address per network; a rule set for it by 0.2.5 or older names its MAC address, shows as not
connected now, and is set again once. A rule for an adapter that is not
there now is kept and shown as not present; it applies when the adapter comes back. Rules travel
in a [rules file](#rules-files).

**Where the rules are enforced.** `groupn adapters list`, `groupn status` and the app's adapters
page say whether this device's agent acts on the rules or only stores them:

- **Linux: enforced.** The agent reads the adapters from the kernel and follows every change. The
  tunnel's own connection, the dial to the hub and the router's direct connections are kept on the
  adapter chosen (`SO_BINDTOIFINDEX`) and move together when it changes. A rule edit takes effect
  at once, connected or not. With no rule set and the exit answering through every adapter, the
  agent binds nothing and the OS routes as it always did. Applications on the *never* list leave
  by the adapter chosen too, for IPv4. While an adapter other than the OS's own is chosen, the
  router looks names up through that adapter's own DNS servers. The app shows NetworkManager's
  name for an adapter where there is one, with the kernel's name below it.
- **Windows: enforced.** As on Linux, with the IP Helper notices and `IP_UNICAST_IF`. An
  adapter is named by its GUID, shown with its name from Settings ("Ethernet 2"). Applications on
  the *never* list reach the router and leave on its connections, so they follow the adapter
  chosen too.
- **macOS: enforced, best-effort.** The agent reads the interfaces and the network services from
  SystemConfiguration and keeps its connections on the interface chosen with `IP_BOUND_IF`, as
  the other systems do. macOS ranks the ways out by the service order in **System Settings >
  Network**, so that order is the adapters' metric, and only an interface whose service has a
  router can carry the tunnel. Another VPN set to route all traffic can override the binding, so
  the list says best-effort. The app shows the service's name ("Wi-Fi"), with the interface's
  name (`en0`) below it.

How the agent follows the adapters:

- When the adapter in use loses its link or goes away, the tunnel moves to the next adapter at
  once, without waiting for a probe. In the labs the overlay was silent for about a second, and an
  open SSH session stayed up.
- A path that is up but carries nothing raises no event, so while the exit is in use and another
  adapter could take the tunnel, the agent asks the exit for a handshake through the adapter
  every 5 seconds (5 seconds to answer), and at once when a connection through the exit fails.
  One that fails is passed over for 10 seconds. With only one adapter that can carry the tunnel
  there is nowhere to move, so the agent asks nothing through it; a failed connection still
  makes it check the exit itself (see below).
- When every path is dead (the hub is down, say), the tunnel moves at most once and then stays,
  so it does not swap adapters every 10 seconds; an adapter that failed takes the tunnel again
  only after it answers a probe.
- An adapter that comes back, or that a rule puts first, takes the tunnel only after it has been
  ready for 10 seconds and has answered a probe of its own, so a flapping link does not pull the
  tunnel back and forth.
- A connection that is already open keeps the adapter it was made on until it ends.
- With no adapter that can carry the tunnel, the agent behaves as it did before adapter rules
  existed, and the status says so.

## Adapters for one application

An application can prefer adapters of its own: Ethernet carries everything, say, but one program
uses Wi-Fi while Wi-Fi is up. It lists one to four adapters, tried in that order; while none of
them works, the application follows the device's own order, like everything else. This needs a GrouPN
newer than 0.3.4 on the device, and nothing on the hub.

**In the app:** **Network adapters** has a second part, **Adapters for apps**. **Add app…** asks
for the application, then for its adapters, which are put in order with the buttons on each row
(also Alt+Up and Alt+Down, Option on macOS). The list shows what each application prefers, which
adapter it uses now, and why when that is not the first one. An application rule's menu leads to
the same place with **Adapters for this app…**. On Windows and macOS the app says what the first
one changes for the whole device before it is added, and while any is listed. An agent older than
the feature shows none of this.

**On the command line:**

```text
$ groupn adapters app set app:/usr/bin/firefox Wi-Fi
$ groupn adapters app list
/usr/bin/firefox  prefers Wi-Fi  (uses Wi-Fi)
$ groupn adapters app clear app:/usr/bin/firefox
```

The application is written as in an [application rule](#application-rules), and an adapter by its
name or its ID. `groupn status` has a line for each application. This works in every profile and
while GrouPN is off, once a hub's bundle is imported.

**What it changes.** Only the adapter that the application's internet connections leave by. Where
they go is still up to the rules and the profile:

- A connection that goes direct leaves by the preferred adapter.
- A connection that goes through a hub is made to that hub by the preferred adapter. The tunnel
  itself, and every other application, stay where they are.
- Connections to a hub's devices and services, and to private addresses such as a printer's, keep
  to the device's order. They may exist on one network only.
- The application's name lookups are made by the system, on the device's own network. A name on the
  rule lists is the exception: the router looks it up through the preferred adapter.
- It uses IPv4 only, as in the Internet and Full profiles.

**It comes before the adapter rules.** An adapter set to *never* is still used by an application
that names it, and so is another VPN or a virtual adapter. GrouPN's own tunnel is never used.

**When an adapter stops working:**

- When it loses its link, new connections use the next adapter at once, and the application's open
  connections on it are closed, so that it connects again instead of waiting.
- An adapter can be up and carry nothing. GrouPN sends no probes to find out. A connection that
  fails through the adapter is tried again by the next one, and if that works, the adapter is
  passed over for this application for 10 seconds, then longer each time, up to 5 minutes. So the
  first connection can take up to 5 seconds longer. An application that only sends UDP does not
  show that its adapter is dead.
- A network that blocks a hub may still reach the rest of the internet. GrouPN keeps the two apart,
  and the status says which hub does not answer.
- An adapter that comes back is used for new connections after it has been ready for 10 seconds.
  Open connections stay where they are until they end.
- When the tunnel moves to another adapter or reconnects, the application's connections through that
  hub are closed too, as every application's are.

**On each system:**

- **Linux.** Quit the application if it is running, then open it from the app menu, whose entry the
  GrouPN app writes as it does for an [application rule](#on-linux-start-the-application-with-groupn-run),
  or start it with `groupn run -- APP`. The entry of an application with no rule opens it also
  while the agent is stopped, without its preference; one on the *always* list stays closed. A Snap
  app cannot have adapters of its own yet. The application has a control group of its own
  (`/sys/fs/cgroup/groupn-app-` and 16 hex digits), and its own rule, if it has one, still applies
  there. Name the application the same way in both; the app does so by itself. All of its internet
  traffic passes the agent's router, also when it is on the *never* list or GrouPN is off, which
  costs it some speed; other programs are not affected. If the agent dies, the application goes on
  without its preference, unless it is on the *always* list, which stays blocked as always. The
  agent uses `ip` rules 4753 and 4754 and table 4754 for this.
- **Windows and macOS.** Best-effort. The agent finds the program behind each connection as it does
  for an application rule, with the same misses, and a connection it cannot place uses the device's
  order. While any application prefers an adapter, the agent takes **all of the device's traffic**
  into its router, also while GrouPN is off or in the LAN profile. That costs speed, and `ping` and
  IPv6 do not work meanwhile, as with an *always* application rule. On macOS it cannot be done for
  Safari and other web views, and the list says so.
- **Android** has no adapter rules, and no adapters for one application either.

## Rules files

Rules can be exported to a file and imported on another device, from the menu on Rules or with
`groupn rules export` and `groupn rules import`. The file is plain text:

```text
# GrouPN routing rules (groupn-rules/5)
[always]
example.com
=intranet.example.org
203.0.113.0/24
app:/usr/bin/firefox
[always profile=work]
app:/usr/bin/discord
udp/50000-65535
[never]
198.51.100.7
app:C:\Program Files\Foo\foo.exe
[adapters]
prefer 1 {3F2504E0-4F89-11D3-9A0C-0305E82C3301}
never aa:bb:cc:dd:ee:ff
[app adapters]
app:/usr/bin/firefox
prefer 1 wlp2s0
prefer 2 aa:bb:cc:dd:ee:01
```

`=` before a domain makes it exact. `app:` before a value makes it an application. `#` starts a
comment, and blank lines are ignored. An application line has no comment at its end, because a
path may hold `#`; put a comment on a line of its own. An import adds new rules to the end of
their lists, sets the adapter rules and the adapters of applications that the file names, and
shows the lines it skips, each with its reason. A file that holds only adapter lines can be
imported too. A CRLF line end and a byte-order mark are accepted.

`groupn-rules/2` is `groupn-rules/1` with the `app:` lines added, so a version 1 file imports as
it always did, and an import reads all versions alike. A device that only knows version 1 skips the
`app:` lines as invalid values and imports the rest.

`groupn-rules/3` adds the `[adapters]` section, one line per adapter: `prefer NUMBER ID` or
`never ID`, the ID being the rest of the line (an adapter's name may hold a `#`, so a line has no
comment at its end). An adapter with no line is automatic. An adapter line sets that adapter's
rule, replacing the one it has, since an adapter has one rule; the import counts the adapters it
changed. A version 2 file is a valid version 3 file. A device that only knows version 2 skips the
`[adapters]` header as unknown and its lines as outside a list, and imports the rest. Since IDs
differ from device to device, a file from another device names adapters this one does not have:
those rules wait, shown as not present.

`groupn-rules/4` adds port lines and the hub an *always* section goes through, as in
`[always profile=work]`: a name `groupn profiles` lists, or the hub's ID. A header with no
profile, or an empty one, is for whichever hub is selected. An export writes the name, or the ID
of a hub this device no longer has. An import takes any ID, and the rule waits for its hub; a
section with a name this device does not know is skipped, and so are `[never]` and `[adapters]`
sections that name one. A version 3 file is a valid version 4 file. A device that only knows
version 3 skips the port lines and the sections that name a hub, and imports the rest.

`groupn-rules/5` adds the `[app adapters]` section: an `app:` line, then one `prefer NUMBER ID` line
for each adapter that application prefers, lower numbers first. It replaces what the application
preferred before. An application with no adapter below it is skipped, and so is a fifth adapter.
A version 4 file is a valid version 5 file. A device that only knows version 4 skips the section
and imports the rest.
