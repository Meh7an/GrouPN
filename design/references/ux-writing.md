# UX writing

Formulas, length limits, capitalization, punctuation, legal points and checks for every string in a product UI. Loaded by the copy voice stage (S17) and by any stage or build step that writes interface text. Marketing pages: [marketing-copy.md](marketing-copy.md). Voice options: [catalog-voices.md](catalog-voices.md).

Evidence tags: `[E]` research, `[P]` platform guidance, standard or law, `[C]` convention, `[T]` taste, `[U]` unverified. Apple points tagged `[U]` were read through HIG mirrors (Apple's Writing page was updated 16 Dec 2025); re-check the official HIG before quoting them to a user.

## Contents
- [Voice and tone](#voice-and-tone)
- [Tone map by situation](#tone-map-by-situation)
- [Voice as tokens](#voice-as-tokens)
- [Buttons and links](#buttons-and-links)
- [Labels, placeholders and hints](#labels-placeholders-and-hints)
- [Error messages](#error-messages)
- [Success, empty and loading text](#success-empty-and-loading-text)
- [Confirmations and destructive actions](#confirmations-and-destructive-actions)
- [Tooltips and onboarding copy](#tooltips-and-onboarding-copy)
- [Notifications and permission requests](#notifications-and-permission-requests)
- [Settings copy](#settings-copy)
- [Capitalization by platform](#capitalization-by-platform)
- [Punctuation](#punctuation)
- [Numbers, dates, currency and units](#numbers-dates-currency-and-units)
- [Plain language and reading level](#plain-language-and-reading-level)
- [Writing for scanning](#writing-for-scanning)
- [Inclusive language](#inclusive-language)
- [Accessible copy](#accessible-copy)
- [Localization-ready writing](#localization-ready-writing)
- [Dark patterns in copy](#dark-patterns-in-copy)
- [Microcopy formula table](#microcopy-formula-table)
- [Copy QA checklist](#copy-qa-checklist)

## Voice and tone

- Voice is a fixed personality; tone is a dial that moves with the user's emotional state. [P]
  - Mailchimp: "You have the same voice all the time, but your tone changes," and tone "changes depending on the emotional state of the person you're addressing."
  - Microsoft adapts tone "from serious to empathetic to lighthearted—to fit the context and the customer's state of mind."
  - Apple: "Determine your app's voice… Match your tone to the context." [U]
- NN/g's four dimensions turn tone into settings Claude can reuse: funny↔serious, formal↔casual, respectful↔irreverent, enthusiastic↔matter-of-fact. [P]
- Humor falls as stakes rise. [P]
  - Mailchimp: "If you're unsure, keep a straight face." Apple: a hard-fall alert is "straightforward and direct", a Move streak is "light and congratulatory".
  - Money, security, health, errors and destructive actions get serious, plain and specific copy.
- Casual is not the same as funny. Most product UI is casual-to-neutral, serious, respectful and matter-of-fact; humor is a per-moment exception, never a default. [E]
- Default voice settings come from the chosen voice module ([catalog-voices.md](catalog-voices.md#how-to-use)); the [tone map](#tone-map-by-situation) overrides them by situation. [C]

### Evidence: NN/g tone study

- NN/g tone study (7 Aug 2016): 8 samples across 4 industries that differed only in tone. [E]
  - Found "measurable effects... on users' impressions of an organization's friendliness, trustworthiness, and desirability".
  - Funny, casual sample: 4.2 for friendliness but 3.7 for trust; serious sample: 3.9 and 4.0.
  - Trustworthiness affected desirability 2.2 times as much as friendliness did.
  - The funny, casual insurance sample read as friendlier but less formal; "a conversational but serious tone can be successful for a bank."

### How mature systems define voice

| System | Voice attributes (as published) | Useful pattern to copy | Ev |
|---|---|---|---|
| Mailchimp | "We are plainspoken." "We are genuine." "We are translators." "Our humor is dry." | Each attribute has a why plus a boundary ("weird but not inappropriate, smart but not snobbish"); "forced humor can be worse than none at all." | P |
| Microsoft | "Warm and relaxed," "Crisp and clear," "Ready to lend a hand" | Behavioral glosses: "We write for scanning first, reading second." "Occasionally, we're fun. (We know when to celebrate.)" | P |
| Apple HIG | Voice derived from audience and values (banking: "trust and stability"; game: "excitement and fun") | "Create a list of common terms, and reference that list"; read writing out loud. | U |
| Shopify Polaris | Lean, actionable, plain | "Weigh every word"; "Let visuals and icons do the talking wherever you can ('+' not '+ Add')"; "Approach content like Jenga." | P |
| NN/g | Four dimensions: funny↔serious, formal↔casual, respectful↔irreverent, enthusiastic↔matter-of-fact | Plot a tone profile and choose 3–5 tone words from NN/g's 37-word list. | P |

### Apple copy guidance

- WWDC25 "Make a big impact with small writing changes" boils the guidance down to "simplify"; it points to the Apple Style Guide (updated June 2026) for terms. [P]
- "Use possessive pronouns sparingly": "Favorites" rather than "Your Favorites". [U]
- "Avoid using *we* altogether": prefer "Unable to load content" to "We're having trouble loading this content." [U]

## Tone map by situation

Synthesis: the serious end is backed by Apple's fall-detection example and Mailchimp's "keep a straight face"; the light end is convention. These rows override the voice module's defaults, including a cheeky voice: a payment error carries no jokes. [C]

| Situation (user state) | Humor | Formality | Enthusiasm | Rules | Ev |
|---|---|---|---|---|---|
| Success, small (relieved) | Light allowed | Casual | Low–medium | Confirm outcome; no confetti for routine saves | C |
| Milestone (proud) | Light allowed | Casual | Medium–high | Specific: "35-day Move streak", not "Amazing!" | C |
| Onboarding (curious, uncertain) | Minimal | Casual | Medium | Benefit-first, one idea per screen, skippable | C |
| User error (frustrated) | None | Neutral | Low | Fix-first, no blame, no "Oops" | C |
| System error / outage (anxious) | None | Neutral | Low | Own it plainly, give status and next step | C |
| Money, payments, billing (careful) | None | Neutral–formal | Low | Exact amounts, dates, terms; no urgency | C |
| Security, privacy, permissions (wary) | None | Neutral | Low | Specific purpose, no pressure | C |
| Health, safety (vulnerable) | None | Neutral–formal | Low | Direct and calm (Apple: "it looks like you've taken a hard fall") | C |
| Destructive action (hesitant) | None | Neutral | Low | Name object, count, consequence, reversibility | C |
| Legal, terms (skeptical) | None | Formal-precise | None | Plain language, but no paraphrase that changes meaning | C |
| Empty state, first use (exploring) | Light allowed | Casual | Medium | Teach and offer one action | C |

## Voice as tokens

Encode voice as data, not adjectives. [C]

```yaml
voice:
  attributes: [plainspoken, warm, precise]      # 3, each with do/don't
  this_not_that:
    - {this: "Save changes", not: "Submit"}
    - {this: "Payment failed. Your card was declined.", not: "Oops! Something went wrong"}
  tone_profile: {humor: 1, formality: 2, respect: 5, enthusiasm: 2}  # absolute values, 1-5 NN/g scales
  tone_overrides: {error: {humor: -2, enthusiasm: -1}, money: {humor: -2}, success: {enthusiasm: 1}}  # signed deltas -2..+2, 0 = unchanged
  reading_level: {target_grade: 7, max_sentence_words: 20, ui_string_max_words: 12}
  person: second            # "you"; avoid "we" in errors (Apple)
  capitalization: sentence  # or "apple-platform"
  punctuation: {exclamation_max_per_screen: 1, em_dash: sparing, ellipsis_char: "…"}
  glossary:
    preferred: {"sign in": "not log in/login as verb"}
    banned: [delve, elevate, seamless, unlock, empower, leverage, robust, cutting-edge, game-changer, revolutionize]
    product_terms: {"workspace": "top-level container for projects and people"}
  locale: {default: en-US, formats: intl}
```

- One scale: `tone_profile` holds absolute values on NN/g's 1–5 scale; `tone_overrides` are signed deltas from -2 to +2 (0 = unchanged); the result clamps to 1–5. [C]
- Direction of each 1–5 value: humor 1 serious → 5 funny; formality 1 casual → 5 formal; respect 1 irreverent → 5 respectful; enthusiasm 1 matter-of-fact → 5 enthusiastic. [T]
- Any value written on a 0-based scale is re-expressed on 1–5 when the voice is built (0 becomes 1). [C]
- Fill `banned` and `product_terms` per project; the example lists are starting points. [C]
- Reading level: `target_grade: 7` is the default; the lint limit is grade 8 (see [plain language](#plain-language-and-reading-level)). [C]
- Record the serial-comma choice in the tokens (see [Punctuation](#punctuation)). [P]
- Verb semantics (Delete, Remove, Archive, Discard, Create, Add, Sign in) belong in the glossary: see [Buttons and links](#buttons-and-links). [C]

## Buttons and links

- Formula: {verb}+{noun}, describing the outcome. [P]
  - Polaris: "use the {verb}+{noun} format on buttons except in the case of common actions like Save, Close, Cancel, or OK"; "Never deceive merchants by mislabeling a button"; drop articles ("Add menu item", not "Add a menu item").
  - Apple: "it's almost always best to use a verb… just saying 'Send' often works better than 'Let's do it!'" [U]
- Length: 1–3 words, about 20 characters in English. [C]
  - Leave room for expansion: 40% for strings over 10 characters; 200–300% for strings up to 10 characters (see [Localization-ready writing](#localization-ready-writing)).
- The primary button names the outcome ("Publish post"). [C]
  - The secondary button names the alternative ("Save draft"), not a vague "Cancel" if something else happens.
  - In dialogs, never use bare "Yes/No/OK" when the verb is knowable.
- Add "…" when the command opens a follow-up that needs more input ("Rename…", "Export…"), following Apple/Microsoft desktop convention and the Vercel guidelines. Do not add it to commands that act immediately. [P]
- Multi-step flows (Apple): start with "Get Started", move with "Continue" or "Next" consistently, and finish with "Done." [U]
- Possessives: Apple says "use possessive pronouns sparingly" and don't switch perspective. [U]
  - "Account" or "Profile" beats both "My account" and "Your account."
  - If a possessive is needed, pick one form and keep it.
- First-person CTAs on marketing pages are a hypothesis to test: see [CTAs](marketing-copy.md#ctas). [U]

### Verb semantics (glossary rule)

| Verb | Meaning | Ev |
|---|---|---|
| Delete | Permanent, or after a trash period | C |
| Remove | Takes an item out of a container; the item still exists | C |
| Archive | Hidden, recoverable | C |
| Discard | Throws away unsaved changes | C |
| Create | Makes a new object | C |
| Add | Puts an existing or new item into a collection | C |
| New | A menu noun ("New file") only | C |
| Sign in / Sign out | Pick one pair and never mix it with "Log in" | C |

### Links

- Avoid "Click here" (Apple: use "Learn more about UX Writing"). [P]
- WCAG 2.4.4 requires link purpose to be clear from the link text or its context. [P]
- Bare "Learn more" repeated across cards fails screen-reader link lists: write "Learn more about pricing", or give it an accessible name that starts with the visible text (WCAG 2.5.3 Label in Name). [P]
- More: [Accessible copy](#accessible-copy) and [accessibility](accessibility.md#content-and-copy-accessibility).

### Bad and good

| Bad | Good | Why | Ev |
|---|---|---|---|
| Submit | Create invoice | Names outcome | P |
| New order | Create order | Polaris verb-first | P |
| Let's do it! | Send | Apple: clarity over cute | P |
| Yes / No | Delete 3 files / Keep files | Verb names consequence | P |
| Click here | Read the refund policy | WCAG 2.4.4 | P |
| Try Apple Pay | Activate Apple Pay | Polaris: predictable | P |

## Labels, placeholders and hints

- Labels are short noun phrases in sentence case with no colon (Material advises against colons after labels). Keep the label visible above the field. [P]
- Mark optional fields "(optional)" rather than starring required ones. [C]
- Section headings describe the group ("Shipping address"); field labels describe the datum ("Postcode"). [C]
- Use a placeholder only for an example value ("name@example.com", which Apple endorses), never for instructions or the label. Put essential hints outside the field. [E]
- Use helper (hint) text when the format or the reason is not obvious. [C]
  - Put it between the label and the input so it is read before typing, and associate it with `aria-describedby`. More: [forms](accessibility.md#forms-and-authentication).
- GOV.UK hint format: "For example, 27 3 2007." It shows the order and that leading zeros aren't needed. [P]
- Phrase hints positively: Apple prefers "Use only letters for your name" to "Don't use numbers or symbols." [U]

### Why placeholders fail (NN/g, Sherwin 2014, reviewed 2018)

Seven failure modes: [E]
1. Disappearing text "strains users' short-term memory."
2. Users "cannot check their work before submitting."
3. People can't fix errors.
4. Placeholders irritate keyboard users.
5. Filled fields are "less noticeable."
6. Placeholders get mistaken for autofill.
7. Users sometimes have to delete them by hand.

Accessibility problems on top: low contrast; extra burden for cognitive and motor impairments; "not all screen readers read placeholder text aloud." [E]

## Error messages

- NN/g 2023 error-message guidelines (Neusesser and Sunwall, 14 May 2023; 12 guidelines plus a scoring rubric): [E]
  - Put the message next to the source.
  - Use indicators beyond color.
  - Keep a non-blaming tone.
  - Preserve input.
  - Avoid premature validation ("hostile patterns").
  - Field-level rules: [forms and validation](patterns-forms-auth.md#forms-and-validation).
- Formula: [What's wrong, in the user's terms] + [how to fix it]. Add why only if it helps the fix. [C]
- Apology rule (reconciles "don't apologize" with empathy): [C]
  - User errors get no apology, because the fix is the kindness.
  - System failures may take one brief "Sorry" if the voice uses it ([catalog-voices.md](catalog-voices.md#modules) says which do). Never "Oops": Apple calls "oops!" and "uh-oh" "typically unnecessary" and potentially "insincere". [U]
  - Apple's guidance to avoid "we" produces "Unable to load content. Check your connection and try again." [U]
- No exclamation marks in errors (see [Punctuation](#punctuation)). [C]

### Templates by type (GOV.UK date input)

| Type | Template | Example | Ev |
|---|---|---|---|
| Missing | "Enter [whatever it is]" | Enter your date of birth. | P |
| Wrong range | "[Whatever it is] must be in the past" | Date of birth must be in the past. | P |
| Partial | "[Whatever it is] must include a [missing part]" | Date of birth must include a month. | P |

GOV.UK patterns are tested in government services. [P]

### Inline and summary

- The same wording appears inline and in the error summary. [P]
- GOV.UK adds a visually hidden "Error:" prefix so screen readers announce "Error: The date your passport was issued must be in the past." [P]

### Security exception

- Sign-in errors should not reveal which credential was wrong ("Email or password is incorrect"). [P]
- GOV.UK says to give suggestions "unless the suggestion would compromise security." [P]
- See [sign-in and sign-up](patterns-forms-auth.md#sign-in-and-sign-up).

### Avoid

- Codes without explanation ("Error 0x80070057"). [C]
- "Invalid name" (Apple calls this robotic). [U]
- Blame ("You entered…"). [C]
- Validation while the user is still typing. [C]

### Bad and good

| Bad | Good | Ev |
|---|---|---|
| Oops! Something went wrong. | Payment didn't go through. Your card was declined. Try another card. | C |
| Invalid date | Date of birth must be in the past | C |
| That password is too short | Choose a password with at least 8 characters | C |
| Error 500 | Couldn't save changes. Try again in a few minutes. Your draft is kept. | C |

## Success, empty and loading text

### Success

- Formula: [object] + [past-tense verb] + optional [next step or Undo]: "Invoice sent to Dana Ruiz. Undo." Under 10 words. [C]
- Use a toast for reversible, low-stakes results; use a page or banner when users must act on the result. See [toasts](components-feedback.md#toasts-and-snackbars). [C]
- Don't over-celebrate routine actions. Microsoft's "We know when to celebrate" implies celebrating rarely. [P]

### Empty states

- Apple: "Provide clear next steps on any blank screens… don't show crucial information that could then disappear." [U]
- Layout and states: [empty, error and loading states](patterns-shell.md#empty-error-and-loading-states).

| Type | Formula | Example | Ev |
|---|---|---|---|
| First use | What goes here + why it's useful + 1 action | "No projects yet. Projects keep files and people together. Create project" | C |
| User-cleared | Neutral confirmation + optional next | "Inbox clear." | C |
| No results | What was searched + recovery | "No results for 'invioce'. Check spelling or search all workspaces." | C |
| No permission | Why + who can help | "You don't have access to Billing. Ask a workspace admin." | C |
| Error | What failed + retry | "Couldn't load reports. Retry" | C |

### Loading

- Loading text: present-progressive verb + object + ellipsis character: "Saving…", "Uploading 3 of 10 files…". [C]
- Give determinate progress when you know it. For waits over 10 seconds, add a percent-done indicator with a time estimate ("About 2 minutes left"). [E]
  - Jakob Nielsen (NN/g, "Response Times: The 3 Important Limits") calls 10 seconds "about the limit for keeping the user's attention."
  - Components: [progress and loaders](components-feedback.md#progress-and-loaders).
- No jokey rotating loading messages in money, health or security contexts. [C]
- For AI features, name the actual step ("Searching 14 documents…", "Drafting summary…"), not "Thinking…": see [streaming and thinking states](patterns-ai.md#streaming-and-thinking-states). [C]

## Confirmations and destructive actions

- Title: a question naming the verb, object and count ("Delete 12 invoices?"). [C]
- Body: consequence plus reversibility. [P]
  - Material's model: "Move to trash?" with "Big birthday bash will be deleted after 30 days."
  - Material warns against "Are you sure…?" and against misrepresenting consequences "to influence a user's decision."
  - Dialog component: [dialogs](components-feedback.md#dialogs).
- Buttons repeat the verb ("Delete 12 invoices"). The cancel button preserves ("Cancel" or "Keep invoices"). [C]
- Prefer Undo over confirmation for reversible actions ([pattern catalog](progressive-disclosure.md#pattern-catalog)). [C]
- Use type-to-confirm only for irreversible, high-blast-radius actions ("Type the workspace name to delete it"). [C]

## Tooltips and onboarding copy

- Tooltips: short supplementary info, under about 80 characters. Never essential (unreachable on touch, easy to miss). They never repeat the label. [C] Component: [tooltips](components-feedback.md#tooltips).
- Icon-only buttons need an accessible name regardless of the tooltip. [C] See [icon buttons](components-inputs.md#icon-buttons).
- Onboarding: benefit-first, one idea per screen, always skippable, and progressive. [C]
  - Progressive means tips in context, empty states that teach, and a 3–5 item checklist ([onboarding and lifecycle](progressive-disclosure.md#onboarding-and-lifecycle)).
- Apple's Q&A and its TipKit guidance stress concision in onboarding. [P]
- Welcome-screen formula: [What you can do] + [how fast or easy, only if true] + [single CTA]. [C]
  - Example: "Track every invoice in one place. Import from Stripe in 2 minutes. Connect Stripe."
  - Layout: [onboarding](patterns-shell.md#onboarding).

## Notifications and permission requests

### Notifications

- Formula: [Who/what] + [what changed] + [why it matters or the action]. [C]
  - Example: "Dana approved your expense report. $412 will be paid on Mar 14."
- Front-load the first few words, because lock-screen truncation varies by device and setting. Convention: test on device. [C]
- Apple's notification checklist: ask whether the message is important, timely and new. [P]
- Email subject lines: sentence case (Polaris) and specific ("Your March invoice is ready: $1,240"). [P]
- No clickbait ("You won't believe…"), guilt ("Your team misses you"), or fake urgency. [C]
- Delivery patterns: [notifications](patterns-shell.md#notifications).

### Permission requests

- Timing: ask for permission "when people actually use an app feature that requires access." [U]
- iOS purpose string: one "brief, complete sentence that's straightforward, specific," in "sentence case, avoid passive voice, and include a period at the end," naming the feature or outcome. [U]
  - App Review guideline 5.1.1(ii): "Name the specific feature or outcome the data makes possible." [P]
  - Good: "The app records during the night to detect snoring sounds." / "Your location is used to determine the recommended route to your destination and provide turn-by-turn directions."
  - Bad: "Microphone access is needed for a better experience." (vague, passive) / "Turn on microphone access." (no justification)
- Pre-permission (priming) screen on iOS: benefit plus one button titled "Continue" or "Next", never a fake "Allow." [C]
- Android and web rationale dialogs use the same priming pattern: [C]
  - Explain the benefit.
  - Say what still works without access.
  - Accept denial gracefully, with a path back in Settings.

## Settings copy

- Label + description pattern (Apple): "Describe what it does when turned on, and people can infer the opposite" (the Handwashing Timer example). [U]
- Toggle labels name the feature, never a negation ("Show previews", not "Don't show previews"), so there are no double negatives. [C]
- State consequences when they aren't obvious ("Turning this off stops backups on all devices"). [C]
- Link directly to the setting instead of describing a path (Apple). [U]
- Settings group headings are nouns. [C]
- Layout: [settings](patterns-shell.md#settings).

## Capitalization by platform

- Sentence case is the default nearly everywhere except Apple system chrome. [P]
  - Material 3: "All text, including titles, headings, labels, menu items, navigation components, app bars, and buttons should use sentence-style capitalization."
  - Polaris uses sentence case for headings, subheadings, buttons, card titles and email subject lines.
  - Microsoft and GOV.UK also specify sentence case.
  - Apple keeps title case for its own buttons and menus, but now lets apps choose per element type.
- Apple HIG Writing: "choose a style for each UI element type and use it consistently." "Title case is generally considered formal, while sentence case is more casual." Certain components, such as button labels, "have specific guidelines." [U]
- Skill rule: sentence case by default. Set `capitalization: apple-platform` (voice token; project platform `apple`) to switch buttons and menu items to title case using Apple Style Guide rules. Product names keep their own casing. [C]
- Never use ALL CAPS in source strings. If a style wants caps, use CSS `text-transform` with tracking, so screen readers and translators get normal text. Mind Turkish dotted-İ casing: [Turkish and locale casing](i18n-and-rtl.md#turkish-and-locale-casing). [C]

| System | UI default | Notes | Ev |
|---|---|---|---|
| Material 3 | Sentence case everywhere, including buttons | "Don't use title case capitalization." M2's all-caps buttons are gone | P |
| Microsoft Writing Style Guide | Sentence case | Default for headings, titles, buttons, checkboxes; no all-caps for emphasis | P |
| Shopify Polaris | Sentence case | Headings, buttons, card titles, email subject lines | P |
| GOV.UK | Sentence case | Headings and UI | P |
| Apple HIG | Per element type, consistent; system buttons and menus are title case | Dec 2025 Writing page. On Apple platforms, match system controls | U |
| Atlassian, IBM Carbon | Sentence case (reported; not re-verified) | From secondary summaries | U |

## Punctuation

- No periods on labels, buttons, menu items or single-sentence fragments. Use periods in full sentences and multi-sentence text (Polaris: "Skip the punctuation (exceptions: questions or text with 2+ sentences)"). Apple purpose strings take a period. [P]
- Exclamation marks: at most one per screen, never in errors. `python3 scripts/copy_lint.py` counts per screen when strings are grouped by screen, otherwise per string. [C]
- Use the "…" character, not three dots. [C]
- Use en dashes for ranges in compact UI ("10–20"). GOV.UK writes "to" in prose ranges ("10am to 11am", "500 to 900"). [P]
- Em dashes: sparing, not banned. [T]
  - Wikipedia treats them as a historical AI tell and some skills ban them; commas, colons or parentheses usually work.
  - `python3 scripts/copy_lint.py` warns when either limit is passed: more than 1 per 100 words, or more than 1 in a paragraph or string. Warning only, never a hard-floor failure.
- Ampersands only in space-starved labels or brand names. [C]
- Serial comma: follow the chosen guide (Microsoft and Google developer docs use it; GOV.UK generally does not). Pick one per project and record it in the [voice tokens](#voice-as-tokens). [P]

## Numbers, dates, currency and units

- Never write 03/04/2026. Use "3 March 2026" or "Mar 3, 2026." Use ISO 8601 for data and machine contexts. [C]
- GOV.UK style: "4 June 2017" (no comma), "5pm" not "17:00," "midday" and "midnight" not "12pm" and "12am," "6 hours 30 minutes," and "to" in ranges. [P]
  - For a GOV-style project, set `hour12` explicitly, because `en-GB` defaults to 24-hour output.
- Relative time ("2 minutes ago") works for recent activity. [C]
  - Show absolute date and time on hover, or for anything older than about a week, and for legal, financial or audit events.
  - Show the time zone whenever users span zones or deadlines matter.
- Put a non-breaking space between number and unit. [C]
- Show currency codes (USD, CAD) when symbols are ambiguous ($). [C]
- Format with `Intl`, never hand-built strings, for numbers, dates, times, currency and units. Output depends on the CLDR version in the runtime, so test in the target runtime. Code and typical outputs: [formatting with Intl](i18n-and-rtl.md#formatting-with-intl). [P]
- Chart axes and labels: [number formatting in charts](data-viz.md#number-formatting-in-charts).

## Plain language and reading level

- ISO 24495-1:2023 defines plain language as communication where "wording, structure and design are so clear that intended readers can easily find what they need, understand what they find, and use that information." Other standards: the US Federal Plain Language Guidelines and GOV.UK's plain-English approach. [P]
- WCAG 3.1.5 Reading Level (AAA) asks for supplemental content when text needs more than lower-secondary reading ability. See [accessibility](accessibility.md#content-and-copy-accessibility). [P]
- Targets: [C]
  - Aim for grade 7; `python3 scripts/copy_lint.py` fails only above grade 8.
  - At most 20 words per sentence.
  - Active voice (Mailchimp, Microsoft).
  - Front-load the key word.
  - Use common words over jargon.
  - Avoid idioms (they hurt translation too).
- Flesch-Kincaid and Hemingway count syllables and sentence length. They can't detect jargon that happens to be short, or whether the text is true. Use them as a lint signal, not a goal. [C]
- Unbounce benchmark (41,000 landing pages, 57 million conversions, July 2023–July 2024): grade 5–7 copy converted at 11.1% vs 5.3% for professional-level copy. [E]
  - Figures vary by segment (one industry page cites 12.9% at grades 5–7). Treat as directional, not causal: observational, from Unbounce's own customer pages.

## Writing for scanning

- Microsoft: "We write for scanning first, reading second." [P]
  - Use descriptive headings rather than clever ones.
  - Put the information-carrying words first in headings and links (NN/g's first-two-words guidance).
  - One idea per paragraph; bullets for parallel items; inverted pyramid.
  - Apple: "put the most important information first."
- Layout side (F-pattern, layer-cake, key numbers): [reading patterns](layout-and-spacing.md#reading-patterns). [E]

## Inclusive language

Drawn from the bias-free and inclusive-language guidance in the Microsoft, Google developer documentation, Apple and Polaris style guides. Check each guide's current list for exact wording. [P]

| Avoid | Use | Ev |
|---|---|---|
| master / slave | primary / replica (or main / secondary) | P |
| whitelist / blacklist | allowlist / blocklist | P |
| crazy, insane | surprising, unexpected | P |
| cripple(d) | slow down, impair, degrade | P |
| blind spot | gap, oversight | P |
| kill, abort (UI) | stop, end, cancel, close | P |
| guys | everyone, folks, team | P |
| he/she (generic) | they; or rewrite with "you" | P |

## Accessible copy

- WCAG success criteria that shape copy: [P]
  - 2.4.4 link purpose.
  - 2.4.6 descriptive headings and labels.
  - 3.3.2 labels or instructions for input.
  - 1.3.3 no sensory characteristics such as "the green button on the right".
  - 2.5.3 the accessible name contains the visible label.
- Alt text describes function and meaning in context. Decorative images get empty alt. [C] See [icons, images and media](accessibility.md#icons-images-and-media).
- Emoji are read aloud by name ("sparkles"), so never put meaning only in emoji or lead bullets with them. [C]
- Full requirements: [content and copy accessibility](accessibility.md#content-and-copy-accessibility).

## Localization-ready writing

- Never concatenate sentence fragments ("You have " + n + " new " + noun). Use ICU MessageFormat with `plural`, `select` (gender and variants) and named placeholders. [C]
  - Plural example: `{count, plural, one {# file} other {# files}}`.
- Add a translator comment for every variable ("{name} = workspace name, may be long"). [C]
- Avoid idioms, puns, sports and holiday references, and text baked into images. [P]
  - Keep one term per concept (Mailchimp: "Avoid using synonyms for the same word," "Avoid double negatives," "Use contractions with caution").
- Expansion budget: 40% for strings over 10 characters; 200–300% for strings up to 10 characters. [C] See [text expansion](i18n-and-rtl.md#text-expansion).
- More: [writing for localization](i18n-and-rtl.md#writing-for-localization).

## Dark patterns in copy

Legal status (as of Oct 2026; not legal advice): [P]
- FTC click-to-cancel rule: vacated by the Eighth Circuit on 8 July 2025 (*Custom Communications v. FTC*). The FTC restored the older Negative Option Rule on 12 February 2026 and opened an ANPRM in March 2026, so rulemaking is at the proposal stage. ROSCA and Section 5 enforcement continue. New York City's municipal click-to-cancel rule takes effect 1 October 2026.
- California's CPRA treats consent obtained through dark patterns as invalid.
- EU: DSA Art. 25 prohibits deceptive interface design on online platforms. The UCPD and GDPR fairness (EDPB Guidelines 03/2022 v2.0, adopted 14 February 2023) apply more broadly.
- EU Digital Fairness Act: a proposal expected in mid-November 2026 (European Parliament research briefing of 5 October 2026, known via secondary reports). Treat it as forthcoming, with no adopted text. [U]
- Reviews and testimonials law: [honest social proof](marketing-copy.md#honest-social-proof-and-placeholders).

| Pattern (Deceptive.design / EDPB) | Dark copy | Honest alternative | Ev |
|---|---|---|---|
| Confirmshaming | "No thanks, I hate saving money" | "No thanks" | P |
| Trick question / double negative | "Uncheck to not receive offers" | "Send me product offers by email" (unchecked) | P |
| Fake urgency | "Only 2 left! Offer ends in 09:59" (looping timer) | Real stock or deadline: "Sale ends 31 October, 11:59pm GMT" | P |
| Fake social proof | "Trusted by 50,000+ teams" (invented) | Sourced figure with date, or a labelled placeholder | P |
| Hidden costs / drip pricing | "$9" then fees at checkout | "$9 + $2.50 service fee = $11.50 total" up front | P |
| Sneak into basket | Pre-added "Protection plan" | Opt-in: "Add 2-year protection ($19)?" | P |
| Roach motel | "Call to cancel" | "Cancel subscription" in Settings, same number of steps as sign-up | P |
| Misleading defaults (EDPB "deceptive snugness") | Most data-invasive option on by default | Privacy-protective default, neutral wording | P |
| Nagging | "Turn on notifications?" every session | Ask once in context; "Not now" stays respected | P |
| Emotional steering (EDPB) | "Your friends will miss you" on account deletion | "Deleting removes your posts and messages. This can't be undone." | P |

## Microcopy formula table

The major systems agree on the formulas below. Mechanics come from GOV.UK, Microsoft, Material and Polaris; formatting comes from `Intl`/CLDR rather than hand-written strings. [P]
- Buttons are {verb}+{noun} (Polaris: "Create order", not "New order").
- Errors name the field and the fix (GOV.UK: "Enter your date of birth", "Date of birth must be in the past").
- Confirmations state the consequence and reversibility (Material: "Move to trash?" … "will be deleted after 30 days").
- Settings describe the "on" state (Apple).
- Placeholders show an example format and are never the label (NN/g).

Lengths and notification truncation are convention; test notifications on device. [C]

| Type | Formula | Length | Good | Bad | Ev |
|---|---|---|---|---|---|
| Button | Verb + noun | 1–3 words | Create invoice | Submit | C |
| Link | Destination or purpose | 2–6 words | Read refund policy | Click here | C |
| Label | Noun phrase | 1–3 words | Billing email | Enter your billing email: | C |
| Placeholder | Example value | ≤ field | name@example.com | Enter email | C |
| Hint | Format or why | 1 sentence | For example, 27 3 2007 | Must be valid | C |
| Error | Problem + fix | ≤ 2 sentences | Date of birth must be in the past | Invalid date | C |
| Success | Object + verb (+ Undo) | ≤ 10 words | Invoice sent. Undo | Success!!! | C |
| Empty | What goes here + value + action | ≤ 2 lines + CTA | No projects yet… Create project | Nothing here | C |
| Confirm title | Verb object count? | ≤ 6 words | Delete 12 invoices? | Are you sure? | C |
| Loading | Verb-ing + object + progress | ≤ 6 words | Uploading 3 of 10… | Hang tight! (with a rocket emoji) | C |
| Tooltip | Supplementary fact | ≤ 80 chars | Shortcut: ⌘K | Settings (on Settings icon) | C |
| Notification | Who/what + change + action | Front-load first 40 chars | Dana approved your $412 expense | Something happened! | C |
| Purpose string | Active sentence naming feature | 1 sentence + period | The app records during the night to detect snoring sounds. | Microphone access is needed for a better experience. | U |
| Setting | Name + "when on" description | Label ≤ 4 words | Handwashing timer: Apple Watch can detect… | Don't disable timer | U |

## Copy QA checklist

Run before handoff and after any copy change. `python3 scripts/copy_lint.py` automates the reading-grade, exclamation and em-dash checks; the rest is manual. Critique usage: [copy QA](rules-critique.md#copy-qa). [C]

- [ ] Every action label is a verb + object, and the same action uses the same verb everywhere.
- [ ] Errors name the field and the fix and match the summary.
- [ ] Destructive actions name count, consequence and reversibility.
- [ ] Capitalization is consistent with the platform setting.
- [ ] Numbers and dates go through `Intl`, with no ambiguous dates.
- [ ] Link text makes sense out of context, accessible names include visible labels, and there are no sensory-only instructions.
- [ ] Strings are externalized, plurals use ICU, there's 40% expansion room, and there are no idioms.
- [ ] No confirmshaming, fake urgency, hidden fees, pre-checked upsells or hard cancellation.
- [ ] Every metric, testimonial, logo and rating has a source and date, or is a placeholder.
- [ ] AI-tell scan done ([copy tells](rules-anti-slop.md#copy-tells)); specifics added where it flagged.

### Evidence vs convention vs taste

- Evidence-based: NN/g placeholder and error research, NN/g tone study, Unbounce reading-level correlation (observational, from Unbounce's own customer pages), Kobak et al. vocabulary data, GOV.UK patterns tested in government services. [E]
- Convention or platform rule: capitalization, ellipsis, punctuation, section order, notification lengths. [C]
- Taste: banned-word lists, em-dash limits, voice options. [T]
- How to read the AI-tell list: [rules-anti-slop.md](rules-anti-slop.md#how-to-use-this-list).
