import AgentContract
import Foundation
import Observation

/// The page a bundle file is chosen on.
public enum FirstRunStep: Sendable, Equatable {
    /// No file yet: drop or choose one.
    case choose
    /// The agent described the file; review it, then import.
    case review
    /// The file was refused, with the reason beside it.
    case fileError
}

/// First run's single page (design S5): choose or drop the bundle, review what the agent read
/// from it, then import. The same page serves More, then Import Bundle.
@MainActor
@Observable
public final class FirstRunModel {
    /// The largest file taken as a bundle; real bundles are a few kilobytes.
    public static let maxBundleBytes = 1024 * 1024

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private var bundle: [UInt8]?

    public private(set) var step = FirstRunStep.choose
    public private(set) var isWorking = false
    public private(set) var fileName = ""
    public private(set) var device = ""
    public private(set) var kind = ""
    public private(set) var address = ""
    /// The profile to start with; Full by default.
    public var startProfile = Profile.full
    /// Why the file was refused, shown at the file.
    public private(set) var fileError: String?
    /// Why an import of a reviewed file failed.
    public private(set) var importError: String?

    /// Called once a bundle is imported.
    @ObservationIgnored public var onImported: (() -> Void)?

    public init(gateway: any AgentGateway) {
        self.gateway = gateway
    }

    public var canChoose: Bool {
        !isWorking
    }

    public var canImport: Bool {
        step == .review && !isWorking && bundle != nil
    }

    /// Goes back to the empty page.
    public func reset() {
        bundle = nil
        step = .choose
        fileName = ""
        fileError = nil
        importError = nil
        startProfile = .full
    }

    /// Reads a file the user picked or dropped, and asks the agent what it holds.
    public func load(_ file: PickedFile) async {
        bundle = nil
        fileName = file.name
        importError = nil
        guard let content = file.content else {
            refuse(Strings.errorFileUnreadable)
            return
        }
        guard !content.isEmpty, content.count <= Self.maxBundleBytes else {
            refuse(Strings.errorNotABundle)
            return
        }

        isWorking = true
        defer { isWorking = false }
        let bytes = [UInt8](content)
        do {
            let response = try await gateway.previewBundle(bytes)
            switch response.result {
            case .summary(let summary)?:
                show(summary)
                bundle = bytes
            case .error(let error)?:
                refuse(Names.describe(error))
            case nil:
                refuse(Strings.errorRefused)
            }
        } catch .unavailable {
            refuse(Strings.errorServiceNotRunning)
        } catch {
            refuse(Strings.errorAgentFailure)
        }
    }

    public func importAndConnect() async {
        await importBundle(connect: true)
    }

    public func importOnly() async {
        await importBundle(connect: false)
    }

    private func importBundle(connect: Bool) async {
        guard canImport, let bundle else { return }
        let profile = Names.profiles.contains(startProfile) ? startProfile : .full
        importError = nil
        isWorking = true
        defer { isWorking = false }
        do {
            let response = try await gateway.importBundle(
                bundle,
                startProfile: profile,
                connect: connect
            )
            switch response.result {
            case .summary?:
                onImported?()
            case .error(let error)?:
                let text = Names.describe(error)
                if Self.isAboutTheFile(error) {
                    refuse(text)
                } else {
                    importError = text
                }
            case nil:
                importError = Strings.errorRefused
            }
        } catch .unavailable {
            importError = Strings.errorServiceNotRunning
        } catch {
            importError = Strings.errorAgentFailure
        }
    }

    private static func isAboutTheFile(_ error: ResponseError) -> Bool {
        guard case .agent(let agent)? = error.kind else { return false }
        switch agent.kind {
        case .bundleForPhone, .bundleNotRecognized: return true
        default: return false
        }
    }

    private func show(_ summary: Groupn_Agent_V1_BundleSummary) {
        device = summary.peer.name
        kind = Strings.kindNodeThisComputer
        address = summary.peer.host.address
        fileError = nil
        step = .review
    }

    private func refuse(_ reason: String) {
        bundle = nil
        fileError = reason
        step = .fileError
    }
}
