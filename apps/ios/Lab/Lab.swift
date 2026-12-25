// Measures how the system's own glass looks and moves, as the reference the other apps are fitted to.
// Not part of the browser. Arguments: -scene <background> [-glass 1] [-merge 1] | -motion <name>
import SwiftUI

@main struct LabApp: App {
    var body: some Scene {
        WindowGroup {
            let d = UserDefaults.standard
            Group {
                if let motion = d.string(forKey: "motion") { Motion(name: motion) }
                else { Still(scene: d.string(forKey: "scene") ?? "check16", glass: d.bool(forKey: "glass"), merge: d.bool(forKey: "merge")) }
            }
            .statusBarHidden().persistentSystemOverlays(.hidden)
        }
    }
}

/// Backgrounds with a known colour at every point.
struct Backdrop: View {
    let name: String
    var body: some View {
        Canvas { c, size in
            func fill(_ r: CGRect, _ red: Double, _ green: Double, _ blue: Double) {
                c.fill(Path(r), with: .color(.init(.sRGB, red: red, green: green, blue: blue)))
            }
            let all = CGRect(origin: .zero, size: size)
            let number = Double(name.drop { !$0.isNumber }) ?? 0
            switch name.prefix(while: { !$0.isNumber }) {
            case "grey": fill(all, number / 100, number / 100, number / 100)
            case "red": fill(all, 0.9, 0.1, 0.1)
            case "green": fill(all, 0.1, 0.8, 0.2)
            case "blue": fill(all, 0.1, 0.3, 0.9)
            case "check":
                fill(all, 1, 1, 1)
                for y in 0...Int(size.height / number) {
                    for x in 0...Int(size.width / number) where (x + y) % 2 == 0 {
                        fill(CGRect(x: Double(x) * number, y: Double(y) * number, width: number, height: number), 0.1, 0.1, 0.1)
                    }
                }
            case "edge":  // one hard edge through the middle of everything
                fill(all, 0.85, 0.85, 0.85)
                fill(CGRect(x: 0, y: 0, width: size.width / 2, height: size.height), 0.35, 0.35, 0.35)
            case "rampx":
                for x in 0..<Int(size.width) { let v = Double(x) / size.width; fill(CGRect(x: Double(x), y: 0, width: 1, height: size.height), v, 0.5, 1 - v) }
            case "rampy":
                for y in 0..<Int(size.height) { let v = (Double(y) / 200).truncatingRemainder(dividingBy: 1); fill(CGRect(x: 0, y: Double(y), width: size.width, height: 1), v, 0.5, 1 - v) }
            default:  // "mix": colours, shapes and text as on a web page
                fill(all, 0.96, 0.96, 0.98)
                for i in 0..<60 {
                    let x = Double(i * 97 % 400), y = Double(i * 211 % 880), s = 30 + Double(i * 37 % 70)
                    fill(CGRect(x: x, y: y, width: s, height: s * 0.6), Double(i * 53 % 100) / 100, Double(i * 29 % 100) / 100, Double(i * 71 % 100) / 100)
                }
                for i in 0..<44 {
                    c.draw(Text(verbatim: "Glass 0123456789 リキッド \(i)").font(.system(size: 15)).foregroundStyle(.black), at: CGPoint(x: 14, y: Double(i) * 20 + 10), anchor: .leading)
                }
            }
        }
        .ignoresSafeArea()
    }
}

struct Still: View {
    let scene: String, glass: Bool, merge: Bool
    var body: some View {
        ZStack(alignment: .topLeading) {
            Backdrop(name: scene)
            if glass && merge { gaps } else if glass { shapes }
        }
        .ignoresSafeArea()
    }
    /// The sizes the browser uses, plus one large panel.
    private var shapes: some View {
        ZStack(alignment: .topLeading) {
            Color.clear
            piece(.capsule, 40, 80, 260, 46)
            piece(.circle, 320, 80, 46, 46)
            piece(.rect(cornerRadius: 26), 40, 160, 320, 260)
            piece(.rect(cornerRadius: 12), 40, 460, 150, 100)
            piece(.capsule, 220, 460, 140, 38)
            Text("文字 Aa").font(.system(size: 17)).frame(width: 140, height: 46).glassEffect(.regular, in: .capsule).offset(x: 220, y: 520)
            Color.clear.frame(width: 320, height: 60).glassEffect(.clear, in: .capsule).offset(x: 40, y: 600)
            Color.clear.frame(width: 320, height: 60).glassEffect(.regular.tint(.blue), in: .capsule).offset(x: 40, y: 690)
        }
    }
    private func piece(_ shape: some Shape, _ x: Double, _ y: Double, _ w: Double, _ h: Double) -> some View {
        Color.clear.frame(width: w, height: h).glassEffect(.regular, in: shape).offset(x: x, y: y)
    }
    /// Pairs of circles further and further apart, to see from where they run together.
    private var gaps: some View {
        GlassEffectContainer(spacing: 20) {
            ZStack(alignment: .topLeading) {
                Color.clear
                ForEach(0..<8, id: \.self) { i in
                    let y = 70 + Double(i) * 90
                    piece(.circle, 100, y, 56, 56)
                    piece(.circle, 156 + Double(i) * 4, y, 56, 56)
                }
            }
        }
    }
}

/// Movements to be filmed. A black square at the top left turns white when one starts.
struct Motion: View {
    let name: String
    @State private var on = false
    @Namespace private var space

    var body: some View {
        ZStack(alignment: .topLeading) {
            Backdrop(name: "check16")
            Color(white: on ? 1 : 0).frame(width: 24, height: 24)
            content
        }
        .ignoresSafeArea()
        .task {
            guard name != "press", name != "menu" else { return }
            for _ in 0..<6 {
                try? await Task.sleep(for: .seconds(1.5))
                withAnimation(name == "smooth" ? .smooth : .bouncy(duration: 0.4)) { on.toggle() }
            }
        }
    }

    @ViewBuilder private var content: some View {
        switch name {
        case "press":
            VStack(spacing: 60) {
                Button {} label: { Image(systemName: "plus").frame(width: 46, height: 46) }
                    .glassEffect(.regular.interactive(), in: .circle).accessibilityIdentifier("circle")
                Button {} label: { Text("アドレス").frame(width: 260, height: 46) }
                    .glassEffect(.regular.interactive(), in: .capsule).accessibilityIdentifier("bar")
            }
            .buttonStyle(.plain).frame(maxWidth: .infinity, maxHeight: .infinity)
        case "menu":
            Menu {
                ForEach(0..<8, id: \.self) { Button("項目 \($0)", systemImage: "star") {} }
            } label: { Image(systemName: "ellipsis").frame(width: 46, height: 46).contentShape(.circle) }
                .buttonStyle(.plain).glassEffect(.regular.interactive(), in: .circle).accessibilityIdentifier("menu")
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing).padding(.top, 70).padding(.trailing, 16)
        case "appear":
            GlassEffectContainer(spacing: 20) {
                if on { Color.clear.frame(width: 260, height: 120).glassEffect(.regular, in: .rect(cornerRadius: 26)) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        default:  // "morph", "smooth": a round button grows into a panel
            GlassEffectContainer(spacing: 20) {
                if on { Color.clear.frame(width: 300, height: 340).glassEffect(.regular, in: .rect(cornerRadius: 26)).glassEffectID("a", in: space) }
                else { Color.clear.frame(width: 46, height: 46).glassEffect(.regular, in: .circle).glassEffectID("a", in: space) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing).padding(.top, 70).padding(.trailing, 16)
        }
    }
}
