<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-a11y-levels.md. Modules: a11y.aa-plus. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: a11y.aa-plus -->
### AA plus (`a11y.aa-plus`)
**Pick when:** public-facing web and mobile products, consumer and fintech apps, anything used on touch by a broad audience. **Avoid when:** a pointer-only compact tool where 44px targets would break the density mode, or when the brief demands full AAA.
**Axis:** strictness 2 of 3. All of WCAG 2.2 AA, plus higher touch targets, a body-text quality target, a high-contrast mode and CVD coverage.
**Values:**

| Check | Threshold | Basis | Ev |
|---|---|---|---|
| Everything in WCAG 2.2 AA | body 4.5:1, large 3:1, non-text 3:1, 1.4.1, 2.4.7, 2.4.11, 2.5.8, 1.4.4, 1.4.10, 1.4.12, 2.3.1, 3.3.7, 3.3.8 | AA | P |
| Primary body text target | ≥ 7:1 / APCA Lc 90 (aim); minimum Lc 75 for body | Lc 90 preferred, Lc 75 minimum (APCA, advisory) | C |
| Secondary text | ≥ 4.5:1 (target Lc 75 where readability matters) | color roles | C |
| Target size, web touch | ≥ 44×44 CSS px (decision C41; AAA 2.5.5 value) | C41 | P |
| Target size, native | iOS 44×44pt, Android 48×48dp | HIG / M3 | P |
| Pointer-only compact density | visual size may shrink; hit area never below 24×24 CSS px | 2.5.8 | P |
| Focus ring | 2px solid `outline`, offset 2px, ≥ 3:1 vs adjacent on every surface, ideally two-tone | 2.4.7, color roles | C |
| High-contrast mode | `prefers-contrast: more` set: Δtone 60–70, stronger borders, no alpha text; iOS Increase Contrast four variants; Android contrast levels 0 / 0.5 / 1.0 | color roles | C |
| Forced colors | real borders and `outline`; no shadow-only affordances | `forced-colors: active` | C |
| CVD | error and success differ in lightness and shape; Machado simulation passes | 1.4.1 | C |
| Dark-mode text | thin light-on-dark text gets +1 weight step; Lc check run in dark | APCA polarity | C |

**Rules:**
- Gate on WCAG 2.2 AA; use Lc 75-90 as the quality target for body text, dark themes, mid-tone fills and thin fonts, and document both numbers per token pair. [C]
- Weights 100-200 are not used for text; small gray captions use weight 500. [P]
- Support Dynamic Type / browser zoom; containers grow with text. [P]
- Offer light and dark and follow the OS setting; both must pass. [C]
- Reduced motion: replace movement with crossfade; no parallax or scroll-jacking by default. [C]
**Build checks:**
1. Everything in `a11y.aa` build checks.
2. `python3 scripts/contrast.py --fg <hex> --bg <hex>` reports Lc per pair; flag body pairs under Lc 75 and primary text under 7:1.
3. Verify the HC set (light and dark) with the same helper.
4. Target-size audit at 44px web touch.
5. Emulate `forced-colors`, `prefers-contrast`, `prefers-reduced-motion` in DevTools.
6. If a step fails, `python3 scripts/oklch_scale.py` regenerates the ramp with the lightness ladder adjusted.
**Preview:** the AA contrast matrix with an added Lc column, a 44px button next to a 24px control, and the same card in standard and high-contrast mode.
**Pairs with:** `color.tonal-brand`, `color.mono-accent`, `color.duotone`, `color.near-black-technical` **Clashes with:** `color.neon-dark` (saturated accents on dark need per-pair Lc checks)
**Evidence:** [P] WCAG 2.2 AA, WCAG 2.5.5 value, M3 contrast levels, iOS Increase Contrast; [C] Lc 75-90 target (APCA advisory), decision C41.
<!-- /module -->
