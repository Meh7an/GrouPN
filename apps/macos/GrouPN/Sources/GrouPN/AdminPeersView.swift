import GrouPNCore
import SwiftUI

extension AddPeerForm: Identifiable {}

/// Admin's Peers and Bundles: the same list, with Add Peer…, Names, Move and Revoke on Peers and
/// Save Bundle… on Bundles. Each change asks the key to sign.
struct AdminPeersView: View {
    let admin: AdminModel
    let knowsNames: Bool

    /// The peer whose menu has the focus.
    @FocusState private var focused: String?
    /// The peer the Names sheet was opened for, whose menu takes the focus back.
    @State private var named: String?
    @State private var naming: PeerNamesForm?
    @State private var adding: AddPeerForm?
    @State private var moving: Moving?
    @State private var revoking: AdminPeerRow?

    /// The Move sheet's field and the peer it moves.
    private struct Moving: Identifiable {
        let row: AdminPeerRow
        let field: HostField

        var id: String { row.id }
    }

    private var peers: AdminPeersModel {
        admin.peers
    }

    private var isBundles: Bool {
        admin.section == .bundles
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if isBundles {
                Text(Strings.adminBundlesIntro)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let error = peers.error {
                Banner(text: error, kind: .error)
            }
            if let notice = peers.notice {
                Banner(text: notice, kind: .success)
            }
            if let added = peers.added {
                Banner(text: peers.addedNotice, kind: .success) {
                    Button(Strings.adminSaveBundle) {
                        Task { await peers.saveBundle(added) }
                    }
                    .disabled(!peers.canChange)
                    IconButton(Strings.dismiss, systemImage: "xmark") {
                        peers.dismissAdded()
                    }
                }
            }
            if !isBundles {
                Button(Strings.adminAddPeer) {
                    adding = peers.newAddForm()
                }
                .disabled(!peers.canChange)
            }
            if !peers.rows.isEmpty {
                Card {
                    ForEach(Array(peers.rows.enumerated()), id: \.element.id) { index, row in
                        if index > 0 {
                            Divider().padding(.leading, 12)
                        }
                        rowView(row)
                    }
                }
            }
            if !isBundles, let old = peers.oldNamesHub(knowsNames: knowsNames) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Image(systemName: "info.circle")
                        .accessibilityHidden(true)
                    Text(old)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
            }
            if !isBundles {
                Text(Strings.adminSignsNote)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .sheet(item: $adding) { form in
            AddPeerSheet(form: form, peers: peers)
        }
        .sheet(item: $naming) {
            focused = named
        } content: { form in
            PeerNamesSheet(form: form, peers: peers)
        }
        .sheet(item: $moving) { moving in
            MovePeerSheet(row: moving.row, field: moving.field, peers: peers)
        }
        .sheet(item: shownCode) { code in
            BundleCodeSheet(code: code) { peers.hideCode() }
        }
        .alert(
            revoking?.revokeTitle ?? "",
            isPresented: isRevoking,
            presenting: revoking
        ) { row in
            // No button takes Return, so it never revokes by accident; Esc cancels.
            Button(Strings.cancel, role: .cancel) {}
                .keyboardShortcut(.cancelAction)
            Button(row.revokeButton, role: .destructive) {
                Task { await peers.revoke(row) }
            }
        } message: { row in
            Text(row.revokeBody + "\n\n" + Strings.adminSignsNote)
        }
    }

    private func rowView(_ row: AdminPeerRow) -> some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                (Text(row.name) + Text(row.kindSuffix).foregroundStyle(.secondary))
                Text(row.detail)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                if let also = row.also {
                    Text(also)
                        .font(.caption)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(row.accessibleName)
            Spacer(minLength: 8)
            if isBundles {
                bundleActions(row)
            } else {
                IconMenu(name: row.optionsName) {
                    rowActions(row)
                }
                .focused($focused, equals: row.id)
                .disabled(!peers.canChange)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(minHeight: 52)
        .contextMenu {
            if isBundles {
                bundleActions(row)
            } else {
                rowActions(row)
            }
        }
    }

    @ViewBuilder private func bundleActions(_ row: AdminPeerRow) -> some View {
        if row.groupnApp {
            Button(Strings.adminShowCode) {
                Task { await peers.showCode(row.name) }
            }
            .disabled(!peers.canChange)
        }
        Button(Strings.adminSaveBundle) {
            Task { await peers.saveBundle(row.name) }
        }
        .disabled(!peers.canChange)
    }

    @ViewBuilder private func rowActions(_ row: AdminPeerRow) -> some View {
        if peers.canNamePeers {
            Button(Strings.adminNames) {
                named = row.id
                naming = peers.newNamesForm(row)
            }
            .disabled(!peers.canChange)
        }
        Button(Strings.adminMove) {
            moving = Moving(row: row, field: peers.newMoveField(row))
        }
        .disabled(!peers.canChange)
        Button(Strings.adminRevoke) {
            revoking = row
        }
        .disabled(!peers.canChange)
    }

    private var shownCode: Binding<BundleCode?> {
        Binding {
            peers.code
        } set: { code in
            if code == nil {
                peers.hideCode()
            }
        }
    }

    private var isRevoking: Binding<Bool> {
        Binding {
            revoking != nil
        } set: { shown in
            if !shown {
                revoking = nil
            }
        }
    }
}

/// The Add a Peer sheet: name, kind, address and, for a node, its subnets.
private struct AddPeerSheet: View {
    @Bindable var form: AddPeerForm
    let peers: AdminPeersModel

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: Strings.adminAddPeerTitle)
            if let error = form.error {
                Banner(text: error, kind: .error)
            }
            Field(label: Strings.adminPeerNameLabel, error: form.nameError) {
                TextField(
                    Strings.adminPeerNameLabel,
                    text: $form.name,
                    prompt: Text(Strings.adminPeerNamePlaceholder)
                )
                .disabled(!form.canEdit)
            }
            if form.nameError == nil {
                Text(Strings.adminPeerNameHint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Field(label: Strings.adminPeerKindLabel, error: nil) {
                Picker(Strings.adminPeerKindLabel, selection: $form.kind) {
                    Text(Strings.adminPeerKindNodeHint).tag(AddPeerForm.kinds[0])
                    Text(Strings.adminPeerKindPhoneHint).tag(AddPeerForm.kinds[1])
                }
                .pickerStyle(.radioGroup)
                .disabled(!form.canEdit)
            }
            HostFieldView(label: Strings.adminAddressLabel, field: form.host, submit: submit)
                .disabled(!form.canEdit)
            if form.isNode {
                Field(label: Strings.adminSubnetsLabel, error: form.subnetsError) {
                    TextField(
                        Strings.adminSubnetsLabel,
                        text: $form.subnets,
                        prompt: Text(Strings.adminSubnetsPlaceholder)
                    )
                    .font(.body.monospaced())
                    .disabled(!form.canEdit)
                }
            }
            Text(Strings.adminAddPeerNote)
                .font(.callout)
                .fixedSize(horizontal: false, vertical: true)
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(form.isBusy)
                Button(Strings.adminAddButton, action: submit)
                    .keyboardShortcut(.defaultAction)
                    .prominentButton()
                    .disabled(!form.canAdd)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(form.isBusy)
        .task {
            await peers.prepare(form)
        }
    }

    private func submit() {
        Task {
            if await peers.add(form) {
                dismiss()
            }
        }
    }
}

/// A GrouPN phone's bundle code, black on white whatever the appearance, so any camera reads it.
private struct BundleCodeSheet: View {
    let code: BundleCode
    let done: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: code.title)
            Text(Strings.adminCodeBody)
                .fixedSize(horizontal: false, vertical: true)
            Canvas { context, size in
                let side = code.size + 2 * BundleCode.quietZone
                let module = min(size.width, size.height) / CGFloat(side)
                context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(.white))
                for row in 0..<code.size {
                    for column in 0..<code.size where code.isDark(row: row, column: column) {
                        let rect = CGRect(
                            x: CGFloat(column + BundleCode.quietZone) * module,
                            y: CGFloat(row + BundleCode.quietZone) * module,
                            width: module,
                            height: module
                        )
                        context.fill(Path(rect), with: .color(.black))
                    }
                }
            }
            .frame(width: 320, height: 320)
            .frame(maxWidth: .infinity)
            .accessibilityElement()
            .accessibilityLabel(Strings.adminCodeImage(code.name))
            .accessibilityAddTraits(.isImage)
            SheetButtons {
                Button(Strings.adminCodeDone, action: done)
                    .keyboardShortcut(.defaultAction)
                    .prominentButton()
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
    }
}

/// The Move sheet: the peer's address now, and a new host number from the free ones.
private struct MovePeerSheet: View {
    let row: AdminPeerRow
    let field: HostField
    let peers: AdminPeersModel

    @State private var isMoving = false
    @State private var loadError: String?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: row.moveTitle)
            Text(row.moveIntro)
                .fixedSize(horizontal: false, vertical: true)
            if let loadError {
                Banner(text: loadError, kind: .error)
            }
            HostFieldView(label: Strings.adminAddressLabel, field: field, submit: submit)
                .disabled(isMoving)
            Text(Strings.adminSignsNote)
                .font(.callout)
                .fixedSize(horizontal: false, vertical: true)
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(isMoving)
                Button(Strings.adminMoveButton, action: submit)
                    .keyboardShortcut(.defaultAction)
                    .prominentButton()
                    .disabled(isMoving || !field.isValid)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(isMoving)
        .task {
            loadError = await peers.loadFree(into: field, fillLowest: false)
        }
    }

    private func submit() {
        guard !isMoving else { return }
        isMoving = true
        Task {
            let moved = await peers.move(row, to: field)
            isMoving = false
            if moved {
                dismiss()
            }
        }
    }
}

/// "10.66.0." and a host number, with the server's free numbers suggested as typed.
private struct HostFieldView: View {
    let label: String
    @Bindable var field: HostField
    let submit: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(.headline)
            HStack(spacing: 4) {
                Text(field.prefix)
                    .font(.body.monospaced())
                    .accessibilityHidden(true)
                TextField(label, text: $field.input)
                    .labelsHidden()
                    .font(.body.monospaced())
                    .textInputSuggestions {
                        ForEach(field.suggestions, id: \.self) { host in
                            Text(field.prefix + host)
                                .textInputCompletion(host)
                        }
                    }
                    .accessibilityLabel(label + " " + field.prefix)
                    .onSubmit(submit)
            }
            if let error = field.error {
                InlineError(text: error)
            }
        }
    }
}
