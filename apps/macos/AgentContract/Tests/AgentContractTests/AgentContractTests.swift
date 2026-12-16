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

@Test func routingFieldsKeepTheirPresenceOnTheWire() throws {
    var status = Groupn_Agent_V1_AgentStatus()
    status.servicesKept = 2
    status.appRules.stored = 2
    status.appRules.enforcement = .bestEffort
    status.appRules.notEnforceable = ["com.apple.Safari"]
    status.adapterEnforcement = .bestEffort
    var wifi = Groupn_Agent_V1_AdapterStatus()
    wifi.id = "3c:22:fb:04:05:06"
    wifi.name = "en0"
    wifi.kind = .wireless
    wifi.present = true
    wifi.rule.kind = .prefer
    wifi.rule.priority = 10
    wifi.carriesTunnel = true
    var dock = Groupn_Agent_V1_AdapterStatus()
    dock.id = "dock-eth"
    dock.rule.kind = .never
    status.adapters = [wifi, dock]

    let decoded = try Groupn_Agent_V1_AgentStatus(serializedBytes: status.serializedBytes() as [UInt8])

    #expect(decoded == status)
    #expect(decoded.adapters[0].hasKind && !decoded.adapters[0].hasSkipped)
    #expect(!decoded.adapters[1].hasKind && !decoded.adapters[1].present)
    #expect(decoded.appRules.notEnforceable == ["com.apple.Safari"])
}

@Test func aServiceLevelOverrideIsUnsetToClearIt() throws {
    var clear = Groupn_Agent_V1_SetServiceLevelRequest()
    clear.peer = "desk-01"
    clear.transport = .tcp
    clear.port = 3389
    var set = clear
    set.level = .full

    let cleared = try Groupn_Agent_V1_SetServiceLevelRequest(serializedBytes: clear.serializedBytes() as [UInt8])
    let kept = try Groupn_Agent_V1_SetServiceLevelRequest(serializedBytes: set.serializedBytes() as [UInt8])

    #expect(!cleared.hasLevel)
    #expect(kept.hasLevel && kept.level == .full)

    var entry = Groupn_Agent_V1_ServiceEntry()
    entry.announcedLevel = .lan
    entry.effectiveLevel = .lan
    #expect(!entry.hasLocalLevel)
    entry.localLevel = .lan
    #expect(entry.hasLocalLevel)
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
