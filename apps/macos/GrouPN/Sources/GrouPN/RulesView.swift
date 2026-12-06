import AgentContract
import GrouPNCore
import SwiftUI

extension RuleEditor: Identifiable {}

/// The Rules view (design/screens/ScreenRules.dc.html): the line on top, the filter, Add Rule,
/// one list most specific first, Edit, Move and Remove in each row's menu, and Import and Export
/// in More Rule Options.
struct RulesView: View {
    let rules: RulesModel

    @State private var editing: RuleEditor?
    @State private var preview: RuleImportPreview?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if !rules.stateLine.isEmpty {
                    StateLine(text: rules.stateLine, isBypassed: rules.isBypassed)
                }
                if rules.isFirstLoad {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                } else if rules.isLoadFailed {
                    failed
                } else {
                    content
                }
            }
            .padding(Layout.margin)
        }
        .sheet(item: $editing) { editor in
            RuleSheet(editor: editor) {
                await rules.saveEditor(editor)
            }
        }
        .sheet(item: $preview) { preview in
            RuleImportSheet(preview: preview) {
                Task { await rules.importRules(preview) }
            }
        }
    }

    private var failed: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(Strings.rulesFailedTitle)
                .font(.headline)
            Text(rules.error ?? "")
                .foregroundStyle(.secondary)
            Button(Strings.tryAgain) {
                Task { await rules.load() }
            }
        }
    }

    @ViewBuilder private var content: some View {
        if let error = rules.error {
            Banner(text: error, kind: .error)
        }
        if let notice = rules.notice {
            Banner(text: notice, kind: .success)
                .onChange(of: notice, initial: true) {
                    AccessibilityNotification.Announcement(notice).post()
                }
        }
        HStack(spacing: 8) {
            if rules.isFilterShown {
                FilterPicker(rules: rules)
            }
            Spacer(minLength: 0)
            moreMenu
        }
        if rules.isEmpty {
            EmptyText(title: Strings.rulesEmptyTitle, text: Strings.rulesEmptyBody)
        }
        Button {
            editing = rules.makeEditor(nil)
        } label: {
            Label(Strings.addRule, systemImage: "plus")
        }
        .buttonStyle(.borderedProminent)
        .tint(Tokens.tunnelFill)
        .disabled(!rules.canEdit)
        if rules.isFilteredEmpty {
            Text(Strings.rulesFilteredEmpty)
                .foregroundStyle(.secondary)
        }
        if rules.hasRows {
            Card {
                ForEach(Array(rules.rows.enumerated()), id: \.element.id) { index, row in
                    if index > 0 {
                        Divider().padding(.leading, 12)
                    }
                    rowView(row)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(Strings.rulesListName)
        }
    }

    private var moreMenu: some View {
        Menu {
            Button(Strings.importRulesMenu) {
                Task { preview = await rules.previewImport() }
            }
            Button(Strings.exportRulesMenu) {
                Task { await rules.export() }
            }
        } label: {
            Image(systemName: "arrow.up.arrow.down")
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .frame(minWidth: 32, minHeight: 32)
        .help(Strings.rulesMore)
        .accessibilityLabel(Strings.rulesMore)
        .disabled(!rules.canEdit)
    }

    private func rowView(_ row: RuleRow) -> some View {
        HStack(spacing: 10) {
            RuleTag(isAlways: row.isAlways, word: row.tag)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.value)
                    .font(row.isAddress ? .body.monospaced() : .body)
                    .fontWeight(.semibold)
                Text(row.detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibleName)
            Spacer(minLength: 8)
            Menu {
                rowActions(row)
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .frame(minWidth: 24, minHeight: 24)
            .help(row.optionsName)
            .accessibilityLabel(row.optionsName)
            .disabled(!rules.canEdit)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 52)
        .contentShape(Rectangle())
        .contextMenu { rowActions(row) }
    }

    @ViewBuilder private func rowActions(_ row: RuleRow) -> some View {
        Button(Strings.ruleEdit) {
            editing = rules.makeEditor(row)
        }
        .disabled(!rules.canEdit)
        Button(row.moveLabel) {
            Task { await rules.move(row) }
        }
        .disabled(!rules.canEdit)
        Divider()
        Button(row.removeLabel) {
            Task { await rules.remove(row) }
        }
        .disabled(!rules.canEdit)
    }
}

/// All, Always and Never, each with its count.
private struct FilterPicker: View {
    @Bindable var rules: RulesModel

    var body: some View {
        Picker(Strings.rulesFilterName, selection: $rules.filter) {
            ForEach(RuleFilter.allCases, id: \.self) { filter in
                Text(rules.label(of: filter)).tag(filter)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .accessibilityLabel(Strings.rulesFilterName)
        .fixedSize()
    }
}

/// What the rules do now. While the VPN is down it is a warning with the bypassed route's
/// dashed line, so the state never rests on color alone.
private struct StateLine: View {
    let text: String
    let isBypassed: Bool

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if isBypassed {
                RouteDash(color: Tokens.statusBypassedForeground, isDashed: true)
            }
            Text(text)
                .font(.callout)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(RoundedRectangle(cornerRadius: 6).fill(background))
        .overlay {
            if isBypassed {
                RoundedRectangle(cornerRadius: 6).strokeBorder(Tokens.statusBypassedForeground)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var background: Color {
        isBypassed
            ? Tokens.statusBypassedBackground
            : Color(nsColor: .quaternaryLabelColor).opacity(0.5)
    }
}

/// The rule tag: a solid teal line and Always, or a dashed grey line and Never. The row's
/// spoken name says the list, so the tag itself is not read.
private struct RuleTag: View {
    let isAlways: Bool
    let word: String

    var body: some View {
        HStack(spacing: 6) {
            RouteDash(color: color, isDashed: !isAlways)
            Text(word)
                .font(.caption.weight(isAlways ? .semibold : .regular))
                .foregroundStyle(isAlways ? Tokens.tunnelForeground : Color.primary)
        }
        .padding(.horizontal, 8)
        .frame(height: 20)
        .overlay(Capsule().strokeBorder(color))
        .fixedSize()
        .accessibilityHidden(true)
    }

    private var color: Color {
        isAlways ? Tokens.tunnelForeground : Tokens.routeDirect
    }
}

/// A short route line: solid for through, dashed for direct and bypassed.
private struct RouteDash: View {
    let color: Color
    let isDashed: Bool

    var body: some View {
        Path { path in
            path.move(to: CGPoint(x: 0, y: 1))
            path.addLine(to: CGPoint(x: 14, y: 1))
        }
        .stroke(color, style: StrokeStyle(lineWidth: 2, dash: isDashed ? [4, 2] : []))
        .frame(width: 14, height: 2)
        .accessibilityHidden(true)
    }
}

/// The Add Rule and Edit sheets: the value with its error, Match for a domain, and the list.
private struct RuleSheet: View {
    @Bindable var editor: RuleEditor
    let save: () async -> Bool

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: editor.title)
            if let error = editor.saveError {
                Banner(text: error, kind: .error)
            }
            Field(label: Strings.ruleValueLabel, error: editor.valueError) {
                TextField(
                    Strings.ruleValueLabel,
                    text: $editor.value,
                    prompt: Text(Strings.ruleValuePlaceholder)
                )
                .autocorrectionDisabled()
            }
            if editor.isMatchShown {
                Field(label: Strings.ruleMatchLabel, error: nil) {
                    Picker(Strings.ruleMatchLabel, selection: $editor.match) {
                        ForEach(RuleEditor.matches, id: \.self) { match in
                            Text(RuleEditor.name(of: match)).tag(match)
                        }
                    }
                    .pickerStyle(.radioGroup)
                }
            }
            Field(label: Strings.ruleListLabel, error: nil) {
                Picker(Strings.ruleListLabel, selection: $editor.list) {
                    ForEach(RuleEditor.lists, id: \.self) { list in
                        Text(RuleEditor.choiceName(of: list)).tag(list)
                    }
                }
                .pickerStyle(.radioGroup)
            }
            Text(Strings.rulesHint)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(editor.isSaving)
                Button(editor.saveLabel, action: submit)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!editor.canSave)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(editor.isSaving)
    }

    private func submit() {
        Task {
            if await save() {
                dismiss()
            }
        }
    }
}

/// The import preview: what the file adds, the lines it skips behind Show Skipped Lines, then
/// Import N Rules or Cancel.
private struct RuleImportSheet: View {
    let preview: RuleImportPreview
    let confirm: () -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var isSkippedShown = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: preview.title)
            Text(preview.summary)
                .fixedSize(horizontal: false, vertical: true)
            if let skipped = preview.skippedSummary {
                Text(skipped)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                DisclosureGroup(Strings.importShowSkipped, isExpanded: $isSkippedShown) {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(Array(preview.skippedLines.enumerated()), id: \.offset) { line in
                            Text(line.element)
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 4)
                }
            }
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(preview.importLabel) {
                    dismiss()
                    confirm()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(!preview.canImport)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
    }
}
