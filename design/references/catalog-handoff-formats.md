<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-handoff-formats.md. Modules: handoff.code-first. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: handoff.code-first -->
### Code-first repo (`handoff.code-first`)
**Pick when:** a repository exists or will exist, the host is Claude Code, or the people who build it are engineers or coding agents. **Avoid when:** the only consumers are non-technical stakeholders with no repo access, or the team's source of truth is a Figma library.
**Axis:** repo files as the source of truth; lowest drift, no extra tool.
**Values:**

| Deliverable | Path | Ev |
|---|---|---|
| Design record | `design/DESIGN.md` | K |
| Source tokens | `design/tokens/tokens.json`, `design/tokens/tokens.dark.json` (DTCG 2025.10) | K |
| Generated CSS | `design/tokens/tokens.css`, regenerated with `python3 scripts/tokens_export.py --format css` | K |
| Other exports | `--format tailwind`, `--format shadcn`, `--format json-flat` | K |
| Rules and chosen modules | `design/references/` | K |
| Decision history | `design/_archive/` (`decision-log.yaml`, `transcript.md`, `unchosen-options.md`) | K |
| Agent pointer | a CLAUDE.md line telling the coding agent to read `design/DESIGN.md` and use `design/tokens/` before choosing its own styles | K |

**Rules:**
- Tokens pipeline: Figma Variables (or Tokens Studio) → DTCG JSON in Git → Style Dictionary build → npm/SPM/Maven packages → apps; changes go through PR review like any other code. [C]
- Pin the Style Dictionary version and test DTCG 2025.10 edge cases; full support is still in progress for v5. [P]
- Keep component names, prop names and variants identical to the design system (`variant=primary | secondary`, `size=sm | md | lg`; state handled by the code). [C]
- Storybook is the catalog: one story per component state; Chromatic runs visual regression on every story. [C]
- Claude Code's built-in design skill looks for an existing project design system (CLAUDE.md or theme files) before choosing its own, so point CLAUDE.md at `design/DESIGN.md`. [P]
- The user's prompt overrides the design system, and the design system overrides the skill's own choices. [P]
- Include every state of every key screen (empty, loading, error, long content, dark mode, smallest device); no screen is handed over with only its default state. [C]
- Component library choice and theming rules are in the chosen `components.*` module. [K]
**Preview:** a file tree of the delivered `design/` folder plus the first 10 lines of `tokens.css` and the CLAUDE.md pointer line.
**Pairs with:** `components.headless-themed`, `components.native` **Clashes with:** none
**Evidence:** [C] token pipeline and Storybook practice; [P] Claude Code design-skill behavior, Style Dictionary status; [K] file layout and CLAUDE.md pointer.
<!-- /module -->
