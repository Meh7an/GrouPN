import AgentContract
import GrouPNCore
import SwiftUI

/// The Status view (design/screens/ScreenStatus.dc.html): banners, the hero, the profile, and
/// the address, exit route and rules rows.
struct StatusView: View {
    let status: StatusModel

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if status.isDownBannerVisible {
                    Banner(text: Strings.keepsTrying, kind: .error) {
                        // Diagnostics arrives in M6.1.
                        Button(Strings.openDiagnostics) {}
                            .buttonStyle(.link)
                            .disabled(true)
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
                    InfoCard(status: status)
                }

                if status.isAddressCopied {
                    Banner(text: Strings.addressCopied, kind: .success) { EmptyView() }
                }
            }
            .padding(Layout.margin)
        }
    }
}

/// The profile picker. Changing the profile arrives in M5.1; until then it shows the profile
/// in use or the one to connect with.
struct ProfilePicker: View {
    let status: StatusModel

    var body: some View {
        Picker(status.profilePickerName, selection: .constant(status.profile ?? .full)) {
            ForEach(Names.profiles, id: \.self) { profile in
                Text(Names.name(of: profile)).tag(profile)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .accessibilityLabel(status.profilePickerName)
        .disabled(true)
    }
}

/// The address, exit route and rules rows, in one card.
private struct InfoCard: View {
    let status: StatusModel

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
                    Button {
                        Task { await status.copyAddress() }
                    } label: {
                        Image(systemName: "doc.on.doc")
                            .frame(width: 24, height: 24)
                    }
                    .buttonStyle(.borderless)
                    .help(Strings.copyAddress)
                    .accessibilityLabel(Strings.copyAddress)
                }
            }
            if status.isExitRowVisible {
                divider
                Row(title: Strings.exitRoute) {
                    Text(status.exitName)
                } action: {
                    // Changing the exit route arrives in M5.1.
                    Button(Strings.changeExitRoute) {}
                        .buttonStyle(.link)
                        .disabled(true)
                }
            }
            if status.isRulesRowVisible {
                divider
                Row(title: Strings.rulesTitle) {
                    Text(status.rulesSummary)
                } action: {
                    // The Rules view arrives in M5.5.
                    Button(Strings.editRules) {}
                        .buttonStyle(.link)
                        .disabled(true)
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
        case success
    }

    let text: String
    let kind: Kind
    @ViewBuilder let action: Action

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: kind == .error ? "exclamationmark.circle.fill" : "checkmark.circle.fill")
                .foregroundStyle(kind == .error ? Tokens.statusDownForeground : Tokens.tunnelForeground)
                .accessibilityHidden(true)
            Text(text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            action
        }
        .padding(12)
        .background(
            RoundedRectangle(cornerRadius: 6)
                .fill(kind == .error ? Tokens.statusDownBackground : Color(nsColor: .controlBackgroundColor))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 6)
                .strokeBorder(kind == .error ? Tokens.statusDownForeground : Tokens.tunnelForeground)
        )
        .accessibilityElement(children: .combine)
    }
}
