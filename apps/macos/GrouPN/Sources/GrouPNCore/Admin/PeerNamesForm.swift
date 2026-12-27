import AgentContract
import Foundation
import Observation

/// The Names sheet of a peer in Admin (design/screens/ScreenPeerNamesEditMacLinux.dc.html): the
/// names an admin gives it besides its own. A name is checked as it is added, Save signs the whole
/// list once, and the hub decides in the end.
@MainActor
@Observable
public final class PeerNamesForm: Identifiable {
    /// The most names a peer can have besides its own.
    public nonisolated static let most = 8

    /// Names that programs look up by themselves (Windows for the last two).
    private nonisolated static let reserved = ["localhost", "wpad", "isatap"]

    public let peer: String
    private let hub: String

    /// The names the hub has for the peer.
    @ObservationIgnored private var before: [String]
    /// The hub's peers with their names, to say who has one.
    private var peers: [AdminPeerRow]
    /// The name in the list that the hub refused, since another peer has it.
    private var refused: String?
    /// The hub's list is being read, so nothing is added, removed or saved yet.
    private var isReading = true

    public private(set) var names: [String]

    public var input = "" {
        didSet {
            if input != oldValue {
                inputError = nil
            }
        }
    }

    /// Why the typed name was not added; cleared once it changes.
    public private(set) var inputError: String?
    /// Why the list was not read or saved, above it.
    public private(set) var error: String?
    public private(set) var isSaving = false
    /// What VoiceOver says once a name was added.
    public private(set) var announcement = ""

    /// The sheet for the peer of `row` on `hub`, before the hub's list was read again.
    init(_ row: AdminPeerRow, hub: String, peers: [AdminPeerRow]) {
        peer = row.name
        self.hub = hub
        self.peers = peers
        before = row.names
        names = row.names
    }

    public var title: String {
        Strings.adminNamesTitle(peer)
    }

    public var intro: String {
        Strings.adminNamesIntro(hub, peer)
    }

    /// Stands in place of the list while it is empty.
    public var noneText: String {
        Strings.adminNamesNone(peer)
    }

    /// "3 of 8", beside the field.
    public var count: String {
        Strings.adminNamesCount(names.count, Self.most)
    }

    /// The sentence in place of the field once the peer has as many names as it can.
    public var limit: String? {
        names.count < Self.most ? nil : Strings.adminNamesLimit(Self.most)
    }

    /// Why the hub refused a name in the list; nil while it may be saved.
    public func error(of name: String) -> String? {
        guard name == refused else { return nil }
        return owner(name).map { Strings.adminNameLost(name, $0) } ?? Strings.errorNameTaken(name)
    }

    public func removeName(_ name: String) -> String {
        Strings.adminNameRemove(name)
    }

    /// The line over the buttons: what Save does, or that it is on its way.
    public var note: String {
        isSaving ? Strings.adminNamesSaving : Strings.adminSignsNote
    }

    /// Whether names may be added and removed now.
    public var canEdit: Bool {
        !isReading && !isSaving
    }

    private var trimmedInput: String {
        limit == nil ? input.trimmingCharacters(in: .whitespacesAndNewlines) : ""
    }

    public var canAdd: Bool {
        canEdit && !trimmedInput.isEmpty && inputError == nil
    }

    /// Something changed, a typed name included, and nothing in the list or the field is wrong.
    public var canSave: Bool {
        canEdit && inputError == nil && refused == nil && (!trimmedInput.isEmpty || isChanged)
    }

    private var isChanged: Bool {
        Set(names) != Set(before)
    }

    /// Adds the typed name, or says under the field why it can't be one.
    @discardableResult
    public func add() -> Bool {
        guard canAdd else { return false }
        let name = trimmedInput
        if let reason = check(name) {
            inputError = reason
            return false
        }
        input = ""
        names.append(name)
        announcement = Strings.adminNameAdded(name, count)
        return true
    }

    private func check(_ name: String) -> String? {
        if let invalid = AddPeerForm.checkName(name) {
            return invalid
        }
        if Self.reserved.contains(name) {
            return Strings.adminNameReserved(name)
        }
        if name == peer || names.contains(name) {
            return Strings.adminNameTwice(peer, name)
        }
        return owner(name).map { Strings.errorNameUsed(name, $0) }
    }

    /// The other peer that has `name`, as its own or by hand.
    private func owner(_ name: String) -> String? {
        peers.first { $0.name != peer && $0.has(name) }?.name
    }

    public func remove(_ name: String) {
        guard canEdit else { return }
        names.removeAll { $0 == name }
        // The same name added again is said again.
        announcement = ""
        if refused == name {
            refused = nil
        }
    }

    /// Starts to save: a name typed but not added counts as added. Nil when nothing is to be saved,
    /// or the typed name can't be one.
    func beginSave() -> AdminAction? {
        guard canSave, trimmedInput.isEmpty || add() else { return nil }
        error = nil
        isSaving = true
        return .with {
            $0.setPeerNames.name = peer
            $0.setPeerNames.names = names
        }
    }

    /// Takes a name of the list that another peer has. The hub's list is read again first, to say
    /// who: `finishRead` ends the save. False for a name that is not in the list.
    func refuse(taken name: String) -> Bool {
        guard names.contains(name) else { return false }
        refused = name
        return true
    }

    /// Takes why nothing was saved.
    func fail(_ reason: String?) {
        isSaving = false
        error = reason
    }

    /// Takes the hub's list, or with `failure` why it could not be read. What was changed here
    /// stays.
    func finishRead(_ rows: [AdminPeerRow], failure: String?) {
        let wasReading = isReading
        let wasChanged = isChanged
        isReading = false
        if refused != nil {
            isSaving = false
        }
        if let failure {
            if wasReading {
                error = failure
            }
            return
        }
        peers = rows
        if let row = rows.first(where: { $0.name == peer }) {
            before = row.names
            if !wasChanged {
                names = row.names
            }
        }
    }
}
