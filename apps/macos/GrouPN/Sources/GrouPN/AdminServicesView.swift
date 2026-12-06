import GrouPNCore
import SwiftUI

/// Admin's Services: every peer with its service count, then one peer's list with Add
/// Service…, and Edit… and Remove in each row's menu. Each change asks the key to sign.
struct AdminServicesView: View {
    let admin: AdminModel

    @State private var editing: Editing?

    /// The sheet's editor and the row it edits; no row for a new service.
    private struct Editing: Identifiable {
        let editor: LocalServiceEditor
        let row: AdminServiceRow?

        var id: ObjectIdentifier { editor.id }
    }

    private var services: AdminServicesModel {
        admin.services
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let error = services.error {
                Banner(text: error, kind: .error)
            }
            if let notice = services.notice {
                Banner(text: notice, kind: .success)
            }
            if admin.section == .peerServices {
                peerPage
            } else {
                peerList
            }
        }
        .sheet(item: $editing) { editing in
            LocalServiceSheet(editor: editing.editor) {
                await services.saveEditor(editing.editor, editing.row)
            }
        }
    }

    @ViewBuilder private var peerList: some View {
        Text(Strings.adminServicesIntro)
            .fixedSize(horizontal: false, vertical: true)
        if !services.rows.isEmpty {
            Card {
                ForEach(Array(services.rows.enumerated()), id: \.element.id) { index, row in
                    if index > 0 {
                        Divider().padding(.leading, 12)
                    }
                    peerRow(row)
                }
            }
        }
    }

    private func peerRow(_ row: AdminServicesPeerRow) -> some View {
        Button {
            admin.openPeerServices(row)
        } label: {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    (Text(row.name) + Text(row.kindSuffix).foregroundStyle(.secondary))
                    Text(row.detail)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 8)
                Image(systemName: "chevron.forward")
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.accessibleName)
        .accessibilityAddTraits(.isButton)
    }

    @ViewBuilder private var peerPage: some View {
        if let note = services.nodeNote {
            Banner(text: note, kind: .warning)
        }
        if services.isEmpty {
            Text(services.emptyText)
                .foregroundStyle(.secondary)
        }
        if !services.serviceRows.isEmpty {
            Card {
                ForEach(services.serviceRows) { row in
                    if row.index > 0 {
                        Divider().padding(.leading, 12)
                    }
                    serviceRow(row)
                }
            }
        }
        Button(Strings.addService) {
            editing = Editing(editor: services.makeEditor(nil), row: nil)
        }
        .disabled(!services.canAdd)
        if services.isFull {
            Text(services.fullNote)
                .font(.callout)
                .foregroundStyle(.secondary)
        }
        Text(Strings.adminSignsNote)
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func serviceRow(_ row: AdminServiceRow) -> some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                Text(row.endpoint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibleName)
            Spacer(minLength: 8)
            Menu {
                rowActions(row)
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .frame(minWidth: 24, minHeight: 24)
            .help(row.optionsName)
            .accessibilityLabel(row.optionsName)
            .disabled(!services.canChange)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 52)
        .contextMenu { rowActions(row) }
    }

    @ViewBuilder private func rowActions(_ row: AdminServiceRow) -> some View {
        Button(Strings.editService) {
            editing = Editing(editor: services.makeEditor(row), row: row)
        }
        .disabled(!services.canChange)
        Button(Strings.removeService) {
            Task { await services.remove(row) }
        }
        .disabled(!services.canChange)
    }
}
