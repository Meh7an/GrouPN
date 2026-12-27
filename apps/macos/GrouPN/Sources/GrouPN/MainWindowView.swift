import GrouPNCore
import SwiftUI

extension ShellView {
    var title: String {
        switch self {
        case .status: Strings.viewStatus
        case .peers: Strings.viewPeers
        case .services: Strings.viewServices
        case .rules: Strings.viewRules
        }
    }

    /// Command-1 to Command-4.
    var shortcut: KeyEquivalent {
        KeyEquivalent(Character(String(rawValue + 1)))
    }

    var symbol: String {
        switch self {
        case .status: "power"
        case .peers: "person.2"
        case .services: "server.rack"
        case .rules: "list.bullet"
        }
    }
}

/// The main window: 400 points wide, as on Windows; only its height changes.
struct MainWindowView: View {
    let shell: ShellModel

    var body: some View {
        VStack(spacing: 0) {
            if shell.isReconnectingToService {
                ReconnectingNote()
            }
            page
                .capsuleButton()
                .disabled(shell.isReconnectingToService)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if shell.isSwitcherVisible {
                ViewSwitcher(shell: shell)
                    .padding([.horizontal, .bottom], Layout.margin)
            }
        }
        .frame(width: Layout.windowWidth)
        .frame(minHeight: Layout.windowMinHeight, maxHeight: .infinity, alignment: .top)
        .toolbar { toolbar }
        .navigationTitle(ProductInfo.name)
        .onChange(of: shell.hubs.announcement) { _, news in say(news) }
        .onChange(of: shell.lan.announcement) { _, news in say(news) }
    }

    private func say(_ news: HubAnnouncement?) {
        guard let news else { return }
        // Low, so it waits for the state title the hero may announce at the same moment.
        var message = AttributedString(news.text)
        message.accessibilitySpeechAnnouncementPriority = .low
        AccessibilityNotification.Announcement(message).post()
    }

    @ViewBuilder private var page: some View {
        switch shell.page {
        case .starting:
            VStack(spacing: 12) {
                ProgressView()
                Text(Strings.starting)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .unreachable:
            UnreachableView(shell: shell)
        case .firstRun, .importBundle:
            FirstRunView(model: shell.firstRun, heading: shell.heading, cancel: shell.back)
        case .main:
            switch shell.view {
            case .status:
                StatusView(
                    status: shell.status,
                    ownName: shell.lan.ownName,
                    selectedHub: shell.hubs.selected?.id,
                    openHubs: shell.showHubs,
                    editRules: shell.showRules,
                    openDiagnostics: shell.showDiagnostics,
                    openServices: shell.showServices,
                    openAdapters: shell.showAdapters
                )
            case .peers: PeersView(shell: shell)
            case .services: ServicesView(shell: shell)
            case .rules: RulesView(rules: shell.rules, appAdapters: shell.appAdapters)
            }
        case .hubs:
            HubsView(shell: shell)
        case .peerDetail:
            if let detail = shell.lan.detail {
                PeerDetailView(shell: shell, detail: detail)
            }
        case .localServices:
            LocalServicesView(local: shell.local)
        case .admin:
            AdminView(
                admin: shell.admin, knowsNames: shell.lan.knowsNames, changeHub: shell.showHubs
            )
        case .diagnostics:
            DiagnosticsView(diagnostics: shell.diagnostics)
        case .adapters:
            AdaptersView(adapters: shell.adapters, appAdapters: shell.appAdapters)
        }
    }

    /// Each button has its name twice: with macOS 26's look a toolbar drops the label's text, and
    /// VoiceOver then finds only the tooltip.
    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        if shell.isBackVisible {
            ToolbarItem(placement: .navigation) {
                Button {
                    shell.back()
                } label: {
                    Label(Strings.back, systemImage: "chevron.backward")
                }
                .help(Strings.back)
                .accessibilityLabel(Strings.back)
                .keyboardShortcut(.cancelAction)
            }
        }
        if shell.page == .hubs {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    shell.showAddHub()
                } label: {
                    Label(Strings.addHub, systemImage: "plus")
                }
                .help(Strings.addHub)
                .accessibilityLabel(Strings.addHub)
                .disabled(!shell.hubs.canAdd)
            }
        }
        if shell.isSwitcherVisible {
            ToolbarItem(placement: .primaryAction) {
                Menu {
                    Button(Strings.hubsTitle) {
                        shell.showHubs()
                    }
                    .disabled(!shell.canShowHubs)
                    Button(Strings.moreImportBundle) {
                        shell.showImport()
                    }
                    Button(Strings.moreDiagnostics) {
                        shell.showDiagnostics()
                    }
                    .disabled(!shell.canShowDiagnostics)
                    Button(Strings.adaptersMenu) {
                        shell.showAdapters()
                    }
                    Button(Strings.moreAdmin) {
                        Task { await shell.showAdmin() }
                    }
                } label: {
                    Label(Strings.more, systemImage: "ellipsis")
                }
                .menuIndicator(.hidden)
                .help(Strings.more)
                .accessibilityLabel(Strings.more)
            }
        }
    }
}

/// The reconnect grace's one-line note above the last status, announced once as it appears.
private struct ReconnectingNote: View {
    var body: some View {
        HStack(spacing: 8) {
            ProgressView()
                .controlSize(.small)
            Text(Strings.reconnectingToService)
                .foregroundStyle(.secondary)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, Layout.margin)
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
        .onAppear {
            AccessibilityNotification.Announcement(Strings.reconnectingToService).post()
        }
    }
}

/// The view switcher (DESIGN.md, macOS navigation): a floating glass bar at the window's
/// bottom, each view's symbol over its name, the current one in a tunnel-tinted capsule.
/// Pages scroll under it; macOS 15 draws a material capsule in place of the glass.
private struct ViewSwitcher: View {
    let shell: ShellModel

    @Namespace private var highlight
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var bounces: [ShellView: Int] = [:]

    var body: some View {
        HStack(spacing: 2) {
            ForEach(ShellView.allCases) { view in
                tab(view)
            }
        }
        .background {
            Capsule()
                .fill(Tokens.tunnelForeground.opacity(0.2))
                .matchedGeometryEffect(id: shell.view, in: highlight, isSource: false)
        }
        .padding(4)
        .glassBar()
        .animation(reduceMotion ? nil : .snappy(duration: 0.32), value: shell.view)
        .onChange(of: shell.view) { _, view in
            bounces[view, default: 0] += 1
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Strings.views)
    }

    private func tab(_ view: ShellView) -> some View {
        let isCurrent = shell.view == view
        return Button {
            shell.showView(view)
        } label: {
            VStack(spacing: 3) {
                Image(systemName: view.symbol)
                    .font(.system(size: 17, weight: .medium))
                    .frame(height: 20)
                    .symbolEffect(.bounce, value: reduceMotion ? 0 : bounces[view, default: 0])
                Text(view.title)
                    .font(.system(size: 11, weight: isCurrent ? .semibold : .regular))
            }
            .frame(maxWidth: .infinity, minHeight: 52)
            .foregroundStyle(
                isCurrent ? AnyShapeStyle(Tokens.tunnelForeground) : AnyShapeStyle(.primary)
            )
            .matchedGeometryEffect(id: view, in: highlight, isSource: true)
            .contentShape(Capsule())
        }
        .buttonStyle(GlassSegmentStyle())
        .accessibilityLabel(view.title)
        .accessibilityAddTraits(isCurrent ? .isSelected : [])
    }
}
