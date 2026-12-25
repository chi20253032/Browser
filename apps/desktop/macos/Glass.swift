// The system's own Liquid Glass (macOS 26) between the page and our text and icons.
// Rust decides where every piece of glass is; older systems get the glass Rust draws.
import AppKit
import SwiftUI

/// Same layout as `Pane` in native_glass.rs.
struct Pane {
    var x: Float, y: Float, w: Float, h: Float, radius: Float, opacity: Float
    var layer: Int32
}

/// Clicks belong to the window below.
private final class Through: NSView {
    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

@available(macOS 26.0, *)
private final class ThroughHost<Content: View>: NSHostingView<Content> {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

@MainActor private final class Model: ObservableObject {
    @Published var layers: [[Pane]] = []
}

@available(macOS 26.0, *)
private struct Panes: View {
    @ObservedObject var model: Model

    var body: some View {
        ZStack(alignment: .topLeading) {
            Color.clear
            ForEach(model.layers.indices, id: \.self) { l in
                GlassEffectContainer(spacing: 8) {
                    ZStack(alignment: .topLeading) {
                        Color.clear
                        ForEach(model.layers[l].indices, id: \.self) { piece(model.layers[l][$0]) }
                    }
                }
            }
        }
        .ignoresSafeArea()
    }

    private func piece(_ p: Pane) -> some View {
        Color.clear
            .frame(width: CGFloat(max(p.w, 1)), height: CGFloat(max(p.h, 1)))
            .glassEffect(.regular, in: RoundedRectangle(cornerRadius: CGFloat(min(p.radius, min(p.w, p.h) / 2)), style: .continuous))
            .opacity(Double(p.opacity))
            .offset(x: CGFloat(p.x), y: CGFloat(p.y))
    }
}

@MainActor private var stage: (model: Model, glass: NSView, ink: NSView)?

@available(macOS 26.0, *)
@MainActor private func build(in parent: NSView) {
    let model = Model()
    let glass = ThroughHost(rootView: Panes(model: model))
    let ink = Through()
    ink.wantsLayer = true
    ink.layer?.contentsGravity = .resize
    ink.layer?.actions = ["contents": NSNull()]
    for view in [glass, ink] {
        view.frame = parent.bounds
        view.autoresizingMask = [.width, .height]
        parent.addSubview(view)
    }
    stage = (model, glass, ink)
}

/// Shows the panes; false when this system has no Liquid Glass. No panes hide everything.
/// `pixels` is premultiplied RGBA for the whole window. Main thread only.
@_cdecl("shizuku_glass_show")
public func show(_ view: UnsafeMutableRawPointer, _ panes: UnsafeRawPointer?, _ count: Int, _ dark: Bool,
                 _ pixels: UnsafePointer<UInt8>?, _ width: Int, _ height: Int) -> Bool {
    guard #available(macOS 26.0, *) else { return false }
    return MainActor.assumeIsolated {
        if stage == nil {
            if count == 0 { return true }
            build(in: Unmanaged<NSView>.fromOpaque(view).takeUnretainedValue())
        }
        guard let stage else { return false }
        stage.glass.isHidden = count == 0
        stage.ink.isHidden = count == 0
        guard count > 0, let panes, let pixels else { return true }
        let all = UnsafeBufferPointer(start: panes.assumingMemoryBound(to: Pane.self), count: count)
        var layers: [[Pane]] = Array(repeating: [], count: 4)
        for p in all { layers[Int(min(max(p.layer, 0), 3))].append(p) }
        stage.model.layers = layers
        stage.glass.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        let data = Data(bytes: pixels, count: width * height * 4) as CFData
        if let provider = CGDataProvider(data: data), let space = CGColorSpace(name: CGColorSpace.sRGB) {
            stage.ink.layer?.contents = CGImage(
                width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4, space: space,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        }
        return true
    }
}
