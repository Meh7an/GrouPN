import GrouPNCore
import SwiftUI

extension SniForm: Identifiable {}
extension CdnForm: Identifiable {}

/// Admin's Server settings: the REALITY SNI and the CDN fallback as the server has them now,
/// each with its Change sheet, and the root step a CDN change leaves on the server. Every
/// change reaches every node, so Return cancels its sheet and the turn-off alert.
struct AdminSettingsView: View {
    let settings: AdminSettingsModel

    @State private var sniForm: SniForm?
    @State private var cdnForm: CdnForm?
    @State private var isTurningOff = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(Strings.adminSettingsIntro)
                .fixedSize(horizontal: false, vertical: true)
            if settings.isLoadFailed {
                failed
            } else {
                content
            }
        }
        .sheet(item: $sniForm) { form in
            SniSheet(form: form, impact: settings.sniImpact) {
                await settings.changeSni(form)
            }
        }
        .sheet(item: $cdnForm) { form in
            CdnSheet(form: form) {
                await settings.setCdn(form)
            }
        }
        .alert(Strings.adminCdnOffTitle, isPresented: $isTurningOff) {
            Button(Strings.cancel, role: .cancel) {}
                .keyboardShortcut(.cancelAction)
            Button(Strings.adminCdnOffButton, role: .destructive) {
                Task { await settings.turnOffCdn() }
            }
        } message: {
            Text(Strings.adminCdnOffBody + "\n\n" + Strings.adminSignsNote)
        }
    }

    private var failed: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(Strings.adminSettingsFailedTitle)
                .font(.headline)
            Text(settings.error ?? "")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Button(Strings.tryAgain) {
                Task { await settings.load() }
            }
        }
    }

    @ViewBuilder private var content: some View {
        if let error = settings.error {
            Banner(text: error, kind: .error)
        }
        if let notice = settings.notice {
            Banner(text: notice, kind: .success)
        }
        if let step = settings.rootStep {
            RootStepBar(step: step, copy: settings.copyRootStep, close: settings.dismissRootStep)
        }
        if !settings.isLoaded {
            ProgressView()
                .frame(maxWidth: .infinity)
        } else {
            Card {
                sniRow
                Divider().padding(.leading, 12)
                cdnRow
            }
        }
    }

    private var sniRow: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(Strings.adminSniLabel)
                    .font(.headline)
                Text(settings.sni)
                    .font(.body.monospaced())
                    .textSelection(.enabled)
                Text(Strings.adminSniHint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            Button(Strings.adminSniChangeButton) {
                sniForm = settings.newSniForm()
            }
            .disabled(!settings.canChange)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    private var cdnRow: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(Strings.adminCdnLabel)
                    .font(.headline)
                Text(settings.cdnSummary)
                    .font(settings.isCdnOn ? .body.monospaced() : .body)
                    .textSelection(.enabled)
                if !settings.cdnDetail.isEmpty {
                    Text(settings.cdnDetail)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                }
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            Button(settings.cdnSetLabel) {
                cdnForm = settings.newCdnForm()
            }
            .disabled(!settings.canChange)
            if settings.isCdnOn {
                Button(Strings.adminCdnTurnOff) {
                    isTurningOff = true
                }
                .disabled(!settings.canChange)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }
}

/// The root command the server needs next, selectable, with Copy Command and a close button.
private struct RootStepBar: View {
    let step: String
    let copy: () -> Void
    let close: () -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(Tokens.statusBypassedForeground)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 6) {
                Text(Strings.adminRootStepTitle)
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                Text(Strings.adminRootStepBody)
                    .fixedSize(horizontal: false, vertical: true)
                Text(step)
                    .font(.body.monospaced())
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Button(Strings.adminCopyCommand, action: copy)
            }
            Spacer(minLength: 0)
            IconButton(Strings.dismiss, systemImage: "xmark", action: close)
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
    }
}

/// The Change the REALITY SNI sheet: what the change does, then the new name.
private struct SniSheet: View {
    @Bindable var form: SniForm
    let impact: String
    let save: () async -> Bool

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: Strings.adminSniTitle)
            if let error = form.error {
                Banner(text: error, kind: .error)
            }
            Text(form.now)
            Text(impact)
                .fixedSize(horizontal: false, vertical: true)
            Field(label: Strings.adminSniLabel, error: form.inputError) {
                TextField(
                    Strings.adminSniLabel,
                    text: $form.input,
                    prompt: Text(Strings.adminSniPlaceholder)
                )
                .disabled(!form.canEdit)
            }
            Text(Strings.adminSignsNote)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            SheetButtons {
                CancelButton(isBusy: form.isBusy)
                Button(Strings.adminSniButton, action: submit)
                    .disabled(!form.canSave)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(form.isBusy)
    }

    private func submit() {
        Task {
            if await save() {
                dismiss()
            }
        }
    }
}

/// The Turn On and Change sheets of the CDN fallback: domain, origin port and optional edge.
private struct CdnSheet: View {
    @Bindable var form: CdnForm
    let save: () async -> Bool

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: form.title)
            if let error = form.error {
                Banner(text: error, kind: .error)
            }
            Text(Strings.adminCdnImpact)
                .fixedSize(horizontal: false, vertical: true)
            Field(label: Strings.adminCdnDomainLabel, error: form.domainError) {
                TextField(
                    Strings.adminCdnDomainLabel,
                    text: $form.domain,
                    prompt: Text(Strings.adminCdnDomainPlaceholder)
                )
                .disabled(!form.canEdit)
            }
            Hint(text: Strings.adminCdnDomainHint)
            Field(label: Strings.adminCdnPortLabel, error: nil) {
                Picker(Strings.adminCdnPortLabel, selection: $form.port) {
                    ForEach(CdnForm.ports, id: \.self) { port in
                        Text(String(port)).tag(port)
                    }
                }
                .pickerStyle(.menu)
                .fixedSize()
                .disabled(!form.canPickPort)
            }
            if form.isPortLocked {
                Hint(text: Strings.adminCdnPortLocked)
            }
            Field(label: Strings.adminCdnEdgeLabel, error: form.edgeError) {
                TextField(Strings.adminCdnEdgeLabel, text: $form.edge)
                    .disabled(!form.canEdit)
            }
            Hint(text: Strings.adminCdnEdgeHint)
            SheetButtons {
                CancelButton(isBusy: form.isBusy)
                Button(form.saveLabel, action: submit)
                    .disabled(!form.canSave)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(form.isBusy)
    }

    private func submit() {
        Task {
            if await save() {
                dismiss()
            }
        }
    }
}

/// Cancel as the sheet's default button, so Return never changes the server by accident; Esc
/// still cancels.
private struct CancelButton: View {
    let isBusy: Bool

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Button(Strings.cancel, role: .cancel) { dismiss() }
            .keyboardShortcut(.defaultAction)
            .prominentButton()
            .disabled(isBusy)
            .onExitCommand {
                if !isBusy {
                    dismiss()
                }
            }
    }
}

/// A field's hint under it.
private struct Hint: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }
}
