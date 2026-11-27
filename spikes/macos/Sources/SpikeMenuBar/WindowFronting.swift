import AppKit

/// Opens the main window and brings it in front of every other app.
@MainActor
final class WindowFronting {
    enum Strategy: String {
        /// Apple's advice: `openWindow`, then `NSApp.activate()`.
        case plain
        /// The app turns `.regular` while the window is open, then orders the window front;
        /// an accessory (LSUIElement) app's windows otherwise tend to open behind the
        /// active app.
        case regular
    }

    static let shared = WindowFronting()
    static let windowID = "main"

    /// Set by the menu-bar label, the one SwiftUI view that is always alive.
    var openWindow: (() -> Void)?
    private var closeObserver: NSObjectProtocol?

    var mainWindow: NSWindow? {
        NSApp.windows.first { $0.identifier?.rawValue.hasPrefix(Self.windowID) == true }
    }

    func show(strategy: Strategy = .regular) {
        if strategy == .regular {
            NSApp.setActivationPolicy(.regular)
        }
        openWindow?()
        NSApp.activate()
        guard strategy == .regular else { return }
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

    func close() {
        mainWindow?.close()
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
