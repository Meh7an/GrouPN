# GrouPN design spec

## Status

| Field | Value |
|---|---|
| State | Locked (approved by Mehran, M4.1) |
| Locked on | 2026-11-28 |
| Skill version | 1.0.0 |
| Produced by | design-wizard, wizard mode, on Claude Code with a Design canvas |
| Decision log | `design/_archive/decision-log.yaml` (29 records, 28 active) |
| Visual reference | Design canvas "GrouPN Client Design" (private artifact): https://claude.ai/artifact/MfR6C81HU1yEiV5ZohGfwR, Screens page; explorations on its Explorations page |

Load before designing anything in this project:

- Tokens: `design/tokens/tokens.json`, `design/tokens/tokens.dark.json`, `design/tokens/tokens.hc.json`, `design/tokens/tokens.css`
- Rules in force: `design/references/rules-hard-floor.md`, `rules-anti-slop.md`, `rules-critique.md`, `accessibility.md`
- In-scope knowledge: `design/references/ux-writing.md`, `design/references/platforms.md`
- Chosen modules: `design/references/catalog-*.md`, written by `export_modules.py --log`. Each file holds only the chosen modules of its catalog: `a11y.aa-plus`, `color.tonal-brand`, `components.native`, `depth.platform-glass`, `disclosure.balanced`, `flow.single-page-progressive`, `handoff.code-first`, `icons.fluent-system-icons`, `icons.sf-symbols`, `layout.calm`, `motion.b-calm`, `nav.tab-bar`, `platform.desktop-pro`, `platform.multi-platform`, `style.fluent-2`, `voice.plain`.
- Screens: `design/screens/*.dc.html` (Design Component files, values inline and resolved from the tokens; they render on the canvas)

Precedence: Mehran's brief, then this spec, then the skill defaults. The hard floor is not waivable.

## Brief

- Subject: GrouPN, the client manager for Mehran's private WireGuard LAN overlay (the stealth-lan method), as three native apps over a privileged local agent.
- Audience: mixed. Mehran as owner and admin (expert), plus a few node owners who mostly connect and find peers.
- Single job: see and change my connection and profile at a glance, so I can use the LAN or the private internet path without thinking about the tunnel. Peers, services and rules sit one view away.
- Platforms and stack: Windows 11, C# WinUI 3 on Windows App SDK 2.7 with H.NotifyIcon; macOS 15+, SwiftUI MenuBarExtra plus a window; Linux, Rust gtk4-rs with libadwaita and a ksni tray (GNOME with and without the AppIndicator extension, KDE).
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
- High contrast (`tokens.hc.json`, `@media (prefers-contrast: more)` in `tokens.css`): muted text becomes default text, borders become `#15191c` at 2 px, the tunnel steps to `#004c54` (9.71:1), and the direct line to `#3c434a`. Windows contrast themes replace every GrouPN color with system colors (see Windows notes); the solid, dashed and dotted patterns stay.
- Meaning never rests on color: every state has a word, and lines differ by pattern (solid, dashed, dotted). Online and offline peers differ by filled and hollow dots plus text, and rule tags by line pattern plus a word.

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

Native components used (all states come from the toolkit): buttons (primary in the tunnel fill, standard), segmented profile picker, view switcher, list rows and boxed lists, search field, text field with inline error, radio groups, switches, menus and flyouts, dialogs (exit, address, import preview, revoke), banners (down, bypassed, legacy services), empty and error pages, toasts ("Address copied").

## Patterns

- Navigation (S6): a view switcher with Status, Peers, Services and Rules, plus More (Import bundle…, Diagnostics, Admin, Settings, Quit GrouPN).
  - Narrow window (default about 400 px): a detail opens as a page with Back.
  - From about 720 px: list and detail sit side by side, and the switcher moves into the title or header bar.
  - Secondary pages (Admin, Diagnostics, Settings, first run) hide the switcher and show Back.
  - Shortcuts: Ctrl or ⌘ + 1–4 switch views; Ctrl+Shift+C or ⌘⇧C copies my address.
- Flow (S5): first run is one page. Choose or drop the bundle, review it (device, kind, address, profiles, start profile, keys notice), then Import and connect.
- Disclosure (S8), balanced:

| Layer | What | Where |
|---|---|---|
| L0 | Connect, profile, exit, my address with copy, health state, rules summary | Status view; mirrored in the tray menu and popup |
| L1 | Peers and peer detail; services with reachability; the rules list with add, edit, remove | Peers, Services, Rules views |
| L2 | Rules import and export; change my address; my announced services; bundle import after first run; admin; diagnostics; settings | Overflow menus, More, detail pages |
| Expert | Diagnostics view, shortcuts, the tray menu | Parallel routes, never the only route |

- Tray rule: every tray item also lives in the main window. The tray popup and the macOS popover show only the Status content, plus Open GrouPN.
- Quit: Quit GrouPN closes only the app. The agent keeps the VPN and the rules in their current state. While connected, the label reads "Quit GrouPN (VPN stays on)".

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
- **Type:** hero `TitleTextBlockStyle`, section `SubtitleTextBlockStyle`, body `BodyTextBlockStyle` and `BodyStrongTextBlockStyle`, caption `CaptionTextBlockStyle`, address in Cascadia Mono.
- **Tokens:**
  - One `GrouPN.Tokens.xaml` ResourceDictionary with Light, Dark and HighContrast ThemeDictionaries, as brushes named from the token path (`GrouPNTunnelFillBrush`, `GrouPNRouteDirectBrush`, and so on).
  - In HighContrast, every brush maps to a `SystemColor*` resource: window text, highlight, button face, gray text.
- **Notifications:** an app toast when the VPN goes down or comes back (a setting).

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
- **Copy casing:** the GNOME HIG uses header capitalization for some labels. M4.4 checks the current HIG against the sentence-case rule and records the choice.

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

## Content

- Voice: `voice.plain`. Short and specific, active voice, reading grade 7 (copy lint: grade 3.6 overall), no exclamation marks.
- Case: sentence case on Windows; title case for macOS buttons and menu items; GNOME is checked at M4.4.
- Tone map: no humor anywhere. Errors say what happened and how to fix it; destructive titles name the verb and the object.
- Glossary:
  - Preferred terms: VPN, peer, node, phone, profile (LAN, Internet, Full), exit route (REALITY, CDN fallback), always via VPN, never via VPN, rule (never "entry"), bundle, service, admin, sign (an admin change), go direct.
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
- High-contrast theme: yes (`tokens.hc.json`; system colors on Windows).
- Reduced motion: no pulse and an instant state swap. Reduced transparency: solid surfaces from each OS.
- Keyboard: every action is reachable without a pointer, with shortcuts listed in Patterns. The tray menu follows the OS's keyboard access.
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

## Change log

| Date | Change | Why | Decision IDs |
|---|---|---|---|
| 2026-11-28 | Spec written from the wizard; awaiting Mehran's approval | M4.1 design | D001-D020 |
| 2026-11-28 | Hero control gets a power or cancel glyph above its label. The revoke button now reads "Revoke laptop-02" (the long label overflowed) | Mehran's review | none (two-way, no decision reopened) |
| 2026-11-28 | Spec locked | Mehran approved the design | D021 |
| 2026-11-28 | Popup hero grows from 72 to 96 px, and the window hero label goes from 15 to 14 px | Mehran: "Disconnect" filled the circle | none (two-way) |
| 2026-12-07 | Logo, app icon and G tray marks designed; masters and platform exports in `design/brand/` | Mehran asked for a logo and standard formats | D022-D029 |