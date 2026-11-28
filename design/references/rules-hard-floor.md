# Hard floor

Non-negotiable rules copied into every project's `design/references/`. Check every row before anything is shown to the user. Each row has a pass test (a value, a threshold or a yes/no check); the reason and the details live in the linked knowledge files. A brief, a style or a user preference never lowers this floor; the user can only raise it (see `a11y.aa-plus`, `a11y.aaa`).

## Contents
- [Accessibility floor](#accessibility-floor)
- [Interaction floor](#interaction-floor)
- [Motion and transparency floor](#motion-and-transparency-floor)
- [Content honesty floor](#content-honesty-floor)
- [Internationalization floor](#internationalization-floor)
- [Platform floor](#platform-floor)
- [Performance floor](#performance-floor)
- [Verification floor](#verification-floor)

## Accessibility floor

Details: [accessibility.md](accessibility.md#contrast-math-and-thresholds), [typography.md](typography.md#units-and-platform-scaling-apis), [ux-writing.md](ux-writing.md#accessible-copy).

| Rule | Pass test | Ev |
|---|---|---|
| Text contrast | Normal text at least 4.5:1 (WCAG 1.4.3). Large text (18pt, or 14pt bold; 24px or 18.66px bold) at least 3:1. Measure with `python3 scripts/contrast.py --fg "#767676" --bg "#ffffff"` | P |
| Non-text contrast | Control boundaries, state indicators and meaningful graphics at least 3:1 (1.4.11) | P |
| No hue-only meaning | Every status, chart series and state has a second cue (icon, label, pattern, position). No meaning carried only by color, emoji or position (1.4.1). About 1 in 12 men have color vision deficiency (National Eye Institute) | E |
| Visible focus | Every focusable element shows a visible, unobscured focus indicator (2.4.7, 2.4.11); use `:focus-visible`; no `outline: none` without a replacement indicator | E |
| Keyboard and order | Every action is operable by keyboard; focus order follows reading order | P |
| Names and semantics | Native elements or accessible primitives (Base UI, React Aria, Radix) before ARIA; every control has an accessible name; every icon-only button has an `aria-label` | E |
| Labels | Field labels are visible nouns; placeholders hold example values only; optional fields say "(optional)"; hints sit above inputs; the accessible name contains the visible label | E |
| Link text | Descriptive out of context; no "click here" | P |
| Resize and reflow | Text resizes to 200% (1.4.4); no two-dimensional scroll at 320 CSS px (1.4.10); layout survives line height 1.5, paragraph spacing 2x, letter spacing 0.12em, word spacing 0.16em (1.4.12) | P |
| Web type units | Type in `rem`; `html { font-size: 100% }`; no px-only root, no 62.5% hack. Fluid type is `clamp(rem, rem + vw, rem)` with max at most 2.5x min; never bare `vw` | P |
| Mobile text scaling | iOS Dynamic Type works through AX5; Android scaling works to 200% (text in `sp`). Never disable scaling (`allowFontScaling={false}`, `TextScaler.noScaling`) | P |

## Interaction floor

Details: [accessibility.md](accessibility.md#target-size-and-pointer), [progressive-disclosure.md](progressive-disclosure.md#layered-feature-model), [motion.md](motion.md#accessibility-and-ethics).

| Rule | Pass test | Ev |
|---|---|---|
| Target size | At least 24 CSS px (WCAG 2.5.8). Touch: 44pt (iOS), 48dp (Android), 44px (web on mobile) | E |
| Never block the user | Browser zoom works; paste works in every field; submit is not pre-disabled; no keystroke blocking (1.4.4, password-manager guidance) | E |
| Input during animation | No animation blocks input | C |
| Action signifiers | Every clickable action has at least one strong signifier: filled button, underline, or border with shadow (NN/g 2017: weak signifiers waste users' time) | E |
| Hidden layers | Critical actions are never below L1. Destructive actions get confirmation, not concealment. Anything in L-parallel also exists in L0-L2. No interaction needs more than two disclosure levels. Cancellation, privacy settings and cheaper options are never buried under "More" | C |
| Non-hover equivalents | Every hover or right-click behavior has a touch and keyboard equivalent; hover content meets WCAG 1.4.13 | C |

## Motion and transparency floor

Details: [motion.md](motion.md#accessibility-and-ethics), [accessibility.md](accessibility.md#motion-flashing-and-vestibular), [depth.md](depth.md#web-glass-with-fallbacks).

| Rule | Pass test | Ev |
|---|---|---|
| Reduced motion | `prefers-reduced-motion` (and the OS setting) is honored. Replace, do not delete: slides, zooms and springs become 100-200 ms crossfades; feedback stays; parallax, auto-advance and decorative loops stop (2.3.3) | P |
| Reduced transparency | Glass UIs honor `prefers-reduced-transparency`; Apple Reduce Transparency turns Liquid Glass into opaque fills | P |
| Flashing | At most 3 flashes per second unless below thresholds (2.3.1: opposing luminance change of 10% or more of max where the darker state is below 0.80; area about 0.006 sr, ~25% of a 10-degree field); no red/white strobing | P |
| Auto-moving content | Anything that moves automatically for more than 5 s beside other content has a pause, stop or hide control (2.2.2): carousels, marquees, looping Lottie, endless shimmer | P |
| Looping animation | Loops pause when off-screen; no perpetual decorative micro-animation | E |

## Content honesty floor

Details: [marketing-copy.md](marketing-copy.md#honest-social-proof-and-placeholders), [imagery.md](imagery.md#placeholders-in-mockups), [data-viz.md](data-viz.md#perception-research), [ux-writing.md](ux-writing.md#dark-patterns-in-copy).

| Rule | Pass test | Ev |
|---|---|---|
| Real copy | Every component has real copy; no Latin dummy text. Unknown facts become visibly styled placeholders `[Label — to be supplied]` that can be counted | C |
| No invented proof | No invented metrics, testimonials, logos, ratings or "most popular". Every claim has a source and date, or is a placeholder. Every number has a source and timeframe | E |
| No fake people or brands | No fabricated logos, testimonials or faces of real people; no hand-drawn SVG people; no stock people for testimonials, sensitive topics (health, crime, politics) or implied endorsement | C |
| Sample data | Sample data is labelled "Sample data" (footer in single-file HTML). Realistic-looking made-up numbers appear only in clearly labelled prototypes | E |
| Chart truth | Bars and areas start at zero; bubbles scale by area; no dual axes; every chart has a text alternative and a data table | E |
| Review law (as of Oct 2026) | No fake, AI-generated or undisclosed insider reviews or testimonials; no suppression of negative reviews (FTC 16 CFR Part 465, effective October 21, 2024, civil penalties) | P |
| AI-image labelling (as of Oct 2026) | EU AI Act Art. 50 applies from 2 Aug 2026: deepfakes labelled; machine-readable marking from providers (2 Dec 2026 for systems already on the market). Single secondary source for the July 2026 guidelines | U |
| Honest persuasion | Permission and notification copy states the specific benefit; no pressure, guilt, fake urgency, confirmshaming, hidden fees, pre-checked upsells or hard cancellation | P |

## Internationalization floor

Details: [i18n-and-rtl.md](i18n-and-rtl.md#writing-for-localization), [i18n-and-rtl.md](i18n-and-rtl.md#formatting-with-intl), [ux-writing.md](ux-writing.md#localization-ready-writing).

| Rule | Pass test | Ev |
|---|---|---|
| Formatting | Numbers, dates, currency and units go through `Intl`; no ambiguous numeric dates; time zones shown when they matter | P |
| Strings | No string concatenation; ICU plural and select; no idioms; no text baked into images | P |
| Expansion | 40% expansion headroom on every label (30-40% overall; strings up to 10 characters can grow 200-300%) | P |
| Arabic script | Never letter-space Arabic | C |

## Platform floor

Details: [platforms.md](platforms.md#interaction-models-by-platform), [typography.md](typography.md#licensing-rules), [depth.md](depth.md#materials-liquid-glass).

| Rule | Pass test | Ev |
|---|---|---|
| Native conventions | iOS and Android use system components and conventions; new OS APIs are gated (for example `#available(iOS 26, *)`) with a fallback | E |
| Responsive web | No horizontal scroll at 320 CSS px; verified at 320, 375, 414 and 768 px | E |
| Viewport and safe areas | `dvh` (`min-h-[100dvh]`, `h-dvh`), never `h-screen`; safe areas respected | E |
| Glass | Glass only on floating navigation and controls, with an opaque fallback; never on content; never glass on glass | P |
| Capitalization | Sentence case by default; title case only for Apple-platform buttons and menus; no ALL CAPS in source strings | P |
| Font licensing | Referencing `system-ui, -apple-system, "Segoe UI", Roboto, sans-serif` is fine. Never bundle SF Pro, Segoe UI or Helvetica; no FFL fonts in public open-source repos | P |
| Host minimums (leaked prompt, illustration only) | Slide text at least 24px, print at least 12pt, mobile hit targets at least 44px; this floor must match or exceed them | U |

## Performance floor

Details: [motion.md](motion.md#performance), [imagery.md](imagery.md#formats-and-responsive-images), [typography.md](typography.md#font-loading).

| Rule | Pass test | Ev |
|---|---|---|
| No `transition: all` | Every transition lists its properties | E |
| Compositor properties | Animate only `transform` and `opacity`; never `width`, `height`, `top`, `left`, `margin`, `padding` | E |
| Web fonts | Self-hosted (GDPR and speed); fallback with matched metrics so text does not shift on load | P |
| LCP image | Above the fold: `fetchpriority="high"`, never `loading="lazy"`. Below the fold: `loading="lazy"` | C |
| Image size | Every image has width and height (or an aspect-ratio token) | C |

## Verification floor

Details: [rules-critique.md](rules-critique.md#verification-loop), [rules-critique.md](rules-critique.md#honest-reporting).

| Rule | Pass test | Ev |
|---|---|---|
| Tokens only | Every color, font and spacing value references a token; zero inline hex and zero inline `font-family` in screens (Hallmark gate 48) | C |
| All states | Every interactive component ships default, hover, focus-visible, active, disabled, loading, empty, error and success | E |
| Dependencies | No library assumed to exist: check the project's package file before importing; no new icon packages | E |
| Lint run | `python3 scripts/lint_ui.py` and `python3 scripts/copy_lint.py` ran on the deliverable and the copy QA checklist was completed | C |
| No fake pass | Every check reported as passed was run; unrun checks are listed as unrun | C |
