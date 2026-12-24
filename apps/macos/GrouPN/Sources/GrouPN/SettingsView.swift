import GrouPNCore
import SwiftUI

/// The Settings scene (Command-comma): the Updates and About tabs.
struct SettingsView: View {
    let updates: UpdatesModel

    var body: some View {
        TabView {
            Tab(Strings.settingsUpdates, systemImage: "arrow.down.circle") {
                UpdatesTab(updates: updates)
            }
            Tab(Strings.settingsAbout, systemImage: "info.circle") {
                AboutTab(updates: updates)
            }
        }
        .frame(width: 480)
        .capsuleButton()
    }
}

/// Automatic updates as a grouped form: the switch, what is installed, the last check and its
/// result, and Check Now. The state is read while the tab shows.
private struct UpdatesTab: View {
    let updates: UpdatesModel

    var body: some View {
        Group {
            if updates.isNewerServiceNeeded {
                note(updates.newerServiceNote)
            } else if updates.isLoaded {
                form
            } else if let error = updates.error {
                note(error)
            } else {
                ProgressView()
                    .frame(maxWidth: .infinity, minHeight: 120)
            }
        }
        .frame(minHeight: 340)
        .onAppear { updates.setActive(true) }
        .onDisappear { updates.setActive(false) }
    }

    private var form: some View {
        Form {
            if let error = updates.error {
                Section {
                    Banner(text: error, kind: .error)
                }
            }
            Section {
                Toggle(isOn: automatic) {
                    Text(Strings.updatesAutomatic)
                    Text(Strings.updatesAutomaticNote)
                }
                .toggleStyle(.switch)
                .disabled(!updates.canToggle)
            }
            Section {
                LabeledContent {
                    Text(updates.installed)
                } label: {
                    Text(Strings.updatesInstalled)
                    if let note = updates.olderService {
                        Text(note)
                    }
                }
                .accessibilityElement(children: .combine)
                LabeledContent(Strings.updatesLastChecked, value: updates.lastChecked)
                if let result = updates.result {
                    LabeledContent(Strings.updatesResult) {
                        ResultLine(line: result)
                    }
                    .accessibilityElement(children: .combine)
                }
            } footer: {
                VStack(alignment: .leading, spacing: 8) {
                    Text(Strings.updatesFooter)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 8) {
                        Button(Strings.updatesCheckNow) {
                            Task { await updates.checkNow() }
                        }
                        .disabled(!updates.canCheck)
                        if updates.isChecking {
                            ProgressView()
                                .controlSize(.small)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
    }

    private var automatic: Binding<Bool> {
        Binding(
            get: { updates.isEnabled },
            set: { enabled in Task { await updates.setAutomatic(enabled) } }
        )
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(20)
    }
}

/// The result's icon beside its sentence; the icon and the words carry it, never the color
/// alone.
private struct ResultLine: View {
    let line: UpdateResultLine

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            icon
                .accessibilityHidden(true)
            Text(line.text)
                .multilineTextAlignment(.trailing)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    @ViewBuilder private var icon: some View {
        switch line.kind {
        case .done:
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(Tokens.tunnelForeground)
        case .info:
            Image(systemName: "info.circle")
                .foregroundStyle(.secondary)
        case .installing:
            ProgressView()
                .controlSize(.small)
        case .rolledBack:
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(Tokens.statusBypassedForeground)
        case .refused:
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(Tokens.statusDownForeground)
        }
    }
}

/// The app's and the service's versions.
private struct AboutTab: View {
    let updates: UpdatesModel

    var body: some View {
        Form {
            Section {
                LabeledContent(ProductInfo.name) {
                    Text(updates.aboutVersions)
                        .textSelection(.enabled)
                }
            }
        }
        .formStyle(.grouped)
        .task { await updates.refresh() }
    }
}
