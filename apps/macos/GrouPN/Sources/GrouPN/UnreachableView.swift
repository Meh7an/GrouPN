import GrouPNCore
import SwiftUI

/// "Can't reach the GrouPN service" (design/screens/ScreenSystem.dc.html): the agent does not
/// answer, and the app asks again every 5 seconds or on Try Again.
struct UnreachableView: View {
    let shell: ShellModel

    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: "exclamationmark.triangle")
                .font(.system(size: 40))
                .foregroundStyle(Tokens.statusDownForeground)
                .accessibilityHidden(true)
            Text(Strings.unreachableTitle)
                .font(.title2.weight(.semibold))
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
                .announced(Strings.unreachableTitle)
            Text(Strings.unreachableBody)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            Button(Strings.tryAgain) {
                shell.retry()
            }
            .buttonStyle(.borderedProminent)
            .tint(Tokens.tunnelFill)
            .keyboardShortcut(.defaultAction)
            Text(Strings.retryNote)
                .font(.callout)
                .foregroundStyle(.secondary)
            Text(Strings.unreachableHint)
                .font(.callout)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(Layout.margin * 2)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
