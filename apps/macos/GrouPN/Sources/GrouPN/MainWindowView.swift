import AppKit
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
            case .status, .rules: StatusView(status: shell.status)
            case .peers: PeersView(shell: shell)
            case .services: ServicesView(shell: shell)
            }
        case .peerDetail:
            if let detail = shell.lan.detail {
                PeerDetailView(shell: shell, detail: detail)
            }
        case .localServices:
            LocalServicesView(local: shell.local)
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
                    // Diagnostics arrives in M6.1 and Admin in M5.7.
                    Button(Strings.moreDiagnostics) {}
                        .disabled(true)
                    Button(Strings.moreAdmin) {}
                        .disabled(true)
                } label: {
                    Label(Strings.more, systemImage: "ellipsis.circle")
                }
                .help(Strings.more)
            }
        }
    }
}

/// The segmented view switcher. SwiftUI's segmented Picker cannot disable one segment, so
/// this is AppKit's control, which can.
private struct ViewSwitcher: NSViewRepresentable {
    let shell: ShellModel

    func makeCoordinator() -> Coordinator {
        Coordinator(shell: shell)
    }

    func makeNSView(context: Context) -> NSSegmentedControl {
        let control = NSSegmentedControl(
            labels: ShellView.allCases.map(\.title),
            trackingMode: .selectOne,
            target: context.coordinator,
            action: #selector(Coordinator.picked(_:))
        )
        for view in ShellView.allCases {
            control.setEnabled(shell.isViewAvailable(view), forSegment: view.rawValue)
        }
        return control
    }

    func updateNSView(_ control: NSSegmentedControl, context: Context) {
        control.selectedSegment = shell.view.rawValue
        control.setAccessibilityLabel(shell.view.title)
    }

    @MainActor
    final class Coordinator: NSObject {
        let shell: ShellModel

        init(shell: ShellModel) {
            self.shell = shell
        }

        @objc func picked(_ control: NSSegmentedControl) {
            guard let view = ShellView(rawValue: control.selectedSegment) else { return }
            shell.showView(view)
            control.selectedSegment = shell.view.rawValue
        }
    }
}
