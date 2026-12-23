import AgentContract

/// The Through field of the rule forms: the hub an always rule goes through.
public struct Through: Sendable, Equatable {
    /// One hub the field offers; the first is whichever hub is selected.
    private struct Option: Sendable, Equatable {
        var hub: String?
        var label: String
        var note: String?
    }

    private let options: [Option]
    private let first: Int
    private var index: Int

    /// The field for a rule that names the hub `via`, on a device with `hubs`; nil where there
    /// is nothing to pick: one hub, and a rule that names none. A hub the rule names that is
    /// gone stays an option, so that opening the form changes nothing.
    init?(_ hubs: [HubStatus], via: String?) {
        guard hubs.count > 1 || via != nil else { return nil }
        let selected = hubs.first(where: \.selected)?.name ?? ""
        var options = [Option(hub: nil, label: Strings.throughSelected(selected), note: nil)]
        options += hubs.map { hub in
            HubState(hub) == .off
                ? Option(
                    hub: hub.id,
                    label: Strings.throughOff(hub.name),
                    note: Strings.throughNoteOff(hub.name)
                )
                : Option(hub: hub.id, label: hub.name, note: Strings.throughNote(hub.name))
        }
        if let via, RuleHub(hubs, via) == .removed {
            options.append(
                Option(
                    hub: via,
                    label: Strings.ruleRemovedHub,
                    note: Strings.ruleRemovedHubNote
                )
            )
        }
        self.options = options
        first = options.firstIndex { $0.hub == via } ?? 0
        index = first
    }

    /// The options, in order: "Selected hub (home now)", "home", "office", "lab (off)".
    public var labels: [String] {
        options.map(\.label)
    }

    public var chosen: Int {
        get { index }
        set {
            if options.indices.contains(newValue) {
                index = newValue
            }
        }
    }

    /// What the pick means when its hub is off or stops answering.
    public var note: String? {
        options[index].note
    }

    /// What the change sends: the hub's id, an empty text for the selected hub, or nil to leave
    /// the rule's hub as it is.
    var value: String? {
        index == first ? nil : options[index].hub ?? ""
    }
}
