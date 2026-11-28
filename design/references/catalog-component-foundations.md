<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-component-foundations.md. Modules: components.native. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: components.native -->
### Platform-native components (`components.native`)
**Pick when:** the product ships on iOS, Android, Windows or macOS and should feel like the platform: SwiftUI/UIKit, Jetpack Compose, WinUI. **Avoid when:** one brand-uniform UI must be pixel-identical on web and mobile; or the web is the main surface.
**Axis:** platform-owned. Sizes, states, motion and accessibility come from the OS; the project only sets tint, typography and content.
**Values:**

| Aspect | iOS 26 (SwiftUI) | Android (Compose, M3 Expressive) | Windows (WinUI) |
|---|---|---|---|
| Button | `controlSize` mini / small / regular / large / extraLarge; styles `.borderedProminent`, `.bordered`, `.glass`, `.glassProminent`; capsule by default; 44pt hit | 32 / 40 / 56 / 96 / 136dp; 48dp target; `MaterialExpressiveTheme` | `AccentButtonStyle` |
| Text field | 44pt row; inputs at least 16px in iOS Safari | 56dp | — |
| List row | 44pt minimum (52pt default reported for iOS 26, unverified) | 56 / 72 / 88dp | — |
| Switch | 51×31pt | 52×32dp | — |
| Bars | floating glass nav bar and tab bar; do not hard-code heights (classic 44pt nav / 49pt tab for pre-26 mockups only) | `ShortNavigationBar` 64dp; rail 80dp | title bar 32px, or 48px tall; Mica |
| Sheets | detents `.presentationDetents` (`.medium` / `.large`) | `ModalBottomSheet`, 32×4dp handle, 28dp radius | `ContentDialog`: Primary, Secondary, Close |
| Dialog / alert | two buttons side by side, three or more stacked; macOS default rightmost | 280-560dp, 28dp radius, 24dp padding | `ContentDialog`, `InfoBar` |
| Hit target | 44×44pt | 48×48dp (`minimumInteractiveComponentSize()`) | 44×44 |

Host API names: SwiftUI `.controlSize(...extraLarge)`, `.buttonStyle(.glass/.glassProminent/.borderedProminent)`, `.tabBarMinimizeBehavior(.onScrollDown)`, `tabViewBottomAccessory`, `Tab(role: .search)`, `.presentationDetents`. Compose `MaterialExpressiveTheme`, button size defaults, `ShortNavigationBar`, split button, `ModalBottomSheet`, `minimumInteractiveComponentSize()`. WinUI `AccentButtonStyle`, `ContentDialog`, `NavigationView`, `InfoBar`.
**Rules:**
- Use system bars, lists, sheets and controls; do not rebuild them. Respect safe-area insets instead of fixed bar heights on iOS 26+. [P]
- iOS has no FAB: use a toolbar or nav bar button. Tab bar: 3-5 labeled destinations; do not stack a toolbar above it; screen-specific actions do not go in the tab-bar accessory. [U]
- Keep the visual size smaller than the hit area only where the system already does (M3E XS button 32dp with a 48dp target). [P]
- Destructive menu actions go last, in red; swipe actions: trailing for destructive, leading for mark/pin. [U]
- Check Xcode or the device for any bar or cell height before drawing a mockup; secondary sources conflict on iOS 26 numbers. [U]
**Preview:** a nav or tab bar, a primary/secondary/destructive button row at the platform's default size, an inset-grouped list with a switch row, and a half-height sheet.
**Pairs with:** `platform.native-mobile`, `platform.cross-native-look`, `style.liquid-glass`, `depth.platform-glass`, `style.m3-expressive`. **Clashes with:** `platform.cross-brand-uniform`.
**Evidence:** [P] Apple HIG and WWDC25, Material 3 Expressive, WinUI docs; [U] numbers from secondary audits.
<!-- /module -->
