import AgentContract
import GrouPNCore
import SwiftUI

/// The Status view (design/screens/ScreenStatus.dc.html): banners, the hero, the profile, and
/// the address, exit route and rules rows.
struct StatusView: View {
    let status: StatusModel
    let editRules: () -> Void
    let openDiagnostics: () -> Void

    @State private var exitPicker: ExitPicker?
    @State private var addressChange: AddressChange?

    var body: some View {
        content
            .sheet(item: $exitPicker) { picker in
                ExitPickerSheet(picker: picker) { exit in
                    Task { await status.selectExit(exit) }
                }
            }
            .sheet(item: $addressChange) { change in
                AddressChangeSheet(change: change)
            }
    }

    private var content: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if status.isDownBannerVisible {
                    Banner(text: Strings.keepsTrying, kind: .error) {
                        Button(Strings.openDiagnostics, action: openDiagnostics)
                            .buttonStyle(.link)
                    }
                }
                if status.isCrashLoopBannerVisible {
                    Banner(text: Strings.crashLoop, kind: .warning) {
                        Button(Strings.openDiagnostics, action: openDiagnostics)
                            .buttonStyle(.link)
                    }
                }
                if let error = status.actionError {
                    Banner(text: error, kind: .error) { EmptyView() }
                }

                StatusHero(status: status)
                    .padding(.vertical, 8)

                VStack(alignment: .leading, spacing: 8) {
                    if status.isConnectWithVisible {
                        Text(Strings.connectWith)
                            .font(.headline)
                    }
                    ProfilePicker(status: status)
                    if status.isProfileHintVisible {
                        Text(Strings.profileHint)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }

                if status.isInfoCardVisible {
                    InfoCard(
                        status: status,
                        changeExit: { exitPicker = status.makeExitPicker() },
                        changeAddress: { addressChange = status.makeAddressChange() },
                        editRules: editRules
                    )
                }

                if status.isAddressCopied {
                    Banner(text: Strings.addressCopied, kind: .success) { EmptyView() }
                }
            }
            .padding(Layout.margin)
        }
    }
}

/// The profile picker: it always shows the agent's profile, so a refused change goes back.
struct ProfilePicker: View {
    let status: StatusModel

    var body: some View {
        // Read so the picker is drawn again after every answer, even a refusal that leaves
        // the agent's profile as it was.
        let _ = status.selectionShown
        Picker(status.profilePickerName, selection: selection) {
            ForEach(Names.profiles, id: \.self) { profile in
                Text(Names.name(of: profile)).tag(profile)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .accessibilityLabel(status.profilePickerName)
        .disabled(!status.canSwitch)
    }

    private var selection: Binding<Profile> {
        Binding {
            status.profile ?? .full
        } set: { profile in
            Task { await status.selectProfile(profile) }
        }
    }
}

/// The address, exit route and rules rows, in one card.
private struct InfoCard: View {
    let status: StatusModel
    let changeExit: () -> Void
    let changeAddress: () -> Void
    let editRules: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if status.isAddressRowVisible, let address = status.address {
                Row(title: Strings.myAddress) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(address)
                            .font(.body.monospaced())
                            .monospacedDigit()
                            .textSelection(.enabled)
                        if let note = status.addressNote {
                            Text(note)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                } action: {
                    HStack(spacing: 4) {
                        Button {
                            Task { await status.copyAddress() }
                        } label: {
                            Image(systemName: "doc.on.doc")
                                .frame(width: 24, height: 24)
                        }
                        .buttonStyle(.borderless)
                        .help(Strings.copyAddress)
                        .accessibilityLabel(Strings.copyAddress)
                        Menu {
                            Button(status.changeAddressLabel, action: changeAddress)
                                .disabled(!status.canChangeAddress)
                        } label: {
                            Image(systemName: "ellipsis.circle")
                        }
                        .menuStyle(.borderlessButton)
                        .menuIndicator(.hidden)
                        .fixedSize()
                        .frame(minWidth: 24, minHeight: 24)
                        .help(Strings.addressOptions)
                        .accessibilityLabel(Strings.addressOptions)
                    }
                }
            }
            if status.isExitRowVisible {
                divider
                Row(title: Strings.exitRoute) {
                    Text(status.exitName)
                } action: {
                    Button(Strings.changeExitRoute, action: changeExit)
                        .buttonStyle(.link)
                        .disabled(!status.canSwitch)
                }
            }
            if status.isRulesRowVisible {
                divider
                Row(title: Strings.rulesTitle) {
                    Text(status.rulesSummary)
                } action: {
                    Button(Strings.editRules, action: editRules)
                        .buttonStyle(.link)
                }
            }
        }
        .background(
            RoundedRectangle(cornerRadius: 6)
                .fill(Color(nsColor: .controlBackgroundColor))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 6)
                .strokeBorder(Color(nsColor: .separatorColor))
        )
    }

    private var divider: some View {
        Divider().padding(.leading, 12)
    }
}

/// One row of the info card: a caption, its value, and an action at the end.
private struct Row<Value: View, Action: View>: View {
    let title: String
    @ViewBuilder let value: Value
    @ViewBuilder let action: Action

    var body: some View {
        HStack(alignment: .center, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                value
            }
            Spacer(minLength: 8)
            action
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 56)
        .accessibilityElement(children: .contain)
    }
}

/// An inline banner. GrouPN's own status colors stand in for the native severity colors,
/// which SwiftUI on macOS has no banner for (design D017 allows either).
struct Banner<Action: View>: View {
    enum Kind {
        case error
        case warning
        case success
    }

    let text: String
    let kind: Kind
    @ViewBuilder let action: Action

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: symbol)
                .foregroundStyle(foreground)
                .accessibilityHidden(true)
            Text(text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            action
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 6).fill(background))
        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(foreground))
        .accessibilityElement(children: .combine)
    }

    private var symbol: String {
        switch kind {
        case .error: "exclamationmark.circle.fill"
        case .warning: "exclamationmark.triangle.fill"
        case .success: "checkmark.circle.fill"
        }
    }

    private var foreground: Color {
        switch kind {
        case .error: Tokens.statusDownForeground
        case .warning: Tokens.statusBypassedForeground
        case .success: Tokens.tunnelForeground
        }
    }

    private var background: Color {
        switch kind {
        case .error: Tokens.statusDownBackground
        case .warning: Tokens.statusBypassedBackground
        case .success: Color(nsColor: .controlBackgroundColor)
        }
    }
}

extension Banner where Action == EmptyView {
    init(text: String, kind: Kind) {
        self.init(text: text, kind: kind) { EmptyView() }
    }
}
