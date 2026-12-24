import AgentContract
import Foundation
import Observation

public typealias Updates = Groupn_Agent_V1_Updates
public typealias UpdateOutcome = Groupn_Agent_V1_UpdateOutcome

/// How the Updates tab draws a result: each kind has its own icon, so color is never the only
/// signal.
public enum UpdateResultKind: Sendable, Equatable {
    /// Up to date or installed: a checkmark in the tunnel color.
    case done
    /// Available, failed, or no release package: an info mark in the text color.
    case info
    /// Installing: a spinner.
    case installing
    /// Rolled back: a warning in amber.
    case rolledBack
    /// Not signed: a warning in red.
    case refused
}

/// The Result row: its kind and its sentence, read as one element.
public struct UpdateResultLine: Sendable, Equatable {
    public var kind: UpdateResultKind
    public var text: String

    public init(_ kind: UpdateResultKind, _ text: String) {
        self.kind = kind
        self.text = text
    }
}

/// Settings' Updates tab and the About tab's versions. The agent installs releases itself
/// (revision 10); the tab shows whether it does so on its own, what is installed, and how the
/// last check or install ended, worded here from the result rather than the agent's detail,
/// which goes to Diagnostics. An older agent answers UNIMPLEMENTED, so the tab says a newer
/// service is needed instead of showing an error.
@MainActor
@Observable
public final class UpdatesModel {
    /// How often the tab reads the state again while it shows.
    public static let refreshInterval = Duration.seconds(30)
    /// After Check Now the state is read this often, `checkReads` times or until the result
    /// changes: about 30 s in all.
    static let checkReadInterval = Duration.seconds(3)
    static let checkReads = 10

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let delay: Delay
    @ObservationIgnored private let text: LanText
    @ObservationIgnored private let appVersion: String
    @ObservationIgnored private var loop: Task<Void, Never>?
    @ObservationIgnored private var reads = 0

    /// The state as last read; nil before a read worked.
    public private(set) var updates: Updates?
    /// The agent is older than revision 10.
    public private(set) var isNewerServiceNeeded = false
    /// Why the last call failed; nil after one that worked.
    public private(set) var error: String?
    /// True from Check Now until the result changes or the reads after it end.
    public private(set) var isChecking = false
    /// The switch's new position while SetAutoUpdate runs.
    private var pendingEnabled: Bool?
    /// The agent's version, from the updates or, for an older agent, from GetAgentInfo.
    public private(set) var serviceVersion: String?

    public init(
        gateway: any AgentGateway,
        clock: StatusClock = .system,
        delay: @escaping Delay = realDelay,
        appVersion: String = ProductInfo.version
    ) {
        self.gateway = gateway
        self.delay = delay
        text = LanText(clock: clock)
        self.appVersion = appVersion
    }

    public var isLoaded: Bool {
        updates != nil
    }

    public var newerServiceNote: String {
        Strings.updatesNeedNewerService
    }

    public var isEnabled: Bool {
        pendingEnabled ?? updates?.enabled ?? false
    }

    public var canToggle: Bool {
        isLoaded && !isNewerServiceNeeded && pendingEnabled == nil
    }

    public var canCheck: Bool {
        isLoaded && !isNewerServiceNeeded && !isChecking && result?.kind != .installing
    }

    /// "GrouPN 0.2.0".
    public var installed: String {
        updates.map { Strings.updatesRelease($0.installedVersion) } ?? ""
    }

    /// Under the installed version while the service that runs is older than this app, as after an
    /// update that replaced the app and not the service; nil otherwise.
    public var olderService: String? {
        guard let service = updates?.installedVersion,
            let running = Self.release(service),
            let own = Self.release(appVersion),
            running.lexicographicallyPrecedes(own)
        else { return nil }
        return Strings.updatesOlderService(service, appVersion)
    }

    /// "12 min ago", or "Never" before a first check.
    public var lastChecked: String {
        guard let updates, updates.hasLastCheck else { return Strings.updatesNever }
        return text.ago(updates.lastCheck.at)
    }

    /// The last install when it ended after the last check, otherwise the last check; nil
    /// before either.
    public var result: UpdateResultLine? {
        guard let updates, let outcome = shownOutcome else { return nil }
        let version = release(outcome, updates)
        return switch outcome.result {
        case .upToDate: UpdateResultLine(.done, Strings.updatesUpToDate)
        case .available: UpdateResultLine(.info, Strings.updatesAvailable(version))
        case .installing: UpdateResultLine(.installing, Strings.updatesInstalling(version))
        case .installed:
            UpdateResultLine(.done, Strings.updatesInstalledAt(version, text.ago(outcome.at)))
        case .rolledBack:
            UpdateResultLine(
                .rolledBack,
                Strings.updatesRolledBack(version, updates.installedVersion)
            )
        case .failed: UpdateResultLine(.info, Strings.updatesFailed)
        case .refused: UpdateResultLine(.refused, Strings.updatesRefused)
        case .noBuild: UpdateResultLine(.info, Strings.updatesNoBuild)
        case .unspecified, .UNRECOGNIZED: nil
        }
    }

    /// "Versions: app 0.2.0 · service 0.2.0", or the app's alone before the agent answered.
    public var aboutVersions: String {
        guard let serviceVersion else { return Strings.aboutAppVersion(appVersion) }
        return Strings.aboutVersions(appVersion, serviceVersion)
    }

    /// Tells whether the Updates tab shows. While it does, the state is read now and every
    /// `refreshInterval`.
    public func setActive(_ active: Bool) {
        guard active != (loop != nil) else { return }
        if active {
            loop = Task { [weak self] in await self?.runLoop() }
        } else {
            loop?.cancel()
            loop = nil
        }
    }

    /// Reads the state now. A newer read wins over one still in flight.
    public func refresh() async {
        reads += 1
        let read = reads
        do {
            let response = try await gateway.getUpdates()
            guard read == reads else { return }
            switch response.result {
            case .updates(let updates):
                self.updates = updates
                serviceVersion = updates.installedVersion
                isNewerServiceNeeded = false
                error = nil
            case .error(let refusal):
                error = Names.describe(refusal)
            case nil:
                error = Strings.errorRefused
            }
        } catch {
            guard read == reads else { return }
            await failed(error)
        }
    }

    /// The switch: turns automatic updates on or off, then reads the state again.
    public func setAutomatic(_ enabled: Bool) async {
        guard canToggle, enabled != isEnabled else { return }
        pendingEnabled = enabled
        defer { pendingEnabled = nil }
        do {
            switch try await gateway.setAutoUpdate(enabled).result {
            case .done:
                error = nil
                updates?.enabled = enabled
            case .error(let refusal):
                error = Names.describe(refusal)
                return
            case nil:
                error = Strings.errorRefused
                return
            }
        } catch {
            await failed(error)
            return
        }
        await refresh()
    }

    /// Check Now: the agent checks at once and answers before the check ends, so the state is
    /// read again a few times until the result changes.
    public func checkNow() async {
        guard canCheck else { return }
        isChecking = true
        defer { isChecking = false }
        let before = shownOutcome
        do {
            switch try await gateway.checkForUpdates().result {
            case .done:
                error = nil
            case .error(let refusal):
                error = Names.describe(refusal)
                return
            case nil:
                error = Strings.errorRefused
                return
            }
        } catch {
            await failed(error)
            return
        }
        for _ in 0..<Self.checkReads {
            do {
                try await delay(Self.checkReadInterval)
            } catch {
                return
            }
            await refresh()
            if shownOutcome != before || isNewerServiceNeeded {
                return
            }
        }
    }

    private var shownOutcome: UpdateOutcome? {
        guard let updates else { return nil }
        let check = updates.hasLastCheck ? updates.lastCheck : nil
        guard updates.hasLastInstall else { return check }
        let install = updates.lastInstall
        switch install.result {
        case .installed, .rolledBack, .failed:
            if let check, install.at.date < check.at.date {
                return check
            }
            return install
        default:
            return check
        }
    }

    /// The numbers of a release's version; nil for any other build's, such as "dev".
    private static func release(_ version: String) -> [Int]? {
        let parts = version.split(separator: ".", omittingEmptySubsequences: false)
        let numbers = parts.compactMap { Int($0) }
        return numbers.count == 3 && parts.count == 3 ? numbers : nil
    }

    /// The release an outcome is about, as "0.2.1".
    private func release(_ outcome: UpdateOutcome, _ updates: Updates) -> String {
        if outcome.hasVersion {
            outcome.version
        } else if updates.hasLatestVersion {
            updates.latestVersion
        } else {
            updates.installedVersion
        }
    }

    private func failed(_ error: AgentCallError) async {
        guard case .unimplemented = error else {
            self.error = Names.describe(error)
            return
        }
        isNewerServiceNeeded = true
        self.error = nil
        guard serviceVersion == nil,
            let response = try? await gateway.getAgentInfo(),
            case .info(let info)? = response.result
        else { return }
        serviceVersion = info.version
    }

    private func runLoop() async {
        while !Task.isCancelled {
            await refresh()
            do {
                try await delay(Self.refreshInterval)
            } catch {
                return
            }
        }
    }
}
