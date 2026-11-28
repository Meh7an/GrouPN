# Platforms

Units, frame sizes, breakpoints, window size classes, interaction and navigation models, 2025-2026 visual languages, cross-platform frameworks, safe areas and multi-platform organization. Loaded by S2 (platform and surface strategy), S6 (navigation), S12 (spacing) and any stage that needs a platform value. Device sizes and platform visual languages are dated facts (as of Oct 2026); verify them against the current kits before locking.

## Contents
- [Units and density](#units-and-density)
- [Reference frame sizes](#reference-frame-sizes)
- [Breakpoints and window size classes](#breakpoints-and-window-size-classes)
- [Responsive vs adaptive](#responsive-vs-adaptive)
- [Interaction models by platform](#interaction-models-by-platform)
- [Navigation patterns by platform](#navigation-patterns-by-platform)
- [Visual language 2025-2026](#visual-language-2025-2026)
- [Cross-platform frameworks](#cross-platform-frameworks)
- [Safe areas, edge-to-edge and foldables](#safe-areas-edge-to-edge-and-foldables)
- [Platform differences for divergent components](#platform-differences-for-divergent-components)
- [Multi-platform organization](#multi-platform-organization)

## Units and density

- Design to platform rules: Apple in points at @1x/2x/3x; Android in dp with Material's 600/840/1200/1600 breakpoints; web in px/rem, mobile-first. [P]

| Platform | Design unit | Density handling | Notes | Ev |
|---|---|---|---|---|
| iOS / iPadOS / macOS / watchOS / visionOS | **pt** (points) | @1x/@2x/@3x scale factors; current iPhones are @3x | Design at 1x points; export PNG at 2x/3x or use SF Symbols/PDF/SVG | P |
| Android | **dp** (density-independent px); **sp** for text | mdpi 1x, hdpi 1.5x, xhdpi 2x, xxhdpi 3x, xxxhdpi 4x | Vector drawables preferred | P |
| Web | **CSS px**, **rem/em**, %, vw, container queries | devicePixelRatio (DPR) 1-3; `srcset` | Treating 1 dp ≈ 1 CSS px is a common working assumption, not a spec | P |
| Windows (Fluent) | effective px (epx) | scaling 100-400% | 4px base unit | P |

- Text-scaling behavior per unit (rem, sp, Dynamic Type text styles, epx) is in [typography](typography.md#units-and-platform-scaling-apis).
- Why spacing uses multiples of 4 or 8: density factors (@1x, @1.5x, @2x, @3x on Android; @2x/@3x on iOS) turn 4- and 8-unit values into whole device pixels. At @1.5x: 4 becomes 6px and 8 becomes 12px with no half-pixel blur; 5 becomes 7.5px. See [spacing base and grids](layout-and-spacing.md#spacing-base-and-grids). [P]

## Reference frame sizes

Sizes change every September. Verify against Figma presets and Apple's/Google's current kits. The Android and web sizes are common conventions, not exhaustive standards. [U]

| Device class | Size (design units) | Source/notes | Ev |
|---|---|---|---|
| iPhone 17 / 17 Pro / 16 Pro | **402×874 pt** @3x (1206×2622 px) | Shared by the base and Pro models in the 17 generation | U |
| iPhone 17 Pro Max / 16 Pro Max | **440×956 pt** @3x | | U |
| iPhone Air | 420×912 pt @3x | | U |
| iPhone 16 / 15 / 15 Pro / 14 Pro | 393×852 pt @3x | | U |
| iPhone 17e / 16e / 14 / 13 | 390×844 pt @3x | Still the most common "safe" small-modern frame | U |
| iPhone SE-class (legacy) | 375×667 pt | Test the smallest supported device | U |
| Android compact phone | ~360-412 dp wide (e.g., 412×917 Figma preset) | Material **compact <600dp** | U |
| Web desktop frames | 1280, **1440** (common Figma desktop preset), 1920 px wide | Design at 1440 with max-width containers; test 1280 and 1920 | U |

- iOS designs are drawn in points, e.g., 402×874 pt for iPhone 17/17 Pro, rendered @3x to 1206×2622 px. [U]
- A secondary source reports that Apple's HIG Layout page stopped listing device sizes in September 2026. If so, Apple's design resources (the bezel kits) become the reference. The point sizes above are corroborated by multiple independent sources. [U]
- Classic iOS bar and list numbers (44pt nav bar, 49pt tab bar, readable-content width, `NavigationSplitView` sidebar widths, inset-grouped insets) were not re-checked against current HIG pages. iOS 26 floating glass bars and a reported 52pt default list cell suggest some have changed. Check in Xcode before hard-coding. See [navigation patterns](#navigation-patterns-by-platform). [U]

## Breakpoints and window size classes

### Which set to use

- Follow the stack, and record the choice in S2/S12: [C]
  - Compose/Android: Material window size classes (below).
  - Tailwind projects: Tailwind's breakpoints.
  - Bootstrap projects: Bootstrap's breakpoints.
  - Framework-free web: the 600/1040/1440 grid in [column grids per breakpoint](layout-and-spacing.md#column-grids-per-breakpoint).

### Material 3 window size classes (dp)

| Class | Width | Typical device | Panes | Margin | Ev |
|---|---|---|---|---|---|
| Compact | <600 | Phone portrait (~360-412 dp wide) | 1 | 16dp | P |
| Medium | 600-839 | Foldable unfolded / small tablet portrait | 1 (2 only for low-density content) | 24dp | P |
| Expanded | 840-1199 | Tablet landscape / large unfolded | 2 | 24dp | P |
| Large | 1200-1599 | Large tablet / desktop | 2 | 24dp | P |
| Extra-large | ≥1600 | Large desktop / ultra-wide | up to 3 | 24dp | P |

- Gutter between panes: 24dp spacer. [P]
- Medium: "a single-pane layout is recommended"; two panes only for "content with lower information density, such as a settings screen", at 50% each. The supporting pane sits below on compact/medium and beside (360dp) from expanded up. [P]
- Mobile app margins: Material 16/24dp, Apple 16/20pt (system side margins), default UIKit view margins 8pt. [P]
- Apple uses size classes (compact/regular) with layout guides rather than numeric breakpoints. [P]

### Web framework breakpoints

| System | Breakpoints | Note | Ev |
|---|---|---|---|
| Tailwind default (px) | sm 640 · md 768 · lg 1024 · xl 1280 · 2xl 1536 | Do not line up with M3; teams often customize | C |
| Tailwind v4 (rem) | sm 40rem · md 48rem · lg 64rem · xl 80rem · 2xl 96rem | Same values as above in rem | P |
| Bootstrap 5 (px) | sm 576 · md 768 · lg 992 · xl 1200 · xxl 1400 | Container max 540/720/960/1140/1320 | P |

Full grid tables (columns, gutters, Carbon 2x) live in [column grids per breakpoint](layout-and-spacing.md#column-grids-per-breakpoint).

## Responsive vs adaptive

- Android's documentation says to "first optimize your layout for the expanded width size class". [P]
- Responsive: fluid layouts that reflow continuously between breakpoints (percentages, flex/grid, container queries). Adaptive: distinct layouts switched at defined classes. Material window size classes and Apple size classes are adaptive frameworks. [C]
- Mobile-first (web): design the most constrained layout first, then progressively enhance. The CSS base styles are the compact layout, with `min-width` queries layered on top. [C]
- In practice most teams design 2-3 key breakpoints per screen in Figma (compact, medium, expanded/desktop) and specify fluid behavior between them with auto layout constraints and annotations ("fill container, max-width 1200"). See [screen-level checklist](mockup-anatomy.md#screen-level-anatomy-checklist). [C]
- Baseline layout tools for 2026: CSS Grid, `subgrid`, container queries (`@container`), `aspect-ratio`, and logical properties (`margin-inline`, `padding-block`, `inset-inline-start`) for RTL. Use container queries for component layout and media queries for page layout. See [RTL layout](i18n-and-rtl.md#rtl-layout). [C]

## Interaction models by platform

| Aspect | iOS/iPadOS (HIG) | Android (Material 3) | Web | Desktop (macOS/Windows/Electron/Tauri) | Ev |
|---|---|---|---|---|---|
| Primary nav | Tab bar (Liquid Glass, floating, shrinks on scroll in iOS 26); sidebar on iPad | Navigation bar → rail → drawer by window class | Top nav, sidebar, breadcrumbs | Sidebar + toolbar + menu bar | P |
| Input | Touch, gestures, Dynamic Type; pointer on iPad | Touch, back gesture; keyboard/mouse on large screens | Mouse, keyboard, touch; **hover exists** | Mouse/keyboard first, shortcuts, right-click menus | P |
| States | Pressed/highlighted; little hover | Ripple + state layers | Hover, focus-visible, active | Hover, focus, keyboard navigation everywhere | P |
| Chrome | Status bar, home indicator, Dynamic Island | System bars, edge-to-edge | Browser chrome, not controlled | Window title bar, traffic lights (macOS) vs caption buttons (Windows) | P |
| Visual language 2025+ | **Liquid Glass** (June 2025) | **M3 Expressive** (May 2025) | Brand system | Fluent 2 / macOS Tahoe Liquid Glass | P |

- Hover and right-click do not exist on touch. Mobile relies on sheets, long-press and overflow menus, which are discoverability-poor; give mobile fewer hidden layers and more inline defaults. See [progressive-disclosure anti-patterns](progressive-disclosure.md#anti-patterns). [C]

## Navigation patterns by platform

- Material 3: navigation moves from a navigation bar (compact) to a rail (medium/expanded) to an expanded rail or drawer (large+). [P]
  - Navigation bar on compact and medium (3-5 destinations); rail on medium and expanded; standard or expanded rail/drawer on large and up; modal expanded rail when there are more than 5 destinations on small windows. [P]
  - Canonical layouts: list-detail (1 pane until expanded, then 2), supporting pane, and feed (adds columns as width grows). [P]
- Adaptive rule: compact gives a nav bar; medium a collapsed rail; expanded an expanded rail or sidebar. The iPhone tab bar becomes a sidebar on iPad. [C]
- Back navigation: Android has predictive back, never hijack it; iOS edge swipe plus back button; web, every view needs a deep-linkable URL. [C]
- Bar dimensions (C03-C05 decisions): [P]

| Item | Value | Status | Ev |
|---|---|---|---|
| M3 Expressive navigation bar | **64dp** flexible bar | Current | P |
| M3 legacy navigation bar | 80dp | "Not recommended" under M3 Expressive; use only for legacy M3 | P |
| M3 navigation rail (collapsed) | 80dp | Documented; a 96dp M3E value reported by implementers is unverified | U |
| iOS 26+ nav and tab bars | No fixed height | Floating glass bars defined by behavior; use system bars and safe-area insets. Do not hard-code heights | U |
| iOS pre-26 (classic) | Nav bar 44pt, tab bar 49pt | Use only for pre-26 mockups | U |

- Apple (iOS 26): sidebars "are now inset and built with Liquid Glass, allowing content to flow behind them." `NavigationSplitView` handles 2/3-column layouts. On iPhone the tab bar floats and can minimize on scroll with `.tabBarMinimizeBehavior(.onScrollDown)`. Screen-specific actions do not belong in the tab-bar accessory. [P]
- Windows: Mica on the window and title bar, a NavigationView-style pane on the left, Acrylic only on flyouts and menus, Smoke behind dialogs. [P]
- Component specs: [navigation bars, rails and tab bars](components-navigation.md#navigation-bars-rails-and-tab-bars); structure choice: [navigation structures](patterns-shell.md#navigation-structures); module options: `nav.tab-bar`, `nav.sidebar-content` in [catalog-navigation-models](catalog-navigation-models.md#modules).

## Visual language 2025-2026

Dates as of Oct 2026.

- Both mobile platforms changed visual language in 2025. Design files and token sets made before mid-2025 likely need auditing. [P]
  - Apple introduced Liquid Glass on June 9, 2025. Alan Dye, Apple's VP of Human Interface Design: "our broadest software design update ever".
  - Google announced Material 3 Expressive on May 13, 2025 at The Android Show: I/O Edition, describing "a system of more natural, springy animations".
- Liquid Glass: [P]
  - Platforms: iOS 26, iPadOS 26, macOS Tahoe 26, watchOS 26, visionOS 26 (tvOS 26 also).
  - Dye: "This is our broadest software design update ever… the new design features an entirely new material called Liquid Glass."
  - The HIG positions it as a functional layer for controls and navigation that floats above content.
  - Apps rebuilt against the iOS 26 SDK pick it up automatically for standard components; custom components do not.
  - Variants: *Regular* is the default and adapts to content; *Clear* is reserved for media-rich backgrounds with a dimming layer. Apple says not to mix the two.
  - Legibility backlash revisions: iOS 26.1 (November 2025) added a Clear/Tinted setting ("increases opacity and adds more contrast"). iOS 27 (WWDC June 2026) replaced it with a continuous slider (Settings › Appearance › Liquid Glass), stronger diffusion of complex content, a darkened edge and brighter specular highlights; apps get these without recompiling. The iOS 27 slider's default position is unconfirmed (reports conflict) and no HIG text changes were verified. Details: [Liquid Glass material](depth.md#materials-liquid-glass).
- Material 3 Expressive (May 2025): Google calls it its "most researched update… ever"; expressive designs were rated higher for "energetic," "playful" and "friendly," and older users spotted key elements as quickly as younger ones. [P]
  - Added XS-XL buttons, toggle buttons, round and square shapes, shape morphing on press, split buttons and button groups.
  - Introduced the 64dp flexible nav bar (80dp baseline bar now "not recommended") and an expanded nav rail that replaces the navigation drawer.
  - Motion physics is spring-based (spatial and effects springs, each fast/default/slow; "expressive" and "standard" schemes; 21 Compose components use it by default). Motion tokens are springs, not duration plus easing. Values: [platform spring constants](motion.md#platform-spring-constants-and-m3-tokens).
  - Color: three tokenized contrast levels, tone-based surfaces, light surface moved from tone 99 to 98 (see [dynamic color](color.md#dynamic-color)). Apple: "Use color sparingly in Liquid Glass".
- iOS/iPadOS/macOS 26 controls: floating tab bar that minimizes on scroll, tab bar bottom accessory, search tab role, grouped glass toolbar items, extra-large buttons, `.glass`/`.glassProminent` button styles. macOS controls also got slightly taller. [P]
- iOS 26 bars are defined by behavior, not fixed heights; rely on safe-area insets. [U]
- Audit rule: check iOS screens against Liquid Glass (and NN/g's legibility concerns); check Android motion against M3 Expressive spring tokens. [C]
- Web additions (Liquid Glass revisions, CSS `corner-shape: squircle`, `display: grid-lanes`, Material 3's 10-step shape scale) are progressive enhancements, not defaults. Use progressive enhancement for `corner-shape`, `grid-lanes`, `text-box-trim` and `prefers-reduced-transparency`; none is cross-browser baseline as of October 2026. [C]
- Style modules: `style.liquid-glass`, `style.m3-expressive`, `style.fluent-2`. Platform-native vs brand-uniform choice: [platform strategies](catalog-platform-strategies.md#modules).

## Cross-platform frameworks

| Framework | What it renders | Design implication | Ev |
|---|---|---|---|
| **SwiftUI / UIKit** | Native Apple controls | Use Apple's iOS 26 kit; design in pt; prefer system components so Liquid Glass and Dynamic Type come for free | C |
| **Jetpack Compose** | Native Material components | Use the Material 3 Figma kit; window size classes map to code directly | C |
| **React Native** | Native platform views | Often one design with platform-variant components (iOS tab bar vs Android nav bar) | C |
| **Flutter** | Its own rendering engine (Material/Cupertino widgets) | Can look identical on both platforms; decide deliberately between "brand-uniform" and "platform-native" | C |
| **Electron / Tauri** | Web UI in a desktop window | Web design system + desktop chrome and keyboard conventions; Tauri uses the OS webview | C |
| **Web (React/Vue/web components)** | DOM | Tokens → CSS variables; breakpoints/container queries | C |

- Pick the platform strategy explicitly: "platform-native" (SwiftUI/Compose with HIG/Material kits) or "brand-uniform" (Flutter/RN with platform-variant components). Organize files to match who implements them. Modules: `platform.native-mobile`, `platform.cross-native-look`, `platform.cross-brand-uniform`. [C]
- Flutter spacing and shape APIs: `EdgeInsets`, `BorderRadius.circular`, `Material(elevation:)` / `BoxShadow`, `ThemeData.visualDensity` (token pipeline: [token tooling](design-system-anatomy.md#token-tooling-and-pipelines)). [P]

## Safe areas, edge-to-edge and foldables

- iPhone 17 Pro: status bar 54 pt; portrait safe-area insets 62 pt top and 34 pt bottom. Device-specific; verify against Apple's current kits. [U]
- iOS: respect safe areas. Liquid Glass bars float over content, which then scrolls under them with a scroll-edge effect. [P]
- Android 15 enforces edge-to-edge for apps targeting SDK 35, so handle `WindowInsets`. [P]
- Web: use `env(safe-area-inset-*)` with `viewport-fit=cover`. Size mobile heroes with `dvh`/`svh` units, not `100vh`. [C]
- Foldables: treat the hinge as a pane spacer. [C]
- Full rules: [safe areas and edge-to-edge](layout-and-spacing.md#safe-areas-and-edge-to-edge); floor checks: [platform floor](rules-hard-floor.md#platform-floor).

## Platform differences for divergent components

| Topic | Web | iOS/iPadOS 26 | Android M3E | macOS 26 | Windows 11 | Ev |
|---|---|---|---|---|---|---|
| Dialog action order | Primary on the right (Carbon/Fluent/shadcn) | Default action trailing; 3+ stacked | Confirm rightmost, text buttons | Default rightmost | Primary first | U |
| Navigation | Header + sidebar | Floating glass tab bar → sidebar on iPad | Nav bar → rail → expanded rail | Sidebar + toolbar | NavigationView | U |
| Sheets | Drawer / dialog | Detents, glass | Bottom sheet, 32×4 handle | Window sheets | Flyouts | U |
| Switch | 32-40 wide | 51×31pt | 52×32dp | Prefer checkbox in forms | 40×20 | U |
| Tabs | Tabs | Segmented in-page; tab bar app-level | Primary / secondary | Segmented | TabView | U |
| Back | Browser + URLs | Edge swipe | Predictive back | ⌘[ | Alt+← | U |
| Search | Header + ⌘K | Bottom toolbar / search tab | Search bar → view | Toolbar field | Title-bar box | U |
| Hit floor | 24 (AA) / 44 (AAA) | 44pt | 48dp | Pointer | 44 for touch | U |

- List rows: 44pt is the iOS floor; a 52pt default for iOS 26 is reported by a forum source and unverified (C06). See [list rows](components-data.md#list-rows). [U]
- Disclosure mechanisms per platform: [mapping](progressive-disclosure.md#mapping-to-components-mockups-and-figma). [C]

## Multi-platform organization

- Figma's guidance for multi-platform files: arrange frames on the canvas by platform (mobile row above desktop row, grouped in sections); split into separate pages or files once you head toward "hundreds of frames per platform". [P]
  - The deciding question is the handoff: "Is the same developer(s) working on both mobile and web here? If yes, it makes sense to be in the same file. If not, split them up."
- How to organize: [C]
  - Keep one shared foundations/token library with platform modes (e.g., a "Platform" variable mode for type families and radii).
  - Make platform-variant components (Button / iOS, Button / Android, Button / Web) where behavior genuinely differs.
  - Keep separate product files or pages per platform when different engineers implement them (Figma's handoff-based rule above).
- File layout detail: [Figma file organization](process-and-handoff.md#figma-file-organization). Strategy module: `platform.multi-platform`.
