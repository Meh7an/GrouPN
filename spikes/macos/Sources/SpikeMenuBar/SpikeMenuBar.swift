import AppKit
import MenuBarExtraAccess
import SwiftUI

/// The spike's menu-bar app: a MenuBarExtra that shows the daemon's ticks and opens a
/// separate main window in front of other apps.
@main
struct SpikeMenuBarApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @State private var isMenuPresented = false

    var body: some Scene {
        MenuBarExtra {
            MenuPanel(model: .shared, isPresented: $isMenuPresented)
        } label: {
            MenuBarLabel(model: .shared)
        }
        // MenuBarExtraAccess extends MenuBarExtra itself, so it must be the first modifier.
        .menuBarExtraAccess(isPresented: $isMenuPresented)
        .menuBarExtraStyle(.window)

        Window("GrouPN Spike", id: WindowFronting.windowID) {
            MainWindowView(model: .shared)
        }
        .defaultLaunchBehavior(.suppressed)
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        // SwiftUI opts apps into automatic termination, so once the window closes macOS may
        // quit this windowless app while idle and take the menu-bar item with it.
        ProcessInfo.processInfo.disableAutomaticTermination("lives in the menu bar")
        TickModel.shared.start()
        FrontTestHook.shared.install()
    }

    // The app lives in the menu bar, so closing its only window must not quit it.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }
}

struct MenuBarLabel: View {
    let model: TickModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Text(model.menuTitle)
            .monospacedDigit()
            .onAppear {
                // openWindow only exists inside views; the label is the one view that is
                // always alive, so it hands the action to code outside SwiftUI.
                WindowFronting.shared.openWindow = { openWindow(id: WindowFronting.windowID) }
            }
    }
}

struct MenuPanel: View {
    let model: TickModel
    @Binding var isPresented: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("GrouPN spike")
                .font(.headline)
            Text(model.statusLine)
                .font(.callout)
                .foregroundStyle(.secondary)
            Divider()
            Button("Open Window") {
                isPresented = false
                WindowFronting.shared.show()
            }
            Button("Quit") {
                NSApp.terminate(nil)
            }
        }
        .padding(12)
        .frame(width: 280, alignment: .leading)
    }
}

struct MainWindowView: View {
    let model: TickModel

    var body: some View {
        VStack(spacing: 12) {
            Text(model.lastSeq.map { "tick \($0)" } ?? "no tick yet")
                .font(.largeTitle)
                .monospacedDigit()
            Text(model.statusLine)
                .foregroundStyle(.secondary)
        }
        .padding(24)
        .frame(minWidth: 360, minHeight: 200)
    }
}
