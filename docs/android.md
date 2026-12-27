# GrouPN on Android

The GrouPN app runs the same core as the desktop apps on an Android phone: it joins the
overlay, shows peers and services, and applies routing rules, all inside Android's VPN. It
replaces the sing-box app on Android phones; iPhones keep the sing-box app until there is an iOS
app.

## Installing

GrouPN needs Android 10 or later on a 64-bit ARM phone (every phone made in the last several
years). It is not in an app store: each release on the
[Releases](https://github.com/meh7an/GrouPN/releases) page carries `GrouPN-<version>-arm64.apk`.

1. On the phone, open the release page and download the APK.
2. Open it. Android asks once to allow installs from the browser or file app that opened it;
   allow it, then tap **Install**.

Android installs an update only when it is signed with the same key as the installed app, so a
different APK cannot replace GrouPN. The release notes link the certificate's SHA-256, and
`SHA256SUMS` lists the APK's checksum ([install.md](install.md#checking-a-download)).

## First run

Your admin adds the phone and shows its code:

- `groupn admin peer add NAME --kind app --app groupn`, or **Admin > Peers** on a computer;
- `groupn admin bundle NAME --qr`, or **Admin > Bundles > Show Code**. The code holds the phone's
  keys: it is shown only while asked and never saved.

On the phone, GrouPN opens the camera at first start: point it at the code. Without a camera, the admin can export the
`.groupn` file instead (`groupn admin bundle NAME --out DIR`); move it to the phone privately,
choose **Open a bundle file**, and delete the file once it is imported.

GrouPN shows what the bundle holds: the device, its address and profiles. **Import and connect**
asks for the VPN permission. Android 17 asks for the local network before the first connection, and
from Android 13 on Android asks for notifications after it. Both can be declined, but without the
local network the phone gets no peers, services or names ([Local network](#local-network)).

## Connecting

The **Status** tab has the round button, the state, and where traffic goes. The profile switch
picks LAN, Internet or Full, and **Exit route** picks the exit when the profile has more than one.
While connected, a notification shows the state; the quick-settings tile turns GrouPN on and off
from the shade (add it from the quick-settings editor), and a long press on it opens **Hubs**.

**Off** keeps a narrow VPN up when always rules or kept services need it, and the notification
says how many rules are active ("Off · 3 rules active"). With none, Off turns the VPN off entirely.

GrouPN also tells you when the VPN goes down and when it is back, without sound or vibration.
**Settings > Alert when the VPN goes down** turns these alerts off. For a sound, open Android's
notification settings for GrouPN and change **Alerts** there.

### Always-on and lockdown

Android, not GrouPN, keeps a VPN on: **Settings > Keep GrouPN on** shows whether GrouPN is the
always-on VPN and whether lockdown blocks traffic outside it, and opens Android's VPN settings to
change them. Android runs one VPN at a time; if another app is the always-on VPN, GrouPN says so
when you connect and opens the VPN settings.

### Networks

**Settings > Use GrouPN on** chooses all networks or only some: Wi-Fi networks by name, and
mobile data. On a network you did not choose, GrouPN turns itself off (always rules and kept
services still work) and back on when a chosen network returns. Android shows Wi-Fi names only
with location access: choose precise location, then **Allow all the time**, so GrouPN can check
the name with the app closed. If it cannot read the name, GrouPN stays on.

To other apps the VPN is as metered as the network under it: on Wi-Fi they back up and download as
they do without it, and on mobile data they hold back. In the Internet and Full profiles that
traffic goes through the hub.

### Local network

While you use the phone on Wi-Fi, it and your other devices on the same network reach each other
without the hub, still encrypted ([usage.md](usage.md#local-network)). **Settings > Local network**
turns that off.

**Android's permission.** From Android 17 on GrouPN needs Android's permission for the local
network, also with that switch off: to Android a hub's address inside the VPN counts as local too.
Without it the VPN itself works, but the phone gets no peers, services or names, and traffic between
your devices goes through the hub. **Peers**, **Services** and **Settings > Local network** then
offer **Allow local network access**, or **Open Android settings** once Android no longer asks.

## Several hubs

A phone can join up to 8 hubs and stay connected to several at once. **Hubs** in the Status menu
lists them; [usage.md](usage.md#several-hubs) explains the selected hub and what the others carry.

- **Add hub** scans or opens another hub's bundle. A review page says whether it adds a hub or
  replaces the keys and address of one you have; nothing changes before you confirm there.
- The round button, the profile, the quick-settings tile and **Services** act on the selected hub;
  **Peers** lists the devices of every connected hub. Each other hub has its own **Connect** and
  **Disconnect** on the Hubs page.
- **Use GrouPN on**, always-on and Android's own switch for the VPN cover every hub.
- GrouPN tells you when a hub you did not select can't be reached and when it is back, under
  **Settings**, with the other alerts.

## Peers and services

The **Peers** tab lists every device on the overlay, with search; a peer's page shows its address
and its services. With several hubs connected, it lists the devices of all of them, and a device on
more than one is one entry with all its addresses ([usage.md](usage.md#peers-and-services)). The **Services** tab lists every service with its access level, and **This
phone** announces services the phone itself offers. With several hubs, a level can hold for every
hub or only while the selected one is. **My address** on Status copies the phone's address, and
**Change my address** moves it to a free one.

A peer is also reached by its name, such as `nas` in a browser or an SSH app
([usage.md](usage.md#reaching-a-peer-by-its-name)). Its page lists its names, each with **Copy**, and
search finds it by any of them. A row in the list adds the names an admin set by hand, such as "Also
bank, files"; they are set on a computer ([admin.md](admin.md#what-an-admin-can-do)).

Android asks the VPN for names only while **Private DNS**, in Android's network settings, is **Off**
or **Automatic**. With one provider set there no name works: a peer's page says so and opens those
settings, and addresses go on working. While names work, all of the phone's lookups pass through GrouPN, in the LAN profile too;
there it sends the others to the network's own DNS servers.

## Routing rules

The **Rules** tab holds domain, address and port rules (**Always** via VPN, **Never** via VPN) and
app rules. With several hubs, **Through** sends an always rule through one of them
([routing.md](routing.md#rules-for-one-hub)); app rules have no hub on a phone. Android gives a VPN
one app list, so app rules use one mode at a time:

- **All apps except these**: the chosen apps go direct;
- **Only these apps**: only the chosen apps use the VPN, and while GrouPN is off they keep using
  it.

Rules import and export as the desktop apps' rules files; adapter rules stay on computers
([routing.md](routing.md)).

## Diagnostics and licenses

**Diagnostics** in the Status menu shows the connection's details, with **Copy details** and
**Share logs** (names are redacted as on desktop). **Settings > Open-source licenses** lists the
libraries in the app and their licenses, and Settings shows the app's version.

## Updates

GrouPN looks for a new release about every 6 hours, downloads it on Wi-Fi and installs it while you
are not using the phone. An update keeps the imported bundles, the rules and the settings, and the
hubs that were on connect again by themselves.

**The permission.** Android lets GrouPN install its updates only after you allow it once. When the
first update is out, GrouPN sends a notification: tap **Allow updates**, then **Open Android
settings**, and turn on **Allow from this source**. Nothing is downloaded before that.

**What Android asks.** On Android 12 and later an update installs without a question. Android may
still want to ask, and Android 10 and 11 always do; GrouPN then sends one notification, and
**Install now** opens Android's question. If you cancel it, GrouPN does not ask again for that
release.

**The VPN stops for a few seconds.** Installing ends the app, and the VPN with it, until the new
version starts. During that time traffic goes out directly, unless **Block connections without
VPN** is on in Android's VPN settings ([Always-on and lockdown](#always-on-and-lockdown)).

**Settings > Updates** shows how updates stand and has the one button for it:

- **Check now** looks for a release at once, on any network.
- **Download now** does not wait for Wi-Fi, and says how much mobile data it uses. A Wi-Fi that
  Android counts as metered, such as a hotspot, is treated as mobile data.
- **Install now** does not wait until the phone is idle.
- **Install updates automatically** turns the downloads and installs off. GrouPN still checks, and
  this page says when a newer release is out.

GrouPN reads the release straight from GitHub, outside the VPN, and through the VPN if that fails.
It installs only an APK that the release key signed for, that is newer than the installed version
and that has the same application id and certificate ([security.md](security.md#releases)).

**From a store.** When a store such as Google Play installed GrouPN, the store updates it, and
GrouPN does not update itself. Google Play's build has neither the updater nor the permission to
install apps. GrouPN is not in Google Play yet.

**By hand** works as before: download the APK of a newer release and open it.

Test builds from a computer are called **GrouPN dev** and install beside GrouPN; only one of them
can be connected at a time.

## A new phone

Android's backup and its transfer to a new phone leave GrouPN's data behind, so the phone's keys
never leave it. On the new phone, install GrouPN and scan the phone's code again
(`groupn admin bundle NAME --qr`); export the rules on the old phone first to bring them along.

## Switching a phone from the sing-box app

The admin switches the phone in the companion; its name, address and keys stay:

1. `groupn admin peer app NAME groupn`.
2. Install GrouPN on the phone, scan the phone's code (`groupn admin bundle NAME --qr`) and
   connect.
3. Check that the phone shows as online under **Peers** on another device.
4. Remove the sing-box app's GrouPN profiles, or the app.

The sing-box profiles keep working until step 4, so `groupn admin peer app NAME sing-box` undoes
the switch.

## Not on the phone

- Admin mode: admin keys stay on computers.
- Adapter rules, their priorities, and adapters for one app: Android picks the network.
