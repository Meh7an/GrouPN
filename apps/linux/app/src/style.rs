//! GrouPN's own styling: the token colors as CSS variables for the current theme, and the rules
//! for the few custom pieces (the hero, the drop zone, error text, presence dots, the rules
//! line and tags). Everything else is libadwaita's. Sizes that hold text are in points, which
//! follow the desktop's text scale as pixels do not: 3pt are 4px at 100 %. With animations off
//! (`gtk-enable-animations`), GTK runs no CSS animation or transition, so the connecting pulse
//! stops and state changes swap at once.

use groupn_linux_core::tokens::{self, Theme};
use gtk::gdk;

const STYLESHEET: &str = "
.groupn-hero {
  min-width: 84pt;
  min-height: 84pt;
  padding: 0;
  border-radius: 9999px;
  border: var(--groupn-border-width) solid transparent;
  transition: background-color 150ms ease-out, color 150ms ease-out;
}
.groupn-hero.off {
  background-color: var(--groupn-ink-fill);
  color: var(--groupn-on-ink);
}
.groupn-hero.connected {
  background-color: var(--groupn-tunnel-fill);
  color: var(--groupn-on-tunnel);
}
.groupn-hero.connecting {
  background-color: var(--groupn-card);
  color: var(--groupn-tunnel-fg);
  border: 3px solid var(--groupn-tunnel-fg);
  animation: groupn-pulse 1.6s ease-in-out infinite;
}
.groupn-hero.down {
  background-color: var(--groupn-status-down-bg);
  color: var(--groupn-status-down-fg);
  border: 2px solid var(--groupn-status-down-fg);
}
.groupn-hero:hover {
  filter: brightness(1.08);
}
.groupn-hero:active {
  filter: brightness(0.92);
}
.groupn-hero:disabled {
  filter: opacity(0.5);
}
@keyframes groupn-pulse {
  50% { border-color: var(--groupn-card); }
}
.groupn-hero-label {
  font-size: 10.5pt;
  font-weight: 600;
}
.groupn-hero-glyph {
  -gtk-icon-size: 18pt;
}
.groupn-drop-zone {
  padding: 24px 16px;
  border: var(--groupn-border-width) dashed var(--groupn-border-control);
}
.groupn-error {
  color: var(--groupn-status-down-fg);
}
.groupn-warning {
  padding: 12px;
  border: 2px solid var(--groupn-status-bypassed-fg);
}
.groupn-dot {
  min-width: 10px;
  min-height: 10px;
  border-radius: 9999px;
  border: 2px solid var(--groupn-tunnel-fg);
}
.groupn-dot.online {
  background-color: var(--groupn-tunnel-fg);
}
.groupn-dot.offline {
  border-color: var(--groupn-route-direct);
}
.groupn-dot.unknown {
  border-color: var(--groupn-route-direct);
  border-style: dotted;
}
.groupn-state-line.bypassed {
  color: var(--groupn-status-bypassed-fg);
  border-left: 3px dashed var(--groupn-status-bypassed-fg);
  padding-left: 8px;
}
.groupn-rule-tag {
  min-height: 15pt;
  min-width: 39pt;
  padding: 0 6px;
  margin-right: 4px;
  border-radius: 9999px;
  font-size: 9pt;
  font-weight: 600;
}
.groupn-rule-tag.always {
  border: 2px solid var(--groupn-tunnel-fg);
}
.groupn-rule-tag.never {
  border: 2px dashed var(--groupn-route-direct);
}
.groupn-rule-tag.inactive {
  border: 2px dotted var(--groupn-route-direct);
}
.groupn-address label.title {
  font-family: monospace;
}
.groupn-note {
  padding: 10px 12px;
}
.groupn-bypassed-text {
  color: var(--groupn-status-bypassed-fg);
}
";

/// The theme libadwaita shows now.
pub fn theme() -> Theme {
    let manager = adw::StyleManager::default();
    Theme {
        dark: manager.is_dark(),
        high_contrast: manager.is_high_contrast(),
    }
}

/// Loads the stylesheet, and the token variables for the current theme, reloading them when
/// the dark style or high contrast changes. `on_change` runs after each reload, so custom
/// drawings can draw again.
pub fn install(on_change: impl Fn() + Clone + 'static) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let rules = gtk::CssProvider::new();
    rules.load_from_string(STYLESHEET);
    gtk::style_context_add_provider_for_display(
        &display,
        &rules,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let variables = gtk::CssProvider::new();
    variables.load_from_string(&tokens::css_variables(theme()));
    gtk::style_context_add_provider_for_display(
        &display,
        &variables,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let reload = move |_: &adw::StyleManager| {
        variables.load_from_string(&tokens::css_variables(theme()));
        on_change();
    };
    let manager = adw::StyleManager::default();
    manager.connect_dark_notify(reload.clone());
    manager.connect_high_contrast_notify(reload);
}
