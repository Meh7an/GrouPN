import GrouPNCore
import SwiftUI

/// The Names sheet of a peer in Admin (design/screens/ScreenPeerNamesEditMacLinux.dc.html): the
/// names set by hand with a Remove button each, a field that adds one, and Save Names, which signs
/// the whole list once.
struct PeerNamesSheet: View {
    @Bindable var form: PeerNamesForm
    let peers: AdminPeersModel

    private enum Control: Hashable {
        case field
        case remove(String)
    }

    @Environment(\.dismiss) private var dismiss
    @FocusState private var focused: Control?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                SheetTitle(text: form.title)
                Text(form.intro)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let error = form.error {
                Banner(text: error, kind: .error)
            }
            names
            if let limit = form.limit {
                Text(limit)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                field
            }
            Text(form.note)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .announced(form.isSaving ? form.note : "")
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(form.isSaving)
                Button(Strings.adminNamesSave, action: save)
                    // Return adds a typed name first.
                    .keyboardShortcut(form.canAdd ? nil : .defaultAction)
                    .prominentButton()
                    .disabled(!form.canSave)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(form.isSaving)
        .announced(form.announcement)
        .task {
            focused = .field
            await peers.prepare(form)
        }
    }

    private var names: some View {
        Card {
            if form.names.isEmpty {
                Text(form.noneText)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 12)
                    .frame(minHeight: 40)
            }
            ForEach(form.names, id: \.self) { name in
                if name != form.names.first {
                    Divider().padding(.leading, 12)
                }
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(name)
                            .fontWeight(.semibold)
                            .fixedSize(horizontal: false, vertical: true)
                        if let error = form.error(of: name) {
                            InlineError(text: error)
                        }
                    }
                    .accessibilityElement(children: .combine)
                    Spacer(minLength: 0)
                    IconButton(form.removeName(name), systemImage: "xmark") { remove(name) }
                        .focused($focused, equals: .remove(name))
                        .disabled(!form.canEdit)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .frame(minHeight: 40)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(form.title)
    }

    private var field: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(Strings.adminNamesField)
                    .font(.headline)
                Spacer()
                Text(form.count)
                    .font(.caption)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }
            HStack(spacing: 8) {
                TextField(Strings.adminNamesField, text: $form.input)
                    .labelsHidden()
                    .focused($focused, equals: .field)
                    .onSubmit(add)
                    .disabled(form.isSaving)
                Button(Strings.adminAddButton, action: add)
                    .disabled(!form.canAdd)
            }
            if let error = form.inputError {
                InlineError(text: error)
            } else {
                Text(Strings.adminPeerNameHint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    /// Adds the typed name; the focus stays in the field for the next one.
    private func add() {
        form.add()
        focused = .field
    }

    /// The next name's button takes the focus from the one that goes, else the field.
    private func remove(_ name: String) {
        if focused == .remove(name) {
            let next = form.names.drop { $0 != name }.dropFirst().first
            focused = next.map(Control.remove) ?? .field
        }
        form.remove(name)
    }

    private func save() {
        Task {
            if await peers.saveNames(form) {
                dismiss()
            } else {
                let refused = form.names.first { form.error(of: $0) != nil }
                focused = refused.map(Control.remove) ?? .field
            }
        }
    }
}
