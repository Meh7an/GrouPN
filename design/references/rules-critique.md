# Critique and verification

The verification loop, the separate evaluator, the critique rubric, the audits and honest reporting. Loaded at the pre-show check of every stage, at the build and lock stage, and by any fresh-context evaluator. Pass/fail values for the non-negotiables live in [rules-hard-floor.md](rules-hard-floor.md); the tells to look for live in [rules-anti-slop.md](rules-anti-slop.md).

## Contents
- [Verification loop](#verification-loop)
- [Separate evaluator](#separate-evaluator)
- [Critique rubric](#critique-rubric)
- [Squint and structure audits](#squint-and-structure-audits)
- [Layout, radius, elevation and separator audits](#layout-radius-elevation-and-separator-audits)
- [Icon and image audits](#icon-and-image-audits)
- [Copy QA](#copy-qa)
- [Chart QA](#chart-qa)
- [Accessibility checks](#accessibility-checks)
- [Honest reporting](#honest-reporting)

## Verification loop

Best results come from a plan, a floor and a look at the rendered result. Check the render, not the code: take screenshots and revise from them. [C]

| Phase | Step | Check | Ev |
|---|---|---|---|
| Before | 1 | Direction and token plan written (see [Ranked DOs](rules-anti-slop.md#ranked-dos) 2 and 3) | C |
| Before | 2 | [Anti-attractor step](rules-anti-slop.md#anti-attractor-step): compare the plan with what you would produce for a similar brief; revise the generic parts and say what changed and why | C |
| During | 3 | Derive every value from tokens; no inline hex or `font-family` (Hallmark gate 48) | C |
| During | 4 | Watch CSS specificity collisions (frontend-design warns about `.section` vs `.cta` padding conflicts) | C |
| After | 5 | Run a deterministic lint for mechanical tells and accessibility basics: `python3 scripts/lint_ui.py`, `python3 scripts/copy_lint.py` | C |
| After | 6 | Visual QA from screenshots at several viewports (320, 375, 414, 768, 1280+ on web); use Playwright to exercise interaction: `node scripts/screenshot.mjs` (Anthropic harness, taste v2, Figma `get_screenshot`, pptx render) | C |
| After | 7 | Score against explicit criteria ([Critique rubric](#critique-rubric)); fix anything below threshold; after each evaluation decide refine or pivot | C |
| After | 8 | Restraint pass: "remove one accessory" (cut decoration that does not serve the brief) | C |
| After | 9 | Report honestly ([Honest reporting](#honest-reporting)) | C |

Use inline self-critique for cheap fixes; send important work to a [separate evaluator](#separate-evaluator). Deterministic lint handles the mechanical tells; taste judgments go to the critic.

### Checklist: during

- [ ] Every color/font/spacing value references a token; no inline hex/font-family
- [ ] All states built: default, hover, focus-visible, active, disabled, loading, empty, error, success
- [ ] Real content or labelled placeholders; no invented metrics, testimonials, logos; no "Elevate/Seamless" filler
- [ ] Semantic HTML / accessible primitives; icon-only buttons labelled; one real icon set, no emoji icons
- [ ] Type: deliberate roles, readable body (~45-80 ch), weight-based hierarchy; distinctiveness spent on display, not body
- [ ] Color: one dominant hue + accent; contrast ≥4.5:1 text, ≥3:1 UI; no color-only meaning; no default purple gradient
- [ ] Layout: not the hero→3-cards→CTA template unless chosen; no nested cards; structural devices encode real information
- [ ] Motion: purposeful, 100-300 ms, ease-out entrances, transform/opacity only, no `transition: all`, none on high-frequency actions, reduced-motion variant
- [ ] Responsive at 320/375/768/1280+; `dvh` and safe areas; hit targets ≥24px (44pt touch); zoom and paste never blocked
- [ ] Native platforms: system components/materials, glass only on navigation layer, availability fallbacks

The after-phase checklist is in [Honest reporting](#honest-reporting).

### Reference patterns from Anthropic skills

- canvas-design writes a 4-6 paragraph "design philosophy" .md first, then a canvas that is "90% visual design, 10% essential text"; overlap and out-of-margin content are treated as failure. [P]
- theme-factory ships preset palettes plus font pairings; web-artifacts-builder scaffolds and bundles to a single HTML file; pptx requires a render loop before delivery. [P]
- Use scripts for deterministic work (scaffolding, linting, search over curated data, render validation) and instruct the model never to fake a pass. [C]

## Separate evaluator

Decision (C21): use both. Inline self-critique for cheap fixes, plus a separate critic pass in a subagent or fresh context, with explicit criteria, for important work. [P]

Why:
- "Harness design for long-running apps" (Prithvi Rajasekaran, Anthropic Labs, Mar 24, 2026): "agents tend to respond by confidently praising the work—even when, to a human observer, the quality is obviously mediocre". Agents skew positive when grading their own work. [P]
- "Tuning a standalone evaluator to be skeptical turns out to be far more tractable than making a generator critical of its own work." Anthropic separated the generator from a Playwright-driven evaluator. [P]
- Hallmark also uses a fresh-context reviewer. [C]

Harness facts to size the effort: generator/evaluator loop with four criteria (design quality, originality, craft, functionality) and a Playwright evaluator; "I ran 5 to 15 iterations per generation… Full runs stretched up to four hours"; the full-stack harness cost $200 over 6 hr versus $9 / 20 min solo; "museum quality" wording caused convergence, so do not use that phrase in criteria. [P]

When to run the separate pass: key screens before the build and lock stage, and after any change of direction or pivot. Cheap fixes (a spacing value, a label) do not need one. [C]

Evaluator protocol (this skill's operationalization of C21; the steps are not from the research): [K]
1. Give the evaluator only: the brief, the decision log, the rendered screenshots (all viewports and states), the lint output, and this file plus the [hard floor](rules-hard-floor.md) and [anti-slop list](rules-anti-slop.md). Do not give it the generator's reasoning or its own scores.
2. Tune the evaluator to be skeptical: it must name at least one concrete defect per axis it scores above the threshold or explain why none exists, and must cite the screenshot or file location.
3. It scores each axis of the [Critique rubric](#critique-rubric), runs the audits below and returns: scores, defects ranked by severity, and a refine-or-pivot call.
4. The generator fixes, re-renders and sends the changed screens back; loop until no axis is under threshold or the user accepts the remaining gaps.
5. Keep lint for mechanical checks; the evaluator does not repeat them from memory.

## Critique rubric

Score each axis from 1 to 5 from the rendered output, not from intent (Hallmark's pre-emit critique is also 1-5). [C]

| Axis | Question to answer from the screenshots | Evidence to inspect |
|---|---|---|
| Philosophy | Does the result follow the chosen direction and recorded decisions? | Decision log, DESIGN.md Brief and Decisions |
| Hierarchy | One focal point and 2-4 clear groups per view? | [Squint test](#squint-and-structure-audits) |
| Execution | Spacing, alignment, radius, elevation, separators and states are correct and consistent? | [Layout, radius, elevation and separator audits](#layout-radius-elevation-and-separator-audits), lint |
| Specificity | Do the content and details belong to this brief, not to a generic one? | [Copy tells](rules-anti-slop.md#copy-tells), [Anti-attractor step](rules-anti-slop.md#anti-attractor-step) |
| Restraint | Boldness spent in one place; nothing present only as decoration? | Restraint pass |
| Variety | Structural variety across screens, not the same section rhythm every time? | [Component and pattern tells](rules-anti-slop.md#component-and-pattern-tells) |

These are Hallmark's six axes. Anthropic's harness uses four: design quality, originality, craft, functionality. Map them when a host or evaluator uses the shorter set: design quality = Philosophy + Hierarchy; originality = Specificity + Variety; craft = Execution + Restraint; functionality = the [hard floor](rules-hard-floor.md) and the component checks below. [C]

Scoring and decision:
- Threshold (this skill's default, not from the research): any axis below 4, or any hard-floor failure, is revised before showing. A hard-floor failure caps the whole result: it is not averaged away. [K]
- After each evaluation decide refine or pivot: refine when the direction is right and execution is weak; pivot when the same axis (Philosophy, Specificity or Variety) stays under threshold after two rounds (the two-round limit is this skill's default). [K]
- Record the scores and the decision in the decision log.

### Component and pattern checks

- Every component: named anatomy; a size from the ladder; hit area at or above the platform floor; all 8 states; an accessible name; APG keyboard support; tokens, not hard-coded values; RTL; labels survive 200% text scaling. See [components-inputs.md](components-inputs.md#size-ladder-and-tokens). [C]
- Pattern checks: Forms - one column, summary plus inline errors, autocomplete tokens. Auth - passkey autofill, paste allowed, 15-character minimum. Checkout - guest first, 14 elements or fewer. Tables - density matches the header, select-all scope is explicit, undo available. AI - Stop button, citations, plan and approvals, a polite live region. [C]
- Products with hidden layers: also run the progressive-disclosure review checklist in [progressive-disclosure.md](progressive-disclosure.md#review-checklist) (layer per feature, no more than two disclosure levels, visible labeled triggers, APG patterns with `aria-expanded`, WCAG 1.4.13 hover content, non-hover equivalents, critical and cancellation actions not buried, collapsed/expanded/empty/first-run/expert mockups). [C]

## Squint and structure audits

Run at 320 / 375 / 768 / 1280+. [C]

- Squint (blur) test: blur the screenshot by 4-8px. Pass: you can identify exactly one focal point and 2-4 clear groups. Fail: several equal-weight blobs, or one undifferentiated field. See [layout-and-spacing.md](layout-and-spacing.md#visual-hierarchy-techniques). [C]

## Layout, radius, elevation and separator audits

Run at 320 / 375 / 768 / 1280+. Checklist source: [layout-and-spacing.md](layout-and-spacing.md#checklist) and [depth.md](depth.md#audit). [C]

| Audit | Pass test | Ev |
|---|---|---|
| Spacing | Every gap is on the scale; between-group spacing at least 2x within-group; heading space above greater than below | C |
| Alignment | Shared left edges; icons centered to cap height; no orphan elements off the grid | C |
| Radius | 4 radius values or fewer in use; nested corners concentric; pills only on pill-shaped controls | C |
| Elevation | 3 levels or fewer visible at once; one light direction; dark mode uses tone and rings, not black blobs | C |
| Separator | No edge with more than one of border, shadow or tone change; boundaries of interactive controls at least 3:1 | C |
| Responsive | Column count and margins change at breakpoints; no horizontal scroll at 320; hit areas at least 24px / 44pt / 48dp | C |
| Material | Glass only on chrome; text contrast holds over the worst background; reduced-transparency fallback present | C |
| Cards | No card nested in a card; not everything in cards; not one radius and one soft shadow on everything ([Ranked DON'Ts](rules-anti-slop.md#ranked-donts) 4) | C |

## Icon and image audits

Sources: [iconography.md](iconography.md#audit), [imagery.md](imagery.md#audit). [C]

Icon audit:
- one library;
- stroke = token at every size;
- sizes from the scale only;
- labels on navigation;
- `aria-hidden` / `aria-label` correct;
- 3:1 contrast;
- RTL mirroring list applied;
- filled = selected only.

Image audit:
- ratio tokens;
- focal point set;
- AVIF/WebP + width/height;
- LCP prioritised;
- alt text;
- scrim contrast checked on worst crop;
- consistent grading;
- no unlicensed people.

## Copy QA

Primary checklist: [ux-writing.md](ux-writing.md#copy-qa-checklist). Run `python3 scripts/copy_lint.py` first. [C]

- [ ] Every action label is a verb + object, and the same action uses the same verb everywhere.
- [ ] Errors name the field and the fix and match the summary.
- [ ] Destructive actions name count, consequence and reversibility.
- [ ] Capitalization is consistent with the platform setting.
- [ ] Numbers and dates go through `Intl`, with no ambiguous dates.
- [ ] Link text makes sense out of context, accessible names include visible labels, and there are no sensory-only instructions.
- [ ] Strings are externalized, plurals use ICU, there is 40% expansion room, and there are no idioms.
- [ ] No confirmshaming, fake urgency, hidden fees, pre-checked upsells or hard cancellation.
- [ ] Every metric, testimonial, logo and rating has a source and date, or is a placeholder.
- [ ] AI-tell scan done; specifics added where it flagged.

Notes:
- Count placeholders: unknown proof must appear as visibly styled placeholders (`[Customer quote — to be supplied]`) that the verifier can count, and the count goes in the report. [C]
- Reading-level formulas and AI-tell detectors are noisy; use them to prompt edits, not as pass/fail gates on meaning. The em-dash check warns only. See [Contradictions and resolutions](rules-anti-slop.md#contradictions-and-resolutions). [C]

## Chart QA

Primary checklist: [data-viz.md](data-viz.md#chart-qa-checklist). Math checks: `python3 scripts/chart_math.py`. Tells: [Chart and dashboard tells](rules-anti-slop.md#chart-and-dashboard-tells). [C]

1. **Truth:** LF ≈ 1; bars and areas at zero; bubbles area-scaled; no dual axes; window justified; uncertainty shown where estimated.
2. **Labels:** active title, metric + unit + period subtitle, source + "Updated" footer, direct labels, consistent decimals, U+2212 minus.
3. **Colour:** palette tokens only, 8 categories or fewer, CVD-checked, colour never the sole encoding.
4. **Contrast:** marks and axes 3:1, text 4.5:1.
5. **Accessibility:** alt/summary, data table, keyboard reach, dismissible tooltips.
6. **States:** loading, empty, error-with-retry, partial, null ≠ 0, partial current period marked.
7. **Mobile:** 4 ticks or fewer, horizontal bars, tap-to-inspect, 44pt targets.
8. **Performance:** downsample above ~2x pixel width in points; canvas above ~5k marks; no re-animation on refresh.

## Accessibility checks

The pass values are in the [hard floor](rules-hard-floor.md#accessibility-floor); test methods are in [accessibility.md](accessibility.md#testing-tools). Checks to run on the rendered output: [C]

- Contrast: `python3 scripts/contrast.py --fg "#767676" --bg "#ffffff"` for each text/background pair, including dark theme, disabled-looking states and text over images (worst crop).
- Keyboard: tab through every screen; focus visible, unobscured, in reading order; no trap.
- Zoom and reflow: 200% and 400% zoom, 320 CSS px width, WCAG 1.4.12 text-spacing override; nothing clipped or overlapping.
- Reduced motion and transparency: toggle both; motion becomes 100-200 ms crossfades, glass becomes opaque.
- Color-only meaning: view in grayscale; every state still readable.

Typography checks (from [typography.md](typography.md#checklist)): [C]
- [ ] Web: rem, `html {font-size:100%}`, `clamp()` with a rem term and max ≤ 2.5x min
- [ ] iOS text styles / `relativeTo:` / `UIFontMetrics` / `@ScaledMetric`, tested xSmall to AX5
- [ ] Android sp for size and line height, tested at font_scale 2.0; Flutter `TextScaler`; RN scaling left on
- [ ] Contrast 1.4.3 (large = 24px / 18.66px bold) plus APCA advisory; 1.4.4, 1.4.10, 1.4.12 tests
- [ ] Body ≥ 16px web / 17pt iOS / 14-16sp Android; measure ≤ 75ch
- [ ] +40% pseudo-localization, RTL mirror, CJK line breaking, `lang` set for casing

## Honest reporting

Never fake a pass. Hallmark: "A fabricated pass is itself slop". ui-ux-pro-max: "Do not fabricate output" and "Never present a 0-result search as if it returned data". [C]

### Checklist: after

- [ ] Deterministic lint run (and its result honestly reported)
- [ ] Screenshots reviewed at multiple viewports; interactions exercised (Playwright where available)
- [ ] Scored against rubric (for example hierarchy, specificity, restraint, craft, functionality); sub-threshold items fixed or direction pivoted
- [ ] Restraint pass: removed one unnecessary decoration
- [ ] Decision log updated with what was tried and chosen

### Report format

State, per check, one of: ran and passed; ran and failed (with the fix or the open item); not run (with the reason: no browser, script missing, no network, out of scope, not applicable to this platform). [C]

| Check | Tool | Viewports / states | Result | Not checked, and why |
|---|---|---|---|---|
| Hard floor rows | contrast.py, lint_ui.py, manual | each viewport and theme | passed / failed / not run | |
| Copy | copy_lint.py, checklist | | warnings listed, not hidden | |
| Visual | screenshot.mjs | 320, 375, 768, 1280+ | | |
| Interaction | Playwright | focus, hover, error states | | |
| Rubric | evaluator or self | six axes | scores | |

Rules:
- Report lint warnings as warnings; do not delete them to look clean. A 0-result or failed run is reported as such, not as a pass.
- Name what was not checked: screens, states, themes, locales and platforms never rendered; tools unavailable in this host.
- Name what the check cannot show: lint cannot judge taste; the contrast script does not see text over images; screenshots of a mockup do not prove runtime behavior.
- Placeholders still present are listed with their count.
