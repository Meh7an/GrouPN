<!-- Copied verbatim by export_modules.py from design-wizard/references/catalog-icon-sets.md. Modules: icons.sf-symbols, icons.fluent-system-icons. Do not edit the module text; record changes in design/_archive/decision-log.yaml. -->

<!-- module: icons.sf-symbols -->
### SF Symbols ✔ (`icons.sf-symbols`)
**Pick when:** native Apple apps (iOS, iPadOS, macOS, watchOS, visionOS). **Avoid when:** web, Android, marketing mockups, logos, app icons or any trademark-related use.
**Axis:** weight and scale variable set that aligns to SF text, with four rendering modes.
**Values:**
| Field | Value |
|---|---|
| License | Apple license: Apple-platform apps only. "You may not use SF Symbols—or glyphs that are substantially or confusingly similar—in your app icons, logos, or any other trademark-related use." |
| Version | SF Symbols 8 (WWDC26, released without a dedicated session); features below arrived in SF Symbols 7 (WWDC25) |
| Count | 7,000+ (v8). Apple's WWDC26 design guide: "a library of over 7,000 symbols… in nine weights and three scales". A Japanese tracker counts 7,151 symbols, with 147 added for the 27-series OSes, plus semantic "Enhanced Search" |
| Styles | 9 weights (ultralight to black) × 3 scales (small/medium/large); monochrome, hierarchical, palette, multicolor; gradients |
| Grid / stroke | Aligns with SF text automatically |
| Packages | SF Symbols app, SwiftUI/UIKit/AppKit |
| Platform fit | ios, ipados, macos, watchos, visionos |
| Flags | Caution: Never on web/Android/marketing mockups |
**Rules:**
- Match symbol weight to the adjacent text weight rather than picking it by size. [P]
- Draw On/Off, Variable Draw, gradients and enhanced Magic Replace all arrived in SF Symbols 7. Gradients are "available across all rendering modes". [P]
- Draw On/Off play "Whole Symbol", "By Layer" or "Individually". Variable Draw conveys progress. A symbol can support variable colour or Draw, but only one at render time. [P]
- Custom symbols start from the exported template, annotated per layer. [P]
- Tab bars: system symbols switch to the fill variant when selected; do not hand-swap. [P]
- Refraction and specular highlights belong to Icon Composer 2, not SF Symbols 8. [P]
**Preview:** the eight icons at three scales and three weights next to SF text, plus a tab bar with the selected item filled.
**Pairs with:** `style.liquid-glass` and Apple-native styles. **Clashes with:** every other icon module outside native shells (never mix sets on one surface).
**Evidence:** [P] Apple license and WWDC guidance (verified ✔).
<!-- /module -->

<!-- module: icons.fluent-system-icons -->
### Fluent System Icons (`icons.fluent-system-icons`)
**Pick when:** Fluent 2 and Microsoft-platform UI (WinUI, web via Fluent UI React, iOS/Android Fluent apps). **Avoid when:** it is not marked verified and you cannot check the license; Segoe Fluent Icons (the Windows system glyph font) is Windows-only and not for the web.
**Axis:** Regular and Filled pairs in many sizes (10-48; 16/20/24 core).
**Values:**
| Field | Value |
|---|---|
| License | MIT |
| Count | thousands |
| Grid | Sizes 10-48 (16/20/24 core) |
| Styles | Regular, Filled (+Light, color subsets) |
| Packages | @fluentui/react-icons, iOS/Android |
| Platform fit | windows, web, ios, android |
| Flags | Not marked verified; verify via Iconify metadata before shipping |
**Rules:**
- Regular by default; Filled for selected/active. [P]
- Use Regular and Filled at 16/20/24. [P]
- Segoe Fluent Icons is the system glyph font: Windows-only license, not for the web. [P]
**Preview:** nav items in Regular with the selected one Filled at 16/20/24.
**Pairs with:** `style.fluent-2`. **Clashes with:** every other icon module (never mix sets).
**Evidence:** [P] Windows/Fluent guidance; [U] library license not marked verified.
<!-- /module -->
