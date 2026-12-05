import AgentContract
import Foundation
import GrouPNCore
import Testing

struct NamesTests {
    static func portInUse(_ by: String) -> ResponseError {
        Bundles.agentError(.portInUse(.with {
            $0.port = 51821
            $0.by = by
        }))
    }

    @Test func portInUseNamesTheProgramHoldingIt() {
        let text = Names.describe(Self.portInUse("wgframe"))
        #expect(text.contains("wgframe"))
        #expect(text.contains("51821"))
    }

    @Test func portInUseByAnUnknownProgramStillNamesThePort() {
        let text = Names.describe(Self.portInUse(""))
        #expect(text.contains("Another program"))
        #expect(text.contains("51821"))
    }

    @Test func errorsFromTheServerReadAsARefusal() {
        var error = ResponseError()
        error.server = Groupn_Agent_V1_ApiError()
        #expect(Names.describe(error) == "The GrouPN service refused this.")
    }

    @Test func callsThatFailBelowTheContractHaveTheirOwnWords() {
        #expect(Names.describe(AgentCallError.unavailable("x")) == "Can't reach the GrouPN service.")
        #expect(
            Names.describe(AgentCallError.fault("x"))
                == "The GrouPN service ran into a problem. Try again."
        )
    }

    @Test func profilesAreListedInPickerOrder() {
        #expect(Names.profiles.map(Names.name(of:)) == ["LAN", "Internet", "Full"])
    }
}

struct AgentSocketTests {
    static let temporary = URL(filePath: "/private/var/folders/xy/T/", directoryHint: .isDirectory)

    static func resolve(_ arguments: [String], _ environment: [String: String] = [:]) -> String {
        AgentSocket.resolve(
            arguments: ["GrouPN"] + arguments,
            environment: environment,
            temporaryDirectory: temporary
        )
    }

    @Test func defaultIsTheAgentService() {
        #expect(Self.resolve([]) == "/var/run/groupn/agent.sock")
    }

    @Test func theOptionWinsOverTheEnvironment() {
        let environment = ["GROUPN_AGENT_SOCKET": "/tmp/from-environment.sock"]
        #expect(Self.resolve(["--agent-socket", "/tmp/from-args.sock"], environment) == "/tmp/from-args.sock")
        #expect(Self.resolve([], environment) == "/tmp/from-environment.sock")
    }

    @Test func fakeNamesTheFakeAgentsSocketInTheTemporaryFolder() {
        #expect(
            Self.resolve(["--agent-socket", "fake"])
                == "/private/var/folders/xy/T/groupn-fake-agent.sock"
        )
    }

    @Test func anOptionWithoutAValueFallsBack() {
        #expect(Self.resolve(["--agent-socket"]) == "/var/run/groupn/agent.sock")
        #expect(Self.resolve([], ["GROUPN_AGENT_SOCKET": "  "]) == "/var/run/groupn/agent.sock")
    }
}
