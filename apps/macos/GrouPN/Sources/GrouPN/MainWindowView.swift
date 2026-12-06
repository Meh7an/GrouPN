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
}

/// The main window: 400 points wide, as on Windows; only its height changes.
struct MainWindowView: View {
    let shell: ShellModel

    var body: some View {
        page
            .frame(width: Layout.windowWidth)
            .frame(minHeight: Layout.windowMinHeight, maxHeight: .infinity, alignment: .top)
            .toolbar { toolbar }
            .navigationTitle(ProductInfo.name)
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
            FirstRunView(model: shell.firstRun, heading: shell.heading)
        case .main:
            switch shell.view {
            case .status: StatusView(status: shell.status, editRules: shell.showRules)
            case .peers: PeersView(shell: shell)
            case .services: ServicesView(shell: shell)
            case .rules: RulesView(rules: shell.rules)
            }
        case .peerDetail:
            if let detail = shell.lan.detail {
                PeerDetailView(shell: shell, detail: detail)
            }
        case .localServices:
            LocalServicesView(local: shell.local)
        case .admin:
            AdminView(admin: shell.admin)
        }
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        if shell.isBackVisible {
            ToolbarItem(placement: .navigation) {
                Button {
                    shell.back()
                } label: {
                    Label(Strings.back, systemImage: "chevron.backward")
                }
                .help(Strings.back)
                .keyboardShortcut(.cancelAction)
            }
        }
        if shell.isSwitcherVisible {
            ToolbarItem(placement: .principal) {
                ViewSwitcher(shell: shell)
            }
            ToolbarItem(placement: .primaryAction) {
                Menu {
                    Button(Strings.moreImportBundle) {
                        shell.showImport()
                    }
                    // Diagnostics arrives in M6.1.
                    Button(Strings.moreDiagnostics) {}
                        .disabled(true)
                    Button(Strings.moreAdmin) {
                        Task { await shell.showAdmin() }
                    }
                } label: {
                    Label(Strings.more, systemImage: "ellipsis.circle")
                }
                .help(Strings.more)
            }
        }
    }
}

/// The segmented view switcher (DESIGN.md, macOS navigation).
private struct ViewSwitcher: View {
    let shell: ShellModel

    var body: some View {
        Picker(Strings.views, selection: selection) {
            ForEach(ShellView.allCases) { view in
                Text(view.title).tag(view)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .fixedSize()
    }

    private var selection: Binding<ShellView> {
        Binding {
            shell.view
        } set: { view in
            shell.showView(view)
        }
    }
}
