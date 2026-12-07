import GrouPNCore
import SwiftUI

/// The Diagnostics page (design/screens/ScreenSystem.dc.html): the agent's health as a
/// definition list, the old services' warning, and Export Diagnostics… with its note.
struct DiagnosticsView: View {
    let diagnostics: DiagnosticsModel

    /// The save sheet drops keyboard focus to Back when it closes; it goes back to Export.
    @FocusState private var isExportFocused: Bool

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(Strings.diagnosticsTitle)
                    .font(.title.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                if let error = diagnostics.error {
                    Banner(text: error, kind: .error)
                }
                if let notice = diagnostics.notice {
                    Banner(text: notice, kind: .success)
                }
                Card {
                    ForEach(Array(diagnostics.rows.enumerated()), id: \.element.id) { index, row in
                        if index > 0 {
                            Divider().padding(.leading, 12)
                        }
                        DefinitionRow(row: row)
                    }
                }
                if let warning = diagnostics.legacyWarning {
                    Banner(text: warning, kind: .warning)
                }
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 8) {
                        Button(Strings.exportDiagnostics) {
                            Task {
                                await diagnostics.export()
                                isExportFocused = true
                            }
                        }
                        .focused($isExportFocused)
                        .disabled(!diagnostics.canExport)
                        if diagnostics.isExporting {
                            ProgressView()
                                .controlSize(.small)
                        }
                    }
                    Text(Strings.exportDiagnosticsNote)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(Layout.margin)
        }
    }
}

/// A term above its value, read as one element ("Stream, Sending and receiving").
private struct DefinitionRow: View {
    let row: DiagnosticsRow

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.label)
                .font(.caption)
                .foregroundStyle(.secondary)
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if row.isWarning {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(Tokens.statusBypassedForeground)
                        .accessibilityHidden(true)
                }
                Text(row.value)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
    }
}
