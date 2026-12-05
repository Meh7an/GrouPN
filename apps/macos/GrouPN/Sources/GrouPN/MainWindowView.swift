import AppKit
import GrouPNCore
import SwiftUI

/// The four views of the switcher. Peers, Services and Rules arrive in M5.2 to M5.5 and show
/// disabled until then.
enum MainView: Int, CaseIterable, Identifiable {
    case status
    case peers
    case services
    case rules

    var id: Int { rawValue }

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
            StatusView(status: shell.status)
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
                ViewSwitcher(selected: .status)
            }
            ToolbarItem(placement: .primaryAction) {
                Menu {
                    Button(Strings.moreImportBundle) {
                        shell.showImport()
                    }
                    // Diagnostics arrives in M6.1 and Admin in M5.4.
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
    let selected: MainView

    func makeNSView(context: Context) -> NSSegmentedControl {
        let control = NSSegmentedControl(
            labels: MainView.allCases.map(\.title),
            trackingMode: .selectOne,
            target: nil,
            action: nil
        )
        for view in MainView.allCases {
            control.setEnabled(view == .status, forSegment: view.rawValue)
        }
        control.selectedSegment = selected.rawValue
        control.setAccessibilityLabel(Strings.viewStatus)
        return control
    }

    func updateNSView(_ control: NSSegmentedControl, context: Context) {
        control.selectedSegment = selected.rawValue
    }
}
