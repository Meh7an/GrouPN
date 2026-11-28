<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-motion-kits.md. Modules: motion.b-calm. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: motion.b-calm -->
### B Calm / Trustworthy (`motion.b-calm`)
**Pick when:** banking, health, insurance, government, news and meditation products where trust and low anxiety matter more than delight. **Avoid when:** the brand needs visible personality, rewards or play, or the product is a power tool where 100–200 ms is preferred.
**Axis:** restrained, unhurried. Spatial ζ 0.95–1.0, tempo 200–300 ms, soft decelerate with no overshoot, stagger 0–30 ms.
**Values:**

| Token | Value |
|---|---|
| `motion.duration.xs` / `s` / `m` / `l` / `xl` | 100 / 150 / 200 / 300 / 450 ms |
| `motion.easing.enter` | cubic-bezier(0,0,.2,1) |
| `motion.easing.exit` | cubic-bezier(.4,0,1,1) |
| `motion.easing.move` | cubic-bezier(.4,0,.2,1) |
| `motion.spring.spatial` | ζ 1.0, k 380, m 1 → Motion c 39.0, Apple R 0.32 s, bounce 0 |
| `motion.spring.effects` | ζ 1.0, k 1600, m 1 |
| `motion.stagger.step` / `max` | 20–30 ms per item / 200 ms total |
| Distance | translate 8–12 px; no scale above 1 (no overshoot, no pop) |
| Reduced motion | 150 ms crossfade replaces translate and scale; progress and status color changes stay |

```css
:root {
  --motion-duration-xs: 100ms; --motion-duration-s: 150ms; --motion-duration-m: 200ms;
  --motion-duration-l: 300ms;  --motion-duration-xl: 450ms;
  --motion-easing-enter: cubic-bezier(0, 0, .2, 1);
  --motion-easing-exit: cubic-bezier(.4, 0, 1, 1);
  --motion-easing-move: cubic-bezier(.4, 0, .2, 1);
}
```

**Rules:**
- No overshoot anywhere: spatial and effects springs both ζ 1.0. No bounce, elastic, pulse for urgency, flashing or parallax.
- Confirmation (payment sent, saved, submitted) uses a calm check draw and tint in 250–400 ms plus a haptic where the platform has one; no confetti.
- Progress is calm and honest: determinate bars tween over 200–300 ms; long waits use a linear sweep of 1.5–2 s.
- Keyboard-initiated and 100+/day actions: no animation. Never block input during an animation.
- Exits shorter than entrances (about 30%); animate `transform` and `opacity` only; list transition properties, never `transition: all`.
- No decorative infinite loops; any loop over 5 s needs a pause control.
- In-car: use this kit (or Kit F). visionOS: use this kit's springs with no camera motion.
**Preview:** a form field focus and error state (text plus color, no shake), a modal entering and leaving, a toast, a balance number change, and a progress bar, next to the reduced-motion variant; confirm nothing scales above 1.
**Pairs with:** `layout.calm`, `type.health-gov`, `type.fintech`, `color.tonal-brand`, `a11y.aa-plus` **Clashes with:** `color.neon-dark`, `type.gaming`
**Evidence:** [U] kit values are synthesized heuristics. Curves match Material 2 decelerate, accelerate and standard [P]; spring 1.0/380 uses the M3 expressive default spatial stiffness at ζ 1 [P for the stiffness]; adjective ranges are [T].
<!-- /module -->
