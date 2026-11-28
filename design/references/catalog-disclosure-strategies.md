<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-disclosure-strategies.md. Modules: disclosure.balanced. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: disclosure.balanced -->
### Balanced (`disclosure.balanced`)
**Pick when:** web SaaS, dashboards, productivity tools and commerce with mixed novice and regular users. **Avoid when:** the audience is purely first-time (use minimal) or purely daily experts (use power-forward).
**Axis:** mid-sized L0 and a visible L1 via inspectors and contextual tools; expert layer present and taught.
**Values:**

| Layer | Content | Mechanism | Ev |
|---|---|---|---|
| L0 Core | Primary job and its common variants | Always visible | C |
| L1 Secondary | Sub-group and medium-frequency features | Inspector panels, "More options", overflow, accordions, contextual toolbars | C |
| L2 Advanced | Specialist, configurable | "Advanced settings" section, settings pages, modal or sheet | C |
| L∥ Accelerators | Shortcuts shown in menus and tooltips, Cmd/Ctrl+K palette, slash commands in editors | Duplicates visible paths | C |
| L∞ Extensibility | Integrations, API, plugins | Separate area (for example a Developers section) | C |
| Disclosure levels | 2 maximum | | C |

**Rules:**
- Teach the expert layer from the novice path: menus display shortcuts, the palette shows shortcuts in results, and suggestions beat locks ("You've done this 5 times. Try the shortcut ⌘D"). [C]
- Use selection-driven disclosure (inspector, contextual toolbar) in place of predictive hiding. [C]
- Offer user customization (pin, density, saved views) before any automatic adaptation; adapt emphasis only, slowly and reversibly. [C]
- Simple/Advanced toggle only for a very wide user range; persist the choice. [C]
- Hover reveals have focus-visible equivalents (WCAG 1.4.13); on touch use overflow. [P]
- Re-validate the split with analytics and usability tests each release. [C]
**Preview:** a key screen at L0 default, L1 expanded, the empty state, and the palette open.
**Pairs with:** `nav.sidebar-content`, `flow.dashboard-first`, `flow.single-page-progressive`, `platform.responsive-web` **Clashes with:** none
**Evidence:** [C] Nielsen/NN/g, Microsoft Ribbon lessons, practitioner convention; [E] adaptive-menu studies
<!-- /module -->
