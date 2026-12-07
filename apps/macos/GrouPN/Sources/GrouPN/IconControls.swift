import SwiftUI

/// The smallest target the design allows (A7), and the size of every icon-only control.
private let iconTarget: CGFloat = 24

/// An icon-only button named by `name`. The plain style makes the whole 24-point square the
/// target; a borderless button only takes clicks on its glyph.
struct IconButton<Icon: View>: View {
    let name: String
    let action: () -> Void
    @ViewBuilder let icon: Icon

    var body: some View {
        Button(action: action) {
            icon
                .frame(width: iconTarget, height: iconTarget)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(name)
        .accessibilityLabel(name)
    }
}

extension IconButton where Icon == Image {
    init(_ name: String, systemImage: String, action: @escaping () -> Void) {
        self.init(name: name, action: action) { Image(systemName: systemImage) }
    }
}

/// An icon-only menu named by `name`, with the same 24-point target as `IconButton`.
struct IconMenu<Content: View>: View {
    let name: String
    var systemImage = "ellipsis.circle"
    @ViewBuilder let content: Content

    var body: some View {
        Menu {
            content
        } label: {
            Image(systemName: systemImage)
                .frame(width: iconTarget, height: iconTarget)
                .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(name)
        .accessibilityLabel(name)
    }
}
