<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-voices.md. Modules: voice.plain. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: voice.plain -->
### Plain and precise (`voice.plain`)
**Pick when:** the product is a tool people use to get work done (SaaS, finance, admin, analytics); the style is Swiss, corporate or minimal; users scan fast and read in a second language. **Avoid when:** the brand promise is delight or community, or the audience is children.
**Axis:** serious, matter-of-fact end. Humor 1, formality 3, respect 5, enthusiasm 1.
**Values:**

| Dimension | Value (1-5) |
|---|---|
| humor (1 serious → 5 funny) | 1 |
| formality (1 casual → 5 formal) | 3 |
| respect (1 irreverent → 5 respectful) | 5 |
| enthusiasm (1 matter-of-fact → 5 enthusiastic) | 1 |

```yaml
voice:
  id: voice.plain
  attributes: [plainspoken, precise, calm]
  tone_profile: {humor: 1, formality: 3, respect: 5, enthusiasm: 1}
  tone_overrides: {error: {humor: -2, enthusiasm: -1}, money: {humor: -2, formality: 1}, success: {enthusiasm: 1}}
  reading_level: {target_grade: 7, max_sentence_words: 20, ui_string_max_words: 12}
  person: second
  capitalization: sentence
  punctuation: {exclamation_max_per_screen: 0, em_dash: sparing, ellipsis_char: "…"}
  apology: none
  locale: {default: en-US, formats: intl}
```

| Item | Value |
|---|---|
| Words to avoid | delve, elevate, seamless, unlock, empower, leverage, robust, cutting-edge, game-changer, revolutionize; "Oops", "uh-oh", "Submit", "Click here", "Invalid", "Are you sure?" |
| Preferred terms | Sign in / Sign out; Create (new object), Add (into a collection), Remove (stays elsewhere), Delete (permanent), Discard (unsaved changes) |
| Button | Create invoice |
| Error | Payment didn't go through. Your card was declined. Try another card. |
| Empty state | No projects yet. Projects keep files and people together. [Create project] |
| Success | Invoice sent to Dana Ruiz. Undo |

**Rules:**
- State the fact, then the next step. No filler openers, no cheerleading. [T]
- No apology in any error, user or system; give status and next step. [C]
- Numbers are exact (amounts, dates, counts); no urgency words. [C]
- Tone-map overrides apply to every row of the [tone map](ux-writing.md#tone-map-by-situation). [C]
**Preview:** a primary button, an inline field error, a first-use empty state card and a toast, using the four strings above; plus a payment error to show that nothing changes when stakes rise.
**Pairs with:** `type.saas`, `layout.productive`, `motion.a-productive` **Clashes with:** `motion.d-playful`
**Evidence:** [T] voice options (taste); [P] verb+noun buttons and error formula (Polaris, GOV.UK); [E] NN/g tone study on trust.
<!-- /module -->
