import GrouPNCore
import SwiftUI

/// The Peers view (design/screens/ScreenPeers.dc.html): search, "5 peers · 4 online", and one
/// row per peer, which opens the peer's page.
struct PeersView: View {
    let shell: ShellModel

    private var lan: LanModel { shell.lan }

    var body: some View {
        if lan.isMessageVisible {
            LanMessageView(shell: shell)
        } else {
            list
        }
    }

    private var list: some View {
        @Bindable var peers = lan.peers
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                GlassSearchField(prompt: Strings.searchPeers, text: $peers.query)
                HStack {
                    Text(peers.countLine)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                    if lan.hubName != nil {
                        ChangeHubLink(action: shell.showHubs)
                    }
                    RefreshButton(lan: lan)
                }
                StaleErrorBanner(lan: lan)
            }
            .padding(Layout.margin)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if peers.isEmpty {
                        EmptyText(title: Strings.peersEmptyTitle, text: Strings.peersEmptyBody)
                    } else if peers.isNoMatch {
                        Text(peers.noMatchText)
                            .padding(.vertical, 8)
                    } else {
                        Card {
                            ForEach(peers.rows) { row in
                                if row.id != peers.rows.first?.id {
                                    Divider().padding(.leading, 36)
                                }
                                PeerRowButton(row: row) { shell.openPeer(row.name) }
                            }
                        }
                        .accessibilityElement(children: .contain)
                        .accessibilityLabel(Strings.peersListName)
                    }
                }
                .padding([.horizontal, .bottom], Layout.margin)
            }
            NoticeBanner(lan: lan)
        }
    }
}

/// One peer in the list: presence by shape (filled or hollow) and words, never color alone.
private struct PeerRowButton: View {
    let row: PeerRow
    let open: () -> Void

    var body: some View {
        Button(action: open) {
            HStack(spacing: 12) {
                PresenceDot(isOnline: row.isOnline)
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.name)
                        .font(.body.weight(.semibold))
                    Text(row.line)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.leading)
                }
                Spacer(minLength: 8)
                Text(row.address)
                    .font(.body.monospaced())
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                Image(systemName: "chevron.forward")
                    .foregroundStyle(.tertiary)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.accessibleName)
        .accessibilityAddTraits(.isButton)
    }
}

/// Online is a filled dot, offline a hollow one.
struct PresenceDot: View {
    let isOnline: Bool

    var body: some View {
        Circle()
            .fill(isOnline ? Tokens.tunnelFill : Color.clear)
            .overlay(
                Circle()
                    .strokeBorder(isOnline ? Tokens.tunnelFill : Tokens.routeDirect, lineWidth: 2)
            )
            .frame(width: 12, height: 12)
            .accessibilityHidden(true)
    }
}

/// A peer's page (design/screens/ScreenPeers.dc.html): presence, address, published subnets
/// and services; a phone gets the phone note instead of services.
struct PeerDetailView: View {
    let shell: ShellModel
    let detail: PeerDetailModel

    private var lan: LanModel { shell.lan }

    var body: some View {
        if lan.isMessageVisible {
            LanMessageView(shell: shell)
        } else {
            VStack(spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        StaleErrorBanner(lan: lan)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(detail.name)
                                .font(.title.weight(.semibold))
                                .accessibilityAddTraits(.isHeader)
                            Text(detail.subtitle)
                                .foregroundStyle(.secondary)
                        }
                        if detail.isGone {
                            Banner(text: detail.goneText, kind: .warning)
                        } else {
                            details
                        }
                    }
                    .padding(Layout.margin)
                }
                NoticeBanner(lan: lan)
            }
        }
    }

    @ViewBuilder private var details: some View {
        Card {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(Strings.peerAddress)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Text(detail.address)
                        .font(.body.monospaced())
                        .textSelection(.enabled)
                }
                Spacer()
                IconButton(Strings.copyAddress, systemImage: "doc.on.doc") {
                    Task { await lan.copyAddress(detail.address) }
                }
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 52)
            if let path = detail.path {
                Divider().padding(.leading, 12)
                VStack(alignment: .leading, spacing: 2) {
                    Text(Strings.peerPath)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Text(path)
                }
                .padding(.horizontal, 12)
                .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                .accessibilityElement(children: .combine)
            }
        }
        if detail.hasSubnets {
            VStack(alignment: .leading, spacing: 4) {
                Text(detail.subnetsLabel)
                    .font(.headline)
                ForEach(detail.subnets, id: \.self) { subnet in
                    Text(subnet)
                        .font(.body.monospaced())
                        .textSelection(.enabled)
                }
                Text(detail.subnetHint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        if detail.isPhone {
            Text(Strings.phoneNote)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        if detail.isServicesVisible {
            VStack(alignment: .leading, spacing: 8) {
                Text(Strings.peerServices)
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                if detail.isNoServicesVisible {
                    Text(detail.noServicesText)
                        .foregroundStyle(.secondary)
                } else {
                    ServiceRows(lan: lan, rows: detail.services)
                }
            }
        }
    }
}

/// The Services view (design/screens/ScreenServices.dc.html): the peers' services grouped by
/// peer, an All or Reachable filter, and the way to this device's own services.
struct ServicesView: View {
    let shell: ShellModel

    private var lan: LanModel { shell.lan }

    var body: some View {
        if lan.services.isMessageVisible {
            LanMessageView(shell: shell)
        } else {
            list
        }
    }

    private var list: some View {
        @Bindable var services = lan.services
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    GlassSegmentedPicker(
                        name: Strings.servicesFilterName,
                        values: [ServicesModel.Filter.all, .reachable],
                        label: { $0 == .all ? services.allLabel : services.reachableLabel },
                        selection: $services.filter,
                        minSegmentWidth: 72
                    )
                    .fixedSize()
                    Spacer()
                    RefreshButton(lan: lan)
                }
                if let count = services.countLine {
                    HStack {
                        Text(count)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Spacer()
                        ChangeHubLink(action: shell.showHubs)
                    }
                }
                StaleErrorBanner(lan: lan)
                if services.isSavedList {
                    Banner(text: lan.savedNote, kind: .info)
                }
                if let error = lan.levelError {
                    Banner(text: error, kind: .error)
                }
            }
            .padding(Layout.margin)
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if services.isEmpty {
                        EmptyText(
                            title: Strings.servicesEmptyTitle,
                            text: Strings.servicesEmptyBody
                        )
                        Button(Strings.announceFromDevice) { shell.showLocalServices() }
                    } else if services.isNoneReachable {
                        Text(Strings.noneReachable)
                    }
                    ForEach(services.groups) { group in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(group.heading)
                                .font(.headline)
                                .accessibilityAddTraits(.isHeader)
                            ServiceRows(lan: lan, rows: group.rows)
                        }
                    }
                    LocalServicesLink(shell: shell)
                }
                .padding([.horizontal, .bottom], Layout.margin)
            }
            NoticeBanner(lan: lan)
        }
    }
}

/// Services in a card, each with its state and one action.
private struct ServiceRows: View {
    let lan: LanModel
    let rows: [ServiceRow]

    var body: some View {
        Card {
            ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                if index > 0 {
                    Divider().padding(.leading, 12)
                }
                ServiceRowView(lan: lan, row: row)
            }
        }
    }
}

/// One service: "TCP 445 · Reachable", a note for one the last check did not reach, its access
/// level, its button (Copy, Open in Browser or Check Again) and its More menu, which sets this
/// device's level, for the selected hub only where there are several. Right-click offers Copy and
/// Open as well.
private struct ServiceRowView: View {
    let lan: LanModel
    let row: ServiceRow

    var body: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                Text(row.detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if let note = row.note {
                    Text(note)
                        .font(.caption)
                        .foregroundStyle(Tokens.statusDownForeground)
                }
                Text(row.accessLine)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibleName)
            Spacer(minLength: 8)
            if row.reach == .checking {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityHidden(true)
            }
            if row.hasAction {
                Button(row.actionLabel) {
                    Task { await lan.performAction(row) }
                }
                .accessibilityLabel(row.actionName)
            }
            IconMenu(name: row.moreName, systemImage: "ellipsis", size: iconButtonSize) {
                Picker(Strings.accessMenuHeading, selection: level) {
                    ForEach(LevelChoice.all) { choice in
                        Text(row.label(choice)).tag(choice)
                    }
                }
                .pickerStyle(.inline)
                if let hub = lan.hubName {
                    Divider()
                    Toggle(Strings.levelOnlyWhileSelected(hub), isOn: hubOnly)
                        .disabled(row.levelChoice == .byDefault)
                }
            }
            .disabled(lan.isChangingLevel)
            .accessibilityValue(row.label(row.levelChoice))
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 52)
        .contextMenu {
            if row.hasAction {
                Button(row.copyLabel) {
                    Task { await lan.copyService(row) }
                }
            }
            if row.link != nil {
                Button(Strings.actionOpen) {
                    Task { await lan.openService(row) }
                }
            }
        }
    }

    private var level: Binding<LevelChoice> {
        Binding {
            row.levelChoice
        } set: { choice in
            Task { say(await lan.setLevel(row, choice)) }
        }
    }

    private var hubOnly: Binding<Bool> {
        Binding {
            row.isForHub
        } set: { isHubOnly in
            Task { say(await lan.setHubOnly(row, isHubOnly)) }
        }
    }

    private func say(_ level: String?) {
        if let level {
            AccessibilityNotification.Announcement(level).post()
        }
    }
}

/// The Services view's link to this device's services: "This device's services · 1 announced".
struct LocalServicesLink: View {
    let shell: ShellModel

    var body: some View {
        Button {
            shell.showLocalServices()
        } label: {
            HStack {
                Text(shell.local.linkLabel)
                Spacer()
                Image(systemName: "chevron.forward")
                    .foregroundStyle(.tertiary)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .groupedCard()
        .disabled(!shell.canShowLocalServices)
    }
}

/// What a LAN page shows instead of its lists: not connected, the Internet profile, loading, or
/// a first read that failed, each with its way forward.
struct LanMessageView: View {
    let shell: ShellModel

    private var lan: LanModel { shell.lan }

    var body: some View {
        VStack(spacing: 12) {
            Spacer()
            if lan.isLoading {
                ProgressView()
            }
            if !lan.messageTitle.isEmpty {
                Text(lan.messageTitle)
                    .font(.title3.weight(.semibold))
                    .multilineTextAlignment(.center)
                    .accessibilityAddTraits(.isHeader)
            }
            Text(lan.messageBody)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if lan.isConnectVisible {
                Button(Strings.actionConnect) {
                    Task { await shell.status.performHeroAction() }
                }
                .prominentButton(tint: Tokens.tunnelFill)
            }
            if lan.isSwitchToLanVisible {
                Button(Strings.switchToLan) {
                    Task { await shell.status.selectProfile(.lan) }
                }
                .disabled(!shell.status.canSwitch)
            }
            if lan.isTryAgainVisible {
                Button(Strings.tryAgain) {
                    Task { await lan.refresh() }
                }
            }
            if lan.isConnectVisible || lan.isSwitchToLanVisible,
                let error = shell.status.actionError
            {
                Text(error)
                    .font(.callout)
                    .foregroundStyle(Tokens.statusDownForeground)
                    .multilineTextAlignment(.center)
            }
            Spacer()
            if shell.isServicesViewShown {
                LocalServicesLink(shell: shell)
            }
        }
        .padding(Layout.margin)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// Reads the lists again; the arrow turns into a spinner while a read is on its way.
struct RefreshButton: View {
    let lan: LanModel

    var body: some View {
        IconButton(name: Strings.refresh) {
            Task { await lan.refresh() }
        } icon: {
            if lan.isRefreshing {
                ProgressView()
                    .controlSize(.small)
            } else {
                Image(systemName: "arrow.clockwise")
            }
        }
    }
}

/// A read that failed while the lists from an earlier one still show.
private struct StaleErrorBanner: View {
    let lan: LanModel

    var body: some View {
        if lan.hasStaleError, let error = lan.error {
            Banner(text: error, kind: .warning)
        }
    }
}

/// "Copied 10.66.0.24:445" for a moment after an action, announced as it appears.
struct NoticeBanner: View {
    let lan: LanModel

    var body: some View {
        if let notice = lan.notice {
            Banner(text: notice, kind: .success)
                .padding(Layout.margin)
        }
    }
}

/// An empty page's title and text.
struct EmptyText: View {
    let title: String
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(.headline)
            Text(text)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 8)
    }
}

/// Rows in one rounded box, as the Status view's info card.
struct Card<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .groupedCard()
    }
}
