import GrouPNCore
import SwiftUI

extension LocalServiceEditor: Identifiable {}

/// This device's services page (design/screens/ScreenServices.dc.html): a switch per service
/// that announces it or hides it, Add Service…, and Edit… and Remove in each row's menu.
struct LocalServicesView: View {
    let local: LocalServicesModel

    @State private var editing: Editing?

    /// The sheet's editor and the row it edits; no row for a new service.
    private struct Editing: Identifiable {
        let editor: LocalServiceEditor
        let row: LocalServiceRow?

        var id: ObjectIdentifier { editor.id }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(Strings.localServicesTitle)
                        .font(.title.weight(.semibold))
                        .accessibilityAddTraits(.isHeader)
                    Text(Strings.localServicesIntro)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if local.isFirstLoad {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                } else if local.isLoadFailed {
                    failed
                } else {
                    content
                }
            }
            .padding(Layout.margin)
        }
        .sheet(item: $editing) { editing in
            LocalServiceSheet(editor: editing.editor, showsLevel: true) {
                await local.saveEditor(editing.editor, editing.row)
            }
        }
    }

    private var failed: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(Strings.localServicesFailedTitle)
                .font(.headline)
            Text(local.error ?? "")
                .foregroundStyle(.secondary)
            Button(Strings.tryAgain) {
                Task { await local.load() }
            }
        }
    }

    @ViewBuilder private var content: some View {
        if let error = local.error {
            Banner(text: error, kind: .error)
        }
        if local.isEmpty {
            Text(Strings.localServicesEmpty)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        // Read so the switches are drawn again after every answer, even a refusal that leaves
        // the saved list as it was.
        let _ = local.rowsShown
        if local.hasRows {
            Card {
                ForEach(local.rows) { row in
                    if row.index > 0 {
                        Divider().padding(.leading, 12)
                    }
                    rowView(row)
                }
            }
        }
        Button(Strings.addService) {
            editing = Editing(editor: local.makeEditor(nil), row: nil)
        }
        .disabled(!local.canAdd)
        if local.isFull {
            Text(local.fullNote)
                .font(.callout)
                .foregroundStyle(.secondary)
        }
        Text(Strings.localServicesHint)
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func rowView(_ row: LocalServiceRow) -> some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                Text(row.detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibleName)
            Spacer(minLength: 8)
            Toggle(row.switchName, isOn: announced(row))
                .toggleStyle(.switch)
                .labelsHidden()
                .accessibilityLabel(row.switchName)
                .disabled(!local.canEdit)
            IconMenu(name: row.optionsName) {
                rowActions(row)
            }
            .disabled(!local.canEdit)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 52)
        .contextMenu { rowActions(row) }
    }

    @ViewBuilder private func rowActions(_ row: LocalServiceRow) -> some View {
        Button(Strings.editService) {
            editing = Editing(editor: local.makeEditor(row), row: row)
        }
        .disabled(!local.canEdit)
        Button(Strings.removeService) {
            Task { await local.remove(row) }
        }
        .disabled(!local.canEdit)
    }

    private func announced(_ row: LocalServiceRow) -> Binding<Bool> {
        Binding {
            row.announced
        } set: { announced in
            Task { await local.setAnnounced(row, announced) }
        }
    }
}

/// The Add a Service and Edit sheets: name, TCP or UDP, port, and on this device the access
/// level peers get by default, with inline errors. Admin's Services pages use it for another
/// peer's list.
struct LocalServiceSheet: View {
    @Bindable var editor: LocalServiceEditor
    var showsLevel = false
    let save: () async -> Bool

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: editor.title)
            if let error = editor.saveError {
                Banner(text: error, kind: .error)
            }
            Field(label: Strings.serviceNameLabel, error: editor.nameError) {
                TextField(
                    Strings.serviceNameLabel,
                    text: $editor.name,
                    prompt: Text(Strings.serviceNamePlaceholder)
                )
            }
            Field(label: Strings.serviceProtocolLabel, error: nil) {
                GlassSegmentedPicker(
                    name: Strings.serviceProtocolLabel,
                    values: LocalServiceEditor.transports,
                    label: LanText.transportName,
                    selection: $editor.transport,
                    minSegmentWidth: 64
                )
                .fixedSize()
            }
            Field(label: Strings.servicePortLabel, error: editor.portError) {
                TextField(Strings.servicePortLabel, text: $editor.port)
                    .font(.body.monospacedDigit())
                    .frame(width: 100)
            }
            if showsLevel {
                VStack(alignment: .leading, spacing: 4) {
                    Text(Strings.levelDialogLabel)
                        .font(.headline)
                    Text(Strings.levelDialogHint)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Picker(Strings.levelDialogLabel, selection: $editor.level) {
                        ForEach(LocalServiceEditor.levels, id: \.self) { level in
                            Text(LocalServiceEditor.levelName(level)).tag(level)
                        }
                    }
                    .pickerStyle(.radioGroup)
                    .labelsHidden()
                    .accessibilityLabel(Strings.levelDialogLabel)
                    .accessibilityHint(Strings.levelDialogHint)
                }
            }
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(editor.isSaving)
                Button(editor.saveLabel, action: submit)
                    .keyboardShortcut(.defaultAction)
                    .prominentButton()
                    .disabled(!editor.canSave)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(editor.isSaving)
    }

    private func submit() {
        Task {
            if await save() {
                dismiss()
            }
        }
    }
}

/// A labelled field with its error under it.
struct Field<Control: View>: View {
    let label: String
    let error: String?
    @ViewBuilder let control: Control

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(.headline)
            control
                .labelsHidden()
                .accessibilityLabel(label)
            if let error {
                InlineError(text: error)
            }
        }
    }
}
