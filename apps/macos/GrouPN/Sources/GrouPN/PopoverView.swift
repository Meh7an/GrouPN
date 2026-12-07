import AppKit
import GrouPNCore
import SwiftUI

/// The menu-bar popover (design/screens/ScreenTray.dc.html): the Status content at popup size,
/// then Copy My Address, Open GrouPN and Quit. Every item here also lives in the main window.
struct PopoverView: View {
    let shell: ShellModel
    @Binding var isPresented: Bool

    private var status: StatusModel { shell.status }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            switch shell.page {
            case .starting:
                Text(Strings.starting)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity)
            case .unreachable:
                Label(Strings.unreachableTitle, systemImage: "exclamationmark.triangle")
                    .font(.headline)
                Text(Strings.retryNote)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            case .firstRun:
                Text(Strings.firstRunTitle)
                    .font(.headline)
                Text(Strings.firstRunIntro)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            case .main, .importBundle, .peerDetail, .localServices, .admin, .diagnostics:
                if shell.isReconnectingToService {
                    Text(Strings.reconnectingToService)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                Group {
                    StatusHero(status: status, compact: true)
                    ProfilePicker(status: status)
                }
                .disabled(shell.isReconnectingToService)
                if let error = status.actionError {
                    Text(error)
                        .font(.callout)
                        .foregroundStyle(Tokens.statusDownForeground)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Divider()

            VStack(alignment: .leading, spacing: 2) {
                PopoverButton(status.isAddressCopied ? Strings.addressCopied : Strings.copyMyAddress) {
                    Task { await status.copyAddress() }
                }
                .disabled(status.address == nil || shell.isReconnectingToService)
                PopoverButton(Strings.open) {
                    isPresented = false
                    WindowFronting.shared.show()
                }
                PopoverButton(status.quitLabel) {
                    NSApp.terminate(nil)
                }
            }
        }
        .padding(12)
        .frame(width: Layout.popoverWidth)
    }
}

/// A full-width, menu-like button.
private struct PopoverButton: View {
    let title: String
    let action: () -> Void

    @Environment(\.isEnabled) private var isEnabled
    @State private var isHovered = false

    init(_ title: String, action: @escaping () -> Void) {
        self.title = title
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            Text(title)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(isEnabled ? .primary : .tertiary)
        .background(
            RoundedRectangle(cornerRadius: 4)
                .fill(.quaternary)
                .opacity(isHovered && isEnabled ? 1 : 0)
        )
        .onHover { isHovered = $0 }
    }
}
