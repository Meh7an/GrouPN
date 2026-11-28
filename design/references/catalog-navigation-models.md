<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-navigation-models.md. Modules: nav.tab-bar. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: nav.tab-bar -->
### Flat tab bar (`nav.tab-bar`)
**Pick when:** a mobile app with 3-5 peer destinations used often; iOS tab bar, Android navigation bar. **Avoid when:** six or more destinations, deep hierarchy, or desktop-first products.
**Axis:** flat, shallow; every destination one tap away and always visible.
**Values:**

| Platform | Spec | Ev |
|---|---|---|
| Destinations | 3-5 (Material navigation bar on compact and medium) | P |
| M3 Expressive nav bar | **64dp** flexible bar; item padding 6dp; indicator **56×32**; selected label no longer bold; at ≥600dp items are horizontal | P |
| M3 legacy nav bar | 80dp, "not recommended" under M3 Expressive; use only for legacy M3 | P |
| M3 larger windows | Rail on medium/expanded (collapsed rail 80dp; 96dp reported by implementers, unverified), expanded rail or drawer on large+; modal expanded rail when more than 5 destinations on small windows | P |
| iOS 26 | Floating glass tab bar; minimizes on scroll with `.tabBarMinimizeBehavior(.onScrollDown)`; tab bar bottom accessory; search tab role; no fixed height, use safe-area insets | P |
| iOS pre-26 (classic) | Tab bar 49pt, nav bar 44pt; pre-26 mockups only | U |
| iPad | Tab bar becomes a sidebar | C |
| Hit floor | 44pt iOS; 48dp Android | P |

**Rules:**
- Keep 3-5 destinations; labels always visible; selected state not conveyed by color alone. [C]
- Screen-specific actions do not belong in the tab-bar accessory. [P]
- Tab bar is app-level; in-page switching of views of the same content (2-5) uses a segmented control. [C]
- Android: never hijack predictive back. iOS: edge swipe plus a back button. [C]
- Do not hard-code iOS 26+ bar heights; rely on safe-area insets. [U]
- Each tab keeps its own navigation stack and scroll position. [K]
**Preview:** a phone frame with four tabs, the selected state, and the same screen at medium width with a rail.
**Pairs with:** `platform.native-mobile`, `flow.dashboard-first`, `flow.feed`, `disclosure.minimal` **Clashes with:** `platform.desktop-pro`, `nav.sidebar-content` as the phone shell
**Evidence:** [P] Material 3, Apple HIG; [C] flat-structure rule; [U] classic iOS values
<!-- /module -->
