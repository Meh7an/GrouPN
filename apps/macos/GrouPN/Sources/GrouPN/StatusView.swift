import AgentContract
import GrouPNCore
import SwiftUI

/// The Status view (design/screens/ScreenStatus.dc.html): banners, the hero, the profile, and
/// the hubs, address, exit route and rules rows.
struct StatusView: View {
    let status: StatusModel
    /// What others reach this device by on the selected hub, while a name of it answers.
    let ownName: String?
    /// The selected hub's id, which the exit route and address sheets are about.
    let selectedHub: String?
    let openHubs: () -> Void
    let editRules: () -> Void
    let openDiagnostics: () -> Void
    let openServices: () -> Void
    let openAdapters: () -> Void

    @State private var exitPicker: ExitPicker?
    @State private var addressChange: AddressChange?

    var body: some View {
        content
            .onChange(of: selectedHub) {
                exitPicker = nil
                addressChange = nil
            }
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

                VStack(spacing: 8) {
                    if status.isConnectWithVisible {
                        Text(status.connectWithLabel)
                            .font(.headline)
                    }
                    ProfilePicker(status: status)
                    if status.isProfileHintVisible {
                        Text(Strings.profileHint)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                    }
                }
                .frame(maxWidth: .infinity)

                if status.isInfoCardVisible {
                    InfoCard(
                        status: status,
                        ownName: ownName,
                        openHubs: openHubs,
                        changeExit: { exitPicker = status.makeExitPicker() },
                        changeAddress: { addressChange = status.makeAddressChange() },
                        editRules: editRules,
                        openServices: openServices,
                        openAdapters: openAdapters
                    )
                }

                if status.isAddressCopied {
                    Banner(text: Strings.addressCopied, kind: .success) { EmptyView() }
                }
                if status.isNameCopied {
                    Banner(text: Strings.nameCopied, kind: .success) { EmptyView() }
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
        GlassSegmentedPicker(
            name: status.profilePickerName,
            values: Names.profiles,
            label: Names.name(of:),
            selection: selection
        )
        .disabled(!status.canSwitch)
        .frame(maxWidth: .infinity)
    }

    private var selection: Binding<Profile> {
        Binding {
            status.profile ?? .full
        } set: { profile in
            Task { await status.selectProfile(profile) }
        }
    }
}

/// The hubs, address, exit route, network, rules and kept-services rows, in one card.
private struct InfoCard: View {
    let status: StatusModel
    let ownName: String?
    let openHubs: () -> Void
    let changeExit: () -> Void
    let changeAddress: () -> Void
    let editRules: () -> Void
    let openServices: () -> Void
    let openAdapters: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let hubs = status.hubsSummary {
                Row(title: Strings.hubsTitle) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(hubs.count)
                        if let problem = hubs.problem {
                            Label(problem, systemImage: "exclamationmark.triangle.fill")
                                .font(.caption)
                                .foregroundStyle(Tokens.statusDownForeground)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                } action: {
                    Button(Strings.manageHubs, action: openHubs)
                        .capsuleButton()
                }
            }
            if status.isAddressRowVisible, let address = status.address {
                if status.hubsSummary != nil {
                    divider
                }
                Row(title: status.addressLabel) {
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
                        Button(Strings.copyAddress) {
                            Task { await status.copyAddress() }
                        }
                        .capsuleButton()
                        IconMenu(name: Strings.addressOptions, systemImage: "ellipsis") {
                            if let ownName {
                                Button(Strings.copyMyName(ownName)) {
                                    Task { await status.copyName(ownName) }
                                }
                            }
                            Button(status.changeAddressLabel, action: changeAddress)
                                .disabled(!status.canChangeAddress)
                        }
                    }
                }
            }
            if status.isExitRowVisible {
                divider
                Row(title: Strings.exitRoute) {
                    Text(status.exitName)
                } action: {
                    Button(Strings.changeExitRoute, action: changeExit)
                        .capsuleButton()
                        .disabled(!status.canSwitch)
                }
            }
            if let network = status.network {
                divider
                NetworkRow(network: network, openAdapters: openAdapters)
            }
            if status.isRulesRowVisible {
                divider
                Row(title: Strings.rulesTitle) {
                    Text(status.rulesSummary)
                } action: {
                    Button(Strings.editRules, action: editRules)
                        .capsuleButton()
                }
            }
            if status.isKeptRowVisible {
                divider
                Row(title: Strings.viewServices) {
                    Text(status.keptSummary)
                        .fixedSize(horizontal: false, vertical: true)
                } action: {
                    Button(Strings.servicesLink, action: openServices)
                        .capsuleButton()
                        .accessibilityLabel(Strings.showServices)
                }
            }
        }
        .groupedCard()
    }

    private var divider: some View {
        Divider().padding(.leading, 16)
    }
}

/// The Network row: the adapter that carries the tunnel and direct traffic, a warning when the
/// preferred one is passed over, how far adapter rules apply here, and the way to the adapters.
private struct NetworkRow: View {
    let network: NetworkSummary
    let openAdapters: () -> Void

    var body: some View {
        Row(title: Strings.networkLabel) {
            VStack(alignment: .leading, spacing: 2) {
                Text(network.name)
                    .foregroundStyle(
                        network.isDown
                            ? AnyShapeStyle(Tokens.statusDownForeground) : AnyShapeStyle(.primary)
                    )
                if !network.detail.isEmpty {
                    caption(network.detail)
                }
                if let warning = network.warning {
                    Label(warning, systemImage: "exclamationmark.triangle.fill")
                        .font(.caption)
                        .foregroundStyle(Tokens.statusBypassedForeground)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let enforcement = network.enforcement {
                    caption(enforcement)
                }
                if let apps = network.apps {
                    Text(apps)
                        .font(.caption.weight(.semibold))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(network.accessibleName)
            .announced(network.alert)
        } action: {
            Button(Strings.adaptersButton, action: openAdapters)
                .capsuleButton()
                .accessibilityLabel(Strings.showAdapters)
        }
    }

    private func caption(_ text: String) -> some View {
        Text(text)
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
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
        .padding(.leading, 16)
        .padding(.trailing, 10)
        .padding(.vertical, 8)
        .frame(minHeight: 58)
        .accessibilityElement(children: .contain)
    }
}

/// An inline banner, announced as it appears unless it is a neutral note, which shows on every
/// visit. GrouPN's own status colors stand in for the native severity colors, which SwiftUI on
/// macOS has no banner for (design D017 allows either).
struct Banner<Action: View>: View {
    enum Kind {
        case error
        case warning
        case success
        /// A neutral note, such as what a saved list shows.
        case info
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
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(background))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(foreground))
        .accessibilityElement(children: .combine)
        .announced(kind == .info ? "" : text)
    }

    private var symbol: String {
        switch kind {
        case .error: "exclamationmark.circle.fill"
        case .warning: "exclamationmark.triangle.fill"
        case .success: "checkmark.circle.fill"
        case .info: "info.circle.fill"
        }
    }

    private var foreground: Color {
        switch kind {
        case .error: Tokens.statusDownForeground
        case .warning: Tokens.statusBypassedForeground
        case .success: Tokens.tunnelForeground
        case .info: Tokens.borderControl
        }
    }

    private var background: Color {
        switch kind {
        case .error: Tokens.statusDownBackground
        case .warning: Tokens.statusBypassedBackground
        case .success, .info: Color(nsColor: .controlBackgroundColor)
        }
    }
}

extension Banner where Action == EmptyView {
    init(text: String, kind: Kind) {
        self.init(text: text, kind: kind) { EmptyView() }
    }
}
