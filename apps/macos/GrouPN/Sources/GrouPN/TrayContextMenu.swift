import AppKit
import GrouPNCore

/// The menu-bar item's right-click (and Control-click) menu, which a `.window` MenuBarExtra does
/// not give: the Windows tray menu's items, built from the models each time it opens. A left
/// click still opens the popover.
@MainActor
final class TrayContextMenu {
    static let shared = TrayContextMenu()

    private weak var statusItem: NSStatusItem?
    private var monitor: Any?

    private var shell: ShellModel { AppState.shared.shell }

    /// Watches clicks on `statusItem`'s button. SwiftUI hands the item over again when the label
    /// changes, so only the item is replaced then.
    func attach(to statusItem: NSStatusItem) {
        self.statusItem = statusItem
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.rightMouseDown, .leftMouseDown]) {
            event in
            let secondary =
                event.type == .rightMouseDown || event.modifierFlags.contains(.control)
            guard secondary, let window = event.window else { return event }
            // The event stays on this side: only the window's identity crosses to the main actor.
            let clicked = ObjectIdentifier(window)
            let opened = MainActor.assumeIsolated { TrayContextMenu.shared.open(in: clicked) }
            return opened ? nil : event
        }
    }

    /// Opens the menu when the click landed in the item's button; false for any other window.
    private func open(in window: ObjectIdentifier) -> Bool {
        guard let statusItem, let button = statusItem.button, let own = button.window,
            ObjectIdentifier(own) == window
        else { return false }
        // With a menu set, the button opens it in place of its action; tracking runs inside
        // performClick, so the menu is taken off again once it closes.
        statusItem.menu = makeMenu()
        button.performClick(nil)
        statusItem.menu = nil
        return true
    }

    private func makeMenu() -> NSMenu {
        let model = shell.trayMenu
        let status = shell.status
        let lan = shell.lan
        let menu = NSMenu()
        menu.autoenablesItems = false

        let stateLine = NSMenuItem(title: model.stateLine, action: nil, keyEquivalent: "")
        stateLine.isEnabled = false
        menu.addItem(stateLine)
        menu.addItem(.separator())
        menu.addItem(ActionItem(model.heroLabel, enabled: model.isHeroEnabled) {
            Task { await status.performHeroAction() }
        })
        if !model.hubs.isEmpty {
            menu.addItem(hubsMenu(model))
        }
        menu.addItem(Self.radioMenu(Strings.menuProfile, model.profiles, model.canSwitch) {
            profile in Task { await status.selectProfile(profile) }
        })
        menu.addItem(Self.radioMenu(Strings.menuExitRoute, model.exits, model.canSwitch) {
            exit in Task { await status.selectExit(exit) }
        })
        menu.addItem(.separator())
        menu.addItem(ActionItem(model.copyLabel, enabled: model.isCopyEnabled) {
            Task { await status.copyAddress() }
        })
        let peers = NSMenu()
        peers.autoenablesItems = false
        for peer in model.peers.items {
            peers.addItem(ActionItem(peer.label, enabled: peer.canCopy) {
                Task { await lan.copyAddress(peer.address) }
            })
        }
        let peersItem = NSMenuItem(title: Strings.menuCopyPeerAddress, action: nil, keyEquivalent: "")
        peersItem.submenu = peers
        peersItem.isEnabled = !model.peers.items.isEmpty
        menu.addItem(peersItem)
        if let named = model.peers.names {
            let names = NSMenu()
            names.autoenablesItems = false
            for peer in named {
                names.addItem(ActionItem(peer.label) {
                    Task { await lan.copyName(peer.name) }
                })
            }
            let namesItem = NSMenuItem(title: Strings.menuCopyPeerName, action: nil, keyEquivalent: "")
            namesItem.submenu = names
            namesItem.isEnabled = !named.isEmpty
            menu.addItem(namesItem)
        }
        if let more = model.peers.moreLabel {
            menu.addItem(ActionItem(more) { [shell] in
                shell.showPeers()
                WindowFronting.shared.show()
            })
        }
        menu.addItem(ActionItem(Strings.open) { WindowFronting.shared.show() })
        menu.addItem(.separator())
        menu.addItem(ActionItem(model.quitLabel) { NSApp.terminate(nil) })
        return menu
    }

    /// The Hubs submenu: the selected hub, a check for each hub that is on, and the way to the
    /// Hubs page, which stays open while no hub can change.
    private func hubsMenu(_ model: TrayMenu) -> NSMenuItem {
        let hubs = shell.hubs
        let submenu = NSMenu()
        submenu.autoenablesItems = false
        submenu.addItem(.sectionHeader(title: Strings.menuSelectedHub))
        for hub in model.hubs {
            let item = ActionItem(hub.name, enabled: model.canChangeHubs) {
                Task { await hubs.change(.select(hub.id)) }
            }
            item.state = hub.isSelected ? .on : .off
            submenu.addItem(item)
        }
        submenu.addItem(.separator())
        submenu.addItem(.sectionHeader(title: Strings.menuConnectedHubs))
        for hub in model.hubs {
            let item = ActionItem(hub.name, enabled: model.canChangeHubs) {
                Task { await hubs.change(hub.isOn ? .disconnect(hub.id) : .connect(hub.id)) }
            }
            item.state = hub.isOn ? .on : .off
            submenu.addItem(item)
        }
        submenu.addItem(.separator())
        submenu.addItem(ActionItem(Strings.menuManageHubs) { [shell] in
            shell.showHubs()
            WindowFronting.shared.show()
        })
        let item = NSMenuItem(title: Strings.hubsTitle, action: nil, keyEquivalent: "")
        item.submenu = submenu
        return item
    }

    /// A submenu of radio choices; a checkmark marks the one in use.
    private static func radioMenu<Value>(
        _ title: String,
        _ choices: [TrayChoice<Value>],
        _ enabled: Bool,
        pick: @escaping (Value) -> Void
    ) -> NSMenuItem {
        let submenu = NSMenu()
        submenu.autoenablesItems = false
        for choice in choices {
            let item = ActionItem(choice.title, enabled: choice.isEnabled) { pick(choice.value) }
            item.state = choice.isChecked ? .on : .off
            submenu.addItem(item)
        }
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.submenu = submenu
        item.isEnabled = enabled
        return item
    }
}

/// A menu item that runs a closure; VoiceOver reads its title, and its checkmark as its value.
private final class ActionItem: NSMenuItem {
    private let run: @MainActor () -> Void

    init(_ title: String, enabled: Bool = true, run: @escaping @MainActor () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(runAction), keyEquivalent: "")
        target = self
        isEnabled = enabled
    }

    @available(*, unavailable)
    required init(coder: NSCoder) {
        fatalError("not used from a nib")
    }

    // AppKit sends menu actions on the main thread.
    @MainActor @objc private func runAction() {
        run()
    }
}
