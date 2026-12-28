import SwiftUI

/// The trial's one plain screen.
struct ContentView: View {
    @State private var runner = Runner()
    @Environment(\.scenePhase) private var phase

    var body: some View {
        NavigationStack {
            List {
                Section("Now") {
                    LabeledContent("VPN", value: runner.state)
                    LabeledContent("Extension", value: runner.memory.isEmpty ? "not running" : runner.memory)
                    Text(runner.step)
                }
                Section("Round 1") {
                    button("1. Install VPN") { await runner.install() }
                    button("2. Run round 1") { await runner.roundOne() }
                    button("3. Memory limit") { await runner.memoryLimit() }
                    button("3b. Full and load") { await runner.fullAndLoad() }
                    button("3c. Sizes and names") {
                        await runner.sizes()
                        await runner.names()
                    }
                }
                Section("Round 2") {
                    button("4. On demand on") { await runner.onDemand() }
                    button("5. Alert, control, Wi-Fi name") { await runner.smallThings() }
                    button("6. Off with a rule") { await runner.offWithRule() }
                    button("7. Direct path") { await runner.direct() }
                }
                Section("Early check, M7.3") {
                    button("8. Change while off") { await runner.changeWhileOff() }
                    button("9. Ready for the restart") { await runner.readyForRestart() }
                    button("10. After the restart") { await runner.afterRestart() }
                }
                Section {
                    button("Disconnect") { await runner.disconnect() }
                    button("Remove VPN") { await runner.remove() }
                    ShareLink("Share the log", item: TrialLog.url)
                }
            }
            .navigationTitle("Trial")
        }
        .task { await runner.load() }
        .onChange(of: phase, initial: true) { runner.scene(phase) }
    }

    private func button(_ title: String, _ action: @escaping () async -> Void) -> some View {
        Button(title) { Task { await action() } }.disabled(runner.busy)
    }
}
