<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-platform-strategies.md. Modules: platform.desktop-pro, platform.multi-platform. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: platform.desktop-pro -->
### Desktop pro (`platform.desktop-pro`)
**Pick when:** keyboard- and pointer-first productivity or creative tools on macOS, Windows or both; native (SwiftUI/WinUI) or web-in-window (Electron/Tauri). **Avoid when:** touch-first use or casual consumers.
**Axis:** power-user end; menu bar, shortcuts, inspectors, dense layouts.
**Values:**

| Item | macOS | Windows 11 | Ev |
|---|---|---|---|
| Unit | pt | effective px (epx), scaling 100-400%, 4px base unit | P |
| Primary nav | Sidebar + toolbar + menu bar | NavigationView pane on the left | P |
| Chrome | Traffic lights, window title bar | Caption buttons; title bar 32/48px; Mica on window and title bar | P |
| Overlays | Window sheets | Flyouts (Acrylic), dialogs over Smoke | P |
| Back | ⌘[ | Alt+← | U |
| Dialog order | Default rightmost | Primary first | U |
| Switch | Prefer checkbox in forms | 40×20 | U |
| Hit floor | Pointer | 44 for touch | U |
| Visual language | macOS Tahoe 26 Liquid Glass (controls slightly taller) | Fluent 2 | P |

**Rules:**
- Hover, focus and keyboard navigation everywhere; right-click menus mirrored in visible menus or "…" overflow. [C]
- Show shortcuts in menus and tooltips; provide a "?" cheat sheet and a command palette (Cmd/Ctrl+K) beside, not instead of, visible navigation. [C]
- Web in a window (Electron/Tauri): web design system plus desktop chrome and keyboard conventions; Tauri uses the OS webview. [C]
- Customizable toolbars and workspaces need a "reset to default". [C]
**Preview:** a main window with sidebar, toolbar, inspector, a context menu, and the menu bar showing shortcuts.
**Pairs with:** `nav.sidebar-content`, `flow.canvas-inspector`, `disclosure.power-forward`, `components.fluent-2`, `components.native` **Clashes with:** `nav.tab-bar`
**Evidence:** [P] HIG, Fluent; [C] desktop conventions; [U] per-platform component values
<!-- /module -->

<!-- module: platform.multi-platform -->
### Multi-platform (`platform.multi-platform`)
**Pick when:** one product ships on several surfaces (phone, tablet, web, desktop) with shared foundations. **Avoid when:** a single surface is enough; the cost is carrying every platform's file and QA set.
**Axis:** shared-foundations end; one token library, platform-variant components, split files by implementer.
**Values:**

| Item | Value | Ev |
|---|---|---|
| Token library | One shared foundations library with platform modes (type families, radii) | C |
| Components | Platform-variant: Button / iOS, Button / Android, Button / Web, where behavior genuinely differs | C |
| Files | Same developers on mobile and web: one file; otherwise split. Split into pages or files near "hundreds of frames per platform" | P |
| Canvas | Frames arranged by platform, mobile row above desktop row, grouped in sections | P |
| Adaptive nav | Compact: nav bar; medium: collapsed rail; expanded: expanded rail or sidebar; iPhone tab bar becomes a sidebar on iPad | C |
| Frames | iPhone 402×874 pt; Android 412×917 dp; web 1440 px | U |

**Rules:**
- Choose the file split by handoff: "Is the same developer(s) working on both mobile and web here? If yes, it makes sense to be in the same file. If not, split them up." [P]
- Record per surface which strategy applies (native, cross native-look, brand-uniform, web). [K]
- Keep behavior parity for state, deep links and settings across surfaces; differ on input and chrome only. [K]
- Every web view needs a deep-linkable URL; mobile uses the platform back gesture. [C]
**Preview:** one task shown as a phone frame, a tablet frame and a desktop frame with navigation changing across classes.
**Pairs with:** `nav.tab-bar`, `nav.sidebar-content`, `components.headless-themed` **Clashes with:** `platform.cross-brand-uniform` used as the only mobile strategy
**Evidence:** [P] Figma file guidance; [C] organization rules; [U] frame sizes
<!-- /module -->
