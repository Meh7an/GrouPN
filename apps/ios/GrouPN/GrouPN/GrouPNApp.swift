import GrouPNKit
import SwiftUI
import UserNotifications

@main
struct GrouPNApp: App {
    @State private var vpn = VPN()
    private let inFront = InFront()

    init() { UNUserNotificationCenter.current().delegate = inFront }

    var body: some Scene {
        WindowGroup {
            ContentView(vpn: vpn)
                .task { _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert]) }
        }
    }
}

/// While GrouPN is in front its page says what an alert would.
private final class InFront: NSObject, UNUserNotificationCenterDelegate {
    func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions { [] }
}
