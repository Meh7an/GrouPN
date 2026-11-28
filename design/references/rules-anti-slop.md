# Anti-slop rules

Dated calibration of the defaults a model falls into when a design axis is left free, with ranked DON'Ts and DOs and the resolutions of known contradictions. Calibrated Oct 2026 for current Claude models. Loaded by the style, color, type, copy and review stages; the checklist form is in [rules-critique.md](rules-critique.md#verification-loop).

## Contents
- [How to use this list](#how-to-use-this-list)
- [Gen 1 tells (2024-2025)](#gen-1-tells-2024-2025)
- [Gen 2 tells (2026)](#gen-2-tells-2026)
- [Gen 3 candidates](#gen-3-candidates)
- [Copy tells](#copy-tells)
- [Component and pattern tells](#component-and-pattern-tells)
- [Chart and dashboard tells](#chart-and-dashboard-tells)
- [Icon and imagery tells](#icon-and-imagery-tells)
- [Anti-attractor step](#anti-attractor-step)
- [Ranked DON'Ts](#ranked-donts)
- [Ranked DOs](#ranked-dos)
- [Contradictions and resolutions](#contradictions-and-resolutions)

## How to use this list

### The tells are calibration, not a ban list

- Use the tells to review a plan or a render, after the brief has set the direction. They are not a set of forbidden choices. [C]
- The fingerprint is not a fixed list of bad styles. It is whatever the current model does when an axis is left free. Anthropic: all three 2026 looks "are legitimate for some briefs, but they are defaults rather than choices". [P]
- A tell is a problem only when it was not chosen from this brief. A purple brand, a serif display face or a dark theme is fine when the brief, audience or brand calls for it. The brief's own words win ([Precedence](../SKILL.md#precedence)). [C]
- Ban lists alone help, but they also move the model to its next default. Biggest lesson: ban lists create new attractors. Anthropic's Nov 12, 2025 article admits inside its own prompt that even with Inter banned, Claude would "still tend to converge on common choices (Space Grotesk, for example) across generations." [P]
- Do not answer a tell by swapping in the next-most-common alternative. Choose deliberately from the brief: subject, audience, the page's single job, platform, constraints. Run the [anti-attractor step](#anti-attractor-step) before picking. [C]
- By 2026 the official frontend-design skill warns about a new trio: cream + serif + terracotta, near-black + acid green, broadsheet hairlines. Anti-default lists are dated, model-specific calibration that the brief can override, not eternal law. [P]
- Expect today's "distinctive" choices to become tomorrow's tells. Date and version this file and re-evaluate it with each model release. [C]

### What the evidence supports

| Kind of skill | Examples | Role | Reliability |
|---|---|---|---|
| Taste and art direction | frontend-design, taste-skill, Hallmark, Impeccable, canvas-design | Fight sameness | Mostly convention or preference |
| Correctness | Vercel Web Interface Guidelines, ibelick baseline-ui, Emil Kowalski's skills, Rauno's guidelines, ui-ux-pro-max, Refactoring UI skills, Apple HIG and Liquid Glass skills | Encode craft and accessibility | Mostly evidence-based |

- The strongest setups use both. Across about 20 major design skills, nearly all agree that best results come from (1) an explicit, subject-specific design plan, (2) a non-negotiable accessibility floor ([hard floor](rules-hard-floor.md#accessibility-floor)), (3) checking the rendered result visually. [C]
- No controlled evidence shows that ban lists improve user outcomes. The evidence is vendor before/after screenshots and authors' internal evals. Accessibility, performance and platform rules (WCAG 2.2, HIG, Material, Vercel's perf rules) are the only parts with strong external validation. [C]
- Paul Bakaus (Impeccable): "many popular design skills, including Impeccable and Anthropic's frontend-design, weren't actually very good at...design (the workflow was valuable…)". The transferable value is the workflow (plan, critique, verify); ban lists matter less. [C]
- The field descends from one source: Anthropic's Nov 12, 2025 post "Improving frontend design through Skills" ("distributional convergence" toward "Inter fonts, purple gradients on white backgrounds, and minimal animations"). Impeccable, Hallmark, taste-skill and Koomook's plugin cite it, so high frequency of a rule partly reflects copying, not independent discovery. [P]
- The v0 prompts are leaks or reconstructions (one widely shared version is "almost certainly reconstructed"). Illustration only. [U]
- The ranked lists below carry frequency (Freq: how many of the ~21 sampled sources state the rule), emphasis (quoted source wording) and validity (E evidence-based: WCAG 2.2, platform HIG, measurable performance; C industry convention; T taste). Rules with validity T never override a brief. [C]

### Mechanical versus judgment tells

- Mechanical tells (hex values, `transition: all`, emoji icons, nested cards, copy vocabulary): run `python3 scripts/lint_ui.py` and `python3 scripts/copy_lint.py`. Deterministic linting handles these; taste judgments go to a [separate critic pass](rules-critique.md#separate-evaluator). [C]
- Writing tells are symptoms, not proof. Kobak et al. (Science Advances 11(27), eadt3813, July 2, 2025; more than 15 million PubMed abstracts, 2010-2024) estimate at least 13.5% of 2024 abstracts were LLM-processed. Excess words were *delves* (r = 28.0), *underscores* (13.8), *showcasing* (10.7); the excess moved from content nouns to style verbs and adjectives (66% verbs, 14% adjectives in 2024). The cause is missing facts; the fix is to add specifics. [E]
- Wikipedia's "Signs of AI writing" page says "Not all text featuring these indicators is AI-generated" and calls the signs "only potential signs of a problem." [C]
- Detectors are unreliable. OpenAI withdrew its AI Text Classifier on July 20, 2023 "due to its low rate of accuracy": it caught only 26% of AI-written text and mislabeled human-written text as AI 9% of the time. [E]
- Banned-word lists date quickly: em dashes fell out of chatbot output once they became a known tell. Use lists and reading-level formulas as lint signals to prompt edits, not as pass/fail gates on meaning. [C]
- Evidence versus convention versus taste for copy: NN/g placeholder and error research, NN/g tone study, Kobak vocabulary data and GOV.UK patterns are evidence; capitalization, ellipsis and punctuation are convention or platform rules; banned-word lists, em-dash limits and voice options are taste. See [ux-writing.md](ux-writing.md#copy-qa-checklist). [C]

## Gen 1 tells (2024-2025)

Defaults of 2024-2025; still the most banned. Commonly blamed on Tailwind's old default and its spread through tutorials; the causal story is plausible but anecdotal. [T]

| Axis | Tell | Ev |
|---|---|---|
| Color | Purple/indigo-to-blue gradients on white; purple button glows; Tailwind indigo-500 primary | T |
| Type | Inter/Roboto/Arial/system everywhere, at timid weights (400 vs 600) | T |
| Layout | Centered hero, then three equal icon cards, then CTA, then footer; identical rounded cards with the same radius and soft grey shadow everywhere; nested cards; "big number + small label + gradient accent" stat heroes | T |
| Surface | Glassmorphism everywhere; neon glows; gradient text; pure-black backgrounds; generic stock/Unsplash imagery; fake browser/phone chrome | T |
| Copy and content | "Elevate / Seamless / Unleash / Next-Gen / Game-changer"; John Doe / Acme / Nexus; Latin dummy text; invented "+47%" metrics and "Trusted by 50,000+ teams" (see [Copy tells](#copy-tells)) | T |
| Iconography | Emoji as icons; unstyled default icon sets | T |
| Motion | None at all (2025 complaint), or fade-up on every section and hover effects on every card (2026 complaint) | T |
| Gradients | Aurora and mesh gradients: mature, overused, Stripe lineage, very high slop risk (status Oct 2026; see [style-system.md](style-system.md#trends-2025-2026)) | C |

Sources of the Gen 1 bans:
- Anthropic web-artifacts-builder avoid-list: "excessive centered layouts, purple gradients, uniform rounded corners, and Inter font" (PR #1966 later reframed this). [P]
- TencentCloudBase ui-design rule: "FORBIDDEN COLORS: purple… indigo… fuchsia" with hex ranges, plus bans on "Inter" / "Roboto" / "system-ui". Koomook/claude-frontend-skills: extreme weights (100-200 vs 800-900), cultural themes, staggered reveals. [C]

Purple resolution (C15): purple brands are legitimate and the M3 baseline seed #6750A4 is only a baseline. Always seed dynamic color from the brand; the banned item is the default purple or multicolor gradient. See [Contradictions and resolutions](#contradictions-and-resolutions). [C]

## Gen 2 tells (2026)

Model-specific tells named by Anthropic, taste-skill v2 and Hallmark. Treat as a dated calibration. [T]

- Warm cream background + high-contrast serif + terracotta accent.
- Near-black + a single acid-green or vermilion accent.
- Broadsheet hairline rules, zero radius, dense columns.
- A tracked-out ALL-CAPS eyebrow above every heading.
- Middle-dot meta strings, monospace micro-labels, 01/02/03 indexing, an arrow on every link.
- An italic accent word in headlines. Not a default; allowed when the brand type system calls for it (C19). pptx's "italic accent text" tip is the opposing side.
- In slides: accent lines under titles, side stripes, cream defaults.

## Gen 3 candidates

Candidates, not confirmed tells. [C]

- Most "trendy" looks (glass, aurora gradients, bento, Linear-style dark) are now so common that they read as AI-made unless customized.
- Combined Gen-3 candidate tell: bento + aurora + grain + glass. See [style-system.md](style-system.md#trends-2025-2026).
- Re-check this list at each model release; promote a candidate to Gen 2 only when it shows up as a default.

## Copy tells

Fix by adding specifics, not by swapping words. Procedure: [marketing-copy.md](marketing-copy.md#generic-and-ai-written-copy). Em-dash limits: see [Contradictions and resolutions](#contradictions-and-resolutions) (warning only).

| Tell | Examples | Fix | Ev |
|---|---|---|---|
| Inflated vocabulary | delve, elevate, seamless, unlock, empower, leverage, robust, cutting-edge, game-changer, revolutionize, pivotal, tapestry, testament | Replace with the product-specific verb and object: "syncs invoices from Stripe every 5 minutes" | C |
| Stock openers | "In today's fast-paced world," "Whether you're X or Y" | Start with the user's job or the product fact | C |
| Negative parallelism | "It's not just X, it's Y" | State Y plainly | C |
| Rule of three everywhere | Triplet adjectives, 3 cards, 3 bullets | Let content set the count (2, 4, 5) | C |
| Em-dash density | Dashes where commas fit | Commas, colons, parentheses | C |
| Colon-led headings, "Term: definition" bullets | "Speed: Lightning-fast performance" | Sentence headings with a claim | C |
| Rhetorical questions, "Here's the thing" | "Tired of chaos?" | Name the specific pain in customer words | C |
| Uniform sentence rhythm | Every sentence 12-15 words | Vary: short claim, longer proof | C |
| Promotional tone (Wikipedia: "reading like a tourism website") | "Experience the magic" | Show the screen and state the number | C |
| Unsourced metrics and proof | "+47%", "Trusted by 50,000+ teams" | Real sourced data or labelled placeholder | C |
| Emoji bullets, sparkle emoji for AI | Rocket, lock and similar emoji as bullets | Plain bullets; icons only when they carry meaning | C |

- Rank 8 of the DON'Ts (Freq ~3; category Copy; validity C): cliche marketing copy ("Elevate", "Seamless", "Unleash", "Next-Gen", "Game-changer", "Delve"). Phrasing: minimalist-ui "DO NOT use AI copywriting clichés"; taste v1 "NO Filler Words". Vague copy hurts comprehension (NN/g). [C]
- Rank 9 of the DON'Ts (Freq ~3; category Content; validity C): placeholder identities and filler: "John Doe", "Acme", "Nexus", Latin dummy text, egg avatars. Phrasing: taste v1 "NO Generic Names", "NO Startup Slop Names"; minimalist-ui bans the Latin dummy text. [C]
- Wikipedia now lists the em dash as a historical indicator, because newer chatbots use fewer of them. Structural habits (rule of three, negative parallelism, promotional tone) last. This supports the finding that ban lists create new attractors. [C]
- Caveat: banned-word lists and em-dash limits are taste-level. Em dashes in UI copy are rank 23 of the DON'Ts. [T]

## Component and pattern tells

- Glassmorphism on content cards breaks both Apple's and Windows' material rules. See [depth.md](depth.md#materials-liquid-glass). [P]
- Slides (Anthropic pptx): "NEVER use accent lines under titles"; "NEVER add decorative color bars or accent stripes"; no cream/beige default; a required visual QA render loop. [P]
- Button don'ts: XL pill buttons everywhere; pre-disabled submit button; icon-only primary CTAs. [C]
- Reject on sight: everything in cards; one pill-button size everywhere; invented KPIs with green arrows; social sign-in buttons that are not wired up; sparkle badges and gradient "AI" badges; icon-only nav; a toast for every action; a modal where undo would do; placeholder-only fields; disabled primary buttons; row actions that appear only on hover on touch devices; identical 3-column feature cards. [C]
- Fixes kept in their home files:
  - Asymmetric splits (for example 5/7 or 4/8) create a focal side and are the main fix for "centered hero + 3 equal cards": [layout-and-spacing.md](layout-and-spacing.md#modular-asymmetric-bento-and-masonry). [C]
  - LLM output defaults to cramped, evenly spaced layouts; start with too much whitespace, then remove it: [layout-and-spacing.md](layout-and-spacing.md#composition-math). [C]
  - A single radius on every element is slop; map radius by element size (control < card < sheet/dialog): [depth.md](depth.md#anti-patterns). [C]
  - Border soup (a border, a shadow and a tone change on the same edge) is slop: [depth.md](depth.md#anti-patterns). [C]
  - Do not nest cards; do not use cards for uniform records: [components-data.md](components-data.md#cards). [C]

## Chart and dashboard tells

The most common AI-slop failure is invented KPIs with decorative sparklines, already banned by the rulebook ([hard floor](rules-hard-floor.md#content-honesty-floor)). [C]

- Invented KPIs and random sparklines
- "+12%" badges with no baseline or period
- Gradient-filled or glowing bars and lines
- Donut-everything
- 3D
- Rainbow palettes
- Unlabelled axes
- Smoothed splines on sparse data
- Bento dashboards of metrics with no decisions behind them
- Identical chart types in every tile
- Legends listing 12 colours

Chart audit: [Chart QA](rules-critique.md#chart-qa). Chart rules: [data-viz.md](data-viz.md#misleading-charts).

## Icon and imagery tells

- Emoji as icons; unstyled default icon sets (Gen 1). [T]
- Mixed icon sets: they differ in grid, stroke, terminal (round vs butt), corner radius and metaphor, and are a top "assembled by AI" tell. See [iconography.md](iconography.md#mixing-sets). [C]
- Flat purple-people "corporate Memphis"/Alegria and the unDraw look in general now read as generic and template-made. Use only if restyled to brand tokens, or not at all. See [catalog-imagery-directions.md](catalog-imagery-directions.md#modules). [T]
- "Glossy clay blobs" and generic isometric scenes are slop tells. See [imagery.md](imagery.md#3d-imagery). [T]
- Text and treatments on images: centred text over busy mid-frame detail; gradient text on photos; full-bleed 50% black overlays that kill the image; blur-everything glassmorphism behind body text. See [imagery.md](imagery.md#treatments-and-text-over-images). [C]
- AI imagery in product UI: avoid for people (uncanny skin, extra fingers), garbled text, over-saturated fantasy light, real people's likenesses without consent, anything presented as documentary. See [imagery.md](imagery.md#ai-generated-imagery). [C]
- Ranked icon and imagery don'ts: [below](#icon-and-imagery-rankings).

## Anti-attractor step

A durable skill needs three things: (1) a dated, swappable calibration list (this file); (2) an anti-attractor step; (3) a lint layer for the mechanical tells (`python3 scripts/lint_ui.py`). [C]

Run before designing, after the brief and platform are known (frontend-design step 6): [C]
1. Write down what you would produce for a similar brief with no constraints: the font, palette, layout, motion and copy reflexes. Bakaus: force the model "to enumerate and reject its reflex defaults before picking". Anthropic's current skill asks the model to "work through a similar prompt to see if you arrive somewhere similar".
2. Compare the plan with that list. Every match is a candidate default, not a choice.
3. For each match, either justify it from the brief (subject, audience, single job, platform) or replace it with a choice made from the brief.
4. Do not replace a default with the next-most-common alternative; that is the new attractor. Check the replacement against the same list.
5. Revise the generic parts and say what changed and why (record it in the decision log).

Directions that need a brand-specific twist to clear this check: the "modern SaaS look" is now a cliche. Linear rebuilt its theming on LCH with three inputs (base, accent, contrast) instead of 98 variables and its March 12, 2026 changelog shipped a UI refresh billed as "a calmer, more consistent interface"; a Hacker News thread asked "Why does every B2B SaaS have to look like Linear/Stripe?", and LogRocket notes that "almost every SaaS website looks the same". Dark-technical directions need a twist. See [catalog-styles-quiet.md](catalog-styles-quiet.md#modules). [C]

For copy, the matching procedure (facts sheet, customer language, concrete nouns, proof for each claim, vary rhythm, read aloud, labelled placeholders for missing facts) lives in [marketing-copy.md](marketing-copy.md#generic-and-ai-written-copy). [C]

## Ranked DON'Ts

Columns: rank; the DON'T; Freq (sources stating it), category and validity; source emphasis and notes; Ev. The purple-gradient ban is the most universal "NEVER" in the corpus; the accessibility and motion rules are the best-evidenced. [C]

| # | Don't | Freq / category / validity | Emphasis and notes | Ev |
|---|---|---|---|---|
| 1 | Purple/indigo/violet gradients (esp. on white), purple glows | ~10 / AI slop, Color / T (signal-based, not usability) | taste: "THE LILA BAN… strictly BANNED"; Hallmark: "Never a purple-to-blue gradient"; baseline-ui: "NEVER use purple or multicolor gradients"; Tencent: "FORBIDDEN COLORS"; v0: no indigo/blue unless specified; Anthropic harness Originality criterion: "telltale signs of AI generation like purple gradients over white cards—fail here". Valid as a DEFAULT ban; purple brands are legitimate | T |
| 2 | Defaulting to Inter/Roboto/Arial/Open Sans/system fonts in expressive/marketing work | ~8 / Typography / T | Anthropic `<use_interesting_fonts>`: "Never use: Inter, Roboto, Open Sans, Lato, default system fonts"; taste v1: "NO Inter Font: Banned"; Impeccable: "Don't use overused fonts". Right for marketing heroes; harmful as a universal ban (C01: workhorse and system fonts stay allowed for product UI body and data) | T |
| 3 | Generic template layouts: centered hero + 3 equal feature cards + CTA; same section rhythm every time | ~5 / Layout / T-C | taste: "NO 3-Column Card Layouts… BANNED"; "ANTI-CENTER BIAS"; Hallmark: structural variety, not "hero → 3-feature → CTA → footer rhythm"; web-artifacts-builder: "excessive centered layouts". Template layouts carry a recognition penalty; centered layouts are still fine for short, focused pages | C |
| 4 | Card overuse: cards nested in cards, one radius and one soft shadow on everything | ~5 / Layout, Depth / C | Impeccable: "Don't wrap everything in cards or nest cards inside cards"; Hallmark: "a card inside a card"; frontend-design: "identical rounded cards, one radius on everything". Nesting harms hierarchy (Refactoring UI). Audit: [Layout, radius, elevation and separator audits](rules-critique.md#layout-radius-elevation-and-separator-audits) | C |
| 5 | Emoji used as icons or decoration | ~5 / Iconography / C-E | taste: "ANTI-EMOJI POLICY [CRITICAL]: NEVER use emojis… Emojis are BANNED"; Hallmark: "an emoji as an icon"; ui-ux-pro-max: no emoji icons (use SVGs). Inconsistent rendering and poor screen-reader output | C |
| 6 | Animating layout properties or `transition: all` | ~5 / Motion, Perf / E | Vercel: "NEVER: transition: all"; baseline-ui: "NEVER animate layout properties (width, height, top, left, margin, padding)". Hard floor: [Performance floor](rules-hard-floor.md#performance-floor) | E |
| 7 | Decorative, scattered or perpetual animation, especially on high-frequency actions | ~5 / Motion / E-C | frontend-design: "extra animation contributes to the feeling that the design is AI-generated"; Emil: "Never animate keyboard-initiated actions"; baseline-ui: "NEVER add animation unless it is explicitly requested"; Vercel: "Necessity check". WCAG 2.2.2 requires pause controls for auto-motion over 5 s ([Motion and transparency floor](rules-hard-floor.md#motion-and-transparency-floor)) | C |
| 8 | Cliche marketing copy | ~3 / Copy / C | Details in [Copy tells](#copy-tells) | C |
| 9 | Placeholder identities and filler | ~3 / Content / C | Details in [Copy tells](#copy-tells) | C |
| 10 | Fabricated metrics, testimonials, logos | ~2 / Content, Trust / E | Hallmark: "If the user did not supply a metric, do not invent one"; ui-ux-pro-max: "Do not fabricate output". Taste v1 contradicts this; side with Hallmark. Hard floor: [Content honesty floor](rules-hard-floor.md#content-honesty-floor) | E |
| 11 | Gradient text on headings, neon outer glows, glow as the primary affordance | ~3 / Visual slop / T-E | Impeccable: no gradient text; taste: "NO Excessive Gradient Text", "NO Neon/Outer Glows"; baseline-ui: "NEVER use glow effects as primary affordances". Gradient text often fails contrast checks | T |
| 12 | Glassmorphism by default; glass on content | ~4 / Materials / E (HIG: glass belongs to the navigation layer) | Impeccable: "no glassmorphism as default"; minimalist-ui: no "3D glassmorphism"; ios27-ui: "no glass on content"; Apple skills: native APIs over custom blurs. Taste v1 contradicts this | E |
| 13 | Pure #000 / untinted neutrals | ~2 / Color / T | Impeccable: "Don't use pure black/gray (always tint)"; taste: "NO Pure Black". Reasonable in dark UI; not a usability issue. See [color.md](color.md#common-mistakes) | T |
| 14 | Template chrome and decorative structure: eyebrow above every heading, 01/02/03 markers on non-sequences, mono micro-labels, arrow on every link, accent stripes/bars | ~4 / AI slop 2026 / C | frontend-design: "Structure is information… numbered markers… only appropriate if the content actually is a sequence"; taste v2: monospace labels/index numbers/hairline grids "banned here without exception"; pptx: "NEVER use accent lines under titles"; side-stripe borders in Impeccable's detector. These are the newer tells | C |
| 15 | The 2026 Claude defaults: warm cream (#F4F1EA) + high-contrast serif + terracotta (#D97757); near-black + single acid-green/vermilion accent; broadsheet hairline/zero-radius columns | 2 (Anthropic) + taste v2 / AI slop, model-specific / T (empirically observed by the vendor) | frontend-design: "defaults rather than choices… don't spend that freedom on one of these defaults"; pptx: "Don't default to cream/beige backgrounds". Treat as a dated calibration | T |
| 16 | Italic display headings / one italicized accent word in a headline | 2 / AI slop / T | Hallmark: "Typography purity — no italic headers… one of the most reliable AI tells"; anthropics/skills issue #1959: italic accent words are a model fallback. Contradicted by pptx's "Italic accent text" tip (C19: not a default, allowed when the brand type system calls for it) | T |
| 17 | Hand-drawn fake browser bars, phone frames, IDE windows | 2 / AI slop / T-C | Hallmark: "Re-drawn chrome forbidden" | C |
| 18 | Disabling zoom, blocking paste, pre-disabling submit, blocking keystrokes | 2-3 / A11y, Forms / E (WCAG 1.4.4; password-manager guidance) | Vercel: "Never disable browser zoom", "Never disable paste", "Don't pre-disable submit"; baseline-ui: "NEVER block paste". Hard floor: [Interaction floor](rules-hard-floor.md#interaction-floor) | E |
| 19 | `scale(0)` entrances; ease-in on UI; bounce/elastic easing | 3 / Motion / C | Emil: "Never animate from scale(0)… Start from scale(0.95)"; Rauno: scale from ~0.8; Impeccable: "Don't use bounce/elastic easing (feels dated)". See [motion.md](motion.md#anti-patterns) | C |
| 20 | Assuming libraries exist; adding new icon packages | 3 / Code / E (build safety) | taste: "DEPENDENCY VERIFICATION [MANDATORY]… Never assume a library exists"; Figma: "DO NOT import/add new icon packages". Hard floor: [Verification floor](rules-hard-floor.md#verification-floor) | E |
| 21 | Bulldozing an existing codebase during redesign | 1-2 / Process / E (safety) | Hallmark: "Never delete production files… Deletions require explicit confirmation". See [Workflow: change mode](../SKILL.md#workflow-change-mode) | E |
| 22 | Custom mouse cursors; serif fonts in dashboards | 1 / Taste / T | taste v1: "NO Custom Mouse Cursors"; "Serif fonts are strictly BANNED for Dashboard/Software UIs". The cursor ban is reasonable; the serif ban is preference | T |
| 23 | Em dashes in UI copy | 1 / Copy / T | taste v2: banned "everywhere in output copy". A text-slop signal, not a design rule; optional (see em-dash resolution below) | T |

### Other rules in the corpus

- baseline-ui ("Deslop" fixer for React/Tailwind; ibelick / Julien Thibeaut): "NEVER use gradients unless explicitly requested", "NEVER add animation unless it is explicitly requested", "NEVER exceed 200ms for interaction feedback", `h-dvh` over `h-screen`. [C]
- v0 system prompt (leaked, 2024-2025; authenticity not guaranteed, illustration only): "v0 DOES NOT use indigo or blue colors unless specified"; "ALWAYS uses icons from the 'lucide-react' package"; "MUST generate responsive designs". [U]
- Claude Design host alignment: align the anti-defaults with the host's slop rules: Inter, Roboto, Arial and Fraunces; gradients; emoji; left-border cards. Leaked-prompt basis; see [hosts](../wizard/hosts.md#claude-design-design-artifact-template). [C]
- Make "separation order" and "nested radius" hard checks in the anti-default pass: they are cheap to check and catch most "AI-looking" depth. See [depth.md](depth.md#separator-decision-order) and [depth.md](depth.md#nested-radius-rule). [C]

### Spacing, depth and layout don'ts (kept in their home files)

| Rank of 10 | Don't (and the do instead) | Home | Ev |
|---|---|---|---|
| 1 | Equal spacing everywhere (use spacing to group) | [layout-and-spacing.md](layout-and-spacing.md#dos-and-donts) | C |
| 2 | Spacing soup, arbitrary 13/18/22px (keep every value on the scale) | [layout-and-spacing.md](layout-and-spacing.md#dos-and-donts) | C |
| 3 | Centering everything (exactly one primary action and one focal point per view) | [layout-and-spacing.md](layout-and-spacing.md#dos-and-donts) | C |
| 4 | One radius everywhere or mismatched nested corners (derive inner radii from outer) | [depth.md](depth.md#anti-patterns) | P |
| 5 | Border, shadow and tone on the same edge (whitespace and tone first) | [depth.md](depth.md#anti-patterns) | C |
| 6 | A shadow on every card (shadows for floating elements) | [depth.md](depth.md#anti-patterns) | C |
| 7 | Glass on content or glass on glass (glass only for floating navigation and controls, with an opaque fallback) | [depth.md](depth.md#anti-patterns) | P |
| 8 | Centered hero plus 3 equal cards; bento for homogeneous lists (asymmetric splits and spans) | [layout-and-spacing.md](layout-and-spacing.md#dos-and-donts) | C |
| 9 | Nested cards (cards one level deep; dividers or tone inside) | [layout-and-spacing.md](layout-and-spacing.md#dos-and-donts) | C |
| 10 | Text stretched across a 1440px container (cap line length at 65ch and forms at 640px) | [layout-and-spacing.md](layout-and-spacing.md#dos-and-donts) | C |

### Icon and imagery rankings

Ranked icon and imagery don'ts, in rank order: [C]
1. Emoji as icons; a sparkle as the "AI" icon everywhere.
2. Mixed icon sets or inconsistent stroke and size.
3. Unlabelled icon-only navigation.
4. Generic stock smiles, handshakes, laptops-on-desks.
5. Corporate Memphis people, glossy AI 3D blobs, isometric cliches.
6. Fabricated logo walls or testimonials; fake browser/phone chrome.
7. Gradient or low-contrast text over photos without a scrim.
8. Lazy-loaded LCP image; images without width/height.

## Ranked DOs

Seven rules recur across independent skills: ban purple/indigo gradients; do not default to Inter/Roboto/system fonts in expressive contexts; set a direction and token plan before coding; put every color and font in tokens/CSS variables; design all interaction states; honor reduced motion and visible focus; critique your own output from screenshots. [C]

Legend: Freq = number of the ~21 sampled sources that state the rule explicitly (approximate; derivative skills counted once per author). Validity: E = evidence-based (WCAG 2.2, platform HIG, measurable performance), C = industry convention, T = taste or preference. [C]

| # | Do | Freq / category / validity | Emphasis and notes | Ev |
|---|---|---|---|---|
| 1 | Use named design tokens / CSS variables for every color, font and spacing value; derive all decisions from them | ~10 / Design system / C-E | Hallmark: "Locked tokens — no mid-render improvisation"; Figma: "Avoid hardcoded values, use design tokens"; v0: "MUST USE the builtin Tailwind CSS variable based colors"; blog: "Use CSS variables for consistency". Prevents drift and enables theming | C |
| 2 | Establish context first: subject, audience, the page's single job, platform, constraints | ~8 / Process / E (core UX practice) | frontend-design: "name one concrete subject, its audience, and the page's single job, and state your choice"; Impeccable `init` writes PRODUCT.md; ui-ux-pro-max: never assume a stack. See [S0](../wizard/stages-brief.md#s0-intake-and-context-scan) | E |
| 3 | Commit to an explicit aesthetic direction and write a compact plan before code | ~8 / Process / C | frontend-design: "4-6 named hex values", "2+ roles", ASCII wireframes, one "Signature"; canvas-design philosophy .md; taste/Hallmark theme pick. Strongest anti-convergence lever found | C |
| 4 | Self-critique the rendered output visually (screenshots, Playwright, multiple viewports) and revise | ~8 / Verification / E | frontend-design: "taking screenshots… a picture is worth 1000 tokens"; Hallmark: run `sloplint.mjs --render`; pptx QA render; Figma: "Validate against Figma for 1:1 look". The Anthropic harness found an external evaluator works better than self-grading: [Separate evaluator](rules-critique.md#separate-evaluator) | E |
| 5 | Design every state: default, hover, focus-visible, active, disabled, loading, empty, error (and success) | ~7 / States / E (NN/g, WCAG) | Hallmark: "Every interactive component MUST ship code for all 8 states"; taste v1: "You MUST implement full interaction cycles"; Vercel: "All states designed. Empty, sparse, dense, & error". See [S16](../wizard/stages-system.md#s16-components-and-states) | E |
| 6 | Keep a visible keyboard focus indicator; full keyboard operability | ~6 / Accessibility / E (WCAG 2.4.7, 2.4.11) | Vercel: "Every focusable element shows a visible, unobscured focus ring… Prefer :focus-visible"; ui-ux-pro-max anti-pattern: "Removing focus rings". Hard floor: [Accessibility floor](rules-hard-floor.md#accessibility-floor) | E |
| 7 | Honor `prefers-reduced-motion` | ~6 / Motion, A11y / E (WCAG 2.3.3) | frontend-design: "reduced motion respected"; Vercel: "Honor prefers-reduced-motion"; ui-ux-pro-max anti-pattern "No reduced-motion". Hard floor: [Motion and transparency floor](rules-hard-floor.md#motion-and-transparency-floor) | E |
| 8 | Meet text contrast 4.5:1 (3:1 large text and UI glyphs); never rely on color alone | ~6 / Color, A11y / E (WCAG 1.4.3, 1.4.1, 1.4.11) | ui-ux-pro-max: "Contrast 4.5:1"; Vercel: "Redundant status cues. Don't rely on color alone"; pptx: "Don't use low-contrast elements"; Impeccable: no "gray text on colored backgrounds". Hard floor: [Accessibility floor](rules-hard-floor.md#accessibility-floor) | E |
| 9 | Reuse the project's existing design system, components, fonts and stack before inventing | ~6 / Process, System / C | Figma: "IMPORTANT: Always use components from /path_to_your_design_system"; baseline-ui: "MUST use the project's existing component primitives first"; taste: check `package.json`; Hallmark pre-flight scan. Prevents dependency sprawl and brand drift. See [S0](../wizard/stages-brief.md#s0-intake-and-context-scan) | C |
| 10 | Responsive to mobile; verify at several widths; no horizontal scroll | ~6 / Layout / E | Hallmark: "verified at 320 / 375 / 414 / 768 px"; v0: "MUST generate responsive designs"; Vercel: "Verify on mobile, laptop, & ultra-wide". Hard floor: [Platform floor](rules-hard-floor.md#platform-floor) | E |
| 11 | Animate only compositor properties (transform, opacity); list properties explicitly | ~5 / Motion, Perf / E (rendering performance) | Vercel: "Never `transition: all`"; baseline-ui: "MUST animate only compositor props"; taste: "Never animate top, left, width, or height". Hard floor: [Performance floor](rules-hard-floor.md#performance-floor) | E |
| 12 | Keep UI feedback motion short (about 100-300 ms); ease-out for entrances | ~5 / Motion / C-E | Emil: "UI animations should stay under 300ms"; Rauno/baseline-ui: 200 ms or less; ui-ux-pro-max: "Duration 150-300ms"; Emil: "Never use ease-in for UI animations". Matches the perceived-latency evidence. See [motion.md](motion.md#duration) | C |
| 13 | Scale motion to frequency: no animation for 100+/day or keyboard-initiated actions | ~4 / Motion / C | Emil: "100+ times/day… No animation. Ever."; Rauno: "frequent and low in novelty should avoid extraneous animations"; baseline-ui: never add unrequested animation. See [motion.md](motion.md#motion-budgets) | C |
| 14 | Spend boldness in one place: one signature element, one dominant color with a sharp accent | ~5 / Color, Composition / C | frontend-design: "Spend your boldness in one place"; blog: "Dominant colors with sharp accents outperform timid, evenly-distributed palettes"; taste: "Max 1 Accent Color"; baseline-ui: one accent per view; pptx: one color at 60-70% weight. Consistent with 60-30-10 practice. See [S10](../wizard/stages-visual.md#s10-color) | C |
| 15 | Choose type deliberately: distinct display + body (+ utility) roles, clear scale, intentional weight contrast | ~6 / Typography / C-T | frontend-design: "Typography carries the personality of the page"; Anthropic `<use_interesting_fonts>`: "Use extremes: 100/200 weight vs 800/900, not 400 vs 600. Size jumps of 3x+, not 1.5x."; Refactoring UI: hierarchy via weight/color. Roles and scale are convention; "3x+ jumps" and "extremes" are taste (fine for display, harmful for dense UI). See [S11](../wizard/stages-visual.md#s11-typography) | T |
| 16 | Write plain, specific, user-side copy; verbs on buttons; consistent action names | ~4 / UX writing / E-C (NN/g microcopy guidance) | frontend-design: "'Save changes,' not 'Submit'"; "Errors don't apologize"; Vercel: ellipsis for follow-ups ("Rename…"), loading labels. See [ux-writing.md](ux-writing.md#buttons-and-links) | E |
| 17 | Use real content; if data is missing, use labelled placeholders, never invented metrics or testimonials | ~3 / Content / E (trust, ethics) | Hallmark: "Honest copy — no fabricated content… '+47 % conversion'… are slop the moment they're invented"; frontend-design: "Build with the brief's real content". Taste v1 contradicts this (see Fake data below). Hard floor: [Content honesty floor](rules-hard-floor.md#content-honesty-floor) | E |
| 18 | Use accessible primitives and semantic HTML before ARIA; label icon-only buttons | ~5 / A11y, Code / E | Vercel: "Semantics before ARIA"; baseline-ui: "MUST use accessible component primitives… (Base UI, React Aria, Radix)"; "MUST add an aria-label to icon-only buttons"; v0: "MUST write ACCESSIBLE HTML". Hard floor: [Accessibility floor](rules-hard-floor.md#accessibility-floor) | E |
| 19 | Adequate hit targets: at least 24px (WCAG 2.5.8), 44pt/48dp on touch | ~3 / A11y / E (WCAG 2.2, HIG, Material) | Vercel: "expand its hit target to ≥ 24px. On mobile, the minimum size is 44px"; ui-ux-pro-max: 44×44. Hard floor: [Interaction floor](rules-hard-floor.md#interaction-floor) | E |
| 20 | Follow native platform conventions and system components on iOS/Android | ~4 (platform skills) / Platform / E (Apple HIG, Material) | Apple skills: "Prefer native Liquid Glass APIs over custom blurs"; "Let the system do it"; gate on `#available(iOS 26, *)` with fallback. Hard floor: [Platform floor](rules-hard-floor.md#platform-floor) | E |
| 21 | Let the user's brief override the skill's defaults | ~4 / Meta / C | frontend-design: "the brief's own words always win"; taste: `--allow <rule>` for brand assets; Impeccable/Hallmark ignore lists (for example Inter as "Brand font"). Essential to avoid over-constraint. See [Precedence](../SKILL.md#precedence) | C |
| 22 | Use a constrained spacing scale (4/8-based) and grayscale-first hierarchy | ~3 / Spacing, Hierarchy / C (Refactoring UI, Material 4dp grid) | Refactoring UI skill: "Work in grayscale first"; ui-ux-pro-max: "Define clear vertical rhythm tiers (e.g., 16/24/32/48)". See [layout-and-spacing.md](layout-and-spacing.md#spacing-base-and-grids) | C |
| 23 | Keep body line length readable (about 45-80 characters) | ~3 / Typography / E (readability research) | frontend-design: "Default to line lengths of less than 80 characters"; taste: `max-w-[65ch]`; Impeccable detector checks line length. See [typography.md](typography.md#readability-metrics) | E |
| 24 | Use mobile-safe viewport units and safe areas | ~3 / Layout / E (iOS Safari behavior) | taste: "NEVER use h-screen… ALWAYS use min-h-[100dvh]"; baseline-ui: "NEVER use h-screen, use h-dvh"; Vercel: "Respect safe areas". Hard floor: [Platform floor](rules-hard-floor.md#platform-floor) | E |
| 25 | Restraint pass before shipping: remove one accessory; cut decoration not serving the brief | ~3 / Process / C | frontend-design: "Consider Chanel's advice… remove one accessory"; Impeccable `quieter`/`distill`; Hallmark "Restraint" axis. Part of the [Verification loop](rules-critique.md#verification-loop) | C |

### Icon and imagery DOs

Continuing the ranking: [C]
9. One icon set, tokenised size and stroke, `currentColor`, labels.
10. Real assets or honest placeholders; consistent ratios and grading.

## Contradictions and resolutions

One row per contradiction. The resolution is the rule to follow; the losing side is named so nobody follows it by accident.

| Topic | Side A | Side B | Resolution (wins) | Ev |
|---|---|---|---|---|
| Official skill: bold vs deliberate | 2025 frontend-design: "commit to a BOLD aesthetic direction", "Pick an extreme", "NEVER use generic AI-generated aesthetics" | Current anthropics/skills version (55 lines, 8.07 KB) moved from "be bold" to "be deliberate" | Deliberate. Choose from the brief; do not pick an extreme for its own sake | P |
| Inter / system fonts (C01) | Ban: Anthropic blog ("Never use: Inter… default system fonts"), taste v1, Tencent, Impeccable | Allow: Impeccable's own ignore list (`ignores add-value overused-font Inter --reason "Brand font"`), Apple skills (SF / Dynamic Type), Vercel (Geist), taste uses Geist/Satoshi | Allow system fonts and workhorse sans (SF, Roboto/Material, Inter, Geist) for product UI body and data. Spend distinctiveness on display type in expressive surfaces. Never ban system fonts on native: that contradicts Apple HIG and Material and hurts Dynamic Type and performance. Inter signals "default AI" mainly in marketing heroes. See [typography.md](typography.md#role-to-font-mapping) | C |
| Purple seed / purple gradients (C15) | M3 baseline seed #6750A4 | Purple gradients are the top slop tell | Always seed dynamic color from the brand; purple brands are legitimate; default purple gradients are banned | C |
| Bold maximalism vs restraint | 2025 frontend-design: "Pick an extreme", "UNFORGETTABLE"; Koomook: extreme weights; taste DESIGN_VARIANCE 8 | 2026 frontend-design: "Spend your boldness in one place"; baseline-ui: no unrequested gradients or animation; Impeccable has both `bolder` and `quieter` | Boldness is a per-surface dial set in the style stage ([S9](../wizard/stages-visual.md#s9-style-direction)). Marketing/portfolio: high variance, one signature. Product/admin: low variance, high craft | C |
| Motion everywhere vs minimal | Blog: "Use animations for effects and micro-interactions"; taste v1: "Perpetual Micro-Interactions… continuous, infinite micro-animations" at MOTION_INTENSITY > 5; staggered reveals | Emil: "No animation. Ever." for 100+/day; baseline-ui: "NEVER add animation unless… requested"; frontend-design 2026: extra animation reads as AI | Restraint for high-frequency actions, expressive motion for rare and first-run moments. Perpetual looping micro-animations are rejected: they violate WCAG 2.2.2 when longer than 5 s without a pause, and Vercel says to pause looping animations off-screen | E |
| Custom easing | Emil: "Critical: use custom easing curves. The built-in CSS easings are too weak" | baseline-ui: "NEVER introduce custom easing curves unless explicitly requested" | Both want consistency. Define 2-3 easing tokens (enter/exit/move) in the motion kit, then forbid ad-hoc curves. See [motion.md](motion.md#motion-tokens) | C |
| `transition: all` (C11) | taste v1 dial spec uses `transition: all 0.3s cubic-bezier(...)` | Vercel/Emil: never | Never; list properties (jank from animating layout properties) | E |
| Gradients in general (C16) | Blog: "Layer CSS gradients, use geometric patterns"; Koomook: layered gradients | baseline-ui: "NEVER use gradients unless explicitly requested"; minimalist-ui: no gradients | Gradients are not slop; default purple or multicolor gradients are. Brand-derived atmospheric gradients are allowed only in expressive directions, and only after a text-contrast check | C |
| Shadows | baseline-ui: "SHOULD use Tailwind CSS default shadow scale" | minimalist-ui: "DO NOT use Tailwind's default heavy drop shadows… opacity (< 0.05)"; Refactoring UI: depth via emulated light | Use a tokenized elevation scale with one consistent light source ([depth.md](depth.md#elevation-scale)). No near-invisible shadows on interactive surfaces: affordance beats minimalism | C |
| Icon library | v0: "ALWAYS uses icons from the 'lucide-react' package" | minimalist-ui bans Lucide/Feather/Heroicons; soft-skill bans "thick-stroked Lucide" | Taste-level. One real icon set, consistent stroke and size tokens matched to text weight (Vercel: "Balance contrast in lockups"). Never emoji. Never mix sets. See [iconography.md](iconography.md#mixing-sets) | T |
| shadcn/ui | v0 / web-artifacts-builder: use shadcn by default | taste: "NEVER in its generic default state. You MUST customize the radii, colors, and shadows" | Use shadcn/Radix/Base UI for behavior (keyboard, focus); re-theme the look through tokens. Unstyled shadcn is a recognizable default. See [catalog-component-foundations.md](catalog-component-foundations.md#modules) | C |
| Fake data realism (C12) | taste v1: use "organic, messy data (47.2%, +1 (312) 847-1928)" | Hallmark: never invent metrics; use "metric to confirm" placeholders; FTC fake-review rule | Hallmark for anything user-facing or shippable: realistic fabricated numbers survive into production. Organic sample data only in clearly labelled prototypes. Labelled sample data only; placeholders for proof ([hard floor](rules-hard-floor.md#content-honesty-floor)) | E |
| Glassmorphism | taste v1: "Liquid Glass Refraction" as a baseline effect | Impeccable: not as default; Apple skills: glass only on the navigation layer, native APIs | Platform rule wins. On Apple platforms use system Liquid Glass on controls and navigation, never on content. On the web it is a direction choice, not a default. See [depth.md](depth.md#materials-liquid-glass) | P |
| Italic accents (C19) | pptx: "Italic accent text for key stats or taglines" | Hallmark: no italic headers; issue #1959: italic accent words are a model fallback | Not a default. Allowed when the brand's type system calls for it | T |
| Dark vs light default | pptx: "commit to dark throughout for a premium feel"; blog: "Vary between light and dark themes" | Color research: the theme should follow context and user preference | Do not fix a default theme in the skill. Choose per brief in the option step; support both via semantic tokens where the product needs it. See [color.md](color.md#dark-themes) | C |
| Self-critique vs separate evaluator (C21) | Most skills: self-critique | Anthropic harness: agents "skew positive when grading their own work"; Hallmark uses a fresh-context reviewer | Use both: inline self-critique for cheap fixes, plus a separate critic pass (subagent or fresh context) with explicit criteria for important work. See [Separate evaluator](rules-critique.md#separate-evaluator) | P |
| Em dash limit (C51) | Lint threshold: more than 1 per 100 words | AI-tell table: about 1 per paragraph; the caveats class em-dash limits as taste | `scripts/copy_lint.py` warns when either limit is passed (more than 1 per 100 words, or more than 1 in a paragraph or string). Warning only, never a hard-floor failure. See [ux-writing.md](ux-writing.md#punctuation) | T |

### Rules in the corpus that are wrong or harmful as written

Do not copy these from other skills: [E]
- Banning all system fonts (breaks native platform conventions and Dynamic Type).
- Perpetual micro-animations (WCAG 2.2.2).
- "Organic" fabricated data (trust).
- Near-invisible shadows on interactive elements (affordance).
- `transition: all` in taste v1's own dial spec.
