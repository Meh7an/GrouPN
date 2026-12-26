import GrouPNCore
import SwiftUI

/// The Network Adapters page (canvas "GrouPN desktop routing screens"): how far adapter rules
/// apply here, then the adapters in the order the agent tries them, each with its rule menu.
/// Preferred adapters move with Move Up and Move Down in the menu, or Option-Up and Option-Down.
/// Below them, the apps with adapters of their own.
struct AdaptersView: View {
    let adapters: AdaptersModel
    let appAdapters: AppAdaptersModel

    /// The menu of the row that changed gets the focus back after its call, as the list is
    /// drawn again.
    @FocusState private var focused: String?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(Strings.adaptersTitle)
                    .font(.title.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                Text(adapters.intro)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Banner(text: adapters.enforcementNote, kind: adapters.isNotApplied ? .warning : .info)
                if let error = adapters.error {
                    Banner(text: error, kind: .error)
                }
                if adapters.isEmpty {
                    EmptyText(title: adapters.emptyTitle, text: adapters.emptyBody)
                } else {
                    Card {
                        ForEach(Array(adapters.rows.enumerated()), id: \.element.id) { index, row in
                            if index > 0 {
                                Divider().padding(.leading, 44)
                            }
                            AdapterRowView(adapters: adapters, row: row, focused: $focused)
                        }
                    }
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel(Strings.adapterListName)
                }
                if appAdapters.isKnown {
                    AppAdaptersSection(page: appAdapters)
                        .padding(.top, 8)
                }
            }
            .padding(Layout.margin)
        }
        .onChange(of: adapters.changed) { _, change in
            guard let change else { return }
            focused = change.id
            if !change.text.isEmpty {
                AccessibilityNotification.Announcement(change.text).post()
            }
        }
    }
}

/// One adapter: its kind's symbol, name, the BSD name and rule, what it carries or why it is
/// skipped, and its rule menu.
private struct AdapterRowView: View {
    let adapters: AdaptersModel
    let row: AdapterRow
    var focused: FocusState<String?>.Binding

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            Image(systemName: row.symbol)
                .font(.system(size: 16))
                .frame(width: 20)
                .foregroundStyle(row.isInUse ? Tokens.tunnelForeground : Tokens.routeDirect)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                    .font(.body.weight(row.isInUse ? .semibold : .regular))
                Text(row.ruleLine)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Text(row.stateLine)
                    .font(.caption)
                    .foregroundStyle(
                        row.isInUse ? AnyShapeStyle(Tokens.tunnelForeground) : AnyShapeStyle(.secondary)
                    )
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibleName)
            Spacer(minLength: 8)
            Menu {
                Picker(row.menuName, selection: choice) {
                    ForEach(AdapterChoice.allCases) { choice in
                        Text(choice.label).tag(choice)
                    }
                }
                .pickerStyle(.inline)
                if row.isPreferred {
                    Divider()
                    Button(Strings.moveUp) { Task { await adapters.moveUp(row) } }
                        .disabled(!row.canMoveUp)
                    Button(Strings.moveDown) { Task { await adapters.moveDown(row) } }
                        .disabled(!row.canMoveDown)
                }
            } label: {
                Text(row.choice.label)
            }
            .menuStyle(.button)
            .fixedSize()
            .capsuleButton()
            .disabled(adapters.isBusy)
            .focused(focused, equals: row.id)
            .accessibilityLabel(row.menuName)
            .accessibilityValue(row.choice.label)
            .onKeyPress(keys: [.upArrow, .downArrow], phases: .down) { press in
                guard press.modifiers.contains(.option), row.isPreferred else { return .ignored }
                Task {
                    if press.key == .upArrow {
                        await adapters.moveUp(row)
                    } else {
                        await adapters.moveDown(row)
                    }
                }
                return .handled
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 56)
    }

    private var choice: Binding<AdapterChoice> {
        Binding {
            row.choice
        } set: { choice in
            Task { await adapters.setRule(row, choice) }
        }
    }
}
