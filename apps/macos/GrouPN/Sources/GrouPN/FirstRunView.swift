import AgentContract
import GrouPNCore
import SwiftUI
import UniformTypeIdentifiers

/// First run's single page (design/screens/ScreenFirstRun.dc.html): choose or drop the bundle,
/// review it, then Import and Connect. It also serves More, then Import Bundle.
struct FirstRunView: View {
    let model: FirstRunModel
    let heading: String

    @State private var isChoosing = false
    @State private var isTargeted = false

    /// `.groupn` files, declared by no app, so the system makes a dynamic type for them.
    private static let bundleTypes: [UTType] = [UTType(filenameExtension: "groupn") ?? .data]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(heading)
                    .font(.title.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                Text(Strings.firstRunIntro)
                    .fixedSize(horizontal: false, vertical: true)

                switch model.step {
                case .choose:
                    dropArea
                    Text(Strings.noBundleHint)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                case .review:
                    review
                case .fileError:
                    fileError
                }
            }
            .padding(Layout.margin)
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first, model.canChoose else { return false }
            load(url)
            return true
        } isTargeted: { isTargeted = $0 }
        .fileImporter(isPresented: $isChoosing, allowedContentTypes: Self.bundleTypes) { result in
            if case .success(let url) = result {
                load(url)
            }
        }
    }

    private var dropArea: some View {
        VStack(spacing: 12) {
            Image(systemName: "doc")
                .font(.system(size: 32))
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text(Strings.dropHere)
            Button(Strings.chooseBundle) {
                isChoosing = true
            }
            .disabled(!model.canChoose)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 24)
        .background(
            RoundedRectangle(cornerRadius: 6)
                .strokeBorder(
                    isTargeted ? Color.accentColor : Tokens.borderControl,
                    style: StrokeStyle(lineWidth: isTargeted ? 2 : 1, dash: [6, 4])
                )
        )
    }

    private var fileRow: some View {
        HStack(spacing: 8) {
            Image(systemName: "doc")
                .accessibilityHidden(true)
            Text(model.fileName)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 8)
            Button(Strings.chooseAnother) {
                isChoosing = true
            }
            .disabled(!model.canChoose)
        }
    }

    @ViewBuilder private var review: some View {
        fileRow
        Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 8) {
            reviewRow(Strings.reviewDevice, model.device)
            reviewRow(Strings.reviewKind, model.kind)
            reviewRow(Strings.reviewAddress, model.address, monospaced: true)
            reviewRow(Strings.reviewProfiles, Strings.profilesAll)
        }
        VStack(alignment: .leading, spacing: 8) {
            Text(Strings.startWith)
                .font(.headline)
            Picker(Strings.startWith, selection: startProfile) {
                ForEach(Names.profiles, id: \.self) { profile in
                    Text(Names.name(of: profile)).tag(profile)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .accessibilityLabel(Strings.startWith)
        }
        Label(Strings.keysNotice, systemImage: "lock")
            .font(.callout)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        if let error = model.importError {
            Banner(text: error, kind: .error) { EmptyView() }
        }
        HStack {
            Button(Strings.importOnly) {
                Task { await model.importOnly() }
            }
            Spacer()
            if model.isWorking {
                ProgressView().controlSize(.small)
            }
            Button(Strings.importAndConnect) {
                Task { await model.importAndConnect() }
            }
            .buttonStyle(.borderedProminent)
            .tint(Tokens.tunnelFill)
            .keyboardShortcut(.defaultAction)
        }
        .disabled(!model.canImport)
    }

    @ViewBuilder private var fileError: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.circle.fill")
                .foregroundStyle(Tokens.statusDownForeground)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(model.fileName)
                    .font(.headline)
                Text(model.fileError ?? "")
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
        .announced(model.fileError ?? "")
        Button(Strings.chooseAnotherFile) {
            isChoosing = true
        }
        .disabled(!model.canChoose)
    }

    private func reviewRow(_ title: String, _ value: String, monospaced: Bool = false) -> some View {
        GridRow {
            Text(title)
                .foregroundStyle(.secondary)
            Text(value)
                .font(monospaced ? .body.monospaced() : .body)
                .textSelection(.enabled)
        }
    }

    private var startProfile: Binding<Profile> {
        Binding(get: { model.startProfile }, set: { model.startProfile = $0 })
    }

    private func load(_ url: URL) {
        // A picked file outside the app's reach needs its security scope while it is read.
        let scoped = url.startAccessingSecurityScopedResource()
        let file = PickedFile.read(url, limit: FirstRunModel.maxBundleBytes + 1)
        if scoped {
            url.stopAccessingSecurityScopedResource()
        }
        Task { await model.load(file) }
    }
}
