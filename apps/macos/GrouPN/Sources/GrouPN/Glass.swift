import GrouPNCore
import SwiftUI

extension View {
    /// A Liquid Glass capsule behind the view; macOS 15 draws a material capsule in its place.
    @ViewBuilder func glassBar() -> some View {
        if #available(macOS 26, *) {
            glassEffect(.regular, in: Capsule())
        } else {
            background(.regularMaterial, in: Capsule())
                .overlay(Capsule().strokeBorder(.separator))
        }
    }

    /// A grouped card as macOS 26 forms draw one: a continuous 14-point box with a faint fill.
    func groupedCard() -> some View {
        background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(.quinary))
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(.quaternary, lineWidth: 0.5)
            )
    }

    /// A button as a capsule: Liquid Glass on macOS 26, a bordered capsule on 15. Set on a
    /// page, it styles every button there that sets no style of its own.
    @ViewBuilder func capsuleButton() -> some View {
        if #available(macOS 26, *) {
            buttonStyle(.glass).buttonBorderShape(.capsule)
        } else {
            buttonStyle(.bordered).buttonBorderShape(.capsule)
        }
    }

    /// The main action as a filled capsule, in `tint` or else the accent color.
    @ViewBuilder func prominentButton(tint: Color? = nil) -> some View {
        if #available(macOS 26, *) {
            buttonStyle(.glassProminent).buttonBorderShape(.capsule).tint(tint)
        } else {
            buttonStyle(.borderedProminent).buttonBorderShape(.capsule).tint(tint)
        }
    }
}

/// A segmented control in a glass capsule: one accent pill slides to the chosen value.
/// VoiceOver gets the native segmented picker, and the arrow keys step through the values as
/// they do on it.
struct GlassSegmentedPicker<Value: Hashable>: View {
    let name: String
    let values: [Value]
    let label: (Value) -> String
    @Binding var selection: Value
    var minSegmentWidth: CGFloat = 80

    @Namespace private var pill
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        HStack(spacing: 2) {
            ForEach(values, id: \.self) { value in
                segment(value)
            }
        }
        .background {
            Capsule()
                .fill(isEnabled ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.quaternary))
                .matchedGeometryEffect(id: selection, in: pill, isSource: false)
        }
        .padding(3)
        .glassBar()
        .animation(reduceMotion ? nil : .snappy(duration: 0.3), value: selection)
        .onKeyPress(.leftArrow) { step(-1) }
        .onKeyPress(.rightArrow) { step(1) }
        .accessibilityRepresentation {
            Picker(name, selection: $selection) {
                ForEach(values, id: \.self) { value in
                    Text(label(value)).tag(value)
                }
            }
            .pickerStyle(.segmented)
        }
    }

    private func segment(_ value: Value) -> some View {
        let isCurrent = value == selection
        return Button {
            selection = value
        } label: {
            Text(label(value))
                .fontWeight(isCurrent ? .semibold : .regular)
                .foregroundStyle(
                    isCurrent && isEnabled
                        ? AnyShapeStyle(.white)
                        : AnyShapeStyle(isEnabled ? .primary : .secondary)
                )
                .padding(.horizontal, 12)
                .frame(minWidth: minSegmentWidth, minHeight: 30)
                .matchedGeometryEffect(id: value, in: pill, isSource: true)
                .contentShape(Capsule())
        }
        .buttonStyle(GlassSegmentStyle())
    }

    private func step(_ offset: Int) -> KeyPress.Result {
        guard isEnabled, let index = values.firstIndex(of: selection) else { return .ignored }
        if values.indices.contains(index + offset) {
            selection = values[index + offset]
        }
        return .handled
    }
}

/// A search field in a glass capsule: the magnifier, the field, and a clear button once there
/// is text.
struct GlassSearchField: View {
    let prompt: String
    @Binding var text: String

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            TextField(prompt, text: $text, prompt: Text(prompt))
                .textFieldStyle(.plain)
            if !text.isEmpty {
                Button {
                    text = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .help(Strings.clearSearch)
                .accessibilityLabel(Strings.clearSearch)
            }
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 34)
        .glassBar()
    }
}

/// A segment in a glass bar: it shrinks a little while pressed, as tab bars do on iOS.
struct GlassSegmentStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.94 : 1)
            .animation(.snappy(duration: 0.18), value: configuration.isPressed)
    }
}
