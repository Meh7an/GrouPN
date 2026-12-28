# GrouPN design spec

## Status

| Field | Value |
|---|---|
| State | Locked (approved by Mehran, M4.1; several hubs approved 2026-12-23; local network and peers of every hub approved 2026-12-25; adapters for apps approved 2026-12-26; peer names approved 2026-12-27; iOS app approved 2026-12-28) |
| Locked on | 2026-11-28 |
| Skill version | 1.0.0 |
| Produced by | design-wizard, wizard mode, on Claude Code with a Design canvas |
| Decision log | `design/_archive/decision-log.yaml` (67 records, 66 active) |
| Visual reference | Design canvas "GrouPN Client Design" (private artifact): https://claude.ai/artifact/MfR6C81HU1yEiV5ZohGfwR, Screens page and the three Several hubs pages; explorations on its Explorations page, and for several hubs on the canvas "GrouPN several hubs", https://claude.ai/artifact/55uYcDDumxahxZtJYRC6BG; local network on the canvas "GrouPN local network screens", https://claude.ai/artifact/J6pe29EdDbPeWSzCRMcNk4; peer names on the canvas "GrouPN peer names", https://claude.ai/artifact/HV3LUk3L9DqVEFv7wSeUnr; the iOS app on the canvas "GrouPN iOS app", https://claude.ai/artifact/UcatNdxp6G4s5rqyumAWBt |

Load before designing anything in this project:

- Tokens: `design/tokens/tokens.json`, `design/tokens/tokens.dark.json`, `design/tokens/tokens.hc.json`, `design/tokens/tokens.css`; for iOS also `design/tokens/tokens.ios.json`
- Rules in force: `design/references/rules-hard-floor.md`, `rules-anti-slop.md`, `rules-critique.md`, `accessibility.md`
- In-scope knowledge: `design/references/ux-writing.md`, `design/references/platforms.md`
- Chosen modules: `design/references/catalog-*.md`, written by `export_modules.py --log`. Each file holds only the chosen modules of its catalog: `a11y.aa-plus`, `color.tonal-brand`, `components.native`, `depth.platform-glass`, `disclosure.balanced`, `flow.single-page-progressive`, `handoff.code-first`, `icons.fluent-system-icons`, `icons.sf-symbols`, `layout.calm`, `motion.b-calm`, `nav.tab-bar`, `platform.desktop-pro`, `platform.multi-platform`, `style.fluent-2`, `voice.plain`.
- Screens: `design/screens/*.dc.html` (Design Component files, values inline and resolved from the tokens; they render on the canvas)

Precedence: Mehran's brief, then this spec, then the skill defaults. The hard floor is not waivable.

## Brief

- Subject: GrouPN, the client manager for Mehran's private WireGuard LAN overlay (the stealth-lan method), as three native apps over a privileged local agent.
- Audience: mixed. Mehran as owner and admin (expert), plus a few node owners who mostly connect and find peers.
- Single job: see and change my connection and profile at a glance, so I can use the LAN or the private internet path without thinking about the tunnel. Peers, services and rules sit one view away.
- Platforms and stack: Windows 11, C# WinUI 3 on Windows App SDK 2.7 with H.NotifyIcon; macOS 15+, SwiftUI MenuBarExtra plus a window; Linux, Rust gtk4-rs with libadwaita and a ksni tray (GNOME with and without the AppIndicator extension, KDE). Phones: Android, Jetpack Compose; iPhone with iOS 26 or later, SwiftUI (v0.3 M7.1).
- Register: native utility app.
- Constraints: WCAG 2.2 AA plus (`a11y.aa-plus`); English only, strings externalized and ICU-ready; no regulated domain; every tray action also in the main window; the Windows tray menu is native Win32 and its tooltip is plain text of at most 127 characters; no popup at the tray on Wayland, and stock GNOME has no tray.
- Framing (S1): connection at a glance; activation event: the first connect after importing a bundle.

### Assumptions

| Assumption | Why it was assumed | Confirmed |
|---|---|---|
| The success measures are "connect or switch from the tray in one action" and "find a peer address or port in under 10 s" | No analytics in a private tool; derived from the job | yes (S1 recorded, not objected) |
| Linux tray behavior (no popup on Wayland, GNOME click opens the menu, stock GNOME has no tray) | M0.5 docs and code; the Linux checklist is still open | no, verify in M0.5 or M4.4 |
| Bundles are files made by the server (as `gen.py` does today) | The enrollment model is still open (Waiting on Mehran, before M2.6) | no |
| A normal peer may change its own address | Open (Waiting on Mehran, before M2.6) | no |

## Decisions

Generated from the decision log. One row per active record.

| Stage | Decision | Value | Reason | Door | Decided by | Date |
|---|---|---|---|---|---|---|
| S0 | Intake | brief: mixed audience, English, status-first narrow feel, sample mock data | Mehran's answers | n/a | user | 2026-11-28 |
| S1 | Product framing | `frame.connection-at-a-glance` | Fixed by the brief and the status-first pick | one-way | auto | 2026-11-28 |
| S2 | Platform strategy | `platform.desktop-pro` + `platform.multi-platform`: native per OS, one shared token set | Fixed by ROADMAP.md | one-way | auto | 2026-11-28 |
| S3 | Accessibility level | `a11y.aa-plus` | Status must read in high contrast and for color blindness | one-way | user | 2026-11-28 |
| S4 | Scope | `scope.roadmap-full` with the L0/L1/L2 table in Patterns | Fixed by ROADMAP.md, layers confirmed | one-way | user | 2026-11-28 |
| S5 | Core flow | `flow.single-page-progressive` (first-run import, 2 steps) | Fewest steps, still catches a wrong bundle | two-way | user | 2026-11-28 |
| S6 | Navigation | `nav.tab-bar`: view switcher Status, Peers, Services, Rules plus More | Mehran's pick and lock; fallback hub list | one-way | user | 2026-11-28 |
| S7 | Key screens | Rules = one list tagged Always/Never, most specific first; other screens as on the canvas | Mehran's pick | two-way | user | 2026-11-28 |
| S8 | Disclosure | `disclosure.balanced` | Mixed audience | two-way | auto | 2026-11-28 |
| S9 | Style direction | Route line (`style.fluent-2` base per OS, GrouPN content layer) | Shows what goes where in every state; fixed status palette | two-way | user | 2026-11-28 |
| S10 | Color | `color.tonal-brand`, teal seed `#0b6e79`, light + dark + high contrast | Apart from red and amber for color blindness; not an OS accent | two-way | user | 2026-11-28 |
| S11 | Typography | System font per OS; mono only for addresses and ports | Native apps | two-way | auto | 2026-11-28 |
| S12 | Spacing and density | `layout.calm` | Glanceable narrow window | two-way | auto | 2026-11-28 |
| S13 | Radius and depth | `depth.platform-glass` (native materials) | Native apps | two-way | auto | 2026-11-28 |
| S14 | Icons and imagery | Native set per OS; no imagery | Native apps | two-way | auto | 2026-11-28 |
| S15 | Motion | `motion.b-calm` | State changes only | two-way | auto | 2026-11-28 |
| S16 | Component foundation | `components.native` | Native apps; confirmed | one-way | user | 2026-11-28 |
| S17 | Copy voice | `voice.plain` | Mixed audience, short strings | two-way | user | 2026-11-28 |
| S18 | Data visualization | skipped | No charts | two-way | auto | 2026-11-28 |
| S19 | Handoff | `handoff.code-first` | The apps are built from the repo | two-way | auto | 2026-11-28 |
| S14 | Brand intake | GrouPN; files in `design/brand/`; Windows, macOS, Linux, iOS and Android sets | Mehran's answers | two-way | user | 2026-12-07 |
| S14 | Logo mark | Route G: one route looping round to a node at the center | Most ownable; holds up at 16 px | one-way | user | 2026-12-07 |
| S14 | Wordmark, lockup | Custom monoline; the G carries the teal node, PN in teal | Pairs with the Route G; r and o tightened | two-way | user | 2026-12-07 |
| S14 | App icon tile | White G on a teal (`#00646e`) tile | Stands out on light and dark desktops | two-way | user | 2026-12-07 |
| S14 | Tray marks | G state marks; off and off-with-rules are a power sign | One family with the app icon | two-way | user | 2026-12-07 |
| S19 | Icon export | `design/brand/tools/export-icons.swift` (AppKit, iconutil), no installs | Regenerable from the masters | two-way | user | 2026-12-07 |
| S7 | Where the hubs live | A secondary Hubs page, opened from a Hubs row on Status and from More | Mehran's pick over a list on Status | two-way | user | 2026-12-23 |
| S17 | The word for a hub | "hub" in the apps; "profile" stays LAN, Internet or Full | One word, one meaning | two-way | auto | 2026-12-23 |
| S4 | Several hubs scope | Phase 2 of v0.3 in full; room only for M3.3, M4.2 and M5.2; Android phone screens | Later phases have open questions | one-way | user | 2026-12-23 |
| S16 | Hubs in the tray | A Hubs submenu that selects and connects, from two hubs up | Profile and exit route already change from the tray | two-way | user | 2026-12-23 |
| S16 | Several hubs per platform | Tray icon follows the selected hub; macOS popover Hubs button; Android tile toggles the selected hub; no hub field in Android app rules | Approved with the screens | two-way | user | 2026-12-23 |
| S20 | Several hubs approved | The Several hubs screens join the locked design | Mehran: "Approve all" | one-way | user | 2026-12-23 |
| S7 | Android updates in Settings | An Updates group: the switch, how things stand, one action; a store's name when a store installed the app | The desktop apps' place and wording | two-way | user | 2026-12-24 |
| S16 | Android's install permission | Asked when the first update is waiting: notification, row and sheet | There is something to install then | two-way | user | 2026-12-24 |
| S16 | After an update installed by itself | Only Settings says so | As the desktop apps do | two-way | user | 2026-12-24 |
| S20 | Android updates approved | The Android updates page joins the locked design | Mehran: "Approve the design" | one-way | user | 2026-12-24 |
| S7 | Where the local network shows | On Peers, a peer's page and the tray's peer lines; one switch per device in Settings | Status stays as it is | two-way | user | 2026-12-25 |
| S17 | The word for LAN direct | "Local network"; "direct" stays for traffic outside the VPN | One word, one meaning | two-way | user | 2026-12-25 |
| S16 | When the local network is not used | Neutral lines under the switch: the hub, this device, or Android's permission | The switch would look broken without them | two-way | user | 2026-12-25 |
| S20 | Local network approved | The local network screens join the locked design | Mehran: "Approve all" | one-way | user | 2026-12-25 |
| S7 | Peers of every connected hub | One list for all connected hubs; a device on several hubs is one entry with all its addresses | Mehran's request; replaces "Peers follows the selected hub" | two-way | user | 2026-12-25 |
| S16 | Which name and address come first | The selected hub's; another hub's address when the device is online only there | A copied address should work | two-way | user | 2026-12-25 |
| S17 | Unknown presence | "Unknown" and a dotted ring while a peer's hub doesn't answer | Online or offline would be a guess | two-way | user | 2026-12-25 |
| S20 | Peers of every hub approved | The All peers screens join the locked design | Mehran: "Approve all" | one-way | user | 2026-12-25 |
| S7 | Where an app's own adapters live | A second part of the Adapters page, with a way in from an app's rule | An app that only prefers an adapter has no rule, so Rules has no place for it | two-way | user | 2026-12-26 |
| S17 | The word for an app's own adapters | "Adapters for apps"; an app "prefers" an adapter | "Exception", the contract's word, doesn't say what it does | two-way | user | 2026-12-26 |
| S16 | Warning before the first app | In the dialog and the import preview on Windows and macOS, then a standing note on the page | It changes the whole device, not one app | two-way | user | 2026-12-26 |
| S16 | Off with adapters for apps | "Off · 2 app adapters active" and the off-with-rules icon | GrouPN is off, but not idle | two-way | user | 2026-12-26 |
| S20 | Adapters for apps approved | The App adapters screens join the locked design | Mehran: "Approve all" | one-way | user | 2026-12-26 |
| S7 | Where a peer's names show | A line in the list for names set by hand, and a Names part on the peer's page with Copy per name | The row's title already is the short name; a search has to say why it finds a device | two-way | user | 2026-12-27 |
| S16 | Which form of a name | The shortest that works; on macOS the full one in a name's menu | People type the short name | two-way | user | 2026-12-27 |
| S16 | Names in the tray | A second submenu, "Copy peer name" | Copying an address stays as it is, and no menu gets longer than 10 lines | two-way | user | 2026-12-27 |
| S16 | Editing names set by hand | A dialog from Admin > Peers with the whole list; Save signs once | An error can stand at its name; a peer's page covers every hub, admin only the selected one | two-way | user | 2026-12-27 |
| S16 | Android 17 without the local network permission | Peers, Services, Settings and the first sheet give the reason and the way to allow it | They blamed the profile, the hub or the direct path | two-way | user | 2026-12-27 |
| S20 | Peer names approved | The peer names screens join the locked design | Mehran: "Approve all" | one-way | user | 2026-12-27 |
| S2 | iPhone as a platform | iOS 26 and later, iPhone only, through TestFlight; a wide screen gets the same screens in a centered column | One look; every iPhone from the iPhone 11 on can be updated | one-way | user | 2026-12-28 |
| S6 | Navigation on iPhone | The four views as tabs; More on Status holds Hubs, Import Bundle…, Diagnostics and Settings | The same as the other apps | one-way | user | 2026-12-28 |
| S4 | Extras on iPhone | A Control Center control that asks to unlock first; no widget, no Live Activity | A widget can be out of date, a Live Activity ends after 8 hours | one-way | user | 2026-12-28 |
| S10 | Accent on iPhone | iOS blue, a step darker; teal stays for "through the VPN" | One hue, one meaning; iOS's own blue is too light for small text | two-way | user | 2026-12-28 |
| S16 | The round button on iPhone | Tinted Liquid Glass while connected, the one custom glass control; solid with Reduce Transparency or Increase Contrast | Apple keeps glass for the most important controls | two-way | user | 2026-12-28 |
| S7 | Keeping GrouPN on | A switch over iOS's connect on demand, on from the start; no switch that blocks traffic outside the VPN | The VPN returns after a restart; the block is reported to stop app updates | two-way | user | 2026-12-28 |
| S16 | Alerts on iPhone | Passive: in the list, without sound, the screen stays dark | The same as on Android | two-way | user | 2026-12-28 |
| S7 | A TestFlight build that runs out | Settings always shows the date; Status in the last 14 days; one silent alert 7 days before | After 90 days the app no longer opens | two-way | user | 2026-12-28 |
| S20 | iOS app approved | The iOS screens join the locked design | Mehran: "Approve all" | one-way | user | 2026-12-28 |

Overrides waived by name: none.

## Foundations

Values live in `design/tokens/`; this section explains them.

### Color

The OS owns chrome, controls and selection. GrouPN owns only the content layer: the status hero, the route line, rule tags and status lines. It never uses the OS accent for state, so a red or orange accent can't make "Disconnect" look like an error.

| Role token | Light | Dark | Use | Contrast (checked) |
|---|---|---|---|---|
| `color.bg.window` | `#f6f7f8` | `#14181c` | Window background (under Mica or the system window) | text 16.48 / 15.02 |
| `color.surface.card` | `#ffffff` | `#1d2226` | Boxed lists, dialogs | text 17.68 / 13.50 |
| `color.surface.sunken` | `#eceef0` | `#2e353b` | Info lines, selected rows | text 15.20 / 10.47 |
| `color.fg.default` | `#15191c` | `#e8ecef` | Text | as above |
| `color.fg.muted` | `#545c63` | `#9aa4ab` | Secondary text | 6.34 / 7.03 on window |
| `color.border.subtle` | `#dde1e4` | `#2e353b` | Card edges, dividers (decorative) | n/a |
| `color.border.control` | `#6b7379` | `#6b7379` | Edges of custom controls | 4.50 / 3.70 on window |
| `color.tunnel.fill` | `#00646e` | `#7bcdd9` | Hero fill while connected, and nothing else | on-fill text 6.89 / 9.49 |
| `color.tunnel.fg` | `#00646e` | `#7bcdd9` | Solid route lines, Always tags, reachable marks | 6.42 / 9.83 on window |
| `color.route.direct` | `#6b7379` | `#8b949b` | Dashed route lines, Never tags | 4.50 / 5.20 |
| `color.status.down.fg` | `#b3261e` | `#ff8f85` | Down, unreachable, errors | 6.54 / 7.27 on card |
| `color.status.bypassed.fg` | `#8a5300` | `#f0b45a` | Always rules going direct while down | 6.33 / 8.69 on card |

- Teal means "through the VPN" and nothing else: the connected hero, solid route lines, Always tags, online dots and reachable marks.
  - Primary buttons, selected segments, switches and links use the OS accent (WinUI AccentButton, SwiftUI `accentColor`, the Adwaita accent).
  - The mockups draw them in neutral ink (`#15191c`, `#e8ecef` in dark), so the hue keeps a single meaning.
- High contrast (`tokens.hc.json`, `@media (prefers-contrast: more)` in `tokens.css`): muted text becomes default text, borders become `#15191c` at 2 px, the tunnel steps to `#004c54` (9.71:1), and the direct line to `#3c434a`. Windows contrast themes replace every GrouPN color with system colors (see Windows notes); the solid, dashed and dotted patterns stay. In dark, macOS lightens the cards to about `#565c64` with Increase Contrast, so four colors step up there (`tokens.hc.dark.json`): the tunnel's text and lines to `#a9e6ef`, the direct line to `#c5cbd0`, down to `#ffd2cc`, bypassed to `#ffd694` (4.90:1 or more for text, 4.12:1 for the line).
- Meaning never rests on color: every state has a word, and lines differ by pattern (solid, dashed, dotted). Online, offline and unknown peers differ by filled, hollow and dotted dots plus text, and rule tags by line pattern plus a word.

### Type, space, shape, motion

- Type: the system font per OS, with no custom face. Roles, in the Windows px the mockups use: `type.hero` 28 semibold, `type.section` 20 semibold, `type.body` 14, `type.body-strong` 14 semibold, `type.caption` 12, `type.address` 14 mono with tabular figures. Each OS maps the roles to its own styles (per-OS notes below).
- Space: `layout.calm` on a 4 px base. Window margin 16; rows at least 44 (one line) and 56 (two lines); controls 32 tall on Windows.
- Window: 400 x 760 by default, 360 x 560 minimum. From 720 px wide, lists show their detail beside them.
- Radius and depth: native materials; custom pieces use `radius.control` 4, `radius.card` 6, `radius.overlay` 8, `radius.tag` 10 and `radius.round` (hero and route nodes). No custom shadows.
- Icons: the native set per OS (Fluent System Icons, SF Symbols, Adwaita symbolic). The only custom drawings are the route line glyphs and the GrouPN tray mark. The canvas uses Lucide (ISC) strokes as neutral stand-ins.
- Motion: `motion.b-calm`. The hero and route line crossfade over 150 ms on a state change. The ring pulses (1.6 s) only while connecting. Reduced motion means no pulse and an instant swap, with no motion on tray actions.

### Brand

- Masters and every export live in `design/brand/` (see its README). Canvas: "GrouPN logo and app icon", https://claude.ai/artifact/KvwDefM8GV7WbbipjrXnmh.
- Mark: the Route G, a ring (r14 on a 48 grid, stroke 5, round caps) open between 1:30 and 3 o'clock, with a bar from 3 o'clock to a filled node at the center. Sizes up to 24 px use a 16-grid drawing.
- Logo: the custom monoline wordmark. Its G carries the teal node, and PN is teal; the other letters are ink (`#15191c`, dark `#e8ecef`). Variants: color, dark, mono, reversed.
- App icon: a white G on a teal tile (`#00646e`, 6.89:1). On macOS it is an 824 body on the 1024 canvas; on iOS and Android it is full bleed and the system masks it.
- Tray and menu bar: G state marks on a 16 grid. Connected is a solid G; connecting is a dotted G; off is a power sign (the G turned a quarter counterclockwise, with a hollow node); off with rules is the power sign with a dashed ring and a filled node; down is a dotted G with a badge. `design/screens/ScreenTray.dc.html` and the three apps still draw the route marks until the follow-up redraws them.

## Components

Foundation: `components.native` (WinUI 3, SwiftUI, libadwaita). Only three components are custom. The mockups draw native controls in a Windows-like stand-in style.

| Component | Variants | Sizes | States built | Location |
|---|---|---|---|---|
| StatusHero (round control with a glyph above its label, state title, subtitle, route figure) | connected (teal fill), connecting (teal ring, ✕ Cancel), off and off-rules (ink fill, power Connect), down (red tint); light and dark. Glyphs: power (Segoe Fluent "Power", SF Symbol `power`, `system-shutdown-symbolic`) and cancel (`Cancel`, `xmark`, `process-stop-symbolic`) | window (112, label 14 px), popup (96, label 12 px) | default, hover, focus-visible, pressed, loading (connecting pulse), error (down), disabled (service unreachable) | `design/screens/StatusHero.dc.html`, `design/screens/PartStates.dc.html` |
| RouteLine (part of the hero, also used in banners and tags) | through (solid teal), direct (dashed grey), waiting (dotted grey), unreachable (dotted red), bypassed (dashed amber with a square end node) | stroke 3, segment 56, node 10 | each pattern has a text label; the figure has one accessible name listing all routes | same files |
| RuleTag | Always (solid teal), Never (dashed grey) | 20 tall | static label (not interactive) | `design/screens/ScreenRules.dc.html` |
| Window chrome and view switcher | Status, Peers, Services, Rules current; none (secondary pages); light and dark | 76 (with tabs), 36 (without) | current, default, focus-visible (native) | `design/screens/WinChrome.dc.html` |
| Hub row (native list row: radio, name, state line, connect button, menu) | selected, other; connected, connecting, off, can't be reached, overlap refused, off but still used by a rule | 56, or taller with a second state line | toolkit states; disabled only for Add hub at the limit | `design/screens/HubList.dc.html`, `design/screens/HubsPage.dc.html` |

Native components used (all states come from the toolkit): buttons (primary in the tunnel fill, standard), segmented profile picker, view switcher, list rows and boxed lists, search field, text field with inline error, radio groups, switches, menus and flyouts, dialogs (exit, address, import preview, revoke), banners (down, bypassed, legacy services), empty and error pages, toasts ("Address copied").

## Patterns

- Navigation (S6): a view switcher with Status, Peers, Services and Rules, plus More (Hubs, Import bundle…, Diagnostics, Admin, Settings, Quit GrouPN).
  - Narrow window (default about 400 px): a detail opens as a page with Back.
  - From about 720 px: list and detail sit side by side, and the switcher moves into the title or header bar.
  - Secondary pages (Hubs, Admin, Diagnostics, Settings, first run) hide the switcher and show Back.
  - Shortcuts: Ctrl or ⌘ + 1–4 switch views; Ctrl+Shift+C or ⌘⇧C copies my address.
- Flow (S5): first run is one page. Choose or drop the bundle, review it (device, kind, address, profiles, start profile, keys notice), then Import and connect.
- Disclosure (S8), balanced:

| Layer | What | Where |
|---|---|---|
| L0 | Connect, profile, exit, my address with copy, health state, rules summary; from two hubs up, how many hubs are connected | Status view; mirrored in the tray menu and popup |
| L1 | Peers and peer detail; services with reachability; the rules list with add, edit, remove; the hubs list with select and connect; the hub a rule goes through | Peers, Services, Rules views; Hubs page |
| L2 | Network adapters and adapters for apps; rules import and export; change my address; my announced services; bundle import after first run; add, rename and remove a hub; a service's access for one hub; admin; diagnostics; settings | Overflow menus, More, detail pages |
| Expert | Diagnostics view, shortcuts, the tray menu | Parallel routes, never the only route |

- Tray rule: every tray item also lives in the main window. The tray popup and the macOS popover show only the Status content, plus Open GrouPN. From two hubs up, the tray menus get a Hubs submenu with two groups, Selected hub (radio) and Connected (check), then Manage hubs….
- Quit: Quit GrouPN closes only the app. The agent keeps the VPN and the rules in their current state. While connected, the label reads "Quit GrouPN (VPN stays on)".

### Several hubs

- One hub: every view, the tray and the tile look as before. The only addition is Hubs in More, which is where a second hub is added.
- Selected hub: it sets the profile, exit route, services and admin. Other connected hubs carry their own LAN, plus the rules that use them. Peers shows every connected hub's (Peers of every hub, below).
- Status, from two hubs up: the title names the hub ("Connected to home"), a Hubs row shows the connected count with Manage hubs, and the address row reads "My address on home". A hub that can't be reached adds its name to the row, in words and with an icon.
- Hubs page, a secondary page with Back:
  - The radio selects a hub. The button connects or disconnects it. The row menu has Select, Copy my address, Rename and Remove.
  - The selected hub can't be removed until another is selected.
  - Two hubs whose networks overlap can't both be connected; the row says which one to disconnect first.
  - At 8 hubs, Add hub is disabled and a line says why.
- Add hub reuses the bundle review of first run and adds a name field. "Add and connect" is the main action, "Add only" the other. A bundle from a hub the device already has becomes Replace, which keeps the name and the rules.
- Services names its hub on the count line, with Change hub. Admin names it in the title.
- Rules, from two hubs up: an Always rule gets a Through field (the selected hub, or one hub by name). A Never rule has none, because it goes direct.

| The rule's hub is | The rule | What the row says |
|---|---|---|
| connected | goes through that hub | "through office" |
| off | still uses the hub, without joining its LAN | "lab is off, still used for this rule" |
| can't be reached | is skipped until the hub answers | "Skipped: office can't be reached" |
| removed | does nothing until the hub is added again | "Inactive: its hub was removed" |

- Port rules cover public addresses only; the form says so.
- A service's access can apply to every hub or "Only while home is selected".
- Alerts, under the existing setting: one when a hub other than the selected one can't be reached, one when it is back.

### Peers of every hub

Approved in v0.3 M3.5a, built in M3.5b.

- One hub connected: Peers, a peer's page and the tray look as before, with no hub beside an address.
- The list holds the peers of every connected hub, online first, then unknown, then offline, each by name. The count line reads "7 peers on 2 hubs · 6 online", with Manage hubs.
- A device on several hubs is one row. It shows up to two addresses, each with its hub, then "2 more". The agent recognizes it by a key the device proves to each hub, never by its name.
- Two entries that aren't recognized as one device stay two rows, also with the same name. The hub beside the address tells them apart.
- Name: the one on the selected hub, else on the first hub in the Hubs page's order.
- First address, which the row starts with and Copy and the tray use: the selected hub's, unless the device is offline there and online on another hub.
- Presence of a row: Online when any address is, else Unknown when any is, else the latest "Last seen". "Local network" is about the first address.
- A peer's page: one entry per address with "On home", the address, its presence and path, and Copy. A different name shows as "On office, as work-phone". A published subnet names its hub.
- Services stay with the selected hub: "Services on home". For a device that isn't on it: "Services show for the selected hub, home."
- Android, when the selected hub's companion doesn't answer: "home can't be reached. Its services show once it answers." On Services and on a peer's page (v0.3 M6.1).
- Search finds every name, address and hub.
- Tray: one line per device, "nas-04 · Online · Local network · 10.66.0.24 on home".

| A hub | What Peers shows |
|---|---|
| The user disconnected it | Its peers leave the list. A device on another hub keeps its other addresses |
| Stops answering | "office can't be reached" / "Its peers show as Unknown until it answers." |
| Has not answered since the service started | "office can't be reached" / "Its peers show once it answers." |
| Is the selected one, in the Internet profile, while others are connected | "home's peers aren't listed" / "Your Internet profile doesn't use home's LAN." (neutral, with an info icon) |
| Is the selected one, off, while others are connected | The others' peers, without a notice |
| Is still connecting for the first time | Nothing until it answers |

- Several hubs that don't answer have a notice each, the selected hub's first.
- A page whose device leaves the list says so: "build-01 is no longer on the peers list. Its hub may be disconnected, or an admin may have changed its address or removed it." It fills again when the device is back.
- The note on a phone's page is for the sing-box app only: "This phone runs the sing-box app. It reaches every device, and peers reach it while it is online. It doesn't announce services." A phone with GrouPN's app has no note, and a services part only when it announces some. Android shows no note.

### Peer names

Approved in v0.3 M5.2a, for M5.2b. A device is reached by its own name on a hub and by up to 8 more that the hub's admin set by hand.

- The list: a device with names set by hand has one more line, "Also bank, files", under its state. Two at most, then "6 more". While searching, a name that matches comes first, also a different name on another hub. Every other row looks as before.
- Search finds a device by any of its names.
- A peer's page: a Names part after the addresses, with a sentence on what they are for and one row per name with Copy. Under a name: "Its own name", "Its name on office" or "Set by hand". Each name shows once.
- With several addresses the sentence says where the names lead: to the first address.
- Android shows the same, without editing.
- Copy takes the form that shows, the shortest that works:

| Case | What shows and is copied |
|---|---|
| The short name leads to this device | "nas-04" |
| The system takes full names only (Debian 13) | "nas-04.groupn.internal" |
| An earlier hub has a peer of that name | "desk-01.office.groupn.internal" / "Its full name. The short one leads to desk-01 on home". It leads to the address on that hub |
| macOS | "nas-04"; a name's menu has Copy Name and Copy Full Name, and a line under the names says when the full one is needed |
| Linux without systemd-resolved, Android with Private DNS set to one provider | No names: a neutral line with the reason and what to do |
| A name that doesn't answer now | Not shown |
| An older service | No Names part, no line in the list, nothing in the tray |

- Tray and menu bar: "Copy peer name" under "Copy peer address", with the first 10 peers. A line is the name that is copied and the state. Names set by hand stay out. "All 14 peers…" follows both submenus. Where names don't work, the submenu isn't there.
- This device's own name: "Copy my name (laptop-07)" in the menu of the address row on Status, on the desktop apps.
- Services still copy an address and a port.

Names set by hand, for the admin of the selected hub, on the desktop apps:

- Admin > Peers shows them in each peer's row. "Names…" in a peer's menu opens a dialog: the list with a Remove button each, a field with Add, the count, Cancel and Save. This device has the same menu.
- Save signs the whole list once, and is disabled until something changed. A name typed but not added counts as added. Cancel drops the changes.
- A name is checked as it is added: its letters, the reserved ones, one twice, and who has it. The hub decides in the end.

| What happens | What shows |
|---|---|
| Another peer has the name | At the field: "photos is used by desk-01. Pick another name." |
| Another peer took it meanwhile | At the name in the list; the dialog stays open and the others can be saved without it |
| Eight names | A sentence in place of the field |
| The hub doesn't answer | An error above the list; the names stay |
| The hub is too old | No "Names…", and "home needs a newer version to give peers more names." under the list |
| A new peer gets a name set by hand | The same sentence in Add a peer |
| A peer with such names is revoked | "Its names bank and files become free." in the confirmation; from four names on, "Its 5 other names become free." |

### Local network

Two devices on one LAN can send each other their traffic without the hub (LAN direct). Built in v0.3 M3.3b.

- Peers: a peer reached that way has "Local network" after "Online" in its row. The dot stays presence only. A long line wraps between its parts, never inside one.
- A peer's page: a Path row under Address, "Local network, encrypted" or "Through home".
- Tray: the same words in the lines of Copy peer address. Status, the icon states and the notifications don't change.
- The setting: a Local network group above Updates in Settings (Windows, Android) and Preferences (Linux), and a Local Network tab on macOS. One switch covers every hub.
- Default: on; off on a Linux device that updates from before the setting, until the user turns it on.
- The sentence about the pause shows only while the switch is on.
- Lines under the switch, only while it is on. They are neutral, with an info icon, because traffic goes on through the hub:

| Why it isn't used | What the group shows |
|---|---|
| A hub has it turned off | "home has this turned off", one line per hub |
| A hub is too old | "office needs a newer version", one line per hub |
| This device can't use it | "This device can't use the local network now" (Linux: "yet"), with the reason or what to do |
| Android 17 without the local network permission | A line and "Allow local network access"; once Android no longer asks, "Open Android settings" |
| The service is older than the setting | No switch, and a sentence that says so |

- Without Android 17's permission the phone also reaches no hub's companion, so it has no peers, services or names (v0.3 M5.2a). Peers and Services then show one page with the reason and the button that allows it, in place of the list and of any notice about a hub; This phone stays under it on Services. The lines in Settings show while the switch is off too. The sheet before the first connection says it before Android asks.

### Network adapters

Which adapter GrouPN uses, and which ones an app prefers. The first part was built in v0.2 without a record here; "Adapters for apps" is v0.3 M4.2. Desktop only.

- The way there: the Network row on Status ("Ethernet", "Carries the tunnel and direct traffic") has an Adapters button, and More has Network adapters. It is a secondary page with Back.
- First part: a note on how far the rules apply here, then every adapter in the order GrouPN tries them. A row has the kind's icon, the name, the rule ("Preferred, 1st") and what it carries or why it is skipped.
- A row's menu sets Automatic, Preferred or Never. Preferred adapters move with Move up and Move down, also with Alt+Up and Alt+Down (Option on macOS).
- Second part, "Adapters for apps": the apps that prefer adapters of their own, and Add app…. A row has the app's icon and name, "Prefers Wi-Fi, then Ethernet 2", the adapter it uses now, and a reason when that isn't the first one. Its menu has Change adapters… and Remove.
- Add app… is one dialog in two steps: the app, then its adapters, with Back between them. An app that already has a rule can be chosen. One that already has its own adapters can't be, and says so; nor can Safari on macOS or a Snap app on Linux. The last button names the app ("Add Firefox"); on Windows, where a name over 8 letters doesn't fit beside Back, it says "Add app".
- The adapters step: one to four, in order, with Move up, Move down and Remove buttons on each row and the same keys. There is no dragging. An adapter that isn't connected can stay. GrouPN's own tunnel isn't offered. With none chosen, the main button is disabled and a line says to choose one.
- Rules: an app rule's menu has "Adapters for this app…", which opens the second step, and its row says "Prefers Wi-Fi".
- With an older service none of this shows: no second part, no menu item on Rules, no words on Status or in the tray.

| What happens | What the app's row says |
|---|---|
| It uses a preferred adapter | "Uses Wi-Fi now" |
| The first one doesn't work, a later one does | "Uses Ethernet 2 now" / "Wi-Fi has no cable or network" |
| None works | "Uses the device's order now", with the reason |
| An adapter isn't there | "Ethernet 2 isn't connected" |
| An adapter failed a moment ago | "Wi-Fi is passed over for now: a connection failed through it" |
| A hub doesn't answer through it | "home doesn't answer through Wi-Fi, so connections through home use the next adapter" |
| macOS can't do it for this app (Safari) | "This Mac can't choose an adapter for this app", as a warning |
| Linux, the app was running before | "Running now. Quit it and open it again so this applies.", without a line on the adapter it uses |
| Linux, the app has no menu entry | "Start it with groupn run -- …", where nothing else needs saying; its menu has Copy Command |
| Linux, a Snap app (set on the command line) | "Snap apps can't have adapters of their own yet", as a warning |

- An adapter that isn't here has no name. macOS and Linux show its id. On Windows that is a GUID, so the row says "Prefers an adapter not on this device" and "An adapter it prefers isn't connected", and the dialog shows "Adapter not on this device" with the id below.
- Linux: two adapters with the same name get the system's name after it, "Ethernet (enp0s6)".
- A removal asks nothing. After a change the focus goes to the app's menu, and a screen reader hears "Firefox: Prefers Wi-Fi" or "Firefox follows the device's order". In the dialog it hears "Wi-Fi: 1st of 2" and "Wi-Fi removed".

- On Windows and macOS GrouPN handles all of the device's traffic while any app is listed. The dialog says so before the first app is added, and so does the import preview when a file brings the first one. After that a note stays on the page. Linux has none of this; its dialog says to quit the app and open it again.
- While off: the title counts the apps, unless always rules or kept services do so already. "Nothing goes through the VPN" stays, since it is true. The tray shows the off-with-rules icon, and its first line and tooltip name the apps.
- The Network row says "2 apps have their own adapters" in every state.
- Import: the preview counts adapter rules and apps, and a file with only those can be imported. Afterwards: "Added 3 rules. Set the adapters of 2 apps."

### Key screens

| Screen | Layout | Path | States covered |
|---|---|---|---|
| Custom component states | Hero control, Copy, tags, route patterns | `design/screens/PartStates.dc.html` | default, hover, focus-visible, pressed, loading, error, disabled, copied |
| Tray menu, tooltip, popup, popover, Linux menu, tray icon | Win32 menu with radio submenu; popup and popover with the hero at popup size | `design/screens/ScreenTray.dc.html` | connected, off with rules, down; 5 icon states |
| Status | Hero, profile, address and exit rows, rules summary | `design/screens/ScreenStatus.dc.html` | connected, connecting or reconnecting (profile disabled), off with 3 rules active, VPN down with rules bypassed (banner) |
| Exit picker, my address, internet mode | Dialogs over Status; an empty page on Peers | `design/screens/ScreenRouting.dc.html` | CDN not set up (disabled), address taken (error), LAN features unavailable in the Internet profile |
| Peers | Search and list; detail page; list and detail when wide | `design/screens/ScreenPeers.dc.html` | online, offline (last seen), node with a published subnet, phone |
| Services | Grouped by peer; this device's services | `design/screens/ScreenServices.dc.html` | reachable, not reachable (Check again), checking, announced on and off, empty |
| Rules | One list, most specific first, tags, filters | `design/screens/ScreenRules.dc.html` | connected (row menu), off (add form with the in-both-lists error), down (import preview), empty (import and export menu) |
| First run | Single page | `design/screens/ScreenFirstRun.dc.html` | no bundle, review, wrong bundle error, other errors listed |
| Admin | Unlock with an SSH key; admin sections; revoke; audit log | `design/screens/ScreenAdmin.dc.html` | key refused, unlocked, destructive confirmation, refused entry in the log |
| Service unreachable, diagnostics, settings | Error page; definition list; switches | `design/screens/ScreenSystem.dc.html` | local service down, legacy services found, settings on |
| Dark and high contrast | Status and Rules in dark; Status in high contrast | `design/screens/ScreenThemes.dc.html` | dark connected, dark down, high contrast |
| Several hubs: Status | Status with the Hubs row | `design/screens/ScreenStatusHubs.dc.html` | several connected, another hub down, selected hub off, one hub (unchanged) |
| Several hubs: Hubs page | One list, row menu, dialogs | `design/screens/ScreenHubs.dc.html` | normal, problems, 8 hubs (limit), rename error, remove confirmation |
| Several hubs: add a hub | Bundle review with a name | `design/screens/ScreenAddHub.dc.html` | new hub, replace |
| Several hubs: rules | List with hub states; Through field in the three forms | `design/screens/ScreenRulesHubs.dc.html` | through a hub, hub off, skipped, inactive |
| Several hubs: Peers, Services, Admin | Count line or title names the hub | `design/screens/ScreenServicesAdmin.dc.html` | access for one hub |
| Several hubs: tray and menu bar | Submenu, tooltips, popup, popover, notification | `design/screens/ScreenTrayHubs.dc.html` | connected, another hub down, selected hub off |
| Several hubs: wide | Hubs in one column (640 px at most) with addresses; Peers list and detail | `design/screens/ScreenWideHubs.dc.html` | from 720 px |
| Several hubs: Windows dark, macOS, Linux | The same views per platform | `design/screens/ScreenDarkHubs.dc.html`, `ScreenMacHubs.dc.html`, `ScreenLinuxHubs.dc.html` | light and dark |
| Several hubs: Android | Status, Hubs, add and Services, Rules, system surfaces | `design/screens/ScreenAndroidStatus.dc.html`, `ScreenAndroidHubs.dc.html`, `ScreenAndroidAdd.dc.html`, `ScreenAndroidRules.dc.html`, `ScreenAndroidSystem.dc.html` | light and dark; tile, notifications, tablet |
| Android updates | Updates group in Settings, permission sheet, two notifications | `design/screens/ScreenAndroidUpdates.html` (opens in any browser) | 16 states, installed by a store, built by hand; light and dark |
| Local network: Peers | List, and a peer's page with the Path row | `design/screens/ScreenLocalPeers.dc.html` | on the local network, through the hub |
| Local network: the setting | Local network group in Settings | `design/screens/ScreenLocalSetting.dc.html` | on, off, two hubs don't take part, not possible on this device, older service |
| Local network: macOS and Linux | Peer page, Settings tab, Peers, Preferences | `design/screens/ScreenLocalMacLinux.dc.html` | off after an update, without nftables; light and dark |
| Local network: Android | Settings, Peers, a peer's page | `design/screens/ScreenLocalAndroid.dc.html` | on, permission not given, Android no longer asks, two hubs don't take part; light and dark |
| Local network: dark and high contrast | Windows Peers and Settings | `design/screens/ScreenLocalContrast.dc.html` | dark, high contrast |
| Local network: tray and menu bar | Copy peer address on three systems | `design/screens/ScreenLocalTray.dc.html` | peers on the local network and not |
| Peers of every hub | List, and a peer's page with an entry per address | `design/screens/ScreenAllPeers.dc.html` | two hubs, a device on both, other name, on another hub only, one hub (unchanged) |
| Peers of every hub: states | List and page | `design/screens/ScreenAllPeersStates.dc.html` | a hub stops answering, never answered, the Internet profile, four hubs with long names |
| Peers of every hub: macOS and Linux | List and page | `design/screens/ScreenAllPeersMacLinux.dc.html` | light and dark |
| Peers of every hub: Android | List and page | `design/screens/ScreenAllPeersAndroid.dc.html` | light and dark; offline on one hub |
| Peers of every hub: wide, dark, high contrast | List and detail from 720 px | `design/screens/ScreenAllPeersWide.dc.html` | Windows and macOS |
| Peers of every hub: tray and menu bar | Copy peer address on three systems | `design/screens/ScreenAllPeersTray.dc.html` | two hubs, a hub that doesn't answer |
| Network adapters, with adapters for apps | One page, two parts | `design/screens/ScreenAppAdapters.dc.html` | no app, two apps, an app's menu, four reasons an adapter isn't used |
| Adapters for apps: add and change | Dialog over the page | `design/screens/ScreenAppAdaptersEdit.dc.html` | choose the app, first app with the warning, order, four adapters |
| Adapters for apps: macOS and Linux | Page and dialog | `design/screens/ScreenAppAdaptersMacLinux.dc.html` | Safari, an app that ran before; light and dark |
| Adapters for apps: Status, Rules, import | The same views with the new lines | `design/screens/ScreenAppAdaptersAround.dc.html` | off, connected, a rule's menu, a file that brings the first apps, a file with adapters only |
| Adapters for apps: dark and high contrast | Page and dialog on Windows | `design/screens/ScreenAppAdaptersContrast.dc.html` | dark, high contrast |
| Adapters for apps: tray and menu bar | Icon, tooltip and menu while off | `design/screens/ScreenAppAdaptersTray.dc.html` | off, the selected hub off |
| Peer names | List, and a peer's page with the Names part | `design/screens/ScreenPeerNames.dc.html` | two hubs, one hub, search |
| Peer names: other cases | List and page | `design/screens/ScreenPeerNamesStates.dc.html` | the short name leads elsewhere, two names, many and long names |
| Peer names: macOS and Linux | List and page | `design/screens/ScreenPeerNamesMacLinux.dc.html` | a name's menu, full names only, no names; light and dark |
| Peer names: tray, menu bar and Status | Copy peer name on three systems; the address row's menu | `design/screens/ScreenPeerNamesTray.dc.html` | 14 peers, two hubs with one name, full names only |
| Peer names: wide, dark, high contrast | List and detail from 720 px; the editor | `design/screens/ScreenPeerNamesContrast.dc.html` | Windows |
| Names set by hand: the editor | Dialog over Admin > Peers | `design/screens/ScreenPeerNamesEdit.dc.html` | the way in, a third name, none yet, a taken name, eight names |
| Names set by hand: what can go wrong | Dialogs and the list | `design/screens/ScreenPeerNamesRefused.dc.html` | reserved name, taken meanwhile, no answer, old hub, revoke, add a peer |
| Names set by hand: macOS and Linux | Dialog and menu | `design/screens/ScreenPeerNamesEditMacLinux.dc.html` | while the key signs; light and dark |
| Peer names: Android | List and page | `design/screens/ScreenPeerNamesAndroid.dc.html` | the short name leads elsewhere, Private DNS; light and dark |
| Android 17 without the permission | Peers, Services, Settings, the first sheet | `design/screens/ScreenLocalPermission.dc.html` | Android still asks, no longer asks, several hubs, switch on and off. Its texts replace those in `ScreenLocalAndroid.dc.html` |
| iOS: Status | Round button, routes, profile, one group of rows | `design/screens/ScreenIosStatus.dc.html` | connected, connecting, off, off with always rules, down |
| iOS: Status, other cases | The same page | `design/screens/ScreenIosStatusMore.dc.html` | several hubs, a hub without an answer, the selected hub off, off on this network, turned off in iOS's Settings, another VPN |
| iOS: what opens from Status | Menus and sheets | `design/screens/ScreenIosStatusSheets.dc.html` | More, my address, exit route, change my address, address taken, the build runs out |
| iOS: first run | One page per step | `design/screens/ScreenIosFirstRun.dc.html` | scan, no camera, review, wrong bundle, VPN permission, refused, notifications |
| iOS: Peers | List and page | `design/screens/ScreenIosPeers.dc.html` | one hub, several, search by a name, names, full name only, not connected |
| iOS: Services | List, access menu, add | `design/screens/ScreenIosServices.dc.html` | reachable, not reachable, this iPhone, none yet |
| iOS: Rules | List, menus, add | `design/screens/ScreenIosRules.dc.html` | skipped, hub off, inactive, wrong port, a file with app rules, empty |
| iOS: Hubs | List, menu, questions, add and replace | `design/screens/ScreenIosHubs.dc.html` | normal, problems, rename error, remove |
| iOS: Settings, Network, Diagnostics, licenses | Grouped lists | `design/screens/ScreenIosSettings.dc.html` | all networks, only some |
| iOS: outside the app | The control and the alerts | `design/screens/ScreenIosOutside.dc.html` | 8 states of the control, 5 alerts |
| iOS: dark and high contrast | Status, Peers, Rules, controls, a question | `design/screens/ScreenIosLooks.dc.html` | dark, Increase Contrast, both |
| iOS: large text and sizes | Status, Peers, Rules, first run | `design/screens/ScreenIosSizes.dc.html` | 200 %, the largest size, iPhone SE, Pro Max, landscape |
| iOS: if the trial says no | The screens that would change | `design/screens/ScreenIosTrial.dc.html` | see "What depends on the trial" |

### Scoped exceptions

| Where | What differs | Why | Logged as |
|---|---|---|---|
| Diagnostics and Admin | Technical terms allowed (handshake, wg0, MTU, sing-box, SNI) | Expert layer only | D018 |
| Windows InfoBar, macOS and GNOME banners | Native severity colors may differ slightly from the GrouPN status palette | Native components first | D017 |
| Canvas mockups | Font sizes 13 and 15 px and spacing steps 6, 10 and 14 px appear outside the token scale | Stand-in rendering only. Each app uses its own type ramp and spacing, mapped from the roles above | S20 evaluator note |

### Per-OS adaptation

**Windows (M4.2), WinUI 3 with Fluent 2:**
- **Window:**
  - An OverlappedPresenter window, 400 x 760 by default, 360 x 560 minimum, on a Mica backdrop.
  - X hides the window to the tray: cancel Closing and call `WindowExtensions.Hide`, with `DispatcherShutdownMode.OnExplicitShutdown` (M0.5).
  - Single instancing and start at login are not proven yet.
- **Navigation:**
  - A SelectorBar under the title bar (or NavigationView with `PaneDisplayMode="Top"`) for the four views.
  - More is a button with a MenuFlyout.
  - Wide layout: a Grid with an AdaptiveTrigger at 720 epx.
- **Tray:**
  - H.NotifyIcon.WinUI 2.5.x (2.5.0-beta.3 tested; never 2.4.1, never the ActiveWindow mode).
  - The right-click ContextMenuMode is PopupMenu: native Win32, holding only text, disabled, check, radio, submenus and separators.
  - Left click opens the popup window from M0.5: an OverlappedPresenter with `SetBorderAndTitleBar(true, false)`, always on top, not in switchers, placed with `Shell_NotifyIconGetRect` and `CalculatePopupWindowPosition`. It hides on deactivation, has a 300 ms reopen guard, and uses an Acrylic backdrop.
  - Clicks arrive only through commands.
  - An exception in tray callbacks kills the process, so crash logging is required.
  - Tooltip strings stay under 127 characters; the canonical ones are in Content.
  - The tray icon is drawn on a 16 px grid and shipped at 16, 20, 24 and 32 px, with light and dark taskbar variants. Use `ForceCreate(enablesEfficiencyMode: false)`.
- **Controls:**
  - The hero is a custom round ToggleButton whose AutomationProperties.Name holds the state and the action.
  - The route line uses Line/Path with `StrokeDashArray`.
  - The profile picker needs a decision at M4.2: CommunityToolkit's Segmented (a new dependency) or a horizontal RadioButtons.
  - Banners are InfoBar; dialogs are ContentDialog; switches are ToggleSwitch; lists are ListView.
- **Type:** hero `TitleTextBlockStyle`, section `SubtitleTextBlockStyle`, body `BodyTextBlockStyle` and `BodyStrongTextBlockStyle`, caption `CaptionTextBlockStyle`, address in Consolas.
- **Tokens:**
  - One `GrouPN.Tokens.xaml` ResourceDictionary with Light, Dark and HighContrast ThemeDictionaries, as brushes named from the token path (`GrouPNTunnelFillBrush`, `GrouPNRouteDirectBrush`, and so on).
  - In HighContrast, every brush maps to a `SystemColor*` resource: window text, highlight, button face, gray text.
- **Notifications:** an app toast when the VPN goes down or comes back (a setting).
- **Several hubs:**
  - Status gets a Hubs row with a Manage hubs button; the Hubs page lists radio rows. Rename and Remove are ContentDialogs. Remove uses an outlined red button.
  - The Hubs submenu uses native radio and check items. The popup adds "2 of 3 hubs connected" and Manage hubs.
  - The tray icon follows the selected hub. When only other hubs are connected, it shows the off-with-rules icon.
  - Tooltips over 127 characters shorten the hub names first.

**macOS (M4.3), SwiftUI with the HIG:**
- **Menu bar:**
  - MenuBarExtra in `.window` style with MenuBarExtraAccess (`.menuBarExtraAccess(isPresented:)` first). The popover holds the Status content.
  - Copy, buttons and menu items use title case: Copy My Address, Open GrouPN, Quit GrouPN.
  - The menu-bar icon must be a template image (monochrome), so state is carried by shape only. The tray mark's five states were drawn for that.
- **Window:**
  - `Window(id:)` with `.defaultLaunchBehavior(.suppressed)`.
  - Use the fronting steps from M0.4: switch to `.regular` while open, `openWindow`, `NSApp.activate()`, `makeKeyAndOrderFront` with `orderFrontRegardless`, then back to `.accessory` on close.
  - The app cannot front itself on a background event, so "VPN down" uses a user notification whose action opens the window.
  - Call `disableAutomaticTermination` at launch; M4.3 runs the long idle test.
- **Navigation:**
  - The four views switch in a floating Liquid Glass bar at the window's bottom (`glassEffect(.regular)`, not interactive, so hovering changes no color; a material capsule on macOS 15): each view's SF Symbol (`power`, `person.2`, `server.rack`, `list.bullet`) over its name, the current one in a tunnel-tinted capsule; pages scroll under it. Canvas: GrouPN macOS in Liquid Glass.
  - More is a toolbar Menu of plain dots (`ellipsis`, no menu arrow): Import Bundle…, Diagnostics, Admin.
  - Settings is the standard Settings scene (⌘,) and the app menu holds Quit.
  - Narrow uses NavigationStack; from 720 pt, list and detail sit side by side.
- **Controls:**
  - Every button is a capsule: `.glass` by default, `.glassProminent` for the main action (tinted with the tunnel color) and for a sheet's default button; macOS 15 draws `.bordered` and `.borderedProminent` capsules. Segmented choices are glass capsules with a sliding accent pill; cards are continuous 14-point boxes with a faint fill.
  - The window's hero is 160 points (glyph 38, label 17); while connected, tunnel-colored waves spread from it (one still halo with Reduce Motion).
  - Toggles use `.switch`; lists use List with sections; dialogs are `.alert` and `.sheet`.
  - SF Symbols as needed, for example `doc`, `lock`, `exclamationmark.triangle`, `checkmark`, `xmark.circle`, `arrow.clockwise`, `plus`, `ellipsis`.
- **Type:** hero `.largeTitle` or `.title`, section `.title3` or `.headline`, body `.body`, caption `.caption`, address `.body.monospaced()`.
- **Tokens:**
  - Asset-catalog color sets named after the token path (`GrouPN/TunnelFill`), with Any, Dark and High Contrast appearances.
  - Read `colorSchemeContrast`, `accessibilityReduceMotion` and `accessibilityReduceTransparency`.
  - Liquid Glass (macOS 26+) applies only where the system puts it, never on content.
- **Several hubs:**
  - The popover gets a Hubs button that opens the same menu as the other trays: Selected Hub, Connected, Manage Hubs….
  - The Hubs page is a pushed page with an Add Hub… toolbar button (`plus`). Rename is a sheet; Remove is an alert with a destructive button.
  - The menu-bar icon follows the selected hub, as on Windows.

**Linux (M4.4), GTK4 and libadwaita with the GNOME HIG (KDE via ksni):**
- **Window:**
  - AdwApplicationWindow, 400 x 760 by default, 360 x 560 minimum.
  - AdwToolbarView with an AdwHeaderBar, and an AdwViewStack with four pages.
  - The AdwViewSwitcher sits in the header bar when wide. Below a breakpoint (an AdwBreakpoint whose value M4.4 sets where the four titles stop fitting), an AdwViewSwitcherBar sits at the bottom.
  - Narrow details use AdwNavigationView; from 720 px, an AdwNavigationSplitView.
- **More:** the primary menu (`open-menu-symbolic`): Import Bundle…, Diagnostics, Admin, Preferences, Keyboard Shortcuts, About GrouPN, Quit.
- **Controls:**
  - AdwPreferencesGroup and AdwActionRow (boxed lists); AdwStatusPage for empty and error pages.
  - AdwBanner for the down state; AdwToastOverlay for "Address copied"; AdwAlertDialog for confirmations.
  - The profile picker uses AdwToggleGroup if the libadwaita floor is 1.7 or later, otherwise linked GtkToggleButtons. The WSL lab floor is 1.5, so M4.4 decides the floor.
- **Type:** style classes `title-1` (hero), `title-4` or `heading` (section), `body`, `caption`, and `monospace` plus `numeric` for addresses.
- **Tokens:** a GTK CSS provider with the token colors as named colors. Load a high-contrast sheet when `AdwStyleManager:high-contrast` is set; with animations off (`gtk-enable-animations`), there is no pulse.
- **Tray (from docs; M0.5's Linux checklist is open):**
  - ksni SNI with a DBusMenu holding the same items as Windows; item icons by theme name (`network-vpn-symbolic`, `edit-copy-symbolic`).
  - There is no popup at the icon; activate opens the window.
  - KDE: left click activates, right click opens the menu, and tooltips show.
  - GNOME with the extension: a click opens the menu, and there are no tooltips.
  - Stock GNOME has no tray: window only, and closing it quits the app while the agent keeps the VPN up.
  - Hold an `ApplicationHoldGuard` only while a tray exists.
- **Copy casing:** buttons and menu items use title case, as the shipped app does ("Add Rule", "Copy Address"). Dialog titles that ask a question stay in sentence case.
- **Several hubs:**
  - Hubs is an AdwNavigationPage: a boxed list of AdwActionRows with a GtkCheckButton radio as prefix, and Add Hub… (`list-add-symbolic`) in the header bar.
  - Remove is an AdwAlertDialog with a destructive response. Through is an AdwComboRow.
  - The tray menu gets the same Hubs submenu. Stock GNOME has no tray, so the Hubs row on Status does that work.

**Android, Jetpack Compose with Material 3 (M2.4 adds several hubs):**
- **Status:** the Hubs row appears from two hubs up and opens the Hubs page.
- **Hubs page:** the same rows as on desktop, with an extended FAB "Add hub". On a tablet it stays one column beside the navigation rail and shows this device's address on each hub.
- **Rules:** Always rules for domains, addresses and ports get the Through field, as a menu in the rule sheet. The app list has no hub field: on Android it decides only which apps use the VPN.
- **Quick Settings tile:** a tap connects or disconnects the selected hub; a long press opens Hubs. Labels: "home · Full", "home off · office on".
- **Notification:** the title names the selected hub ("Connected to home · Full"), and other hubs follow in the text. The alerts for down and back make no sound and don't vibrate (Mehran, 2026-12-27).
- **Targets:** 48 dp at least. The radio and the button in a hub row are separate targets.
- **Updates (M2.7):** one group in Settings. The middle row says how things stand, and the last row holds the one action for it. The Google Play build has no switch and no check. The Updates notification channel is silent, and each of its two notifications shows once per release.

**iOS (v0.3 M7.1), SwiftUI with the HIG:** iOS 26 and later, iPhone only, through TestFlight. The Android app is the model: what isn't named here is as there. What iOS allows was checked in Apple's documentation on 2026-12-28.
- **Navigation:**
  - A tab bar with Status, Peers, Services and Rules (`power`, `person.2`, `server.rack`, `list.bullet`). It stays visible and holds no actions.
  - Status has an inline title "Status" and one toolbar button, More (`ellipsis`): Hubs, Import Bundle…, Diagnostics, then Settings. The other views have a large title.
  - Adding is a plus in the toolbar of Services, Rules and Hubs. Rules also has import and export there.
  - Pages: Hubs, a peer, Settings, Network, Diagnostics, licenses. Sheets: exit route, my address, a rule, a service, with Cancel on the left and the action on the right. Questions, renaming and removing are alerts.
- **Liquid Glass:**
  - The system puts it on the tab bar, toolbars, sheets, menus and alerts. Lists, cards and buttons inside the content have none.
  - The one custom glass control is the round button while connected: `glassEffect(.regular.tint(…))` with the tunnel color, and one still ring around it. Off is solid ink, connecting a teal ring, down a red tint with a red edge.
  - With Reduce Transparency or Increase Contrast the round button is a solid fill, and cards and bars have a 2 pt edge with Increase Contrast. An iOS 27 user can make glass clearer, so the label is checked at both ends of that slider.
- **Status:** the round button (152 pt), the state, the routes, the profile picker (`.segmented`, at least 44 pt high), then one group: Hubs (from two hubs up), my address with Copy and a menu, Exit route, Network, Rules. With a problem, the Hubs row has the count and the hub's name under its title.
- **iOS's own VPN switch** knows only on and off:

| What happened | What Status shows |
|---|---|
| Off, but always rules or kept services are active | "Off · 3 rules active", and "iOS shows its VPN sign while rules are active." |
| The VPN was turned off in iOS's Settings and stays off | "Off" / "Turned off in iOS's Settings"; with always rules also a notice and "Turn Rules Back On" |
| Another app's VPN took over | "Off" and the notice "Another VPN is on". Connecting GrouPN turns the other one off, so nothing asks first |
| The permission was refused, or the VPN was deleted in iOS's Settings | The page "GrouPN needs the VPN permission" with Try Again and Open iOS Settings |

- **Keep GrouPN on:** the first switch in Settings, on from the start. It is iOS's connect on demand. Disconnect in GrouPN turns that off first and Connect turns it on again; otherwise the VPN would come right back. There is no switch that blocks traffic outside the VPN.
- **Use GrouPN on:** all networks, or only some, each with a switch. Wi-Fi names need no location permission while GrouPN's VPN is installed. A network is listed once the iPhone has joined it with GrouPN installed.
- **Rules:** domains, addresses, ranges and ports. There are no app rules: iOS allows them only on managed devices. An imported file's app rules are left out, and the message says how many and why.
- **Local network:** the switch and the lines about hubs, as elsewhere. No permission is asked: the VPN extension has access without it. The app itself never contacts an address on the LAN; it asks the extension.
- **Services on this iPhone:** as on Android, with a line that peers reach a service only while its app is open.
- **A bundle file** opens in GrouPN from AirDrop, Files or Mail, on the review page. "Open a Bundle File" and the camera are the other ways.
- **The control** (Control Center, Lock Screen, Action button): a toggle for the selected hub with the G state marks as custom symbols, "GrouPN" and the tile's words. It asks to unlock first, on and off. While the iPhone is locked, iOS hides the words. Before the first bundle it opens the app. Settings says how to add it.
- **Alerts:** passive, asked for without sound. Down, back, a hub down, a hub back, and the build that runs out. None shows while GrouPN is in front.
- **A build that runs out:** the build carries its own date, since iOS doesn't tell it. Settings > Updates always shows it with Open TestFlight, Diagnostics too. Status shows a notice in the last 14 days, and one alert comes 7 days before.
- **Type:** the system's text styles: state `.title` bold, page titles `.largeTitle`, rows `.body`, second lines `.subheadline`, hints `.footnote`, addresses `.body.monospaced()`.
- **Large text:** from the first accessibility size on
  - a row stacks: its title, its value under it, its buttons below, with the arrow or the menu on the right;
  - the profile picker becomes three rows;
  - the round button keeps only its glyph, and its word stands under it;
  - a domain breaks after a dot, never inside a word.
- **Sizes:** drawn for 375 x 667 to 440 x 956 points. Landscape and an open iPhone Duo have the same screens in one column, 520 pt wide at most. Every page scrolls.

**What depends on the trial (v0.3 M7.2).** The memory of a VPN extension is limited, and Apple doesn't say how. `ScreenIosTrial.dc.html` shows the other side of each point:

| If this doesn't work | The design becomes |
|---|---|
| Several hubs at once | One hub connected at a time: selecting one switches. No Connect per hub, no count, no Through in rules |
| Always rules while GrouPN is off | "Off" / "Always rules wait until you connect", and a notice on Rules |
| The Full profile with many connections | The profiles stay. When iOS stopped GrouPN several times, a notice offers LAN |
| Always rules on a network that wasn't chosen | GrouPN is fully off there, and the note under the networks says so |
| Names | Full names only, or "Names don't work on this iPhone now" |
| The local network | No switch, no words on Peers, no Path row |
| The control, or alerts from the extension | Their part of Settings goes, and the question about notifications with it |
| Services on this iPhone | That part of Services goes |

### Token mapping per toolkit

| Token | Windows (XAML resource) | macOS (asset color) | GNOME (GTK CSS name) |
|---|---|---|---|
| `color.bg.window` | none (Mica, system window background) | `windowBackgroundColor` | `window_bg_color` (Adwaita) |
| `color.surface.card` | `CardBackgroundFillColorDefaultBrush` | `controlBackgroundColor` | `card_bg_color` |
| `color.fg.default` / `muted` | `TextFillColorPrimaryBrush` / `TextFillColorSecondaryBrush` | `.primary` / `.secondary` | `window_fg_color` / `.dim-label` |
| `color.tunnel.fill` / `fg` | `GrouPNTunnelFillBrush` / `GrouPNTunnelForegroundBrush` | `GrouPN/TunnelFill` / `GrouPN/TunnelForeground` | `@groupn_tunnel_fill` / `@groupn_tunnel_fg` |
| `color.route.direct` | `GrouPNRouteDirectBrush` | `GrouPN/RouteDirect` | `@groupn_route_direct` |
| `color.status.down.*` | `GrouPNStatusDown*Brush` | `GrouPN/StatusDown*` | `@groupn_status_down_*` |
| `color.status.bypassed.*` | `GrouPNStatusBypassed*Brush` | `GrouPN/StatusBypassed*` | `@groupn_status_bypassed_*` |

Neutral roles use the toolkit's own semantic colors where they exist (left columns). The GrouPN tokens hold the values the mockups use and the values for custom pieces.

iOS, asset colors with Any, Dark and High Contrast appearances (`design/tokens/tokens.ios.json` has the values that differ from the shared ones):

| Token | iOS | Note |
|---|---|---|
| `color.bg.window` | `systemGroupedBackground` | |
| `color.surface.card` | `secondarySystemGroupedBackground` | Cards have a 26 pt radius, as iOS 26 lists do |
| `color.fg.default` | `.primary` | |
| `color.fg.muted` | `GrouPN/Muted` | Not `.secondary`: that is under 4.5:1 on a card |
| `color.accent` (iOS only) | `GrouPN/Accent` for text and icons, `GrouPN/AccentFill` for main buttons and switches | iOS blue, darker in light and lighter in dark |
| `color.tunnel.*`, `color.route.direct`, `color.status.*` | As on macOS, same names | |

## Content

- Voice: `voice.plain`. Short and specific, active voice, reading grade 7 (copy lint: grade 3.6 overall), no exclamation marks.
- Case: sentence case on Windows and Android; title case for buttons and menu items on macOS, iOS and Linux.
- Tone map: no humor anywhere. Errors say what happened and how to fix it; destructive titles name the verb and the object.
- Glossary:
  - Preferred terms: VPN, peer, node, phone, profile (LAN, Internet, Full), exit route (REALITY, CDN fallback), always via VPN, never via VPN, rule (never "entry"), bundle, service, admin, sign (an admin change), go direct.
  - Hub: a GrouPN server this device has joined, with its own LAN. The agent's contract calls it a profile; the apps never do, because profile means LAN, Internet or Full. Hub names are written as typed, with no quotes.
  - Selected hub: the one that sets the profile, exit route and services. Not "default", "active" or "global".
  - Local network: the path between two devices on one LAN that skips the hub. Never "direct", which means outside the VPN, and never "LAN", which is a profile.
  - Adapters for apps: the adapters one app prefers. An app "prefers" them and "uses" one now. Never "exception", which is the contract's word.
  - The device's order: the order on the Adapters page, which every other app follows.
  - Names of a peer: its own name, and names set by hand. Never "alias", "hostname" or "DNS name". The full name is the one that ends in groupn.internal.
  - "Exit route" rather than "exit", because the tray menu also has Quit.
  - Kept out of the Status, Peers, Services and Rules views: WireGuard, sing-box, wgframe, handshake, AllowedIPs, SNI, endpoint, UUID, fail-open. Diagnostics and Admin may use them.
- Numbers and dates: `Intl` for the locale. Relative times under 24 h ("2 h ago"), then the date, and times in the device's time zone.
- Canonical strings:
  - Button: "Import and connect"
  - Error: "This bundle is for a phone. Import it in the sing-box app on phone-03, and choose the bundle made for this computer here."
  - Empty state: "No rules yet. Add a domain or address that should always use the VPN, even while GrouPN is off. Or add one that should never use it."
  - Confirmation: "Revoke laptop-02?" / "laptop-02 loses access now. Its keys can't be restored; it would need a new bundle. Your key signs this change." / "Revoke laptop-02"
  - Tooltip: "GrouPN: connected in Full since 09:14. 3 always rules, 2 never rules."
  - Toast: "Address copied"
  - Notification: "VPN down. Always rules go direct until it is back."
  - Onboarding: "Import the bundle file your admin made for this device."
  - Loading: "Connecting…"
  - Success: "Connected"
- Canonical strings for several hubs:
  - Status title: "Connected to home"; with the selected hub off, "home is off" / "office stays connected"
  - Hubs row: "2 of 3 connected"; with a problem, "office can't be reached"
  - Hubs page: "The selected hub sets your profile, exit route and services. Other connected hubs carry their own LAN and the rules that use them."
  - Overlap: "lab and home both use 10.66.0.0/24. Disconnect home first, then connect lab."
  - Limit: "This device holds 8 hubs at most. Remove one to add another."
  - Rename error: "A name can't contain spaces. Try head-office."
  - Replace: "This device already has office. The new bundle replaces its keys and address. The name office and the rules that use it stay."
  - Remove: "Remove office from this device?" / "This device disconnects from office and deletes its keys. To come back, you need a bundle for office." / "Remove office"
  - Tooltips: "GrouPN: home connected in Full since 09:14. 2 of 3 hubs connected."; "GrouPN: home connected in Full. office can't be reached."; "GrouPN: home is off. office stays connected."
  - Notifications: "office can't be reached" / "home stays connected. 1 rule that uses office is skipped until it answers."; "office is back" / "1 rule uses office again."
- Canonical strings for the local network:
  - Switch: "Use the local network between devices" / "Devices on the same network reach each other without the hub. The traffic stays encrypted." While on, also: "Turning this off can pause traffic between them for a few seconds."
  - Android's switch: "Devices on the same network reach each other without the hub, still encrypted. This phone does so only while you use it."
  - Hub lines: "home has this turned off" / "Its devices reach each other through home."; "office needs a newer version" / "Until then its devices reach each other through office."
  - Linux without nftables: "This device can't use the local network yet" / "Install the nftables package. GrouPN tries again within 5 minutes."
  - Windows: "This device can't use the local network now" / "Windows is set to pass on traffic that isn't for this device. Traffic between devices goes through the hub."
  - Any other cause, under the same title: "The link couldn't be opened. GrouPN tries again within 5 minutes."
  - Linux note: "Firewall rules that name groupn don't cover this link. Name groupn-d0 as well."
  - Older service: "Using the local network needs a newer GrouPN service."
  - Android 17, in Settings: "Android doesn't let GrouPN use your local network" / "Until you allow it, this phone gets no peers, services or names, and traffic between your devices goes through the hub."; with the switch off, "Until you allow it, this phone gets no peers, services or names."; once Android no longer asks, "Allow it for GrouPN in Android's settings. Until then, this phone gets no peers, services or names, and traffic between your devices goes through the hub."
  - Android 17, on Peers and Services, under the same title: "Your hub's address counts as local too. Until you allow access, this phone gets no peers, services or names. The VPN itself works." (several hubs: "Your hubs' addresses count as local too."); once Android no longer asks, "Your hub's address counts as local too. Allow access for GrouPN in Android's settings. Until then, this phone gets no peers, services or names. The VPN itself works."
  - Android 17, before the first connection: "Let GrouPN reach your local network" / "To Android, your hub's address counts as local too. Without access, GrouPN can't show peers, services or names, and can't reach a hub on your Wi-Fi. Android asks you next."
- Canonical strings for adapters for apps, in Windows casing:
  - Page: "An app can prefer adapters of its own, such as Wi-Fi for one program. Everything else keeps the device's order."
  - Standing note (Windows, macOS): "While an app is listed here, GrouPN handles all of this device's traffic, also while it is off. It can be slower, and ping and IPv6 don't work."
  - Dialog: "Choose an app"; "Adapters for Firefox" / "Tried in this order. While none works, Firefox follows the device's order."
  - Warning: "This changes more than Firefox" (import: "This changes more than these apps") / "While any app has its own adapters, GrouPN handles all of this device's traffic, also while it is off or in the LAN profile. Connections can be slower, and ping and IPv6 don't work. A short connection can miss the choice."
  - Linux: "Quit Firefox and open it again so this applies."
  - An adapter set to never: "Ready. Set to never for everything else"
  - Limit: "An app can prefer 4 adapters at most. Remove one to add another."
  - Status and tray: "Off · 1 app adapter active", "Off · 2 app adapters active"; "2 apps have their own adapters"
  - Tooltips: "GrouPN: off. 2 apps have their own adapters."; "GrouPN: home is off. 2 apps have their own adapters."
  - Import: "The adapters of 2 apps will be set. An adapter this device doesn't have waits until it is connected."; with no rule in the file, "There are no new always or never rules in this file." and the button "Import adapters"
- Canonical strings for peer names, in Windows casing:
  - List: "Also bank, files"; "Also cache, docs, 6 more"
  - Names part: "Names" / "Use them wherever you would type the address."; with several addresses also "They lead to 10.66.0.24."
  - Under a name: "Its own name"; "Its name on office"; "Set by hand"; "Its full name. The short one leads to desk-01 on home" (a peer of another name there: "leads to another device on home")
  - macOS: "Copy Name", "Copy Full Name"; "If this Mac's network or another VPN also has a device called nas-04, the short name leads there. The full name always leads here." It names the first short name in the list, and isn't there when only full names show
  - Linux: "Names don't work on this device yet" / "They need the systemd-resolved package. Until it is installed, use the address."
  - Android: "Names don't work on this phone now" / "Private DNS is set to one provider, so Android doesn't ask GrouPN for names. Set it to Automatic, or use the address." / "Open network settings"
  - Tray: "Copy peer name"; Status: "Copy my name (laptop-07)"; toast: "Name copied"
  - Editor: "Names…"; "Names of nas-04" / "Peers on home reach nas-04 by these names too. Its own name stays."; "Another name", "3 of 8", "Lowercase letters, digits and hyphens."; "nas-04 has only its own name."; "Save names"; "Saving. Your key may ask you to confirm."
  - Refused: "photos is used by desk-01. Pick another name." (who has it isn't known: "photos is taken. Pick another name."); "Programs look up wpad by themselves, so no peer can have this name."; "nas-04 already has the name bank."; "cloud is used by build-02 now. Remove it here to save the others."; a peer's own name: "desk-01 is already a peer. Pick another name.", "cloud is a peer now. Remove it here to save the others."
  - After saving: "Changed the names of nas-04"
  - Limit: "A peer can have 8 more names at most. Remove one to add another."
  - Old hub: "home needs a newer version to give peers more names."
  - Revoke: "Its names bank and files become free."; one name: "Its name bank becomes free."
- Canonical strings for iOS. Every other text is Android's, with "this iPhone" for "this phone", "iOS" for "Android", and title case on buttons and menu items:
  - Status: "iOS shows its VPN sign while rules are active."; "Turned off in iOS's Settings"; "Always rules are off too" / "They need GrouPN's VPN, and iOS has turned it off." / "Turn Rules Back On"
  - Another VPN: "Nothing goes through GrouPN"; "Another VPN is on" / "iOS runs one VPN at a time. When you connect GrouPN, the other one turns off."; route: "Everything · not through GrouPN"
  - Permission: "Let GrouPN set up a VPN" / "GrouPN uses iOS's VPN to reach your peers and send internet traffic through your server. iOS asks you next. Choose Allow." / "Set Up the VPN"; refused: "iOS didn't let GrouPN set up its VPN, so it can't connect. Try again and choose Allow." / "Open iOS Settings"
  - Notifications: "GrouPN tells you when the VPN drops and when it is back. The alerts make no sound."
  - Keep GrouPN on: "iOS starts GrouPN again after a restart, or if it stopped." / "To turn the VPN off, use Disconnect in GrouPN. Turned off in iOS's Settings, it comes back by itself."
  - Networks: "GrouPN runs on every Wi-Fi network and on mobile data."; "Not one of yours. GrouPN is off here."; "On other networks GrouPN turns off by itself; always rules and kept services still work. A Wi-Fi network shows here once this iPhone has joined it with GrouPN installed."
  - Rules: "2 app rules were left out. iOS doesn't let GrouPN choose apps."; "Use a port from 1 to 65535, such as tcp/443."; empty: "Add a domain, address or port that should always use the VPN, even while GrouPN is off. Or add one that should never use it."
  - Services: "iOS pauses apps in the background. Peers reach a service only while its app is open."
  - Control Center: "Turn GrouPN on and off from Control Center" / "Open Control Center, tap the plus, then Add a Control, and choose GrouPN. It works on the Lock Screen and the Action button too."
  - Updates: "TestFlight updates GrouPN" / "This build works until 28 March 2027." / "Open TestFlight"; on Status and as an alert: "GrouPN stops opening on 28 March" / "Install the newer build from TestFlight before then."
  - If the trial says no: "An iPhone connects to one hub at a time. Select another one to switch to it."; "Always rules wait until you connect"; "Rules work while GrouPN is connected" / "While it is off, always rules go direct on an iPhone."; "iOS stopped GrouPN 2 times today" / "Full carries every connection, and iOS gives a VPN little memory. LAN needs the least." / "Use LAN"; "Names don't work on this iPhone now" / "Another DNS setting on this iPhone answers first. Turn it off in iOS's Settings, or use the address."

### Content needed

| Placeholder | Where it appears | Owner | Status |
|---|---|---|---|
| App icon and final product name ("GrouPN" may change) | Title bars, tray mark, About | Mehran | done 2026-12-07: GrouPN, `design/brand/`; wiring into the apps and installers is open |
| The local service's name per OS | Service-unreachable page | M3.1 | open |
| Version strings | Settings, About | M7.2 | open |
| Free address range text | Change-address dialog | M2.6 (address pool) | open |

Licenses to carry: none in the apps (native icon sets ship with each OS). The canvas mockups use Lucide stroke paths (ISC) as stand-ins only.

### Open questions this design depends on

1. **Enrollment model** (Waiting on Mehran, before M2.6). The design uses bundle files. A one-time token would add a field to the same first-run page.
2. **Self-service address change** (same item). If it becomes admin-only, the address row says "Ask an admin to change it".
3. **Internet traffic in Full or Internet while REALITY is down.** Decided at M2.2 (Mehran, 2026-12-02): it waits. Unmatched flows are reset until the tunnel is back, and the copy stays "waiting for the tunnel". Always entries still fail open (decision 9).
4. **"Already in use on desk-01".** This error needs a server check; it ships only if M2.6 or M3.2 can answer it before enrollment.
5. **CDN exit route.** It is disabled until `CDN_DOMAIN` is set (Waiting on Mehran, before M5.1).
6. **Tray icon at 16 px.** The hollow nodes and dotted lines are drawn on a 16 px grid. M4.2 checks them on a real taskbar at 100% scaling, light and dark, and thickens them if they blur.

## Data visualization

Skipped (S18, D019): GrouPN shows no charts. Diagnostics shows plain numbers. If throughput history is added later, rerun S18.

## Accessibility

- Level: `a11y.aa-plus`. Floor: WCAG 2.2 AA. APCA is advisory.
- Contrast: 51 semantic pairs across light, dark and high contrast all pass (`contrast.py`, 2026-11-28). Primary body text is at 7:1 or more in light and dark. One failure was fixed: `border.control` moved from `#8a9298` (2.95:1 on the window) to `#6b7379` (4.50:1).
- Targets: native control sizes, never below 24 x 24. Rows are 44 to 56 tall; icon buttons 32 x 32.
- Focus: the native focus visuals on each OS. Custom pieces use `focus.ring` (2 px, offset 2).
- Screen readers:
  - The hero button's name is its action (Connect, Disconnect, Cancel). The state title beside it is announced when it changes. There is no pressed state, which would announce the toggle twice.
  - The route figure carries one name listing every route.
  - State changes are announced: a UIA live region on Windows, `AccessibilityNotification` on macOS, `gtk_accessible_announce` on GTK.
  - Rule tags read "Always via VPN" and "Never via VPN".
  - Hub rows: the radio's name is the hub, with its state line as the description. The button names its hub ("Disconnect office"), and the menu button reads "More for office".
  - A change in any hub's state is announced with the hub's name, once.
- High-contrast theme: yes (`tokens.hc.json`; system colors on Windows).
- Reduced motion: no pulse and an instant state swap. Reduced transparency: solid surfaces from each OS.
- Keyboard: every action is reachable without a pointer, with shortcuts listed in Patterns. The tray menu follows the OS's keyboard access.
  - Hubs page: arrow keys only move the focus inside the radio group, and Space selects; Tab reaches each row's button and menu. Moving through the list must not select or connect anything. After Remove, focus goes to the next row; after a dialog, back to the control that opened it.
- Several hubs, checked 2026-12-23: 63 more color pairs (Windows dark, macOS, Linux, Android) all pass. Text wrapping, keyboard paths and screen readers were not checked on the mockups; M2.3 and M2.4 check them in the apps.
- Local network, checked 2026-12-25: 26 color pairs pass. "Local network" is part of a peer row's accessible name; a peer that changes its path is not announced, since it can happen often. The lines under the switch are its description.
- Peers of every hub, checked 2026-12-25: 31 color pairs pass. A row's accessible name says each address with its hub ("nas-04, Node, Online, 10.66.0.24 on home, 10.67.0.24 on office"), and each Copy button names its address and hub. A hub that stops answering is announced once, as on Status.
- Adapters for apps, checked 2026-12-26: 36 color pairs pass. An app's row reads as "Firefox, prefers Wi-Fi, then Ethernet 2, uses Wi-Fi now". The buttons name the adapter ("Move Wi-Fi up"), and a move is announced as "Wi-Fi: 1st of 2"; the focus stays on the row that moved. A change of the adapter in use is not announced, since it can happen often. A failed save is.
- Peer names, checked 2026-12-27: 43 color pairs pass. A row's accessible name has the other names after the device's own ("nas-04, Also bank, files, Node, Online, …"). Copy buttons name what they copy ("Copy bank"), and Remove buttons what they remove. In the editor the focus stays in the field after Add, and a screen reader hears "cloud added, 3 of 8"; after Remove it goes to the next name's button, else to the field; after the dialog, back to the peer's menu. Enter in the field adds the name. Errors are announced and belong to their field or name.
- Large text, checked in the apps 2026-12-27 (v0.3 M6.1), at 200 %: Windows, Linux and Android. Large text on macOS was not checked.  - Every page scrolls, and Tab brings each control into view. On Windows every dialog scrolls too, and Esc closes it from any field.
  - Linux: with large text in a narrow window the addresses of a peer stand under its name, as the buttons of a hub do. The hero, its label and the rule tags are sized in points, so they grow with the text. A dialog's main button shortens its label before it widens the dialog.
  - Left as it is: on Windows a rule's detail line is cut after two lines, and "Reachable" on Services touches the edge of its half; on Android a word breaks beside "Add a service".
- macOS, checked 2026-12-27 with Increase Contrast and Keyboard navigation, in the look the release has: Tab reaches every control on Status, Peers, Hubs and in the names editor. The title bar's buttons carry their names themselves, since a toolbar drops a label's text in that look.
- iOS, checked on the sheets 2026-12-28: 67 color pairs pass in light, dark, and both with Increase Contrast. No text is cut off at the default size, at 200 % and at the largest accessibility size. Real glass, VoiceOver and touch wait for the app (M7.4).
  - Targets are at least 44 x 44 pt; the radio and the button of a hub are separate ones.
  - VoiceOver order on Status: the title, More, a notice about the build, the round button, the state, any other notice, the routes as one element, the profile, then the rows from top to bottom, and the tab bar last.
  - The round button's name is its action, and the state beside it is announced when it changes, as on the other systems. The check in a sheet's corner has the action's name ("Add Rule", "Change Address").
  - A row is one element with its lines; its Copy button and its menu are separate ("Copy 10.66.0.21", "More for my address"). Rule tags read "Always via VPN" and "Never via VPN", an inactive one "Always via VPN, inactive".
  - The control reads "GrouPN" and its words. Its state is in the symbol's shape too, not only in its color.
  - Reduce Motion: the ring around the round button is still in any case, connecting has no pulse, and states change at once.
  - After a sheet or alert closes, the focus goes back to what opened it; after Remove, to the next row.
- Accepted exceptions: none.
- Tests run at lock: listed in `design/_archive/transcript.md` under S20; per-platform screen-reader and keyboard passes belong to M6.2.

## Handoff

- Format: `handoff.code-first`. Audience: M4.2 (Windows), M4.3 (macOS), M4.4 (Linux), then every M5.x feature milestone.
- What ships:
  - this file;
  - `design/tokens/` (DTCG JSON in light, dark and high contrast, plus generated CSS);
  - `design/screens/` (the screens as Design Component files);
  - `design/references/` (rules and chosen modules);
  - `design/_archive/` (decision log, transcript, unchosen options).
- Visual reference: the Design canvas (private; it opens for Mehran's account only).
- Keeping design and code in sync:
  - Each app maps tokens once, in its own token file (`GrouPN.Tokens.xaml`, an asset catalog, a GTK CSS sheet), named after the token path.
  - A design change runs the design-wizard in change mode, which updates the log, the tokens and this file. Then `tokens_export.py` regenerates `tokens.css`, and the high-contrast and reduced-motion blocks are added back by hand.

### Several hubs: which screen goes where (v0.3 M2.3 and M2.4)

Paths are under `apps/`. Windows views are in `windows/App/Views`, macOS views in `macos/GrouPN/Sources/GrouPN`, Linux views in `linux/app/src`, and Android screens in `android/app/src/main/java/tech/mehran/groupn`.

| Screen | Windows | macOS | Linux | Android |
|---|---|---|---|---|
| Status with the Hubs row | `StatusView.xaml`, `StatusHero.xaml` | `StatusView.swift`, `StatusHero.swift` | `status_view.rs` | `ui/StatusScreen.kt`, `ui/StatusText.kt` |
| Hubs page, rename, remove | new view | new view | new view | new screen |
| Add hub, replace | `FirstRunView.xaml` review, reused | `FirstRunView.swift` review, reused | `first_run_view.rs` review, reused | `ui/FirstRunScreens.kt` review, reused |
| Rules list and Through | `RulesView.xaml`, `RuleRowView.xaml`, `RuleDialog.xaml`, `AppPickerDialog.xaml` | `RulesView.swift`, `AppPickerView.swift` | `rules_view.rs`, `app_picker.rs` | `ui/RulesScreens.kt`, `ui/RulesModel.kt` |
| Peers count line | `PeersView.xaml` | `LanViews.swift` | `peers_view.rs` | `ui/PeersScreens.kt` |
| Services count line, access per hub | `ServicesView.xaml`, `ServiceRowView.xaml` | `LanViews.swift` | `services_view.rs` | `ui/PeersScreens.kt` |
| Admin title | `AdminView.xaml` | `AdminView.swift` | `admin_view.rs` | none |
| Tray, popup, popover | `TrayPopupWindow.xaml`, `../Tray/TrayIcon.cs` | `PopoverView.swift`, `TrayContextMenu.swift`, `TrayMarkImage.swift` | `tray.rs` | `vpn/GroupnTileService.kt`, `vpn/Notifications.kt` |

What agent contract revision 24 does not give these screens:

1. `BundleSummary` doesn't say which hub a bundle is from, its default name, or whether it replaces one. The Add and Replace pages need this before the import.
2. A rule keeps only the id of a removed hub, so the row can't name it. That is why it reads "its hub was removed".
3. A rule doesn't report that it is skipped or inactive. The app works it out from the hub's state.
4. A hub that is off but held open for a rule has no exit state, so "still used" can't show whether that link is up.
5. `ServiceEntry` doesn't say whether its access level is for one hub or every hub. The check "Only while home is selected" needs it.
6. The hub limit (8, and 1 on Android until M2.4) isn't reported. The app learns it only when an import is refused.
7. Peers, services, this device's announced services and admin are for the selected hub only. The screens don't ask for more.
8. The existing alert setting covers every hub; there is no switch per hub, and the design has none.

Fix with this work, because a second hub makes them visible:

- Desktop imports a second hub's bundle silently, and Android replaces the first one silently (`android/core/src/engine.rs`). Both need the review page.
- Windows and macOS admin forms assume `10.66.0.` (`AdminPeersViewModel.cs`, `AdminPeerForms.cs`, `AdminPeersModel.swift`, `AdminPeerForms.swift`).
- Peers are keyed by name in `LanSnapshot.cs` (Windows) and `ui/PeersScreens.kt` (Android); duplicate names break them.
- No rule form mentions ports yet, and the Windows form can't read them.

### Local network: as built (v0.3 M3.3b)

Paths as in the table above; models are in `windows/ViewModels`, `macos/GrouPN/Sources/GrouPNCore` and `linux/core/src`.

| Part | Windows | macOS | Linux | Android |
|---|---|---|---|---|
| The words on Peers, a peer's page and in the tray | `Lan/LanViewModel.cs`, `Lan/TrayPeersViewModel.cs`, `PeerDetailView.xaml` | `Lan/LanModel.swift`, `LanViews.swift` | `lan/mod.rs`, `peers_view.rs` | `ui/LocalNetwork.kt`, `ui/PeersScreens.kt`; no peers in its tile |
| The setting | `Settings/LocalNetworkViewModel.cs`, `SettingsView.xaml` | `Hubs/LocalNetworkModel.swift`, `SettingsView.swift` | `local_network.rs`, `preferences_view.rs` | `ui/LocalNetwork.kt`, `vpn/LocalNetworkPermission.kt` |

- The state comes from the status as it changes; the peer list is up to 30 s old. A peer the list still has as offline shows as reached through the hub.
- The agent words why a device can't use the local network (`LinkProblem` in `shared/src/direct.rs`), so every app says the same. It shows once, above the lines about hubs.
- With an older service the Path row says "Through home".
- Windows keeps its row style on a peer's page: the label beside the value, where the sheet has it above.
- The Linux note names `groupn-d0`, the first hub's link. A second hub's is `groupn-d1`; `docs/admin.md` has the rule for all.

### Peers of every hub: as built (v0.3 M3.5b)

Paths as in the tables above. The agent merges and sorts the devices (`ListDevices`, contract revision 27); the apps only show them.

| Part | Windows | macOS | Linux | Android |
|---|---|---|---|---|
| Names, addresses, presence and notices | `Lan/Devices.cs` | `Lan/Devices.swift` | `lan/devices.rs` | `ui/Devices.kt` |
| When the list is read | `Lan/LanViewModel.cs` | `Lan/LanModel.swift` | `lan/mod.rs` | `ui/NetworkModel.kt` |
| Peers and a peer's page | `PeersView.xaml`, `PeerDetailView.xaml` | `LanViews.swift` | `peers_view.rs` | `ui/PeersScreens.kt` |
| Tray | `Lan/TrayPeersViewModel.cs` | `Lan/LanModel.swift` | `lan/mod.rs` | no peers in its tile |

- The hub stands beside an address only while two or more hubs list peers, and Manage hubs shows only while two or more are on.
- The list is read again at once when a hub connects, leaves or stops answering. The desktop apps also read it every 30 s while it shows.
- With an older service the page shows the selected hub's peers, as before.
- A page follows its device by the hub and name of each address, so it stays open when one address leaves.
- Seen in the apps on 2026-12-26 in light and dark, and in high contrast on Windows and Linux. The names a screen reader gets were read on Windows, macOS and Linux, and tested on Android.

## Change log

| Date | Change | Why | Decision IDs |
|---|---|---|---|
| 2026-11-28 | Spec written from the wizard; awaiting Mehran's approval | M4.1 design | D001-D020 |
| 2026-11-28 | Hero control gets a power or cancel glyph above its label. The revoke button now reads "Revoke laptop-02" (the long label overflowed) | Mehran's review | none (two-way, no decision reopened) |
| 2026-11-28 | Spec locked | Mehran approved the design | D021 |
| 2026-11-28 | Popup hero grows from 72 to 96 px, and the window hero label goes from 15 to 14 px | Mehran: "Disconnect" filled the circle | none (two-way) |
| 2026-12-07 | Logo, app icon and G tray marks designed; masters and platform exports in `design/brand/` | Mehran asked for a logo and standard formats | D022-D029 |
| 2026-12-23 | Several hubs: Hubs page, Hubs row on Status, Through field in rules, access per hub, tray submenu, Android section, handoff list for v0.3 M2.3 and M2.4. Linux copy casing recorded as title case, as shipped | v0.3 Phase 2; Mehran approved all screens | D030-D035 |
| 2026-12-24 | Android updates: Updates group in Settings, permission sheet, two notifications, the store-installed look | v0.3 M2.7b; Mehran approved the page and both recommended choices | D036-D039 |
| 2026-12-25 | Local network: words on Peers and in the tray, the Path row, the setting and its states, Android 17's permission | v0.3 M3.3a; Mehran approved all screens | D040-D043 |
| 2026-12-25 | Local network as built: where it is in each app, and a sentence for any other cause that stops this device | v0.3 M3.3b; Mehran approved the sentence at the gate | none (two-way, no decision reopened) |
| 2026-12-25 | Peers of every hub: one list, one entry per device with all its addresses, Unknown presence. Peers no longer follows the selected hub | v0.3 M3.5a; Mehran's request, and he approved all screens | D044-D047 |
| 2026-12-26 | Peers of every hub as built: where it is in each app, the four cases the sheets didn't draw, and the phone note for the sing-box app only | v0.3 M3.5b; Mehran approved them at the gate | none (two-way, no decision reopened) |
| 2026-12-26 | Network adapters recorded as built in v0.2, and adapters for apps: a second part of that page, its dialog, the warning on Windows and macOS, the off state and the import | v0.3 M4.2a; Mehran approved all screens | D048-D052 |
| 2026-12-27 | Peer names: a line in the list, the Names part of a peer's page, a second tray submenu, the editor for names set by hand, and the texts for Android 17 without the local network permission | v0.3 M5.2a; Mehran approved all screens | D053-D058 |
| 2026-12-27 | Four colors for dark with Increase Contrast on macOS (`tokens.hc.dark.json`); large text and contrast checked in the apps | v0.3 M6.1; macOS lightens the cards there; Mehran approved the colors from a before-and-after picture | none (two-way, no decision reopened) |
| 2026-12-28 | The iOS app: every screen of the Android app for the iPhone in Liquid Glass, what iOS does differently, the control, a build that runs out, and what changes if the trial of the core fails | v0.3 M7.1; Mehran approved all screens | D059-D067 |