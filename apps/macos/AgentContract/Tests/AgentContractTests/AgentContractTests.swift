import SwiftProtobuf
import Testing

import AgentContract

@Test func statusSurvivesTheWireFormat() throws {
    var status = Groupn_Agent_V1_AgentStatus()
    status.connection.connected.selection.profile = .full
    status.connection.connected.selection.exit = .reality
    status.connection.connected.since = Google_Protobuf_Timestamp(seconds: 1_764_320_040)
    status.exits = [.reality, .cdn]
    status.routes.lan = .through
    status.routes.always = .bypassed
    status.rules.always = 3
    status.address = "10.66.0.21"

    let bytes: [UInt8] = try status.serializedBytes()
    let decoded = try Groupn_Agent_V1_AgentStatus(serializedBytes: bytes)

    #expect(decoded == status)
    #expect(decoded.connection.connected.since.seconds == 1_764_320_040)
    #expect(decoded.routes.hasLan && !decoded.routes.hasInternet)
    #expect(decoded.hasAddress)
}

@Test func errorCarriesTheFieldsTheAppWordsItFrom() throws {
    var response = Groupn_Agent_V1_RequestAddressResponse()
    response.error.server.addressTaken.host.number = 22
    response.error.server.addressTaken.host.address = "10.66.0.22"
    response.error.server.addressTaken.by = "desk-01"

    let bytes: [UInt8] = try response.serializedBytes()
    let decoded = try Groupn_Agent_V1_RequestAddressResponse(serializedBytes: bytes)

    guard case .error(let error)? = decoded.result else {
        Issue.record("expected an error, got \(String(describing: decoded.result))")
        return
    }
    #expect(error.server.addressTaken.host.address == "10.66.0.22")
    #expect(error.server.addressTaken.by == "desk-01")
}
