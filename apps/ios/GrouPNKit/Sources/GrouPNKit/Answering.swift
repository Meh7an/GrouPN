import Foundation
import MobileCore

/// The calls that are the core's alone, the same whether it is awake or at rest. The tunnel answers the
/// others itself.
extension Call {
    /// Runs the call on `core`. Nil for one that is the tunnel's.
    func run(on core: Core) throws -> Reply? {
        switch self {
        case .state: return .done
        case let .previewHub(bundle): return .hubPreview(try core.previewHub(bundle: bundle))
        case let .importHub(bundle, selection, name):
            return .hubImport(try core.importHub(bundle: bundle, selection: selection, name: name))
        case let .selectHub(id): try core.selectHub(id: id)
        case let .renameHub(id, name): return .text(try core.renameHub(id: id, name: name))
        case let .removeHub(id): try core.removeHub(id: id)
        case .disconnect: try core.disconnect()
        case let .connectHub(id): try core.connectHub(id: id)
        case let .disconnectHub(id): try core.disconnectHub(id: id)
        case let .select(selection): try core.select(selection: selection)
        case .rules: return .rules(try core.rules())
        case let .addRule(list, value, subdomains, hub):
            try core.addRule(list: list, value: value, subdomains: subdomains, hub: hub)
        case let .updateRule(rule, list, value, subdomains, hub):
            try core.updateRule(rule: rule, list: list, value: value, subdomains: subdomains, hub: hub)
        case let .removeRule(rule): try core.removeRule(rule: rule)
        case let .importRules(file): return .rulesImport(try core.importRules(rulesFile: file))
        case .rulesFile: return .text(try core.rulesFile())
        case .devices: return .devices(try core.devices())
        case .peerNames: return .peerNames(try core.peerNames())
        case .services: return .services(try core.services())
        case let .setServiceLevel(peer, `protocol`, port, level, hub):
            try core.setServiceLevel(peer: peer, protocol: `protocol`, port: port, level: level, hub: hub)
        case .localServices: return .localServices(try core.localServices())
        case let .setLocalServices(services):
            return .localServices(try core.setLocalServices(services: services))
        case .freeAddresses: return .addresses(try core.freeAddresses())
        case let .requestAddress(host): return .text(try core.requestAddress(host: host))
        case let .setLanDirect(on): try core.setLanDirect(on: on)
        case let .diagnostics(client): return .diagnostics(try core.diagnostics(client: client))
        case .connect, .setNetworkChoice, .setAlerts, .stopping, .startOver: return nil
        }
        return .done
    }
}
