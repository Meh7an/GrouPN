<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-styles-platform.md. Modules: style.fluent-2. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: style.fluent-2 -->
### Fluent 2 (Windows 11 / Microsoft 365) (`style.fluent-2`)
**Pick when:** Windows-native apps, Microsoft-ecosystem enterprise tools. **Avoid when:** the product is not Windows-native or part of the Microsoft ecosystem.
**Axis:** D2 S2 Z2 C1 K2 O1 P1 E3. Foundations are Light, Depth, Motion, Material, Scale.
**Values:**

| Field | Value | Ev |
|---|---|---|
| Origin | Microsoft's Fluent (2017, "Project Neon"), now Fluent 2. Materials are Solid, Mica (opaque, wallpaper-tinted), Acrylic (frosted, transient surfaces) and Smoke (dims behind modals) | P |
| Type | Segoe UI Variable on Windows. On the web, the Fluent web stack or Inter at 400/600. Ratio about 1.2 | P |
| Color | Neutral plus brand. The Fluent web brand blue is ≈ #0F6CBD. Supports light, dark and high contrast | P |
| Shape and depth | Radius 4 for controls, 8 for windows and cards. Layered soft shadows (shadow2 to shadow64 ramp). Mica for base, Acrylic only for flyouts | P |
| Space and layout | Productive/Dense (`layout.productive`), with NavigationView patterns | P |
| Icons and imagery | Fluent System Icons (MIT), regular and filled pairs | P |
| Motion | Productive (`motion.a-productive`), about 150–250ms | P |
| Copy | Clear and professional | P |
| Examples | Windows 11 shell, Teams, Outlook | P |

```css
--font-sans:"Segoe UI Variable","Inter",sans-serif; --color-brand:#0F6CBD; --radius-control:4px; --radius-surface:8px; --depth:material-mica; --overlay:material-acrylic; --scrim:material-smoke; --layout:productive-dense; --motion-kit:productive;
```

**Rules:**
- Do map elevation to Fluent materials: Mica base, Acrylic flyouts only, Smoke scrim behind modals. [P]
- Don't put Acrylic on large primary surfaces (Windows 11 moved those to Mica). [P]
- A11y: use the built-in high-contrast themes; materials fall back to solid. [P]
**Preview:** a NavigationView shell on a Mica base with one Acrylic flyout and one modal over a Smoke scrim.
**Pairs with:** brand accent and content-layer styles on Windows. **Clashes with:** `style.liquid-glass` and `style.m3-expressive` on the same platform.
**Evidence:** [P] Fluent 2 docs.
<!-- /module -->
