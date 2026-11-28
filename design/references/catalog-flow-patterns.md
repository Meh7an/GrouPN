<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-flow-patterns.md. Modules: flow.single-page-progressive. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: flow.single-page-progressive -->
### Single page, progressive (`flow.single-page-progressive`)
**Pick when:** a task whose inputs fit one surface, with optional or conditional parts: checkout on one page, settings, filters, creation forms. **Avoid when:** the task is long enough to overwhelm one page, or all fields are always needed in strict order.
**Axis:** balanced; one visible page, deeper detail on request.
**Values:**

| Item | Value | Ev |
|---|---|---|
| Primary mechanisms | Conditional fields ("Ship to a different address?"), "Show more" with `aria-expanded`, accordion for peer sections, "Advanced settings" as the second level | C |
| Disclosure levels | At most 2 | C |
| Form width | Single column; max width 480-640px; field gap 16-24; group gap 32-48 | C |
| Settings width | Single column 560-720px; label above control on mobile, label left (fixed 200-240px) on desktop | C |
| Settings search | Add once there are more than about 30 options | C |
| Saving | Auto-save toggles with "Saved" (`role="status"`); explicit Save for text validated together; do not mix the two in one section | C |

**Rules:**
- Label what is inside a collapsed section ("Advanced: proxy, timeouts"). [C]
- Safety-critical and frequently needed settings stay in L0/L1, not under Advanced. [C]
- Announce newly revealed fields; keep tab order logical. [C]
- Preserve entered values when sections collapse. [K]
**Preview:** the page with all optional sections collapsed, then one expanded, then the validation state.
**Pairs with:** `nav.single-page`, `nav.top-nav`, `disclosure.balanced` **Clashes with:** `flow.conversational`
**Evidence:** [C] NN/g progressive disclosure; [C] form and settings dimensions
<!-- /module -->
