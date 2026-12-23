import AppKit
import GrouPNCore
import SwiftUI

/// The menu-bar popover (design/screens/ScreenTray.dc.html): the Status content at popup size,
/// the hubs' menu where there are several, then Copy My Address, Open GrouPN and Quit. Every item
/// here also lives in the main window.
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
            case .main, .importBundle, .hubs, .peerDetail, .localServices, .admin, .diagnostics,
                .adapters:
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
                    InlineError(text: error)
                }
                if let summary = status.hubsSummary {
                    HubsButton(shell: shell, summary: summary) {
                        isPresented = false
                        shell.showHubs()
                        WindowFronting.shared.show()
                    }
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

/// "Hubs · 2 of 3 connected", which opens the hubs' menu; under it, what is wrong with a hub.
private struct HubsButton: View {
    let shell: ShellModel
    let summary: HubsSummary
    let manage: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Menu {
                HubsMenuContent(shell: shell, manage: manage)
            } label: {
                HStack(spacing: 8) {
                    Text(Strings.hubsTitle)
                        .fontWeight(.semibold)
                    Spacer(minLength: 8)
                    Text(summary.count)
                        .foregroundStyle(.secondary)
                    Image(systemName: "chevron.up.chevron.down")
                        .imageScale(.small)
                        .accessibilityHidden(true)
                }
                .padding(.horizontal, 12)
                .frame(maxWidth: .infinity, minHeight: 36)
                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(.quaternary))
                .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .accessibilityLabel(Strings.hubsTitle)
            .accessibilityValue(summary.count)
            if let problem = shell.hubs.errorText ?? summary.problem {
                InlineError(text: problem)
            }
        }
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
