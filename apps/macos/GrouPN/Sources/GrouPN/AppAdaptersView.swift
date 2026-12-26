import GrouPNCore
import SwiftUI

/// The sheet for an app's own adapters, from Add App… (the app first), a row or an app's rule.
struct AppAdaptersRequest: Identifiable {
    let id = UUID()
    /// The first step; nil when the sheet opened for an app.
    let picker: AppPickerModel?
    let editor: AppAdaptersEditor?
}

/// Adapters for apps, the Network Adapters page's second part
/// (design/screens/ScreenAppAdaptersMacLinux.dc.html): what it does to the rest of the Mac, the
/// apps with the adapter each uses now, and Add App….
struct AppAdaptersSection: View {
    let page: AppAdaptersModel

    @State private var request: AppAdaptersRequest?
    @FocusState private var focused: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(Strings.appAdaptersTitle)
                    .font(.title3.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                Text(Strings.appAdaptersIntro)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let note = page.standingNote {
                Banner(text: note, kind: .info)
            }
            if let error = page.error {
                Banner(text: error, kind: .error)
            }
            if !page.isEmpty {
                Card {
                    ForEach(Array(page.rows.enumerated()), id: \.element.id) { index, row in
                        if index > 0 {
                            Divider().padding(.leading, 48)
                        }
                        rowView(row)
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel(Strings.appAdaptersTitle)
            }
            Button(Strings.appAdaptersAdd) {
                request = AppAdaptersRequest(picker: page.makePicker(), editor: nil)
            }
            .disabled(page.isBusy)
        }
        .sheet(item: $request) { request in
            AppAdaptersSheet(page: page, request: request)
        }
        .onChange(of: page.changed) { _, change in
            guard let change else { return }
            focused = change.id
            AccessibilityNotification.Announcement(change.text).post()
        }
    }

    private func rowView(_ row: AppAdaptersRow) -> some View {
        HStack(alignment: .center, spacing: 12) {
            AppIcon(path: row.path)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                    .fontWeight(.semibold)
                Text(row.prefers)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if let uses = row.uses {
                    Text(uses)
                        .font(.caption)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let note = row.note {
                    ProblemLine(problem: note)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibleName)
            Spacer(minLength: 8)
            IconMenu(name: row.menuName) {
                rowActions(row)
            }
            .disabled(page.isBusy)
            .focused($focused, equals: row.id)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 56)
        .contentShape(Rectangle())
        .contextMenu { rowActions(row) }
    }

    @ViewBuilder private func rowActions(_ row: AppAdaptersRow) -> some View {
        Button(Strings.appAdaptersChange) {
            let editor = page.makeEditor(app: row.id, name: row.name)
            request = AppAdaptersRequest(picker: nil, editor: editor)
        }
        .disabled(page.isBusy)
        Button(row.removeLabel) {
            Task { await page.remove(row) }
        }
        .disabled(page.isBusy)
    }
}

/// What a rule or an app's adapters can't simply do now, with an icon, and as a warning in the
/// warning color.
struct ProblemLine: View {
    let problem: RuleProblem

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
            Image(systemName: problem.isWarning ? "exclamationmark.triangle.fill" : "info.circle")
            Text(problem.text)
                .fixedSize(horizontal: false, vertical: true)
        }
        .font(.caption)
        .foregroundStyle(
            problem.isWarning
                ? AnyShapeStyle(Tokens.statusBypassedForeground) : AnyShapeStyle(.secondary)
        )
    }
}

/// What the first app with adapters of its own does to the rest of the Mac.
struct TrafficWarningNote: View {
    let warning: TrafficWarning

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(Tokens.statusBypassedForeground)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(warning.title)
                    .fontWeight(.semibold)
                Text(warning.text)
            }
            .font(.callout)
            .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(12)
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(Tokens.statusBypassedBackground)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(Tokens.statusBypassedForeground)
        )
        .accessibilityElement(children: .combine)
        .announced("\(warning.title). \(warning.text)")
    }
}

/// The sheet in two steps: the app, then its adapters in order.
struct AppAdaptersSheet: View {
    let page: AppAdaptersModel
    let request: AppAdaptersRequest

    @Environment(\.dismiss) private var dismiss
    @State private var editor: AppAdaptersEditor?

    init(page: AppAdaptersModel, request: AppAdaptersRequest) {
        self.page = page
        self.request = request
        _editor = State(initialValue: request.editor)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let editor {
                OrderStep(editor: editor)
                SheetButtons {
                    if request.picker != nil {
                        Button(Strings.back) { self.editor = nil }
                            .disabled(editor.isSaving)
                    }
                    Button(Strings.cancel, role: .cancel) { dismiss() }
                        .keyboardShortcut(.cancelAction)
                        .disabled(editor.isSaving)
                    Button(editor.saveLabel) { save(editor) }
                        .keyboardShortcut(.defaultAction)
                        .prominentButton()
                        .disabled(!editor.canSave)
                }
            } else if let picker = request.picker {
                SheetTitle(text: Strings.appAdaptersChoose)
                AppChooser(picker: picker)
                SheetButtons {
                    Button(Strings.cancel, role: .cancel) { dismiss() }
                        .keyboardShortcut(.cancelAction)
                    Button(Strings.next) {
                        if let app = picker.chosen {
                            editor = page.makeEditor(app: app.id, name: app.name)
                        }
                    }
                    .keyboardShortcut(.defaultAction)
                    .prominentButton()
                    .disabled(!picker.canAdd)
                }
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(editor?.isSaving == true)
    }

    private func save(_ editor: AppAdaptersEditor) {
        Task {
            if await page.save(editor) {
                dismiss()
            }
        }
    }
}

/// The second step: the chosen adapters with their buttons, Add Adapter, and what a first app
/// changes. Option-Up and Option-Down move an adapter too.
private struct OrderStep: View {
    let editor: AppAdaptersEditor

    private enum Control: Hashable {
        case up(String)
        case down(String)
        case remove(String)
        case add
    }

    @FocusState private var focused: Control?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            SheetTitle(text: editor.title)
            Text(editor.intro)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        if let error = editor.saveError {
            Banner(text: error, kind: .error)
        }
        if !editor.chosen.isEmpty {
            Card {
                ForEach(editor.rows) { row in
                    if row.place > 1 {
                        Divider().padding(.leading, 36)
                    }
                    rowView(row)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(editor.listName)
        }
        VStack(alignment: .leading, spacing: 6) {
            Menu(Strings.appAdaptersAddOne) {
                ForEach(editor.options) { option in
                    Button(option.label) { editor.add(option.id) }
                }
            }
            .menuStyle(.button)
            .fixedSize()
            .disabled(!editor.canAdd)
            .focused($focused, equals: .add)
            if let hint = editor.hint {
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        if let warning = editor.warning {
            TrafficWarningNote(warning: warning)
        }
        // The move that finished keeps the focus on its adapter, on the other button where the
        // one pressed is off now.
        Color.clear
            .frame(height: 0)
            .accessibilityHidden(true)
            .onChange(of: editor.changed) { _, change in
                guard let change else { return }
                focused = control(after: change.id)
                AccessibilityNotification.Announcement(change.text).post()
            }
    }

    private func control(after id: String) -> Control {
        guard let row = editor.rows.first(where: { $0.id == id }) else { return .add }
        return switch focused {
        case .up where row.canMoveUp: .up(id)
        case .up where row.canMoveDown: .down(id)
        case .down where row.canMoveDown: .down(id)
        case .down where row.canMoveUp: .up(id)
        case .add where editor.canAdd: .add
        default: .remove(id)
        }
    }

    private func rowView(_ row: ChosenAdapter) -> some View {
        HStack(alignment: .center, spacing: 8) {
            HStack(alignment: .center, spacing: 8) {
                Text(String(row.place))
                    .fontWeight(.semibold)
                    .monospacedDigit()
                    .frame(width: 14)
                VStack(alignment: .leading, spacing: 1) {
                    Text(row.name)
                        .fontWeight(.semibold)
                    Text(row.state)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibleName)
            Spacer(minLength: 4)
            IconButton(row.moveUpName, systemImage: "chevron.up") { editor.moveUp(row.id) }
                .disabled(!row.canMoveUp || editor.isSaving)
                .focused($focused, equals: .up(row.id))
            IconButton(row.moveDownName, systemImage: "chevron.down") { editor.moveDown(row.id) }
                .disabled(!row.canMoveDown || editor.isSaving)
                .focused($focused, equals: .down(row.id))
            IconButton(row.removeName, systemImage: "xmark") { editor.remove(row.id) }
                .disabled(editor.isSaving)
                .focused($focused, equals: .remove(row.id))
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 48)
        .onKeyPress(keys: [.upArrow, .downArrow], phases: .down) { press in
            guard press.modifiers.contains(.option) else { return .ignored }
            if press.key == .upArrow {
                editor.moveUp(row.id)
            } else {
                editor.moveDown(row.id)
            }
            return .handled
        }
    }
}
