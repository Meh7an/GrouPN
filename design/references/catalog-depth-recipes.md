<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-depth-recipes.md. Modules: depth.platform-glass. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: depth.platform-glass -->
### Platform glass and materials (`depth.platform-glass`)
**Pick when:** native Apple apps (Liquid Glass on iOS/iPadOS/macOS 26+) and Windows apps (Mica, Acrylic, Smoke). **Avoid when:** Android, web (use `depth.web-glass`), or any content layer.
**Axis:** material on the navigation layer; the system draws the depth, not shadow tokens.
**Values:**

| Platform | Material | Where | Ev |
|---|---|---|---|
| Apple | Liquid Glass Regular (default, adaptive) | navigation and control layer floating above content | P |
| Apple | Liquid Glass Clear | only over media-rich content, with a dimming layer and bold content on top; never mixed with Regular | P |
| Windows | Mica | long-lived window and title-bar backgrounds | P |
| Windows | Mica Alt | tabbed title bars | P |
| Windows | Acrylic | only transient, light-dismiss surfaces (flyouts, menus) | P |
| Windows | Smoke | modal scrims, always translucent black | P |

```swift
// SwiftUI
.glassEffect(in: .capsule)              // Regular; .interactive() for touch response
GlassEffectContainer { ... }            // glass "can not sample other glass"; glassEffectID for morphing
Button("Save") { }.buttonStyle(.glass)  // .glassProminent for the primary action
// UIKit: UIGlassEffect / UIGlassContainerEffect
```

**Rules:**
- Glass only on the navigation layer that floats above content; "always avoid glass on glass"; never mix Regular and Clear. `[P]`
- Prefer native APIs over custom blurs; gate with `#available(iOS 26, *)` and provide a fallback. `[P]`
- Tint only primary actions; "refrain from adding color throughout Liquid Glass solely to evoke your brand." Small bars flip between light and dark; large surfaces don't. `[P]`
- Scroll-edge effects: one per view, soft by default, hard mostly on macOS; not decorative. `[P]`
- Reduce Transparency turns the material into opaque fills; also test Increase Contrast and busy content (NN/g critique). Build for user-adjustable transparency: iOS 26.1 added Clear/Tinted, iOS 27 a continuous slider with stronger diffusion and a darkened edge (as of Oct 2026; default slider position unconfirmed). `[P]`
- Windows: Mica on window and title bar, NavigationView-style pane on the left, Acrylic only on flyouts and menus, Smoke behind dialogs; Acrylic is disabled in Battery Saver, Mica isn't. Acrylic on large primary surfaces is a slop tell. `[P]`
- Dark mode: the system material adapts; do not hard-code glass tint over text. Windows materials ship light, dark and high-contrast variants and fall back to solid. `[P]`
**Preview:** a native tab bar or toolbar floating over scrolling content in default, Reduce Transparency and dark variants (Apple); a Mica window with an Acrylic flyout and Smoke dialog (Windows).
**Pairs with:** `depth.tonal-ring` (content layer), `layout.calm` **Clashes with:** `depth.web-glass` on the same surface, `depth.neumorphic-accent`
**Evidence:** [P] Apple WWDC25 "Meet Liquid Glass", Fluent 2 materials, Windows docs; [C] NN/g critique.
<!-- /module -->
