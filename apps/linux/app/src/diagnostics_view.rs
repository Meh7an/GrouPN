//! The Diagnostics page (design/screens/ScreenSystem.dc.html): a definition list of the agent's
//! status and health, the legacy services warning, and Export Diagnostics… with its note.

use std::cell::RefCell;

use adw::prelude::*;
use groupn_linux_core::{
    diagnostics::{DiagnosticsModel, DiagnosticsRow},
    strings,
};

use crate::{
    admin_view::{label, name_titled, restore_focus, show, warning_card},
    intent::{self, Intent, Sink},
    peers_view::{column, scrolled},
};

pub struct DiagnosticsPage {
    pub page: adw::NavigationPage,
    list: gtk::ListBox,
    note: gtk::Label,
    legacy: gtk::Box,
    legacy_text: gtk::Label,
    export: gtk::Button,
    error: gtk::Label,
    notice: gtk::Label,
    rows: RefCell<Vec<adw::ActionRow>>,
    shown: RefCell<Vec<DiagnosticsRow>>,
}

impl DiagnosticsPage {
    pub fn new(sink: &Sink, tag: &str) -> Self {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(strings::DIAGNOSTICS_TITLE)]);
        let note = label(strings::DIAG_HEALTH_OFF, &["dim-label"]);
        let (legacy, legacy_text) = warning_card();
        let export = gtk::Button::builder()
            .label(strings::EXPORT_DIAGNOSTICS)
            .halign(gtk::Align::Start)
            .build();
        export.connect_clicked(intent::on(sink, Intent::ExportDiagnostics));
        let export_note = label(strings::EXPORT_DIAGNOSTICS_NOTE, &["dim-label", "caption"]);
        let error = label("", &["groupn-error"]);
        let notice = label("", &["dim-label"]);

        let content = column();
        content.append(&list);
        content.append(&note);
        content.append(&legacy);
        content.append(&export);
        content.append(&export_note);
        content.append(&error);
        content.append(&notice);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&scrolled(&content)));
        let page = adw::NavigationPage::builder()
            .child(&view)
            .title(strings::DIAGNOSTICS_TITLE)
            .tag(tag)
            .build();

        Self {
            page,
            list,
            note,
            legacy,
            legacy_text,
            export,
            error,
            notice,
            rows: RefCell::new(Vec::new()),
            shown: RefCell::new(Vec::new()),
        }
    }

    pub fn render(&self, diagnostics: &DiagnosticsModel, can_export: bool) {
        self.render_rows(diagnostics.rows());
        self.note.set_visible(diagnostics.health_note().is_some());
        let legacy = diagnostics.legacy_warning();
        self.legacy.set_visible(legacy.is_some());
        self.legacy_text
            .set_label(legacy.as_deref().unwrap_or_default());
        self.export.set_sensitive(can_export);
        show(&self.error, diagnostics.error());
        show(&self.notice, diagnostics.notice());
        // Export turns off while the agent writes the report and the save dialog follows, so
        // focus goes back to it once the export has ended.
        if can_export {
            restore_focus(&self.page, &[self.export.clone().upcast()]);
        }
    }

    /// Updates the values in place while the names stay the same, so keyboard focus stays on
    /// its row as each status arrives; rebuilds the list when the names change.
    fn render_rows(&self, rows: Vec<DiagnosticsRow>) {
        if *self.shown.borrow() == rows {
            return;
        }
        let same_names = {
            let shown = self.shown.borrow();
            shown.len() == rows.len()
                && shown
                    .iter()
                    .zip(&rows)
                    .all(|(old, new)| old.title == new.title && old.warning == new.warning)
        };
        if same_names {
            for (widget, row) in self.rows.borrow().iter().zip(&rows) {
                widget.set_subtitle(&row.value);
                name_titled(widget);
            }
        } else {
            for widget in self.rows.borrow_mut().drain(..) {
                self.list.remove(&widget);
            }
            let widgets: Vec<adw::ActionRow> = rows.iter().map(row_widget).collect();
            for widget in &widgets {
                self.list.append(widget);
            }
            *self.rows.borrow_mut() = widgets;
        }
        self.list.set_visible(!rows.is_empty());
        *self.shown.borrow_mut() = rows;
    }
}

/// One definition: the name, with the value under it in the property style; a crash loop
/// carries a warning icon.
fn row_widget(row: &DiagnosticsRow) -> adw::ActionRow {
    let widget = adw::ActionRow::builder()
        .title(&row.title)
        .subtitle(&row.value)
        .subtitle_selectable(true)
        .css_classes(["property"])
        .build();
    if row.warning {
        let icon = gtk::Image::builder()
            .icon_name("dialog-warning-symbolic")
            .css_classes(["warning"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        widget.add_prefix(&icon);
    }
    name_titled(&widget);
    widget
}
