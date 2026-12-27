import GrouPNCore
import SwiftUI

/// The Admin page (design/screens/ScreenAdmin.dc.html): unlock with a key from the SSH agent,
/// then the hub, Peers, Bundles, Services, Server settings and the audit log. Back and Esc go
/// from a peer's services to the Services list, and from an area to the hub.
struct AdminView: View {
    let admin: AdminModel
    /// Whether the agent knows names of peers.
    let knowsNames: Bool
    let changeHub: () -> Void

    /// The pages that say which hub Admin is for, and how to manage another.
    private var isHubNamed: Bool {
        admin.hubName != nil && (admin.section == .unlock || admin.section == .hub)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(admin.title)
                        .font(.title.weight(.semibold))
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    if isHubNamed {
                        ChangeHubLink(action: changeHub)
                    }
                }
                if isHubNamed {
                    Text(Strings.adminOtherHubNote)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                switch admin.section {
                case .unavailable: unavailable
                case .unlock: AdminUnlockView(admin: admin)
                case .hub: hub
                case .peers, .bundles: AdminPeersView(admin: admin, knowsNames: knowsNames)
                case .auditLog: AdminAuditView(audit: admin.audit)
                case .services, .peerServices: AdminServicesView(admin: admin)
                case .settings: AdminSettingsView(settings: admin.settings)
                }
            }
            .padding(Layout.margin)
        }
    }

    private var unavailable: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(Strings.adminUnavailableTitle)
                .font(.headline)
            Text(admin.unavailableBody)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var hub: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "lock.open")
                    .accessibilityHidden(true)
                Text(admin.unlockedAs)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                Button(Strings.adminLock) {
                    admin.lock()
                }
            }
            Card {
                hubRow(Strings.adminHubPeers, admin.peers.hubDetail, "person.2", .peers)
                Divider().padding(.leading, 12)
                hubRow(Strings.adminHubBundles, Strings.adminHubBundlesDetail, "doc", .bundles)
                Divider().padding(.leading, 12)
                hubRow(
                    Strings.adminHubServices,
                    Strings.adminHubServicesDetail,
                    "server.rack",
                    .services
                )
                Divider().padding(.leading, 12)
                hubRow(
                    Strings.adminHubSettings,
                    Strings.adminHubSettingsDetail,
                    "gearshape",
                    .settings
                )
                Divider().padding(.leading, 12)
                hubRow(
                    Strings.adminHubAudit,
                    Strings.adminHubAuditDetail,
                    "list.bullet",
                    .auditLog
                )
            }
        }
    }

    private func hubRow(
        _ title: String,
        _ detail: String,
        _ symbol: String,
        _ section: AdminSection
    ) -> some View {
        Button {
            Task { await admin.openSection(section) }
        } label: {
            HStack(spacing: 12) {
                Image(systemName: symbol)
                    .frame(width: 20)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                    Text(detail)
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
        .accessibilityLabel("\(title), \(detail)")
    }
}

/// The unlock page: the agent's usable keys as a radio group, Unlock With This Key, and why no
/// key shows when none does.
private struct AdminUnlockView: View {
    let admin: AdminModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(Strings.adminUnlockIntro)
                .fixedSize(horizontal: false, vertical: true)
            if let error = admin.unlockError {
                Banner(text: error, kind: .error)
            }
            if admin.isLoadingKeys {
                ProgressView()
                    .controlSize(.small)
            } else if admin.hasNoKeys {
                Text(admin.noKeysText)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Text(Strings.adminKeyLabel)
                    .font(.headline)
                Picker(Strings.adminKeyLabel, selection: selection) {
                    ForEach(admin.keys) { row in
                        (Text(row.title) + Text("\n" + row.detail).font(.caption))
                            .tag(Optional(row))
                            .accessibilityLabel("\(row.title), \(row.detail)")
                    }
                }
                .pickerStyle(.radioGroup)
                .labelsHidden()
                .disabled(!admin.canPickKey)
            }
            HStack(spacing: 8) {
                Button(Strings.adminLookAgain) {
                    Task { await admin.loadKeys() }
                }
                .disabled(admin.isUnlocking)
                Button(Strings.adminUnlockButton) {
                    Task { await admin.unlock() }
                }
                .prominentButton(tint: Tokens.tunnelFill)
                .keyboardShortcut(.defaultAction)
                .disabled(!admin.canUnlock)
            }
            if admin.isUnlocking {
                HStack(spacing: 8) {
                    ProgressView()
                        .controlSize(.small)
                    if let hint = admin.signingHint {
                        Text(hint)
                    }
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    private var selection: Binding<AdminKeyRow?> {
        Binding {
            admin.selectedKey
        } set: { row in
            admin.selectedKey = row
        }
    }
}

/// The audit log: newest first, a refused line with a cross icon besides its word.
private struct AdminAuditView: View {
    let audit: AuditLogModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let error = audit.error {
                Banner(text: error, kind: .error)
            }
            if audit.isLoading && !audit.isLoaded {
                ProgressView()
                    .frame(maxWidth: .infinity)
            }
            if audit.isEmpty {
                Text(Strings.auditEmpty)
                    .foregroundStyle(.secondary)
            }
            if !audit.rows.isEmpty {
                Card {
                    ForEach(audit.rows) { row in
                        if row.id > 0 {
                            Divider().padding(.leading, 12)
                        }
                        rowView(row)
                    }
                }
            }
            Text(Strings.auditNote)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func rowView(_ row: AuditRow) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: row.isRefused ? "xmark.circle" : "checkmark.circle")
                .foregroundStyle(
                    row.isRefused ? Tokens.statusDownForeground : Tokens.tunnelForeground
                )
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title)
                Text(row.detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 44)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.accessibleName)
    }
}
