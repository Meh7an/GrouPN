import GrouPNCore
import SwiftUI

/// The Hubs page (design/screens/ScreenHubs.dc.html): one radio row per hub with its state, a
/// Connect or Disconnect button and a menu, the Rename sheet and the Remove question. Add Hub is
/// in the window's toolbar.
struct HubsView: View {
    let shell: ShellModel

    /// A control in the list that takes focus back, by its hub.
    fileprivate enum Place: Hashable {
        case radio(String)
        case menu(String)
    }

    @FocusState private var focused: Place?
    @AccessibilityFocusState private var spoken: Place?

    private var hubs: HubsModel { shell.hubs }

    var body: some View {
        @Bindable var hubs = shell.hubs
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text(Strings.hubsTitle)
                        .font(.title.weight(.semibold))
                        .accessibilityAddTraits(.isHeader)
                    Text(hubs.summary)
                        .foregroundStyle(.secondary)
                    list
                    if let note = hubs.limitNote {
                        Text(note)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Text(Strings.hubsIntro)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(Layout.margin)
            }
            NoticeBanner(lan: shell.lan)
        }
        .sheet(item: $hubs.renaming) { dialog in
            RenameHubSheet(dialog: dialog) {
                await hubs.saveRename(dialog)
            }
        }
        .alert(
            hubs.removing?.title ?? "",
            isPresented: isRemoving,
            presenting: hubs.removing
        ) { question in
            // No button takes Return, so it never removes by accident; Esc cancels.
            Button(Strings.cancel, role: .cancel) {}
                .keyboardShortcut(.cancelAction)
            Button(question.confirmLabel, role: .destructive) {
                Task { await hubs.change(.remove(question.id)) }
            }
        } message: { question in
            Text(question.body)
        }
        .onChange(of: hubs.renaming?.id) { before, now in
            if now == nil, let before {
                focus(.menu(before))
            }
        }
        .onChange(of: hubs.removing?.id) { before, now in
            if now == nil, let before {
                focus(.menu(before))
            }
        }
        .onChange(of: hubs.all.map(\.id)) { before, now in
            focusAfterRemoval(before, now)
        }
    }

    private var list: some View {
        // Read so the rows are drawn again after every answer, even a refusal that leaves the
        // hubs as they were.
        let _ = hubs.selectionShown
        let rows = hubs.rows(shell.rules.lists)
        return Card {
            ForEach(rows) { row in
                if row.id != rows.first?.id {
                    Divider().padding(.leading, 42)
                }
                HubRowView(
                    shell: shell,
                    row: row,
                    focused: $focused,
                    spoken: $spoken
                ) { step in
                    move(step, from: row.id, in: rows)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Strings.hubsListName)
    }

    private var isRemoving: Binding<Bool> {
        Binding {
            hubs.removing != nil
        } set: { isShown in
            if !isShown {
                hubs.removing = nil
            }
        }
    }

    /// The arrow keys only move focus: selecting a hub that is off would drop the VPN in Full.
    private func move(_ step: Int, from id: String, in rows: [HubRow]) {
        guard let index = rows.firstIndex(where: { $0.id == id }),
            rows.indices.contains(index + step)
        else { return }
        focused = .radio(rows[index + step].id)
    }

    /// After a hub is removed, focus goes to the row that took its place, or to the last one.
    private func focusAfterRemoval(_ before: [String], _ now: [String]) {
        guard let gone = before.firstIndex(where: { !now.contains($0) }), !now.isEmpty else {
            return
        }
        focus(.radio(now[min(gone, now.count - 1)]))
    }

    private func focus(_ place: Place) {
        focused = place
        spoken = place
    }
}

/// One hub: the radio button with its name and state, what to know about it, its button and its
/// menu.
private struct HubRowView: View {
    let shell: ShellModel
    let row: HubRow
    var focused: FocusState<HubsView.Place?>.Binding
    var spoken: AccessibilityFocusState<HubsView.Place?>.Binding
    let moveFocus: (Int) -> Void

    private var hubs: HubsModel { shell.hubs }
    private var isDown: Bool { row.state == .unreachable }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                radio
                if let action = row.action {
                    Button(action.label) {
                        Task { await hubs.change(action.call(row.id)) }
                    }
                    .fixedSize()
                    .disabled(!hubs.canAct)
                    .accessibilityLabel(row.actionName)
                }
                IconMenu(name: row.optionsName, systemImage: "ellipsis", size: iconButtonSize) {
                    menuItems
                }
                .focused(focused, equals: .menu(row.id))
                .accessibilityFocused(spoken, equals: .menu(row.id))
            }
            .frame(minHeight: 60)
            if let note = row.note {
                Text(note.text)
                    .font(.caption)
                    .foregroundStyle(
                        note.isError
                            ? AnyShapeStyle(Tokens.statusDownForeground) : AnyShapeStyle(.secondary)
                    )
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, 30)
                    .padding(.bottom, 10)
                    .announced(note.isError ? note.text : "")
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, 8)
        .contentShape(Rectangle())
        .contextMenu { menuItems }
    }

    /// The radio button takes the row's width, so its name and state are part of the target.
    private var radio: some View {
        Button {
            Task { await hubs.change(.select(row.id)) }
        } label: {
            HStack(spacing: 12) {
                RadioMark(isOn: row.isSelected)
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.name)
                        .fontWeight(.semibold)
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        if isDown {
                            Image(systemName: "exclamationmark.triangle.fill")
                        }
                        Text(row.stateLine)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(.caption)
                    .foregroundStyle(
                        isDown
                            ? AnyShapeStyle(Tokens.statusDownForeground) : AnyShapeStyle(.secondary)
                    )
                }
                Spacer(minLength: 0)
            }
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 60, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!hubs.canAct)
        .focused(focused, equals: .radio(row.id))
        .onKeyPress(.upArrow) {
            moveFocus(-1)
            return .handled
        }
        .onKeyPress(.downArrow) {
            moveFocus(1)
            return .handled
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.name)
        .accessibilityValue(row.stateLine)
        .accessibilityAddTraits(row.isSelected ? [.isButton, .isSelected] : .isButton)
        .accessibilityFocused(spoken, equals: .radio(row.id))
    }

    @ViewBuilder private var menuItems: some View {
        if !row.isSelected {
            Button(Strings.selectHub(row.name)) {
                Task { await hubs.change(.select(row.id)) }
            }
            .disabled(!hubs.canAct)
        }
        Button(Strings.copyAddressOn(row.name)) {
            Task { await shell.lan.copyAddress(row.address) }
        }
        Button(Strings.renameHubItem(row.name)) {
            hubs.openRename(row.id)
        }
        .disabled(!hubs.canAct)
        Divider()
        if row.isSelected {
            Button(Strings.removeHubSelected(row.name)) {}
                .disabled(true)
        } else {
            Button(Strings.removeHubItem(row.name)) {
                shell.openRemoveHub(row.id)
            }
            .disabled(!hubs.canAct)
        }
    }
}

/// A radio button's circle, as macOS draws one: filled in the accent color with a white dot, or
/// an empty ring.
private struct RadioMark: View {
    let isOn: Bool

    var body: some View {
        Circle()
            .fill(isOn ? Color.accentColor : .clear)
            .overlay {
                if isOn {
                    Circle()
                        .fill(.white)
                        .frame(width: 6, height: 6)
                } else {
                    Circle()
                        .strokeBorder(Tokens.borderControl)
                }
            }
            .frame(width: 18, height: 18)
            .accessibilityHidden(true)
    }
}

/// The Rename sheet: the name with its rules, and what is wrong with it or why the agent
/// refused it.
private struct RenameHubSheet: View {
    @Bindable var dialog: RenameHub
    let save: () async -> Void

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: dialog.title)
            Text(dialog.note)
                .fixedSize(horizontal: false, vertical: true)
            Field(label: Strings.hubNameLabel, error: dialog.error) {
                TextField(Strings.hubNameLabel, text: $dialog.input)
                    .autocorrectionDisabled()
                    .disabled(dialog.isSaving)
            }
            Text(Strings.hubNameHint)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(dialog.isSaving)
                Button(Strings.renameHub) {
                    Task { await save() }
                }
                .keyboardShortcut(.defaultAction)
                .prominentButton()
                .disabled(!dialog.canSave)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(dialog.isSaving)
    }
}

/// The Hubs menu's content, as the menu-bar item's right-click menu has it: the selected hub, a
/// check for each hub that is on, and the way to the Hubs page.
struct HubsMenuContent: View {
    let shell: ShellModel
    let manage: () -> Void

    var body: some View {
        let menu = shell.trayMenu
        // Read so the marks are drawn again after every answer.
        let _ = shell.hubs.selectionShown
        Group {
            Picker(Strings.menuSelectedHub, selection: selected(menu)) {
                ForEach(menu.hubs) { hub in
                    Text(hub.name).tag(hub.id)
                }
            }
            .pickerStyle(.inline)
            Section(Strings.menuConnectedHubs) {
                ForEach(menu.hubs) { hub in
                    Toggle(hub.name, isOn: isOn(hub))
                }
            }
        }
        .disabled(!menu.canChangeHubs)
        Divider()
        Button(Strings.menuManageHubs, action: manage)
    }

    private func selected(_ menu: TrayMenu) -> Binding<String> {
        Binding {
            menu.hubs.first(where: \.isSelected)?.id ?? ""
        } set: { id in
            Task { await shell.hubs.change(.select(id)) }
        }
    }

    private func isOn(_ hub: TrayHub) -> Binding<Bool> {
        Binding {
            hub.isOn
        } set: { isOn in
            Task { await shell.hubs.change(isOn ? .connect(hub.id) : .disconnect(hub.id)) }
        }
    }
}

/// "Change Hub", the link beside what a page shows of the selected hub, or "Manage Hubs" beside
/// what it shows of several.
struct ChangeHubLink: View {
    var title = Strings.changeHub
    let action: () -> Void

    var body: some View {
        Button(title, action: action)
            .buttonStyle(.link)
            .font(.caption)
            .frame(minHeight: 24)
    }
}

/// A rule's Through field: which hub it uses, and what happens while that hub is away.
struct ThroughField: View {
    let through: Through
    let pick: (Int) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Field(label: Strings.ruleThroughLabel, error: nil) {
                Picker(Strings.ruleThroughLabel, selection: chosen) {
                    ForEach(Array(through.labels.enumerated()), id: \.offset) { index, label in
                        Text(label).tag(index)
                    }
                }
                .pickerStyle(.menu)
            }
            if let note = through.note {
                Text(note)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var chosen: Binding<Int> {
        Binding(get: { through.chosen }, set: { pick($0) })
    }
}
