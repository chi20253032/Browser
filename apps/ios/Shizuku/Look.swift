import SwiftUI

/// Apple's Liquid Glass, or Material 3 Expressive drawn with SwiftUI: Google offers no Material for iOS.
nonisolated struct Look {
    var expressive = false
    var calm = false
    var solid = false
    var theme = Core.Theme()

    init() {}
    @MainActor init(_ s: Settings, dark: Bool) {
        expressive = s.look == "expressive"
        calm = s.reduceMotion
        solid = s.reduceTransparency
        if expressive { theme = Core.theme(s.colour, dark: dark) }
    }
    var motion: Animation? { calm ? nil : expressive ? .spring(response: 0.38, dampingFraction: 0.62) : .bouncy(duration: 0.4) }
    var tint: Color { expressive ? theme["primary"] : .accentColor }
}

extension EnvironmentValues { @Entry var look = Look() }

private struct Surface<S: Shape>: ViewModifier {
    @Environment(\.look) private var look
    let shape: S
    let interactive: Bool
    func body(content: Content) -> some View {
        if look.expressive {
            content.background(look.theme[interactive ? "surfaceHigh" : "surfaceContainer"], in: shape).foregroundStyle(look.theme["onSurface"])
        } else {
            let glass: Glass = look.solid ? .regular.tint(Color(.systemBackground).opacity(0.9)) : .regular
            content.glassEffect(interactive ? glass.interactive() : glass, in: shape)
        }
    }
}
extension View {
    func surface(_ shape: some Shape, interactive: Bool = false) -> some View { modifier(Surface(shape: shape, interactive: interactive)) }
}

/// An icon button. Material's become squarer while they are held.
struct IconStyle: ButtonStyle {
    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var enabled
    var filled = false
    func makeBody(configuration: Configuration) -> some View {
        let held = configuration.isPressed
        configuration.label
            .font(.system(size: 18, weight: .medium)).frame(width: filled && look.expressive ? 60 : 46, height: 46)
            .foregroundStyle(look.expressive ? look.theme[filled ? "onPrimary" : "onSurface"] : .primary)
            .opacity(enabled ? 1 : 0.35)
            .background {
                if look.expressive && (filled || held) {
                    RoundedRectangle(cornerRadius: held ? 12 : 23).fill(filled ? look.theme["primary"] : look.theme["primaryContainer"])
                }
            }
            .contentShape(.rect)
            .animation(look.motion, value: held)
    }
}

/// Material's wavy line, or a plain one.
struct Loading: View {
    @Environment(\.look) private var look
    let value: Double
    var body: some View {
        if look.expressive {
            TimelineView(.animation(paused: look.calm)) { time in
                Canvas { c, size in
                    let phase: CGFloat = look.calm ? 0 : CGFloat(time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 600)) * 6
                    let end = size.width * value, middle = size.height / 2
                    var wave = Path(), rest = Path()
                    for x in stride(from: CGFloat(2), through: max(end, 2), by: 2) {
                        let bend: CGFloat = sin(x / 6.4 - phase)
                        let p = CGPoint(x: x, y: middle + 2.5 * bend)
                        if x == 2 { wave.move(to: p) } else { wave.addLine(to: p) }
                    }
                    if end + 8 < size.width { rest.move(to: .init(x: end + 8, y: middle)); rest.addLine(to: .init(x: size.width - 2, y: middle)) }
                    let line = StrokeStyle(lineWidth: 4, lineCap: .round)
                    c.stroke(rest, with: .color(look.theme["primaryContainer"]), style: line)
                    c.stroke(wave, with: .color(look.theme["primary"]), style: line)
                }
            }
            .frame(height: 10)
        } else {
            ProgressView(value: value).tint(.accentColor)
        }
    }
}
