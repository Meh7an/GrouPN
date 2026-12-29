import GrouPNKit
import MobileCore
import NetworkExtension
import SwiftUI
import UniformTypeIdentifiers

/// The bare app of v0.3 M7.3: everything the tunnel can do, on one plain page. M7.4's screens take its
/// place.
struct ContentView: View {
    let vpn: VPN

    @State private var message = ""
    @State private var isBusy = false
    @State private var isImporting = false
    @State private var rules: [RuleRecord] = []
    @State private var newRule = ""
    @State private var devices: [DeviceRecord] = []
    @State private var report: DiagnosticsReport?
    #if GROUPN_CHECKS
        @State private var checks: Checks
    #endif

    init(vpn: VPN) {
        self.vpn = vpn
        #if GROUPN_CHECKS
            _checks = State(initialValue: Checks(vpn: vpn))
        #endif
    }

    var body: some View {
        NavigationStack {
            List {
                if !message.isEmpty { Text(message).font(.footnote).textSelection(.enabled) }
                if !vpn.isSetUp {
                    Button("Set Up the VPN") { run { try await vpn.setUp(); try await vpn.refresh() } }
                } else if vpn.problem != nil {
                    startOver
                } else {
                    state
                    hubs
                    ruleList
                    peers
                    more
                    #if GROUPN_CHECKS
                        ChecksSection(checks: checks)
                    #endif
                }
            }
            .navigationTitle("GrouPN")
            .disabled(isBusy)
            .overlay { if isBusy { ProgressView() } }
            .refreshable { await reload() }
        }
        .fileImporter(isPresented: $isImporting, allowedContentTypes: [.data]) { picked in
            run { try await importBundle(try picked.get()) }
        }
        .task {
            do { try await vpn.load() } catch { message = "\(error)" }
            await reload()
        }
    }

    // MARK: - Sections

    private var state: some View {
        Section("Status") {
            LabeledContent("VPN", value: name(vpn.system))
            if let snapshot = vpn.snapshot {
                LabeledContent("Hub", value: name(snapshot.status.connection) + (snapshot.paused ? ", paused" : ""))
                LabeledContent("Address", value: snapshot.status.address ?? "none")
                LabeledContent("Always rules", value: "\(snapshot.status.alwaysRules)")
                if let last = snapshot.lastStop { LabeledContent("Last stop", value: last.rawValue) }
                if let memory = snapshot.memory {
                    LabeledContent("Memory", value: "\(mebibytes(memory.used)) MiB, most \(mebibytes(memory.peak))")
                }
                if !snapshot.endedByIOS.isEmpty {
                    LabeledContent("Ended by iOS today", value: "\(snapshot.endedByIOS.count)")
                }
            }
            if vpn.isReplaced { Text("Another VPN is on. Connect takes its place.") }
            if vpn.snapshot?.leftOn.selected == true {
                Button("Disconnect") { run { try await vpn.disconnect() } }
            } else {
                Button("Connect") { run { try await vpn.connect() } }
            }
            Picker("Profile", selection: profile) {
                Text("LAN").tag(Profile.lan)
                Text("Internet").tag(Profile.internet)
                Text("Full").tag(Profile.full)
            }
            Toggle("Keep GrouPN On", isOn: Binding { vpn.keepsOn } set: { on in run { try await vpn.setKeepsOn(on) } })
        }
    }

    private var hubs: some View {
        Section("Hubs") {
            ForEach(vpn.snapshot?.status.hubs ?? [], id: \.id) { hub in
                VStack(alignment: .leading) {
                    Text(hub.name + (hub.selected ? " (selected)" : "")).bold()
                    Text("\(hub.address) \(name(hub.connection))" + (hub.refused.map { ", \($0)" } ?? ""))
                        .font(.footnote)
                    if !hub.selected {
                        HStack {
                            Button("On") { run { try await vpn.connectHub(hub.id) } }
                            Button("Off") { send(.disconnectHub(id: hub.id)) }
                            Button("Select") { send(.selectHub(id: hub.id)) }
                            Button("Remove", role: .destructive) { send(.removeHub(id: hub.id)) }
                        }
                        .buttonStyle(.bordered)
                    }
                }
            }
            Button("Import Bundle…") { isImporting = true }
        }
    }

    private var ruleList: some View {
        Section("Rules") {
            ForEach(rules, id: \.self) { rule in
                HStack {
                    Text("\(rule.list == .always ? "Always" : "Never") \(rule.value)")
                    Spacer()
                    Button("Remove", role: .destructive) { send(.removeRule(rule)) }.buttonStyle(.bordered)
                }
            }
            TextField("Domain, address or tcp/443", text: $newRule)
                .textInputAutocapitalization(.never).autocorrectionDisabled()
            HStack {
                Button("Always") { add(.always) }
                Button("Never") { add(.never) }
            }
            .buttonStyle(.bordered).disabled(newRule.isEmpty)
        }
    }

    private var peers: some View {
        Section("Peers") {
            ForEach(devices, id: \.self) { device in
                LabeledContent(device.name, value: device.addresses.map(\.address).joined(separator: ", "))
            }
            Button("Ask the Hubs") {
                run {
                    let started = ContinuousClock.now
                    guard case let .devices(list) = try await vpn.send(.devices) else { return }
                    devices = list.devices
                    let hubs = list.hubs.map { "\($0.name) \($0.state)" }.joined(separator: ", ")
                    message = "\(hubs), \(ContinuousClock.now - started)"
                }
            }
        }
    }

    private var more: some View {
        Section("More") {
            Button("Make the Log") {
                run {
                    guard case let .diagnostics(made) = try await vpn.send(.diagnostics(client: "GrouPN for iOS")) else { return }
                    report = made
                    message = "the log has \(made.text.utf8.count) bytes"
                }
            }
            if let report {
                ShareLink("Share the Log", item: report.text, preview: SharePreview(report.fileName))
            }
        }
    }

    private var startOver: some View {
        Section("The saved hubs and rules can't be opened") {
            if case let .unopenable(reason)? = vpn.problem { Text(reason) }
            Button("Start Over", role: .destructive) { send(.startOver) }
        }
    }

    // MARK: - Actions

    private var profile: Binding<Profile> {
        Binding {
            vpn.snapshot?.status.selection?.profile ?? .lan
        } set: { profile in
            let exit = vpn.snapshot?.status.selection?.exit ?? .reality
            send(.select(Selection(profile: profile, exit: exit)))
        }
    }

    private func add(_ list: RuleList) {
        let value = newRule.trimmingCharacters(in: .whitespaces)
        run {
            try await vpn.send(.addRule(list: list, value: value, subdomains: true, hub: nil))
            newRule = ""
        }
    }

    private func importBundle(_ file: URL) async throws {
        let isScoped = file.startAccessingSecurityScopedResource()
        defer { if isScoped { file.stopAccessingSecurityScopedResource() } }
        let selection = Selection(profile: .lan, exit: .reality)
        let reply = try await vpn.send(.importHub(bundle: Data(contentsOf: file), selection: selection, name: nil))
        if case let .hubImport(hub) = reply { message = "imported \(hub.name)" }
    }

    private func send(_ call: Call) { run { try await vpn.send(call) } }

    private func run(_ action: @escaping @MainActor () async throws -> Void) {
        isBusy = true
        message = ""
        Task {
            do { try await action() } catch { message = "\(error)" }
            await reload()
            isBusy = false
        }
    }

    private func reload() async {
        guard vpn.isSetUp, vpn.problem == nil else { return }
        do {
            if case let .rules(now) = try await vpn.send(.rules) { rules = now }
        } catch {
            message = "\(error)"
        }
    }

    // MARK: - Words

    private func mebibytes(_ bytes: UInt64) -> String {
        (Double(bytes) / 1_048_576).formatted(.number.precision(.fractionLength(1)))
    }

    private func name(_ connection: Connection) -> String {
        switch connection {
        case .off: "off"
        case .connecting: "connecting"
        case .connected: "connected"
        case .reconnecting: "reconnecting"
        case .down: "down"
        }
    }

    private func name(_ status: NEVPNStatus) -> String {
        switch status {
        case .connected: "on"
        case .connecting: "starting"
        case .disconnected: "off"
        case .disconnecting: "stopping"
        case .reasserting: "coming back"
        case .invalid: "not set up"
        @unknown default: "unknown"
        }
    }
}
