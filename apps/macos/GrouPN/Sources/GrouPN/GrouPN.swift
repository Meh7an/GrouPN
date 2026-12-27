import AppKit
import GrouPNCore
import MenuBarExtraAccess
import SwiftUI

/// The menu-bar app: a MenuBarExtra holding the Status content, a main window opened from it,
/// and the Settings scene. The agent's status stream runs for as long as the app does.
@main
struct GrouPNApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @State private var isPopoverPresented = false

    var body: some Scene {
        MenuBarExtra {
            PopoverView(shell: AppState.shared.shell, isPresented: $isPopoverPresented)
        } label: {
            MenuBarLabel(status: AppState.shared.shell.status)
        }
        // MenuBarExtraAccess extends MenuBarExtra itself, so it must be the first modifier. Its
        // status item carries the right-click menu.
        .menuBarExtraAccess(isPresented: $isPopoverPresented) { statusItem in
            TrayContextMenu.shared.attach(to: statusItem)
        }
        .menuBarExtraStyle(.window)

        Window(ProductInfo.name, id: WindowFronting.windowID) {
            MainWindowView(shell: AppState.shared.shell)
        }
        // The login start leaves the window closed, even if it was open at logout.
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .defaultSize(width: Layout.windowWidth, height: Layout.windowDefaultHeight)
        .windowResizability(.contentSize)
        .commands {
            AppCommands(shell: AppState.shared.shell)
        }

        Settings {
            SettingsView(
                updates: AppState.shared.updates,
                localNetwork: AppState.shared.shell.localNetwork
            )
        }
    }
}

/// The models and the status stream, shared by the popover and the window.
@MainActor
final class AppState {
    static let shared = AppState()

    let shell: ShellModel
    let updates: UpdatesModel
    private var running: Task<Void, Never>?

    private init() {
        let gateway = SocketAgentGateway(socketPath: AgentSocket.forThisProcess())
        updates = UpdatesModel(gateway: gateway)
        shell = ShellModel(
            gateway: gateway,
            status: StatusModel(
                gateway: gateway,
                clipboard: Pasteboard(),
                adapterNames: AdapterNames(load: SystemInterfaceNames.load)
            ),
            firstRun: FirstRunModel(gateway: gateway),
            lan: LanModel(gateway: gateway, clipboard: Pasteboard(), launcher: Browser()),
            rules: RulesModel(
                gateway: gateway,
                picker: RulesFilePicker(),
                saver: ExportedFileSaver(),
                apps: WorkspaceAppCatalog()
            ),
            admin: AdminModel(
                gateway: gateway,
                agent: SshAgentClient.socket(path: SshAgentSocket.forThisProcess()),
                saver: ExportedFileSaver(ownerOnly: true),
                clipboard: Pasteboard()
            ),
            diagnostics: DiagnosticsModel(gateway: gateway, saver: ExportedFileSaver())
        )
    }

    func start() {
        guard running == nil else { return }
        // The right-click menu lists the peers, so they are read with no page shown.
        shell.lan.setBackground(true)
        running = Task { await shell.run() }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        // SwiftUI opts apps into automatic termination, so once the window closes macOS may
        // quit this windowless app while idle and take the menu-bar item with it (M0.4).
        ProcessInfo.processInfo.disableAutomaticTermination("lives in the menu bar")
        AppState.shared.start()
    }

    // The app lives in the menu bar, so closing its only window must not quit it.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    // Opened again from Applications or Spotlight while it runs. SwiftUI opens nothing then, as
    // the window's launch behavior is suppressed.
    func applicationShouldHandleReopen(
        _ sender: NSApplication, hasVisibleWindows: Bool
    ) -> Bool {
        WindowFronting.shared.show()
        return false
    }
}

/// The general pasteboard, as the models' clipboard.
struct Pasteboard: Clipboard {
    func setText(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}

/// The default browser, as the models' launcher.
struct Browser: Launcher {
    func open(_ url: URL) -> Bool {
        NSWorkspace.shared.open(url)
    }
}

/// The menu-bar item: the mark for the current state, named by the design's tray summary.
struct MenuBarLabel: View {
    let status: StatusModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Image(nsImage: TrayMarkImage.image(for: status.trayMark))
            .accessibilityLabel(status.summary)
            .help(status.summary)
            .onAppear {
                // openWindow only exists inside views; the label is the one view that is
                // always alive, so it hands the action to code outside SwiftUI.
                WindowFronting.shared.openWindow = { openWindow(id: WindowFronting.windowID) }
            }
    }
}

/// The app's menu commands, live while the window is open (the app is a regular app then).
struct AppCommands: Commands {
    let shell: ShellModel

    var body: some Commands {
        CommandGroup(after: .pasteboard) {
            Button(Strings.copyMyAddress) {
                Task { await shell.status.copyAddress() }
            }
            .keyboardShortcut("c", modifiers: [.command, .shift])
            .disabled(shell.status.address == nil || shell.isReconnectingToService)
        }
        // In the View menu: Command-1 to 4 switch views (design, Patterns), and Command-R
        // reads the lists on screen again, as F5 does on Windows.
        CommandGroup(before: .toolbar) {
            ForEach(ShellView.allCases) { view in
                Button(view.title) {
                    shell.showView(view)
                }
                .keyboardShortcut(view.shortcut, modifiers: .command)
                .disabled(!shell.isSwitcherVisible)
            }
            Button(Strings.refresh) {
                Task { await shell.refresh() }
            }
            .keyboardShortcut("r", modifiers: .command)
            .disabled(!shell.canRefresh)
            Divider()
        }
        CommandGroup(replacing: .newItem) {
            Button(Strings.moreImportBundle) {
                shell.showImport()
            }
            .disabled(!shell.canShowImport)
        }
    }
}

/// Sizes the design gives in points.
enum Layout {
    static let windowWidth: CGFloat = 400
    static let windowDefaultHeight: CGFloat = 760
    static let windowMinHeight: CGFloat = 560
    static let margin: CGFloat = 16
    static let popoverWidth: CGFloat = 320
    static let sheetWidth: CGFloat = 360
}
