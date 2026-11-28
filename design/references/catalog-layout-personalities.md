<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-layout-personalities.md. Modules: layout.calm. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: layout.calm -->
### Calm/Comfortable (`layout.calm`)
**Pick when:** general SaaS, fintech, health, productivity apps for mixed-experience audiences; reading and form-heavy flows. **Avoid when:** dense monitoring consoles, brutalist or high-energy brands.
**Axis:** middle of density and softness; moderate radii, tone first with light shadows.
**Values:**

| Property | Value | Ev |
|---|---|---|
| Base unit / section spacing | 8 / 48 | C |
| Density (table/list rows) | rows 44–48 | C |
| Radius control / card / sheet | 8 / 12 / 16 | C |
| Depth | tonal + level 1–2 soft shadows | C |
| Inset | `space.inset.md` 16, `space.inset.lg` 24 (cards) | K |
| Stack | sm 8, md 16, lg 24 | K |
| Group gap | 32 | K |
| Section (product) | 48 (`dimension.48`) | C |
| Grid (<600 / 600–1039 / 1040–1439 / ≥1440) | 4 / 8 / 12 / 12 columns | K |
| Gutter | 16 / 24 / 24 / 24 | K |
| Margin | 16 / 24 / 32 / auto | K |
| Max content | 1200; forms 480–640; prose 65ch | K |

**Rules:**
- Rest cards at level 1 and lift to level 2 on hover; menus level 3, dialogs level 4 over a scrim. `[C]`
- Separate groups with whitespace first (2–3× ratio when no borders or tone are used). `[C]`
- Row height 44–48 keeps touch-compatible targets without a separate mobile density. `[C]`
- Keep cards one level deep; do not nest cards. `[C]`
**Preview:** a settings or dashboard screen with 48px section gaps, a 12px-radius card at level 1 lifting to level 2, a 48px list row, and a menu at level 3.
**Pairs with:** `motion.b-calm`, `type.saas`, `type.fintech`, `depth.soft-layered`, `depth.tonal-ring`, `depth.web-glass` **Clashes with:** `depth.hard-offset`, `motion.d-playful`
**Evidence:** [C] kit table; [K] derived grid and alias steps.
<!-- /module -->
