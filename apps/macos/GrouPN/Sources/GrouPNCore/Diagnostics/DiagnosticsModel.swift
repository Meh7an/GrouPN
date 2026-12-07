import AgentContract
import Foundation
import Observation
import SwiftProtobuf

public typealias HealthCheck = Groupn_Agent_V1_HealthCheck

/// One line of the Diagnostics list: a term and its value.
public struct DiagnosticsRow: Sendable, Equatable, Identifiable {
    public var label: String
    public var value: String
    /// A part that keeps stopping, drawn in the warning color.
    public var isWarning: Bool

    public var id: String { label }

    public init(_ label: String, _ value: String, isWarning: Bool = false) {
        self.label = label
        self.value = value
        self.isWarning = isWarning
    }
}

/// The Diagnostics page (design/screens/ScreenSystem.dc.html): the agent's latest status and
/// health as a definition list in technical terms (D018), drawn again with every status, and
/// Export Diagnostics…, which saves the agent's redacted report where the user picks.
@MainActor
@Observable
public final class DiagnosticsModel {
    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let saver: any FileSaver
    @ObservationIgnored private let text: LanText
    @ObservationIgnored private let client: String

    /// The latest status from the agent's stream.
    public private(set) var status = AgentStatus()
    public private(set) var isReachable = false
    /// True while the report is built or saved.
    public private(set) var isExporting = false
    /// Why the last export failed; nil when it did not.
    public private(set) var error: String?
    /// "Diagnostics saved" after an export, announced as it appears.
    public private(set) var notice: String?

    public init(
        gateway: any AgentGateway,
        saver: any FileSaver,
        clock: StatusClock = .system,
        client: String = ProductInfo.client
    ) {
        self.gateway = gateway
        self.saver = saver
        text = LanText(clock: clock)
        self.client = client
    }

    public func apply(_ status: AgentStatus) {
        self.status = status
        isReachable = true
    }

    public func setUnreachable() {
        isReachable = false
    }

    /// The page opens with no message from an earlier visit.
    public func open() {
        error = nil
        notice = nil
    }

    public var canExport: Bool {
        isReachable && !isExporting
    }

    /// Asks the agent for the report, then a save panel for where to put it, with the agent's
    /// suggested name. The text is written as it came.
    public func export() async {
        guard canExport else { return }
        isExporting = true
        error = nil
        notice = nil
        defer { isExporting = false }
        let report: Groupn_Agent_V1_DiagnosticsReport
        do {
            switch try await gateway.exportDiagnostics(client: client).result {
            case .report(let built):
                report = built
            case .error(let refusal):
                error = Names.describe(refusal)
                return
            case nil:
                error = Strings.errorRefused
                return
            }
        } catch {
            self.error = Names.describe(error)
            return
        }
        let file = ExportedFile.with {
            $0.name = report.fileName
            $0.content = Data(report.text.utf8)
        }
        switch await saver.save(file) {
        case .saved: notice = Strings.diagnosticsSaved
        case .cancelled: break
        case .failed, .exists: error = Strings.errorDiagnosticsNotSaved
        }
    }

    // MARK: The list

    public var rows: [DiagnosticsRow] {
        var rows = [
            DiagnosticsRow(Strings.diagConnection, connection),
        ]
        if status.hasSelection {
            let selection = status.activeSelection ?? status.selection
            rows.append(
                DiagnosticsRow(
                    Strings.diagSelection,
                    Strings.diagSelectionValue(
                        Names.name(of: selection.profile),
                        Names.name(of: selection.exit)
                    )
                )
            )
        }
        guard status.hasHealth else {
            rows.append(DiagnosticsRow(Strings.diagHealth, Strings.diagNotChecked))
            return rows
        }
        let health = status.health
        if health.hasTunnel {
            rows += tunnelRows(health.tunnel)
        }
        if health.hasFramePort {
            rows.append(DiagnosticsRow(Strings.diagFramePort, framePort(health.framePort)))
        }
        if health.hasExit {
            rows.append(DiagnosticsRow(Strings.diagExit, exit(health.exit)))
        }
        if health.hasRouterTunUp {
            let value = health.routerTunUp ? Strings.diagUp : Strings.diagDownState
            rows.append(DiagnosticsRow(Strings.diagRouterTun, value))
        }
        rows += health.processes.map(process)
        if health.hasTunnel {
            rows.append(
                DiagnosticsRow(
                    Strings.diagTransfer,
                    Strings.transfer(
                        bytes(health.tunnel.receivedBytes),
                        bytes(health.tunnel.sentBytes)
                    )
                )
            )
        }
        if health.hasCheckedAt {
            rows.append(DiagnosticsRow(Strings.diagCheckedAt, clockTime(health.checkedAt)))
        }
        return rows
    }

    /// The old stealth-lan services' warning; nil when none were found.
    public var legacyWarning: String? {
        let names = status.hasHealth ? status.health.legacyServices : []
        return names.isEmpty ? nil : Strings.legacyServices(names)
    }

    private var connection: String {
        switch status.connection.state {
        case .connecting:
            return Strings.diagConnecting
        case .connected(let up):
            return Strings.diagConnected(when(up.since))
        case .reconnecting(let back):
            let state = Strings.diagReconnecting(when(back.since))
            guard back.hasCause, let cause = cause(back.cause) else { return state }
            return Strings.diagWithCause(state, cause)
        case .down(let down):
            return Strings.diagDown(when(down.since))
        case .off, nil:
            return Strings.diagOff
        }
    }

    private func cause(_ cause: Groupn_Agent_V1_ReconnectCause) -> String? {
        switch cause {
        case .exit: Strings.causeExit
        case .stream: Strings.causeStream
        case .tunnel: Strings.causeTunnel
        case .network: Strings.causeNetwork
        default: nil
        }
    }

    private func tunnelRows(_ tunnel: Groupn_Agent_V1_TunnelHealth) -> [DiagnosticsRow] {
        let interface =
            !tunnel.up
            ? Strings.diagDownState
            : tunnel.hasMtu ? Strings.diagUpMtu(tunnel.mtu) : Strings.diagUp
        let handshake =
            tunnel.hasLatestHandshake ? text.ago(tunnel.latestHandshake) : Strings.diagNoHandshake
        var rows = [
            DiagnosticsRow(Strings.diagInterface, interface),
            DiagnosticsRow(Strings.diagHandshake, handshake),
        ]
        if tunnel.hasStream {
            rows.append(DiagnosticsRow(Strings.diagStream, stream(tunnel.stream)))
        }
        return rows
    }

    private func stream(_ stream: Groupn_Agent_V1_StreamHealth) -> String {
        switch stream.state {
        case .flowing: Strings.streamFlowing
        case .sendOnly(let only): Strings.streamSendOnly(when(only.since))
        case .idle: Strings.streamIdle
        case .closed, nil: Strings.streamClosed
        }
    }

    private func framePort(_ port: Groupn_Agent_V1_PortHealth) -> String {
        let address = Strings.framePortAddress
        switch port.state {
        case .listening: return Strings.portListening(address)
        case .inUse(let used) where used.hasBy:
            return Strings.portInUseBy(address, used.by)
        case .inUse: return Strings.portInUse(address)
        case .notListening, nil: return Strings.portNotListening(address)
        }
    }

    private func exit(_ exit: Groupn_Agent_V1_ExitHealth) -> String {
        var parts = [Names.name(of: exit.exit)]
        parts.append(
            exit.hasLastSuccess
                ? Strings.exitLastSuccess(when(exit.lastSuccess)) : Strings.exitNoSuccess
        )
        if exit.failures > 0 {
            let failures =
                exit.failures == 1 ? Strings.exitFailureOne : Strings.exitFailuresMany(exit.failures)
            if exit.hasLastFailure, let why = failure(exit.lastFailure) {
                parts.append(Strings.exitLatestFailure(failures, why))
            } else {
                parts.append(failures)
            }
        }
        return Strings.diagParts(parts)
    }

    private func failure(_ failure: Groupn_Agent_V1_ExitFailure) -> String? {
        switch failure {
        case .refused: Strings.failureRefused
        case .timeout: Strings.failureTimeout
        case .tls: Strings.failureTls
        case .auth: Strings.failureAuth
        case .other: Strings.failureOther
        default: nil
        }
    }

    private func process(_ entry: Groupn_Agent_V1_ProcessEntry) -> DiagnosticsRow {
        switch entry.health.state {
        case .running(let running):
            return DiagnosticsRow(entry.name, Strings.processRunning(restarts(running.restarts24H)))
        case .crashLoop(let loop):
            return DiagnosticsRow(
                entry.name,
                Strings.processCrashLoop(restarts(loop.restarts24H)),
                isWarning: true
            )
        case .stopped, nil:
            return DiagnosticsRow(entry.name, Strings.processStopped)
        }
    }

    private func restarts(_ count: UInt32) -> String {
        count == 1 ? Strings.restartsOne : Strings.restartsMany(count)
    }

    private func when(_ at: Google_Protobuf_Timestamp) -> String {
        text.when(at)
    }

    /// The health check's time with seconds, since checks come every 5 s.
    private func clockTime(_ at: Google_Protobuf_Timestamp) -> String {
        let clock = text.clock
        var style = Date.FormatStyle(date: .omitted, time: .standard)
        style.timeZone = clock.timeZone
        return at.date.formatted(style.locale(clock.locale))
    }

    private func bytes(_ count: UInt64) -> String {
        Int64(clamping: count).formatted(.byteCount(style: .file).locale(text.clock.locale))
    }
}
