import AppKit
import SwiftUI

/// The hero's endless motion: the waves that spread while connected, and the ring that pulses
/// while connecting. Core Animation runs it, since an endless SwiftUI animation redraws the
/// window from the app for every frame, even while the window is covered or closed.
struct HeroMotion: NSViewRepresentable {
    enum Kind {
        case waves
        case pulse
    }

    let kind: Kind
    let size: CGFloat

    func makeNSView(context: Context) -> HeroMotionView {
        HeroMotionView(kind: kind, size: size)
    }

    func updateNSView(_ view: HeroMotionView, context: Context) {}
}

/// Draws the circles as layers, which move only while the window can be seen.
final class HeroMotionView: NSView {
    private static let waves = 3
    private static let wavePeriod = 3.0
    private static let pulsePeriod = 1.6
    /// The motion is slow, so it does not need the display's full rate.
    private static let frameRate = CAFrameRateRange(minimum: 24, maximum: 60, preferred: 30)
    private static let motionKey = "motion"

    private let kind: HeroMotion.Kind
    private let circles: [CALayer]

    init(kind: HeroMotion.Kind, size: CGFloat) {
        self.kind = kind
        circles = (0..<(kind == .waves ? Self.waves : 1)).map { _ in CALayer() }
        super.init(frame: .zero)
        wantsLayer = true
        for circle in circles {
            circle.bounds = CGRect(x: 0, y: 0, width: size, height: size)
            circle.cornerRadius = size / 2
            layer?.addSublayer(circle)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("not used")
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }

    override func layout() {
        super.layout()
        withoutActions {
            for circle in circles {
                circle.position = CGPoint(x: bounds.midX, y: bounds.midY)
            }
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        paint()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        let center = NotificationCenter.default
        let name = NSWindow.didChangeOcclusionStateNotification
        center.removeObserver(self, name: name, object: nil)
        if let window {
            center.addObserver(self, selector: #selector(followWindow), name: name, object: window)
        }
        paint()
        followWindow()
    }

    @objc private func followWindow() {
        let isVisible = window?.occlusionState.contains(.visible) ?? false
        for (index, circle) in circles.enumerated() {
            if !isVisible {
                circle.removeAnimation(forKey: Self.motionKey)
            } else if circle.animation(forKey: Self.motionKey) == nil {
                circle.add(motion(of: index, on: circle), forKey: Self.motionKey)
            }
        }
    }

    private func paint() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            withoutActions {
                for circle in circles {
                    switch kind {
                    case .waves:
                        circle.backgroundColor = NSColor(Tokens.tunnelFill)
                            .withAlphaComponent(0.28).cgColor
                        // Unseen until its first wave starts.
                        circle.opacity = 0
                    case .pulse:
                        circle.borderColor = NSColor(Tokens.tunnelForeground).cgColor
                        circle.borderWidth = 3
                    }
                }
            }
        }
    }

    private func motion(of index: Int, on circle: CALayer) -> CAAnimation {
        switch kind {
        case .waves:
            let spread = CABasicAnimation(keyPath: "transform.scale")
            spread.fromValue = 1
            spread.toValue = 1.3
            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 1
            fade.toValue = 0
            let wave = CAAnimationGroup()
            wave.animations = [spread, fade]
            wave.duration = Self.wavePeriod
            wave.timingFunction = CAMediaTimingFunction(name: .easeOut)
            wave.repeatCount = .infinity
            wave.beginTime = circle.convertTime(CACurrentMediaTime(), from: nil)
                + Self.wavePeriod / Double(Self.waves) * Double(index)
            wave.preferredFrameRateRange = Self.frameRate
            return wave
        case .pulse:
            let pulse = CABasicAnimation(keyPath: "opacity")
            pulse.fromValue = 1
            pulse.toValue = 0.35
            pulse.duration = Self.pulsePeriod / 2
            pulse.autoreverses = true
            pulse.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            pulse.repeatCount = .infinity
            pulse.preferredFrameRateRange = Self.frameRate
            return pulse
        }
    }

    private func withoutActions(_ change: () -> Void) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        change()
        CATransaction.commit()
    }
}
