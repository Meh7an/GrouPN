# design

The UI design for all three apps (milestone M4.1):

- `DESIGN.md`: the spec, with decisions, foundations, per-OS adaptation (Windows, macOS, GNOME),
  token mapping per toolkit, copy rules and open questions. Start here.
- `tokens/`: DTCG tokens (`tokens.json`, `tokens.dark.json`, `tokens.hc.json`) and the generated
  `tokens.css`. Each app maps them into its own styling.
- `screens/`: the screens as Design Component files (`.dc.html`) with values resolved from the
  tokens. They render on the private Design canvas named in `DESIGN.md`.
- `brand/`: the logo, app icon and tray-mark masters, the export script and every platform export.
- `references/`: the design rules and the chosen catalog modules.
- `_archive/`: the decision log, a condensed transcript and the options that lost.
