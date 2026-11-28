<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-color-strategies.md. Modules: color.tonal-brand. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: color.tonal-brand -->
### Tonal brand (`color.tonal-brand`)
**Pick when:** consumer apps, fintech and healthcare apps, Android/Material products, anything where one brand hue should drive containers, selection and surfaces. **Avoid when:** the brand color must stay literal on every surface and no generator step is allowed (use Fidelity), or when the product is pure neutral chrome.
**Axis:** moderate chroma budget; one brand hue expressed across tinted surfaces and tonal containers. [K]
**Values:**

| Part | Guidance |
|---|---|
| Seed | Brand hex → HCT → five key palettes (primary, secondary, tertiary, neutral, neutral-variant) + error. Scheme variant: TonalSpot (default; mid-chroma primary, low-chroma secondary, rotated tertiary); Fidelity when the brand must stay close to the seed hue/chroma ("tonalSpot will desaturate it. fidelity preserves it"); Neutral/Monochrome for enterprise or editorial; Vibrant for media/playful. |
| Primary | Light: primary T40, on-primary T100, container T90. Dark: primary T80, on-primary T20, container T30. |
| Secondary | Lower chroma at the same hue; used for nav pill (`secondaryContainer`/`onSecondaryContainer`) and selection. |
| Tertiary | Rotated hue (temperature theory) for one supporting accent; never for status. |
| Neutrals | Tinted by the brand hue (neutral palettes at low chroma); surfaces from the container ladder. |
| Surfaces | Light: lowest 100, low 96, container 94, high 92, highest 90. Dark: lowest 4, low 10, container 12, high 17, highest 22. |
| Status | Error from the generator; success/warning/info as full scales harmonized slightly toward the brand hue; keep them apart from the brand hue and from each other in lightness. |

**Rules:**
- Elevation is tone, not shadow, in dark mode. [P]
- Modes swap only the semantic layer (primitive scales → semantic roles → component tokens). [C]
- Pin brand-critical and status roles if dynamic color or user-chosen accents are allowed; recompute on-colors after any generator step; never use raw user hex as text. [C]
- Contrast levels: standard 0, medium 0.5, high 1.0 where Material contrast levels are supported. [P]
- Dark theme: primary T80 / on-primary T20 / container T30; surfaces near-black (tone ≈ 6 in Material 3; #121212 acceptable); chroma lowered on large areas. [K]
**Checks to run:** every role pair at tone Δ ≥ 50 verified with the script (Δ50 is a heuristic, T100 vs T50 = 4.48:1); on-primary vs primary ≥ 4.5:1; container pairs ≥ 4.5:1 for text; outline vs surface ≥ 3:1; nav indicator vs bar ≥ 3:1; focus ring ≥ 3:1; HC-light and HC-dark sets.
**Preview:** the five tonal ramps as strips with tone labels, a primary / tonal / outline / ghost button row, a nav bar with the active pill, and the same screen in dark.
**Pairs with:** `a11y.aa-plus`, `a11y.aa`, `color.semantic-data` **Clashes with:** `color.neon-dark`, `color.metallic-luxury`
**Evidence:** [P] Material 3 roles, tones and variants; [C] token tiers; [K] composition.
<!-- /module -->
