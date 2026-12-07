import SwiftUI

extension View {
    /// Has VoiceOver say `text` when this view appears and whenever the text changes, without
    /// moving focus (design A2). The priority is low so it waits for the state title the hero
    /// announces at the same moment instead of cutting it off.
    func announced(_ text: String) -> some View {
        onChange(of: text, initial: true) {
            guard !text.isEmpty else { return }
            var message = AttributedString(text)
            message.accessibilitySpeechAnnouncementPriority = .low
            AccessibilityNotification.Announcement(message).post()
        }
    }
}

/// A field's or a sheet's error line under the control it is about, announced as it appears.
struct InlineError: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.callout)
            .foregroundStyle(Tokens.statusDownForeground)
            .fixedSize(horizontal: false, vertical: true)
            .announced(text)
    }
}
