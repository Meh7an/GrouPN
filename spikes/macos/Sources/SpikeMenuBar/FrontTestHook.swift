import AppKit
import CoreGraphics

/// A test hook: `spike-watch window open|open-plain|close|status` posts a distributed
/// notification, and the app answers with what is in front afterwards. It drives the same
/// code the menu's button calls, minus the click, which gives the app no user activation.
@MainActor
final class FrontTestHook {
    static let shared = FrontTestHook()
    static let command = Notification.Name("groupn.spike.window")
    static let result = Notification.Name("groupn.spike.window.result")

    private static let settleDelay = Duration.milliseconds(700)

    func install() {
        DistributedNotificationCenter.default().addObserver(
            forName: Self.command,
            object: nil,
            queue: .main
        ) { notification in
            let command = notification.object as? String ?? ""
            MainActor.assumeIsolated {
                FrontTestHook.shared.handle(command)
            }
        }
    }

    private func handle(_ command: String) {
        switch command {
        case "open": WindowFronting.shared.show(strategy: .regular)
        case "open-plain": WindowFronting.shared.show(strategy: .plain)
        case "close": WindowFronting.shared.close()
        default: break
        }
        Task {
            try? await Task.sleep(for: Self.settleDelay)
            report()
        }
    }

    private func report() {
        let window = WindowFronting.shared.mainWindow
        let frontmost = NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "none"
        let fields = [
            "active=\(NSApp.isActive)",
            "window=\(window?.isVisible ?? false)",
            "key=\(window?.isKeyWindow ?? false)",
            "frontmost=\(frontmost)",
            "top=\(topWindowOwner() == getpid())",
            "policy=\(NSApp.activationPolicy() == .regular ? "regular" : "accessory")",
            "ticks=\(TickModel.shared.ticks)",
        ]
        DistributedNotificationCenter.default().postNotificationName(
            Self.result,
            object: fields.joined(separator: " "),
            userInfo: nil,
            deliverImmediately: true
        )
    }

    /// The process that owns the frontmost normal window on screen. Window owners and layers
    /// need no Screen Recording permission; only titles do.
    private func topWindowOwner() -> pid_t? {
        let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
        guard let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID)
            as? [[String: Any]]
        else { return nil }
        let top = windows.first { ($0[kCGWindowLayer as String] as? Int) == 0 }
        return top?[kCGWindowOwnerPID as String] as? pid_t
    }
}
