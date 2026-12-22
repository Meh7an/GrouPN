# GrouPN brand

The GrouPN logo, app icon and tray marks (decisions D022-D029 in `design/_archive/decision-log.yaml`,
summary under Brand in `design/DESIGN.md`). Edit only `masters/`; everything else is generated or
mirrors a master.

## Masters (`masters/`)

| File | What |
|---|---|
| `mark.svg`, `mark-dark.svg`, `mark-mono.svg`, `mark-reversed.svg` | The Route G: teal, dark-theme teal, ink, white |
| `logo.svg`, `logo-dark.svg`, `logo-mono.svg`, `logo-reversed.svg` | The monoline wordmark with the node in the G and PN in teal; ink-only and white-only variants |
| `app-icon-tile.svg`, `app-icon-tile-small.svg` | Rounded teal tile (Windows, Linux, Android legacy); the small one is drawn on a 16 grid for 16 to 24 px |
| `app-icon-macos.svg`, `app-icon-macos-small.svg` | 824 body on the 1024 canvas; the small one is for 16 px |
| `app-icon.svg`, `app-icon-dark.svg`, `app-icon-tinted.svg` | Full-bleed iOS and Play Store icon, and the iOS dark and tinted appearances |
| `app-icon-foreground.svg` | The white G alone on the tile's grid (Icon Composer and adaptive-icon foreground) |
| `symbolic.svg` | GNOME symbolic icon: one filled outline, `#2e3436`, so GTK can recolor it |
| `tray/*.svg` | The five tray states on a 16 grid, black, for template images |

## Exports

Regenerate everything from the repository root:

```bash
swift design/brand/tools/export-icons.swift design/brand
```

The Linux tray marks are fill-only symbolic icons (the host recolors them), written into the app:

```bash
swift design/brand/tools/tray-symbolic.swift apps/linux/app/data/icons/hicolor/symbolic/apps
```

| Folder | Contents |
|---|---|
| `windows/` | `GrouPN.ico` (16-256, 15 sizes, PNG entries); `Assets/` with the MSIX set at scales 100-400 (Square44x44, Square71x71, Square150x150, Square310x310, Wide310x150, StoreLogo, SplashScreen, LockScreenLogo) and Square44x44 targetsize 16-256, plated, unplated and lightunplated |
| `macos/` | `AppIcon.appiconset` (16-512 @1x and @2x), `AppIcon.icns`, `menu-bar/Tray*Template.png` (16 and 32 px), `icon-composer/foreground.svg` |
| `linux/` | `hicolor/` PNGs 16-512, `scalable/apps/groupn.app.svg`, `symbolic/apps/groupn.app-symbolic.svg`; `tray/` state SVGs |
| `ios/` | `AppIcon.appiconset`: one 1024 icon with dark and tinted appearances |
| `android/` | Adaptive icon (`res/mipmap-anydpi-v26`, vector foreground and monochrome, background color), legacy mipmaps 48-192, `play-store-512.png` |

`android/res/` XML files and `preview.html` (a review page of the small sizes and logo variants) are
written by hand; keep the vector paths in step with `masters/mark.svg`.

## Use

- The icon names match the app IDs: `groupn.app` on Linux; Windows and macOS take the files as named.
- Keep clear space around the logo of at least half its cap height (16 units on the logo grid).
- Below 32 px use the mark or the app icon, not the wordmark. The wordmark's smallest size is 24 px tall.
- Teal stays the tunnel color: `#00646e` in light, `#7bcdd9` in dark.

## Open

- Wiring the icons into the three apps and the installers (M7.1), and redrawing the tray marks in the
  apps' code (`TrayMarkImage.swift`, `tray.rs`, the Windows tray) with the G states.
- macOS 26 and later prefer an Icon Composer `.icon` file; build one from `macos/icon-composer/foreground.svg`
  on a `#00646e` background, or check that the asset-catalog icon is not placed on a system plate.
- The iOS tinted and dark slots and the Android adaptive layers are untested on devices.
