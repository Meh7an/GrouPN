import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct FirstRunModelTests {
    static let nodeFile = PickedFile(name: "laptop-07.groupn", content: Data([1, 2, 3]))

    let gateway = FakeGateway()

    @Test func aNodeBundleIsReviewedThenImportedAndConnected() async {
        let model = FirstRunModel(gateway: gateway)
        var imported = 0
        model.onImported = { imported += 1 }
        #expect(!model.canImport)

        await model.load(Self.nodeFile)

        #expect(model.step == .review)
        #expect(model.fileName == "laptop-07.groupn")
        #expect(model.device == "laptop-07")
        #expect(model.kind == "Node, this computer")
        #expect(model.address == "10.66.0.21")
        #expect(model.startProfile == .full)
        #expect(model.canImport)

        await model.importAndConnect()

        #expect(gateway.lastImport?.profile == .full)
        #expect(gateway.lastImport?.connect == true)
        #expect(imported == 1)
    }

    @Test func importOnlySendsTheChosenStartProfile() async {
        let model = FirstRunModel(gateway: gateway)
        await model.load(Self.nodeFile)
        model.startProfile = .lan

        await model.importOnly()

        #expect(gateway.lastImport?.profile == .lan)
        #expect(gateway.lastImport?.connect == false)
    }

    @Test func aPhoneBundleIsRefusedAtTheFileWithItsName() async {
        gateway.state.withLock {
            $0.previewReply = {
                .with { $0.error = Bundles.agentError(.bundleForPhone(.with { $0.name = "phone-03" })) }
            }
        }
        let model = FirstRunModel(gateway: gateway)

        await model.load(PickedFile(name: "phone-03.groupn", content: Data([1])))

        #expect(model.step == .fileError)
        #expect(model.fileName == "phone-03.groupn")
        #expect(
            model.fileError
                == "This bundle is for a phone. Import it in the sing-box app on phone-03, and choose the bundle made for this computer here."
        )
        #expect(!model.canImport)
    }

    @Test func filesThatCannotBeBundlesNeverReachTheAgent() async {
        let model = FirstRunModel(gateway: gateway)
        let notABundle = "This file isn't a GrouPN bundle. Choose the .groupn file your admin sent."

        await model.load(PickedFile(name: "empty.groupn", content: Data()))
        #expect(model.fileError == notABundle)

        let large = Data(count: FirstRunModel.maxBundleBytes + 1)
        await model.load(PickedFile(name: "large.groupn", content: large))
        #expect(model.fileError == notABundle)

        await model.load(PickedFile(name: "locked.groupn", content: nil))
        #expect(model.fileError == "This file can't be read. Choose another copy of the bundle.")

        #expect(gateway.previews == 0)
    }

    @Test func aMissingAgentSaysTheServiceIsNotRunning() async {
        gateway.state.withLock {
            $0.previewReply = { () throws(AgentCallError) in throw .unavailable("gone") }
        }
        let model = FirstRunModel(gateway: gateway)

        await model.load(Self.nodeFile)

        #expect(model.step == .fileError)
        #expect(
            model.fileError
                == "The GrouPN service isn't running on this device, so the bundle can't be imported. Start the service, then try again."
        )
    }

    @Test func aBusyAgentKeepsTheReviewOpen() async {
        gateway.state.withLock {
            $0.importReply = { .with { $0.error = Bundles.agentError(.busy(.init())) } }
        }
        let model = FirstRunModel(gateway: gateway)
        await model.load(Self.nodeFile)

        await model.importAndConnect()

        #expect(model.step == .review)
        #expect(model.importError == "GrouPN is busy with another change. Try again in a moment.")
        #expect(model.canImport)

        gateway.state.withLock {
            $0.importReply = { .with { $0.summary = Bundles.node() } }
        }
        await model.importAndConnect()
        #expect(model.importError == nil)
    }

    @Test func anImportRefusedForTheFileMovesTheErrorToTheFile() async {
        gateway.state.withLock {
            $0.importReply = { .with { $0.error = Bundles.agentError(.bundleNotRecognized(.init())) } }
        }
        let model = FirstRunModel(gateway: gateway)
        await model.load(Self.nodeFile)

        await model.importAndConnect()

        #expect(model.step == .fileError)
        #expect(model.importError == nil)
        #expect(!model.canImport)
    }

    @Test func resetReturnsToTheEmptyPage() async {
        let model = FirstRunModel(gateway: gateway)
        await model.load(Self.nodeFile)
        model.startProfile = .lan

        model.reset()

        #expect(model.step == .choose)
        #expect(model.startProfile == .full)
        #expect(!model.canImport)
    }

    @Test func aPickedFileIsReadUpToTheLimit() throws {
        let folder = FileManager.default.temporaryDirectory
            .appending(path: "groupn-tests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appending(path: "big.groupn")
        try Data(count: 100).write(to: file)

        let picked = PickedFile.read(file, limit: 10)
        #expect(picked.name == "big.groupn")
        #expect(picked.content?.count == 10)

        let empty = folder.appending(path: "empty.groupn")
        try Data().write(to: empty)
        #expect(PickedFile.read(empty, limit: 10).content == Data())

        #expect(PickedFile.read(folder.appending(path: "missing"), limit: 10).content == nil)
    }
}
