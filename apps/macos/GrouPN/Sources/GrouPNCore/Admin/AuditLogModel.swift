import AgentContract
import Foundation
import Observation

/// One line of the audit log as the page shows it.
public struct AuditRow: Sendable, Equatable, Identifiable {
    /// The line's place in the log, newest first.
    public var id: Int
    /// "Revoked laptop-02", or "Unlock refused" for a refused action.
    public var title: String
    /// "Today 10:42 · signed by you@laptop-07 · done".
    public var detail: String
    /// Refused lines carry an icon besides their word.
    public var isRefused: Bool

    public var accessibleName: String {
        "\(title). \(detail)"
    }
}

/// The audit log's wording, kept apart from the page.
public enum AuditText {
    /// Words an entry, with times in the clock's time zone relative to its now.
    public static func row(_ entry: AuditEntry, id: Int, clock: StatusClock) -> AuditRow {
        let refusal: Groupn_Agent_V1_AuditOutcome.Refused?
        if case .refused(let refused)? = entry.outcome.result {
            refusal = refused
        } else {
            refusal = nil
        }
        let action = entry.hasAction ? entry.action : nil
        let title = refusal == nil
            ? describe(action, done: true)
            : Strings.auditRefused(describe(action, done: false))
        var parts = [when(entry.hasAt ? entry.at.date : nil, clock: clock)]
        if entry.hasSigner {
            let signer = entry.signer
            let name = signer.comment.isEmpty ? signer.fingerprint : signer.comment
            parts.append(Strings.auditSignedBy(name))
        }
        if let refusal {
            parts.append(reason(refusal.hasReason ? refusal.reason : nil))
        }
        parts.append(refusal == nil ? Strings.auditOutcomeDone : Strings.auditOutcomeRefused)
        return AuditRow(
            id: id,
            title: title,
            detail: parts.joined(separator: " · "),
            isRefused: refusal != nil
        )
    }

    /// "Today 10:42", "Yesterday 18:02", then the date and time.
    public static func when(_ date: Date?, clock: StatusClock) -> String {
        guard let date else { return Strings.auditTimeUnknown }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = clock.timeZone
        var timeStyle = Date.FormatStyle(date: .omitted, time: .shortened)
        timeStyle.timeZone = clock.timeZone
        let time = date.formatted(timeStyle.locale(clock.locale))
        let now = clock.now()
        if calendar.isDate(date, inSameDayAs: now) {
            return Strings.auditToday(time)
        }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
            calendar.isDate(date, inSameDayAs: yesterday)
        {
            return Strings.auditYesterday(time)
        }
        var style = Date.FormatStyle(date: .numeric, time: .shortened)
        style.timeZone = clock.timeZone
        return date.formatted(style.locale(clock.locale))
    }

    /// "Revoked laptop-02" when `done`, else "Revoke laptop-02". A move names only the new
    /// address: the log does not keep the old one.
    public static func describe(_ action: AdminAction?, done: Bool) -> String {
        switch action?.action {
        case .unlock:
            done ? Strings.auditUnlocked : Strings.auditUnlock
        case .addPeer(let add):
            done
                ? Strings.auditAdded(add.peer.name, hostText(add.peer))
                : Strings.auditAdd(add.peer.name, hostText(add.peer))
        case .revokePeer(let revoke):
            done ? Strings.auditRevoked(revoke.name) : Strings.auditRevoke(revoke.name)
        case .readdressPeer(let move):
            done
                ? Strings.auditMoved(move.name, hostText(move))
                : Strings.auditMove(move.name, hostText(move))
        case .exportBundle(let export):
            done ? Strings.auditExported(export.name) : Strings.auditExport(export.name)
        case .setPeerServices(let services):
            done
                ? Strings.auditServicesChanged(services.name)
                : Strings.auditServicesChange(services.name)
        case .setPeerNames(let set):
            done ? Strings.auditNamesChanged(set.name) : Strings.auditNamesChange(set.name)
        case .setPhoneApp(let set):
            done
                ? Strings.auditAppSwitched(set.name, appText(set.groupnApp))
                : Strings.auditAppSwitch(set.name, appText(set.groupnApp))
        case .setRealitySni(let sni):
            done ? Strings.auditSniChanged(sni.sni) : Strings.auditSniChange(sni.sni)
        case .setCdn(let cdn):
            cdn.hasCdn
                ? (done ? Strings.auditCdnChanged : Strings.auditCdnChange)
                : (done ? Strings.auditCdnRemoved : Strings.auditCdnRemove)
        case nil:
            Strings.auditUnknownAction
        }
    }

    /// Why the server refused an action, in a few words.
    public static func reason(_ reason: ApiError?) -> String {
        switch reason?.code {
        case .keyNotAdmin: Strings.auditReasonKeyNotAdmin
        case .signatureInvalid: Strings.auditReasonSignature
        case .challengeExpired: Strings.auditReasonExpired
        case .challengeUsed: Strings.auditReasonUsed
        case .challengeUnknown: Strings.auditReasonUnknownChallenge
        case .nameTaken: Strings.auditReasonNameTaken
        case .addressTaken: Strings.auditReasonAddressTaken
        case .peerNotFound: Strings.auditReasonPeerNotFound
        case .poolFull: Strings.auditReasonPoolFull
        case .invalid: Strings.auditReasonInvalid
        case .serverFailure: Strings.auditReasonServerFailure
        default: Strings.auditReasonOther
        }
    }

    private static func hostText(_ peer: Groupn_Agent_V1_Peer) -> String {
        peer.hasHost ? Names.name(of: peer.host) : ""
    }

    private static func hostText(_ move: AdminAction.ReaddressPeer) -> String {
        move.hasHost ? Names.name(of: move.host) : ""
    }

    private static func appText(_ groupn: Bool) -> String {
        groupn ? Strings.auditAppGroupn : Strings.auditAppSingBox
    }
}

/// Admin's audit log page: every admin change, who signed it, and the result, newest first.
/// The server shows it only within 15 minutes of this device's Unlock.
@MainActor
@Observable
public final class AuditLogModel {
    /// The most lines the page asks for; the server's own default.
    public static let limit: UInt32 = 200

    @ObservationIgnored private let session: AdminSession
    @ObservationIgnored private let clock: StatusClock

    public private(set) var rows: [AuditRow] = []
    public private(set) var isLoaded = false
    public private(set) var isLoading = false
    public private(set) var error: String?

    public init(session: AdminSession, clock: StatusClock) {
        self.session = session
        self.clock = clock
    }

    public var isEmpty: Bool {
        isLoaded && rows.isEmpty && error == nil
    }

    /// Forgets what was read from the hub before.
    func forget() {
        rows = []
        isLoaded = false
        error = nil
    }

    public func load() async {
        isLoading = true
        defer { isLoading = false }
        let (log, error) = await session.readAuditLog(limit: Self.limit)
        self.error = error
        if let log {
            rows = log.entries.enumerated().map { index, entry in
                AuditText.row(entry, id: index, clock: clock)
            }
            isLoaded = true
        }
    }
}
