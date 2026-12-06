import AgentContract
import GrouPNCore
import SwiftUI

extension ExitPicker: Identifiable {}
extension AddressChange: Identifiable {}

/// The exit route sheet (design/screens/ScreenRouting.dc.html): REALITY and the CDN fallback,
/// a route not set up yet shown off with its reason.
struct ExitPickerSheet: View {
    @Bindable var picker: ExitPicker
    let use: (Exit) -> Void

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            SheetTitle(text: Strings.exitPickerTitle)
            Text(Strings.exitPickerIntro)
                .foregroundStyle(.secondary)
            Picker(Strings.exitPickerTitle, selection: $picker.chosen) {
                choice(.reality, Strings.exitRealityDescription)
                    .disabled(!picker.isRealityOffered)
                choice(.cdn, Strings.exitCdnDescription)
                    .disabled(!picker.isCdnOffered)
            }
            .pickerStyle(.radioGroup)
            .labelsHidden()
            if picker.isCdnNoteVisible {
                Text(Strings.exitNotSetUp)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            Text(Strings.exitPickerNote)
                .font(.callout)
                .fixedSize(horizontal: false, vertical: true)
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(picker.useLabel) {
                    use(picker.chosen)
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(!picker.canUse)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
    }

    private func choice(_ exit: Exit, _ description: String) -> some View {
        (Text(Names.name(of: exit)) + Text("\n" + description).font(.caption))
            .tag(exit)
    }
}

/// The Change My Address sheet (design/screens/ScreenRouting.dc.html): "10.66.0." and a host
/// number, with the free ones suggested as typed.
struct AddressChangeSheet: View {
    @Bindable var change: AddressChange

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: Strings.addressChangeTitle)
            Text(change.intro)
                .fixedSize(horizontal: false, vertical: true)
            if let error = change.error {
                Banner(text: error, kind: .error)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(Strings.newAddress)
                    .font(.headline)
                HStack(spacing: 4) {
                    Text(change.prefix)
                        .font(.body.monospaced())
                        .accessibilityHidden(true)
                    TextField(Strings.newAddress, text: $change.input)
                        .labelsHidden()
                        .font(.body.monospaced())
                        .textInputSuggestions {
                            ForEach(change.suggestions, id: \.self) { host in
                                Text(change.prefix + host)
                                    .textInputCompletion(host)
                            }
                        }
                        .accessibilityLabel(Strings.newAddress + " " + change.prefix)
                        .disabled(!change.canEdit)
                        .onSubmit(submit)
                }
                if let fieldError = change.fieldError {
                    Text(fieldError)
                        .font(.callout)
                        .foregroundStyle(Tokens.statusDownForeground)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Text(Strings.newAddressHint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Text(Strings.addressChangeRestarts)
                .font(.callout)
            if change.isChanging {
                HStack(spacing: 8) {
                    ProgressView()
                        .controlSize(.small)
                    Text(Strings.addressChanging)
                }
                .accessibilityElement(children: .combine)
            }
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(change.isChanging)
                Button(Strings.changeAddress, action: submit)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!change.canChange)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(change.isChanging)
        .task { await change.load() }
    }

    private func submit() {
        Task {
            if await change.change() {
                dismiss()
            }
        }
    }
}

/// A sheet's heading.
struct SheetTitle: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.title3.weight(.semibold))
            .accessibilityAddTraits(.isHeader)
    }
}

/// A sheet's buttons at its trailing edge.
struct SheetButtons<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        HStack(spacing: 8) {
            Spacer()
            content
        }
        .padding(.top, 4)
    }
}
