# Accessibility

Standards status, contrast math (WCAG 2 and APCA), color vision deficiency, text, target size, keyboard and ARIA patterns, motion, forms, content, charts, icons, cognitive and low-vision needs, and testing tools. Loaded at S3 (accessibility level), S10 (color), S11 (type) and during checks; the level options are in [catalog-a11y-levels.md](catalog-a11y-levels.md#modules), the hard floor in [rules-hard-floor.md](rules-hard-floor.md#accessibility-floor).

Helpers: `python3 scripts/contrast.py --fg "#767676" --bg "#ffffff"` returns the WCAG 2 ratio, APCA Lc and the nearest passing color; `python3 scripts/oklch_scale.py` builds tonal ramps from a seed with gamut mapping.

## Contents
- [Standards status](#standards-status)
- [Contrast math and thresholds](#contrast-math-and-thresholds)
- [Color vision deficiency](#color-vision-deficiency)
- [Text and typography requirements](#text-and-typography-requirements)
- [Target size and pointer](#target-size-and-pointer)
- [Keyboard, focus and ARIA by component](#keyboard-focus-and-aria-by-component)
- [Motion, flashing and vestibular](#motion-flashing-and-vestibular)
- [Forms and authentication](#forms-and-authentication)
- [Content and copy accessibility](#content-and-copy-accessibility)
- [Charts and data](#charts-and-data)
- [Icons, images and media](#icons-images-and-media)
- [Cognitive and low-vision considerations](#cognitive-and-low-vision-considerations)
- [Testing tools](#testing-tools)

## Standards status

(as of Oct 2026)
- Decision C36: validate against WCAG 2.2 now; APCA is advisory only and never the conformance gate. [P]
  - WCAG 2.2 requires 4.5:1 for text, 3:1 for large text/UI components/focus indicators, 7:1 for AAA.
  - Use APCA to catch dark-mode and mid-tone cases WCAG 2 misjudges.
- WCAG 3 is a Working Draft (latest 10 September 2026; previous 3 March 2026) and states "The contrast algorithm used in WCAG 3 is yet to be determined." APCA appeared in the 2021 first draft; visual contrast was moved out in July 2023. [P]
- APCA (`apca-w3` 0.1.9, 0.0.98G-4g constants) is in "public beta"; its constants and tables are beta. [P]
- ADA case law, Section 508 and EN 301 549 / the European Accessibility Act reference WCAG 2.x. [P]
- Timeline projections: AbilityNet's "WCAG 3.0 overview and update 2026" gives the Candidate Recommendation as "anticipated in Q4 of 2027" and the final Recommendation "will not be earlier than 2028"; a 2024 Deque piece suggested "we may not see WCAG 3.0 before 2030." These come from commentary, not W3C commitments. [U]
- Never label APCA results "WCAG 3 compliant"; that is not a real standard. [C]

## Contrast math and thresholds

### WCAG 2 formula

```
c = c₈ / 255
C_lin = c / 12.92                    if c ≤ 0.04045
C_lin = ((c + 0.055) / 1.055)^2.4    otherwise
L = 0.2126 R_lin + 0.7152 G_lin + 0.0722 B_lin
Contrast ratio = (L_lighter + 0.05) / (L_darker + 0.05)      range 1:1 … 21:1
```

- Before May 2021 the threshold in the definition was 0.03928 instead of 0.04045; the change "has no practical effect" but can flip results right at a threshold. Never round ratios: 4.499:1 fails. [P]
- Color-side context (luminance weights, why blue works as a dark color): [color.md](color.md#relative-luminance-and-contrast-math).

### Thresholds

WCAG 2.2: text 4.5:1 (AA); large text 3:1; non-text UI components and graphics 3:1 (SC 1.4.11). [P]

| SC | Level | Requirement | Ev |
|---|---|---|---|
| **1.4.3** Contrast (Minimum) | AA | Text ≥ **4.5:1**; large ≥ **3:1** | P |
| **1.4.6** Contrast (Enhanced) | AAA | Text ≥ **7:1**; large ≥ **4.5:1** | P |
| **1.4.11** Non-text Contrast | AA | Component boundaries/states, meaningful graphics ≥ **3:1** | P |
| **1.4.1** Use of Color | A | Color not the only means of conveying information | P |
| **2.4.7** Focus Visible | AA | Visible indicator | P |
| **2.4.11** Focus Not Obscured (Min.) | AA (new) | Focused item not fully hidden | P |
| **2.4.13** Focus Appearance | AAA (new) | ≥ 2 CSS px perimeter area, ≥ 3:1 change | P |
| **2.3.1** Three Flashes | A | ≤ 3 flashes/s or below thresholds | P |

- Large text is ≥ 18pt (24 CSS px) regular or ≥ 14pt (≈ 18.66px) bold. Decorative text, logotypes and disabled components are exempt. [P]
- Decision C40: disabled components are exempt from contrast for conformance; keep them recognizable (APCA Lc 30 advisory floor). [P]
- Glare/outdoors: ambient light lifts the effective black (crudely modeled by WCAG's +0.05). Outdoor apps should target ≥ 7:1. [C]
- Interactive boundaries and meaningful icons need ≥ 3:1 (1.4.11); text on photos needs 4.5:1 against the worst-case pixel behind the glyphs (a scrim guarantees it). [P]

### Worked examples (calculated from the published formulas; reproducible, not quoted from sources) [U]

- A1, #767676 on #FFFFFF: 118/255 = 0.46275 → ((0.46275+0.055)/1.055)^2.4 = 0.49076^2.4 = 0.18116. Gray, so L = 0.18116. Ratio = 1.05/0.23116 = **4.54:1**, just passing AA. That is why #767676 is the classic "lightest gray that passes on white."
- A2, Carbon Blue 60 #0F62FE on white: R 0.00477, G 0.12212, B 0.99109 → L = 0.00101 + 0.08734 + 0.07156 = **0.15991** → 1.05/0.20991 = **5.00:1**. Passes AA as a link on white and as a white label on a blue button.
- C, text on #FF8000:
  - WCAG 2: L = 0.2126 + 0.7152·0.21586 = **0.3670**. White text 1.05/0.4170 = **2.52:1 (fail)**; black text 0.4170/0.05 = **8.34:1 (AAA)**.
  - APCA 0.0.98G-4g: Y_bg = 0.2126729 + 0.7151522·0.19127 = **0.3495**. White text: (0.3495^0.65 − 1)·1.14 = −0.5644, +0.027 → **Lc −53.7**. Black text (clamped Y 0.00453): (0.5550 − 0.0461)·1.14 = 0.5802, −0.027 → **Lc 55.3**.
  - WCAG 2 sees a 3.3× difference where APCA sees parity (|Lc| ≈ 54–55, fine for large/bold, not body text). For legal conformance use black text, or darken the orange for white labels.
- Tone/ratio pairs (T100 vs T50 = 4.48:1 etc.): [color.md](color.md#accessible-by-construction-scales).

### Known flaws of the WCAG 2 formula [C]

1. Polarity-blind.
2. The +0.05 flare term makes dark pairs look better than they read, so dark-mode pairs can pass yet look murky.
3. The mid-tone/orange-blue anomaly: black text is strongly preferred on saturated mid-tones even though many readers prefer white.
4. Only a binary size threshold.
5. Ignores font thinness, spatial frequency and Helmholtz–Kohlrausch.

### APCA (advisory)

```
Y = 0.2126729·(R/255)^2.4 + 0.7151522·(G/255)^2.4 + 0.0721750·(B/255)^2.4
Soft clamp: if Y < 0.022 → Y = Y + (0.022 − Y)^1.414
If |Ybg − Ytxt| < 0.0005 → Lc = 0
Dark text on light:  S = (Ybg^0.56 − Ytxt^0.57)·1.14 ;  Lc = S < 0.1 ? 0 : (S − 0.027)·100
Light text on dark:  S = (Ybg^0.65 − Ytxt^0.62)·1.14 ;  Lc = S > −0.1 ? 0 : (S + 0.027)·100
```

- Separate exponent pairs make it polarity-aware; the soft clamp models flare near black; output spans about −108 to +106. Public beta, advisory only. [P]

Merged Lc lookup (Bronze Simple tiers plus Silver size/weight excerpts) [P]:

| Lc | Use | Size/weight lookup | Ev |
|---|---|---|---|
| **90** | Preferred body text, "preferred level for fluent text and columns of body text"; also a *max* for very large bold text in dark mode | ≥ 14px/400 or 18px/300 | P |
| **75** | Minimum body/column text where readability matters | 18px/400, 16px/500, 15px/600, 14px/700 | P |
| **60** | Minimum other content text | 24px/400, 21px/500, 18px/600, 16px/700 | P |
| **45** | Large headlines (> ~36px) / bold large | 36px/400 or 24px/700 | P |
| **30** | Placeholder, visible-disabled, essential non-text; absolute floor | — | P |
| **15** | Non-semantic dividers; below this, effectively invisible | — | P |

- Weights 100–200 "AVOID" in the Silver lookup. In practice make small gray captions weight 500. [P]
- Rough mid-gray mapping from the W3C Silver wiki: 3:1 ≈ Lc 45, 4.5:1 ≈ Lc 60, 7:1 ≈ Lc 75, 10:1 ≈ Lc 90. The mapping breaks down in dark ranges. [P]
- Practice in 2026: gate on WCAG 2.2 AA; use APCA Lc 75–90 as a quality target, especially for dark themes, mid-tone fills and thin fonts; document both per token pair, as Radix does. [C]
- APCA is not a WCAG 2.x conformance method; legibility research is small-scale. [U]
- Typography implications of 1.4.3 (size and weight shift the threshold): [typography.md](typography.md#accessibility).

## Color vision deficiency

- Types: protan (L-cone; reds look dark), deutan (M-cone; most common), tritan (S-cone; rare, can be acquired), achromatopsia/blue-cone monochromacy. [E]
- Prevalence: Colour Blind Awareness gives "approximately 1 in 12 men (8%) and 1 in 200 women"; the US National Eye Institute also gives about 1 in 12 men. These figures describe people of Northern European ancestry. [E]
  - Men: deuteranomaly 4.63%, deuteranopia 1.27%, protanopia ~1%, protanomaly ~1%.
  - Asian populations: 4.2–6.5% of men (Birch 2012).
  - Blue-yellow < 1 in 10,000; complete color blindness ~1 in 30,000.
  - Acquired deficits (cataract, glaucoma, diabetic retinopathy, drugs) rise with age.
  - Prevalence varies by population and method.
- Never rely on hue alone ([hard floor](rules-hard-floor.md#accessibility-floor)). [E]

Simulation math (all on linear RGB) [E]:

| Model | Method | Use |
|---|---|---|
| Brettel, Viénot & Mollon (1997) | Project LMS onto two half-planes anchored at invariant hues (≈ 475/575 nm protan/deutan; 485/660 nm tritan) | Most accurate classic dichromat model |
| Viénot, Brettel & Mollon (1999) | Single-plane simplification, one 3×3 matrix | Good for red-green, poor for tritan |
| Machado, Oliveira & Fernandes (2009) | Shifts cone peaks by a severity parameter (0–1), matrices from anomalous trichromacy to dichromacy | Used by many DevTools-style and Figma simulators |

- Make error/success differ in lightness, not just hue; encode redundantly (icons, labels, patterns, underlines). [C]
- Prefer blue/orange, blue/red, purple/yellow. Use Okabe-Ito or Viridis/Cividis for data (Leonardo can "cycle through your colors to create a colorblind safe palette"). [C]
- Offer CVD themes where red/green is core (code review, trading); see [color.md](color.md#high-contrast-colorblind-and-dimmed-themes). [C]

## Text and typography requirements

WCAG 2.2 rows with design implication [P]:

| WCAG 2.2 | Requirement | Typography implication | Ev |
|---|---|---|---|
| 1.4.3 Contrast (AA) | 4.5:1; large text 3:1 | See [contrast thresholds](#thresholds) | P |
| 1.4.4 Resize Text (AA) | Text can be resized to 200% | rem; no fixed-height text boxes; fluid max ≤ 2.5× min | P |
| 1.4.10 Reflow (AA) | No 2-D scrolling at 320 CSS px | Wrap instead of truncating essential text | P |
| 1.4.12 Text Spacing (AA) | Survives line height 1.5, paragraph spacing 2×, letter spacing 0.12em, word spacing 0.16em | Let containers grow | P |
| 1.4.8 Visual Presentation (AAA) | ≤ 80 characters wide (40 CJK), no justification, line spacing ≥ 1.5 | Good editorial defaults | P |

## Target size and pointer

(as of Oct 2026) Decision C41: per-platform floors; the `a11y.aa-plus` level uses 44px on web touch.

| Rule | Value | Ev |
|---|---|---|
| WCAG 2.5.8 Target Size (Minimum), AA | 24×24 CSS px, or 24px non-overlapping circles around smaller targets. Exceptions: inline targets, equivalent controls, UA defaults, essential | P |
| WCAG 2.5.5 Target Size (Enhanced), AAA | 44×44 CSS px | P |
| Apple | 44×44pt | P |
| Material | 48×48dp target | P |
| Fluent | 44×44 iOS/web, 48×48 Android | P |

- Icon-button hit areas: ≥ 24px on the web (WCAG 2.5.8), 44pt on iOS, 48dp on Android. [P]
- Visual density can drop below 44pt/48dp, but the hit area must not go below 24×24 CSS px (WCAG 2.2 AA); keep 44pt / 48dp on touch platforms; compact modes are for pointer input. See [layout-and-spacing.md](layout-and-spacing.md#density-modes). [P]
- The 44×44pt iOS figure is confirmed only through secondary quotes of the HIG; re-check the HIG before quoting it. [U]
- Component-level touch target rules: [components-inputs.md](components-inputs.md#touch-targets).

## Keyboard, focus and ARIA by component

- Loading button: keep the button's width, set `aria-busy="true"`, use `aria-disabled` rather than `disabled` so focus is not lost. Toggle: `aria-pressed`. Enter and Space activate. Menu button: `aria-haspopup="menu"` and `aria-expanded`. [P]

| Component | Pattern | Keys | ARIA | Focus | Ev |
|---|---|---|---|---|---|
| Button / toggle | `<button>` | Enter, Space | `aria-pressed`, `aria-busy` | Visible ring with 3:1 contrast | P |
| Menu button | Menu button | Enter/Space/↓, ↑↓, →/←, Esc, typeahead | `aria-haspopup`, `aria-expanded` | Returns to the button | P |
| Combobox | Combobox | ↓/↑, Alt+↓, Enter, Esc | `aria-expanded`, `aria-activedescendant` | Stays in the input | P |
| Checkbox | native | Space | `aria-checked="mixed"` | — | P |
| Radio | radiogroup | Arrows | `fieldset`/`legend` | Roving | P |
| Switch | `role=switch` | Space/Enter | `aria-checked` | — | P |
| Slider | Slider | Arrows, PgUp/PgDn, Home/End | `aria-valuetext` | — | P |
| Tabs | Tabs | ←/→, Home/End | `aria-selected`, `aria-controls` | Roving | P |
| Dialog | Dialog | Esc, Tab cycle | `aria-modal`, `aria-labelledby` | Trap, then restore | P |
| Tooltip | Tooltip | Esc | `aria-describedby` | Shows on focus | P |
| Table / grid | `<table>` / Grid | Grid: arrows, Enter/F2 | `aria-sort` | Roving cell | P |
| Toast | Live region | Alt+T (Sonner) | `status` / `alert` | Does not steal focus | P |
| Breadcrumb / pagination | `<nav>` | — | `aria-current="page"` | — | P |
| Stepper | `<ol>` | — | `aria-current="step"` | — | P |
| Chat stream | Live region | Esc stops | `aria-live="polite"`, `aria-busy` | Stays in the composer | P |

Detail per pattern (primary homes linked) [P]:
- Indeterminate checkbox: `aria-checked="mixed"`, clicking it selects every child. Radio group: arrow keys move and select, Tab moves in and out. Switch: `role="switch"`, Space (and Enter per M3). See [components-inputs.md](components-inputs.md#checkboxes-radios-and-switches).
- Menus (APG): Enter, Space or ↓ opens with focus on the first item; ↑/↓ move; → opens a submenu; ← or Esc closes; typing a letter jumps (typeahead); `menuitemcheckbox`/`menuitemradio` for toggles. Site navigation dropdowns are not `role="menu"`: use a disclosure button with a list of links. See [components-navigation.md](components-navigation.md#menus).
- Tabs (APG): arrows move between tabs, Home/End jump, automatic activation if panels show fast, otherwise manual; Tab moves into the panel. See [components-navigation.md](components-navigation.md#tabs-and-segmented-controls).
- Navigation bars: 3-5 labeled mobile destinations; `aria-current="page"` on the current item; a distinct `aria-label` on each `<nav>` landmark. See [components-navigation.md](components-navigation.md#navigation-bars-rails-and-tab-bars).
- Modal dialog (APG): `role="dialog"` with `aria-modal` and `aria-labelledby`; trap focus; Esc closes; return focus to the trigger; `alertdialog` for confirmations; prefer native `<dialog>` with `showModal()`. See [components-feedback.md](components-feedback.md#dialogs).
- Tooltips (WCAG 1.4.13): dismissible with Esc, hoverable, persistent; `role="tooltip"` with `aria-describedby`; never put essential or interactive content in a plain tooltip (touch has no hover). See [components-feedback.md](components-feedback.md#tooltips).
- Disclosure ("Show more"): button with `aria-expanded` (native `<details>/<summary>` on web). Accordion (APG): headings wrap buttons, `aria-controls`, arrow keys optional. Hover reveal: provide focus-visible equivalents; WCAG 1.4.13; avoid on touch and for primary actions. [C] See [progressive-disclosure.md](progressive-disclosure.md#pattern-catalog).
- Disclosure failures to avoid: triggers that are not buttons; missing `aria-expanded`/`aria-controls`; focus lost on collapse; modals without focus trap or return focus; hover-only content violating 1.4.13; focus indicators below 1.4.11's 3:1. See [progressive-disclosure.md](progressive-disclosure.md#anti-patterns). [P]
- Focus rings: use `outline` (2px, offset 2px), never `box-shadow` alone (forced-colors removes it); color rules in [color.md](color.md#role-by-role-guidance). [C]

## Motion, flashing and vestibular

- Photosensitive epilepsy (2.3.1): ≤ 3 flashes per second unless below thresholds. [P]
  - A general flash is opposing luminance changes ≥ 10% of max where the darker state is < 0.80.
  - Red flash covers transitions involving saturated red.
  - Area threshold ≈ 0.006 sr (~25% of 10° visual field).
  - Avoid red/white strobing.
- Vestibular dysfunction is common: Agrawal et al. (*Arch Intern Med*, 2009; NHANES 2001–2004, n=5,086) found "35.4% of US adults aged 40 years and older (69 million Americans) had vestibular dysfunction," cited by web.dev and WebAIM. [E]
- WCAG 2.3.3 (AAA): motion triggered by interaction can be disabled unless essential. Fades, opacity, color and blur are not "motion animation", so crossfade is the correct reduced-motion substitute. [P]
- Vestibular triggers: large-area motion, parallax, zoom, spinning, scroll-jacking, video behind text; decorative motion also derails some users with ADHD, and some autistic users are motion-sensitive. [C]
- OS settings map to `prefers-reduced-motion`: iOS Reduce Motion (`accessibilityReduceMotion`) and Prefer Cross-Fade Transitions; Android "Remove animations" (animator duration scale 0 ends `ValueAnimator`s instantly, Compose respects it); Windows "Animation effects." [P] Full behavior: [motion.md](motion.md#accessibility-and-ethics); floor: [rules-hard-floor.md](rules-hard-floor.md#motion-and-transparency-floor).

## Forms and authentication

- WCAG: 3.3.1 errors in text; 3.3.2 labels; 3.3.3 suggestions; 3.3.4 reversible or confirmed submissions; **3.3.7 Redundant Entry** (do not make users re-enter information; offer "same as shipping"); **3.3.8 Accessible Authentication** (no cognitive tests; allow paste and password managers). [P]
- Placeholders are not labels. NN/g "Placeholders in Form Fields Are Harmful" (Sherwin, 2014, reviewed 2018): disappearing text strains short-term memory; users cannot check work before submitting; errors are harder to fix; irritates keyboard users; filled fields are less noticeable; mistaken for autofill; sometimes must be deleted by hand. Accessibility on top: low contrast, extra burden for cognitive and motor impairments, "not all screen readers read placeholder text aloud." [E]
- Helper (hint) text when the format or reason is not obvious: between label and input so it is read before typing, associated with `aria-describedby`. [C]
- Inline and summary errors use the same wording; GOV.UK adds a visually hidden "Error:" prefix so screen readers announce "Error: The date your passport was issued must be in the past." [P]
- Password rules (NIST SP 800-63B-4) and sign-in patterns: [patterns-forms-auth.md](patterns-forms-auth.md#sign-in-and-sign-up). Copy for errors and labels: [ux-writing.md](ux-writing.md#labels-placeholders-and-hints).

## Content and copy accessibility

- Link purpose: WCAG 2.4.4 (clear from link text or context). Avoid "Click here"; bare "Learn more" repeated across cards fails screen-reader link lists, so write "Learn more about pricing" or give an accessible name that starts with the visible text (2.5.3 Label in Name). [P]
- Descriptive headings and labels: 2.4.6. Labels or instructions for input: 3.3.2. No sensory-only references such as "the green button on the right": 1.3.3. Accessible name contains the visible label: 2.5.3. [P]
- WCAG 3.1.5 Reading Level (AAA) asks for supplemental content when text needs more than lower-secondary reading ability. [P]
- Alt text describes function and meaning in context; decorative images get empty alt. [C]
- See [ux-writing.md](ux-writing.md#accessible-copy) for the copy rules.

## Charts and data

WCAG success criteria mapped to chart requirements [P]:

| WCAG SC | Chart requirement | Ev |
|---|---|---|
| 1.1.1 | Short alt (chart type + data + takeaway, e.g. the CFPB pattern) + long description or table | P |
| 1.3.1 | A real `<table>` equivalent (toggle or adjacent) | P |
| 1.4.1 | Colour never the only encoding: direct labels, shapes, dash patterns, ECharts `aria.decal` | P |
| 1.4.3 / 1.4.11 | Text 4.5:1; marks and axes 3:1 | P |
| 1.4.13 | Tooltips dismissible, hoverable, persistent | P |
| 2.1.1 / 2.4.7 | Keyboard reach to the data (arrow keys), visible focus | P |
| 4.1.2 | Interactive marks expose name/role/value | P |

- Gridlines are "useful but not necessary", so contrast requirements do not apply to them (Analysis Function); axes that bound a chart (heatmaps, for example) need 3:1 (Carbon). [P]
- Apple WWDC22: "use large touch targets" and design equivalent interactions for keyboard, Voice Control, Switch Control and VoiceOver; recheck HIG "Charts" wording before quoting (taken from session transcripts). [P]
- Chartability (Elavsky) audits against POUR + CAF (Compromising, Assistive, Flexible). [C]
- Accessible SVG chart skeleton and chart rules: [data-viz.md](data-viz.md#accessibility); palettes: [color.md](color.md#role-by-role-guidance).

## Icons, images and media

- Decorative icon: `aria-hidden="true"` on the SVG. Meaningful standalone: `role="img"` + `aria-label`, or `<title>` + `aria-labelledby`. Icon buttons: name the `<button>`, not the SVG. [C]
- Meaningful icons need ≥ 3:1 non-text contrast (1.4.11). [P]
- Text on photos: 4.5:1 (1.4.3) against the worst-case pixel behind the glyphs; a scrim guarantees it. See [imagery.md](imagery.md#treatments-and-text-over-images). [P]
- Alt text rules: [Content and copy accessibility](#content-and-copy-accessibility). Details: [iconography.md](iconography.md#accessibility).

## Cognitive and low-vision considerations

- Aging/low vision: yellowing lenses absorb blue and contrast sensitivity drops. Prefer AAA body text and support zoom/Dynamic Type (`a11y.aaa`, `a11y.aa-plus`). [C]
- Older users: 18px or larger, weight 400 or heavier, high contrast. Atkinson Hyperlegible was designed with low-vision specialists; APHont is the older low-vision font. [C]
- Cataract/astigmatism: off-white-on-dark helps some users; halation makes dark mode worse for others. Offer both, default to the OS setting ([color.md](color.md#dark-themes)). [C]
- Migraine / "Irlen syndrome": evidence for colored overlays is weak and contested. The defensible response is user control (themes, dimmed mode, OS settings), not a default tint. [E]
- OpenDyslexic: Wery & Diliberto (*Annals of Dyslexia* 67(2):114–127, 2017) found "no improvement in reading rate or accuracy for individual students with dyslexia, as well as the group as a whole," and no student preferred the font. Rello & Baeza-Yates found no benefit either; readers preferred Verdana and Helvetica. [E]
- Dyslexie: Kuster et al. (*Annals of Dyslexia*, online Dec 2017): "Dyslexie Font Does Not Benefit Reading in Children With or Without Dyslexia." [E]
- Spacing: extra letter spacing helped dyslexic readers (Zorzi et al., *PNAS* 2012). [E]
- Lexend: the main formal evidence is Shaver-Troup's 2018 EdD dissertation (ERIC ED588975; 25 second graders); spacing had no significant effect in a one-minute test and the work was not peer-reviewed. Claims for Lexend (and OpenDyslexic) are weakly supported. [U] See [catalog-fonts.md](catalog-fonts.md#modules).

## Testing tools

| Purpose | Tools | Ev |
|---|---|---|
| WCAG contrast | WebAIM checker, browser DevTools picker, axe/Lighthouse, Stark | C |
| APCA | apcacontrast.com, `apca-w3`, Huetone, Radix custom palette, Polypane | C |
| Palettes | Material Theme Builder, Leonardo, Huetone, OKLCH.com, Radix custom colors | C |
| CVD simulation | Chrome DevTools "Emulate vision deficiencies", Firefox Accessibility Inspector, Figma plugins (Stark, Color Blind), Sim Daltonism, Coblis | C |
| Modes | DevTools emulation of `forced-colors`, `prefers-contrast`, `prefers-color-scheme`; Windows Contrast Themes; Xcode Accessibility Inspector | C |

- Annotation kits for accessibility specs (heading levels, landmarks, focus and reading order, ARIA roles and names, alt text, touch-target sizes, contrast notes, keyboard interactions): Indeed's A11y Annotation Kit, GitHub's Annotation Toolkit, Microsoft's "A11y – Focus Order" plugin and Include. [C]
- Chart audits: Chartability ([Charts and data](#charts-and-data)). [C]
