import GrouPNCore
import SwiftUI

/// The Peers view (design/screens/ScreenAllPeers.dc.html): search, "7 peers on 2 hubs · 6
/// online", what a hub that is not listed as usual needs said, and one row per device, which
/// opens its page.
struct PeersView: View {
    let shell: ShellModel

    private var lan: LanModel { shell.lan }

    var body: some View {
        if lan.peersState != .ready {
            LanMessageView(shell: shell, message: lan.peersMessage)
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
                    if let link = lan.hubsLink {
                        ChangeHubLink(title: link, action: shell.showHubs)
                    }
                    RefreshButton(lan: lan)
                }
                StaleErrorBanner(error: lan.stalePeersError)
                ForEach(peers.notices) { HubNoticeView(notice: $0) }
            }
            .padding(Layout.margin)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if peers.isEmpty {
                        EmptyText(title: Strings.peersEmptyTitle, text: Strings.peersEmptyBody)
                    } else if peers.isNoMatch {
                        Text(peers.noMatchText)
                            .padding(.vertical, 8)
                    } else if !peers.rows.isEmpty {
                        Card {
                            ForEach(peers.rows) { row in
                                if row.id != peers.rows.first?.id {
                                    Divider().padding(.leading, 36)
                                }
                                PeerRowButton(row: row) { shell.openPeer(row.id) }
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

/// "office can't be reached" with what that means for its peers, under the count.
private struct HubNoticeView: View {
    let notice: HubNotice

    private var ink: Color {
        notice.isWarning ? Tokens.statusDownForeground : .primary
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: notice.isWarning ? "exclamationmark.triangle" : "info.circle")
                .foregroundStyle(ink)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 0) {
                Text(notice.title)
                    .fontWeight(.semibold)
                    .foregroundStyle(ink)
                Text(notice.body)
                    .foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}

/// One device in the list: presence by shape (filled, dotted or hollow) and words, never color
/// alone, and its addresses, each after its hub's name where hubs are named.
private struct PeerRowButton: View {
    /// How wide a hub's name may get beside an address before it wraps.
    private static let hubNameWidth: CGFloat = 88

    let row: PeerRow
    let open: () -> Void

    var body: some View {
        Button(action: open) {
            HStack(spacing: 12) {
                PresenceDot(presence: row.presence)
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.name)
                        .font(.body.weight(.semibold))
                    Text(row.line)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.leading)
                    if let also = row.also {
                        Text(also)
                            .font(.caption)
                            .multilineTextAlignment(.leading)
                    }
                }
                Spacer(minLength: 8)
                addresses
                    .layoutPriority(1)
                Image(systemName: "chevron.forward")
                    .foregroundStyle(.tertiary)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        // The button stays the element: one made in its place has no press action.
        .accessibilityLabel(row.accessibleName)
    }

    private var addresses: some View {
        VStack(alignment: .trailing, spacing: 2) {
            ForEach(row.addresses, id: \.address) { shown in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    if let hub = shown.hub {
                        Text(hub)
                            .font(.caption)
                            .multilineTextAlignment(.trailing)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: Self.hubNameWidth, alignment: .trailing)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    Text(shown.address)
                        .font(.body.monospaced())
                        .monospacedDigit()
                }
            }
            if let more = row.more {
                Text(more)
                    .font(.caption)
            }
        }
        .foregroundStyle(.secondary)
    }
}

/// Online is a filled dot, unknown a dotted ring, offline a solid one.
struct PresenceDot: View {
    let presence: PresenceKind

    private var ring: StrokeStyle {
        presence == .unknown
            ? StrokeStyle(lineWidth: 2, lineCap: .round, dash: [0, 3.5]) : StrokeStyle(lineWidth: 2)
    }

    var body: some View {
        Circle()
            .fill(presence == .online ? Tokens.tunnelFill : Color.clear)
            .overlay(
                Circle()
                    .strokeBorder(
                        presence == .online ? Tokens.tunnelFill : Tokens.routeDirect, style: ring
                    )
            )
            .frame(width: 12, height: 12)
            .accessibilityHidden(true)
    }
}

/// A peer's page (design/screens/ScreenAllPeers.dc.html): presence, addresses, published subnets
/// and services; a phone with the sing-box app gets a note instead of services.
struct PeerDetailView: View {
    let shell: ShellModel
    let detail: PeerDetailModel

    private var lan: LanModel { shell.lan }

    var body: some View {
        if lan.peersState != .ready {
            LanMessageView(shell: shell, message: lan.peersMessage)
        } else {
            VStack(spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        StaleErrorBanner(error: lan.stalePeersError)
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
        if detail.entries.isEmpty {
            oneAddress
            PeerNamesView(lan: lan, detail: detail)
            subnets
        } else {
            addressPerHub
            PeerNamesView(lan: lan, detail: detail)
        }
        if detail.isPhoneNoteVisible {
            Text(Strings.phoneNote)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        if detail.isServicesVisible || detail.servicesNote != nil {
            VStack(alignment: .leading, spacing: 8) {
                Text(detail.servicesTitle)
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                if let note = detail.servicesNote {
                    Text(note)
                        .foregroundStyle(.secondary)
                } else if detail.isNoServicesVisible {
                    Text(detail.noServicesText)
                        .foregroundStyle(.secondary)
                } else {
                    ServiceRows(lan: lan, rows: detail.services)
                }
            }
        }
    }

    /// Where several hubs list peers: an entry per address, with the subnets under them.
    private var addressPerHub: some View {
        Card {
            ForEach(detail.entries) { entry in
                if entry.id != detail.entries.first?.id {
                    Divider().padding(.leading, 12)
                }
                HStack(spacing: 12) {
                    CaptionedValue(label: entry.label, value: entry.address, note: entry.state)
                    Spacer(minLength: 0)
                    Button(Strings.actionCopy) {
                        Task { await lan.copyAddress(entry.address) }
                    }
                    .accessibilityLabel(entry.copyName)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
            }
            ForEach(detail.subnets) { group in
                Divider().padding(.leading, 12)
                CaptionedValue(
                    label: group.label,
                    value: group.subnets.joined(separator: "\n"),
                    note: group.hint
                )
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
            }
        }
    }

    private var oneAddress: some View {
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
    }

    private var subnets: some View {
        ForEach(detail.subnets) { group in
            VStack(alignment: .leading, spacing: 4) {
                Text(group.label)
                    .font(.headline)
                ForEach(group.subnets, id: \.self) { subnet in
                    Text(subnet)
                        .font(.body.monospaced())
                        .textSelection(.enabled)
                }
                Text(group.hint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }
}

/// The names that lead to the peer (design/screens/ScreenPeerNamesMacLinux.dc.html), each with Copy
/// and a menu that also copies the full name, and when that one is needed.
private struct PeerNamesView: View {
    let lan: LanModel
    let detail: PeerDetailModel

    var body: some View {
        if let names = detail.names {
            VStack(alignment: .leading, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(Strings.peerNames)
                        .font(.headline)
                        .accessibilityAddTraits(.isHeader)
                    caption(names.intro)
                }
                Card {
                    ForEach(names.rows) { row in
                        if row.id != names.rows.first?.id {
                            Divider().padding(.leading, 12)
                        }
                        rowView(row)
                    }
                }
                if let clash = names.clash {
                    caption(clash)
                }
            }
        }
    }

    private func caption(_ text: String) -> some View {
        Text(text)
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func rowView(_ row: PeerNameRow) -> some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                    .fontWeight(.semibold)
                    .fixedSize(horizontal: false, vertical: true)
                caption(row.note)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 0)
            Button(Strings.actionCopy) { copy(row.name) }
                .accessibilityLabel(row.copyName)
            IconMenu(name: row.optionsName) { items(row) }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .contextMenu { items(row) }
    }

    @ViewBuilder private func items(_ row: PeerNameRow) -> some View {
        Button(Strings.copyShortName) { copy(row.name) }
        Button {
            copy(row.fullName)
        } label: {
            Text(Strings.copyFullName)
            Text(row.fullName)
        }
    }

    private func copy(_ name: String) {
        Task { await lan.copyName(name) }
    }
}

/// A caption over a value in fixed-width digits, with a line under it, read as one element.
private struct CaptionedValue: View {
    let label: String
    let value: String
    let note: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .font(.caption)
                .foregroundStyle(.secondary)
            Text(value)
                .font(.body.monospaced())
                .textSelection(.enabled)
            Text(note)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}

/// The Services view (design/screens/ScreenServices.dc.html): the peers' services grouped by
/// peer, an All or Reachable filter, and the way to this device's own services.
struct ServicesView: View {
    let shell: ShellModel

    private var lan: LanModel { shell.lan }

    var body: some View {
        if lan.services.isMessageVisible {
            LanMessageView(shell: shell, message: lan.servicesMessage)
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
                StaleErrorBanner(error: lan.hasStaleError ? lan.error : nil)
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
    let message: MessagePage

    var body: some View {
        VStack(spacing: 12) {
            Spacer()
            if message.isLoading {
                ProgressView()
            }
            if !message.title.isEmpty {
                Text(message.title)
                    .font(.title3.weight(.semibold))
                    .multilineTextAlignment(.center)
                    .accessibilityAddTraits(.isHeader)
            }
            Text(message.body)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if message.isConnectVisible {
                Button(Strings.actionConnect) {
                    Task { await shell.status.performHeroAction() }
                }
                .prominentButton(tint: Tokens.tunnelFill)
            }
            if message.isSwitchToLanVisible {
                Button(Strings.switchToLan) {
                    Task { await shell.status.selectProfile(.lan) }
                }
                .disabled(!shell.status.canSwitch)
            }
            if message.isTryAgainVisible {
                Button(Strings.tryAgain) {
                    Task { await shell.lan.refresh() }
                }
            }
            if message.isConnectVisible || message.isSwitchToLanVisible,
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
    let error: String?

    var body: some View {
        if let error {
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
