import AppIntents
import NetworkExtension
import SwiftUI
import WidgetKit

@main
struct TrialControls: WidgetBundle {
    var body: some Widget { TrialControl() }
}

/// Point 10: the VPN on and off from Control Center while the app is closed.
struct TrialControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: Trial.controlKind, provider: Provider()) { isOn in
            ControlWidgetToggle("GrouPN trial", isOn: isOn, action: SwitchVPN()) { isOn in
                Label(isOn ? "On" : "Off", systemImage: isOn ? "network" : "network.slash")
            }
        }
        .displayName("GrouPN trial")
    }

    struct Provider: ControlValueProvider {
        let previewValue = false

        func currentValue() async throws -> Bool {
            let manager = try await NETunnelProviderManager.loadAllFromPreferences().first
            let status = manager?.connection.status
            TrialLog.add("control", "asked, status \(status?.rawValue ?? -1)")
            return status == .connected || status == .connecting
        }
    }
}

struct SwitchVPN: SetValueIntent {
    static let title: LocalizedStringResource = "Switch the GrouPN trial"
    static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication

    @Parameter(title: "On")
    var value: Bool

    func perform() async throws -> some IntentResult {
        TrialLog.add("control", "switch to \(value)")
        guard let manager = try await NETunnelProviderManager.loadAllFromPreferences().first else {
            TrialLog.add("control", "no VPN installed")
            return .result()
        }
        do {
            if value {
                try manager.connection.startVPNTunnel()
            } else {
                if manager.isOnDemandEnabled {
                    manager.isOnDemandEnabled = false
                    try await manager.saveToPreferences()
                }
                manager.connection.stopVPNTunnel()
            }
            TrialLog.add("control", "switched")
        } catch {
            TrialLog.add("control", "failed: \(error)")
            throw error
        }
        return .result()
    }
}
