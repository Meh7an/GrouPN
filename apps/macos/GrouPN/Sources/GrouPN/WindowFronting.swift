import AppKit

/// Opens the main window and brings it in front of every other app, with M0.4's steps: the app
/// turns `.regular` while the window is open, opens it, activates, orders it front, and goes
/// back to `.accessory` when it closes. An accessory app's window otherwise tends to open
/// behind the active app.
@MainActor
final class WindowFronting {
    static let shared = WindowFronting()
    static let windowID = "main"

    /// Set by the menu-bar label, the one SwiftUI view that is always alive.
    var openWindow: (() -> Void)?
    private var closeObserver: NSObjectProtocol?

    var mainWindow: NSWindow? {
        NSApp.windows.first { $0.identifier?.rawValue.hasPrefix(Self.windowID) == true }
    }

    func show() {
        NSApp.setActivationPolicy(.regular)
        openWindow?()
        NSApp.activate()
        // SwiftUI creates the window on its next pass, so it is ordered front only then.
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                guard let window = self.mainWindow else { return }
                window.makeKeyAndOrderFront(nil)
                window.orderFrontRegardless()
                self.returnToAccessoryOnClose(of: window)
            }
        }
    }

    private func returnToAccessoryOnClose(of window: NSWindow) {
        guard closeObserver == nil else { return }
        closeObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification,
            object: window,
            queue: .main
        ) { _ in
            MainActor.assumeIsolated {
                NSApp.setActivationPolicy(.accessory)
                if let observer = self.closeObserver {
                    NotificationCenter.default.removeObserver(observer)
                }
                self.closeObserver = nil
            }
        }
    }
}
