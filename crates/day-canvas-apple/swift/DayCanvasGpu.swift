// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// The Swift half of Day's GPU canvas painter (docs/canvas.md "How Apple platforms draw").
//
// `day-canvas-apple` walks the display list in Rust and calls one of the functions below for each
// step; they draw into the `GraphicsContext` SwiftUI is rendering at that moment. Rust finds the
// class by name, so an app built without this file still links and draws with Core Graphics.

import SwiftUI

private typealias DrawPart = @convention(c) (UnsafeRawPointer) -> Void
private typealias DrawInto = @convention(c) (UnsafeRawPointer, CGContext) -> Void

private final class CanvasModel: ObservableObject {
    @Published var tick = 0
    /// The display list's owner, nil once it is gone.
    var canvas: UnsafeRawPointer?
    let draw: DrawPart

    init(canvas: UnsafeRawPointer, draw: @escaping DrawPart) {
        self.canvas = canvas
        self.draw = draw
    }
}

private struct CanvasView: View {
    @ObservedObject var model: CanvasModel

    var body: some View {
        // Read here, so that a change of it draws the canvas again.
        let tick = model.tick
        Canvas { context, _ in
            _ = tick
            guard Thread.isMainThread, let canvas = model.canvas else { return }
            pen = Pen(context)
            model.draw(canvas)
            pen = nil
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

#if os(macOS)
/// Draws and nothing else: the pointer, the focus and the keys stay with the canvas view.
private final class CanvasHost: NSHostingView<CanvasView> {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override var acceptsFirstResponder: Bool { false }
}
#endif

/// The hosted view of one canvas.
@objc(DayCanvasGpu) public final class DayCanvasGpu: NSObject {
    private let model: CanvasModel
#if os(macOS)
    private let host: CanvasHost
    private var view: NSView { host }
#else
    private let host: UIHostingController<CanvasView>
    private var view: UIView { host.view }
#endif

    @objc public init(view superview: NSObject, canvas: UnsafeRawPointer, draw: UnsafeRawPointer) {
        model = CanvasModel(canvas: canvas, draw: unsafeBitCast(draw, to: DrawPart.self))
#if os(macOS)
        host = CanvasHost(rootView: CanvasView(model: model))
        if #available(macOS 13.3, *) { host.safeAreaRegions = [] }
        host.sizingOptions = []
        host.autoresizingMask = [.width, .height]
        super.init()
        guard let superview = superview as? NSView else { return }
        host.frame = superview.bounds
        superview.addSubview(host)
        host.layoutSubtreeIfNeeded()
#else
        host = UIHostingController(rootView: CanvasView(model: model))
        if #available(iOS 16.4, *) { host.safeAreaRegions = [] }
        host.view.backgroundColor = .clear
        host.view.isUserInteractionEnabled = false
        host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        super.init()
        guard let superview = superview as? UIView else { return }
        host.view.frame = superview.bounds
        superview.addSubview(host.view)
        host.view.layoutIfNeeded()
#endif
    }

    @objc public func redraw() { model.tick &+= 1 }

    @objc public func stop() {
        model.canvas = nil
        view.removeFromSuperview()
    }

    /// The table `day_canvas_apple::gpu::Calls` describes: a count, then the functions in order.
    @objc public class func calls() -> UnsafeRawPointer { UnsafeRawPointer(table) }
}

private struct Shadow {
    var color: Color
    var radius: Double
    var dx: Double
    var dy: Double
}

/// Draw `body` under a blur and a shadow measured in canvas points. SwiftUI measures a filter in
/// the context's own space, where the transform would scale the softness and turn the offset.
@inline(__always)
private func filtered(_ context: GraphicsContext, blur: Double = 0, shadow: Shadow?, _ body: (inout GraphicsContext) -> Void) {
    let m = context.transform
    var under = context
    let turned = m.a == m.d && m.b == -m.c, mirrored = m.a == -m.d && m.b == m.c
    let area = m.a * m.d - m.b * m.c
    guard (turned || mirrored) && area != 0 else {
        // Stretched or slanted: filter outside the transform, draw inside it.
        under.transform = .identity
        if let s = shadow { under.addFilter(.shadow(color: s.color, radius: s.radius, x: s.dx, y: s.dy)) }
        if blur > 0 { under.addFilter(.blur(radius: blur)) }
        return under.drawLayer { inner in
            inner.transform = m
            body(&inner)
        }
    }
    let scale = abs(area).squareRoot()
    // The filter added last sees the drawing first.
    if let s = shadow {
        under.addFilter(.shadow(
            color: s.color, radius: s.radius / scale,
            x: (m.d * s.dx - m.c * s.dy) / area, y: (m.a * s.dy - m.b * s.dx) / area))
    }
    if blur > 0 { under.addFilter(.blur(radius: blur / scale)) }
    body(&under)
}

/// What the functions below draw with, for the length of one drawing.
private struct Pen {
    var context: GraphicsContext
    var shadow: Shadow?
    var saved: [(GraphicsContext, Shadow?)] = []
    var path = Path()
    var shading = GraphicsContext.Shading.color(.black)
    var color: (Double, Double, Double, Double)?
    /// How far a radial gradient reaches down for each point it reaches across, and from which
    /// line; SwiftUI's own is a circle.
    var stretch: (CGFloat, CGFloat)?
    var images: [UnsafeRawPointer: GraphicsContext.ResolvedImage] = [:]

    init(_ context: GraphicsContext) { self.context = context }

    /// Draw under the shadow in force.
    @inline(__always) mutating func ink(_ body: (inout GraphicsContext) -> Void) {
        if shadow == nil { body(&context) } else { filtered(context, shadow: shadow, body) }
    }

    /// Fill `path` with the ink in force.
    @inline(__always) func fill(_ context: inout GraphicsContext, _ path: Path, _ style: FillStyle) {
        guard let (ratio, y) = stretch else { return context.fill(path, with: shading, style: style) }
        // Drawn in a space where the gradient is a circle, with the path taken there and back.
        let tall = CGAffineTransform(a: 1, b: 0, c: 0, d: ratio, tx: 0, ty: y - y * ratio)
        var circular = context
        circular.concatenate(tall)
        circular.fill(path.applying(tall.inverted()), with: shading, style: style)
    }

    mutating func resolved(_ image: UnsafeRawPointer) -> GraphicsContext.ResolvedImage {
        if let known = images[image] { return known }
        let made = context.resolve(plain(image))
        images[image] = made
        return made
    }
}

private var pen: Pen?

private func plain(_ image: UnsafeRawPointer) -> Image {
    Image(decorative: Unmanaged<CGImage>.fromOpaque(image).takeUnretainedValue(), scale: 1)
}

private let modes: [GraphicsContext.BlendMode] = [
    .normal, .multiply, .screen, .overlay, .darken, .lighten, .plusLighter, .destinationOut,
    .colorDodge, .colorBurn, .hardLight, .softLight, .difference, .exclusion,
]

private let shape: @convention(c) (Int32, Double, Double, Double, Double, Double) -> Void = { kind, a, b, c, d, radius in
    let rect = CGRect(x: a, y: b, width: c, height: d)
    switch kind {
    case 0: pen?.path = Path(rect)
    case 1: pen?.path = Path(roundedRect: rect, cornerRadius: radius, style: .circular)
    case 2: pen?.path = Path(ellipseIn: rect)
    default:
        pen?.path = Path { $0.move(to: CGPoint(x: a, y: b)); $0.addLine(to: CGPoint(x: c, y: d)) }
    }
}

private let path: @convention(c) (UnsafePointer<UInt8>, Int, UnsafePointer<Double>) -> Void = { verbs, count, xy in
    pen?.path = Path { path in
        var i = 0
        func next() -> CGPoint {
            i += 2
            return CGPoint(x: xy[i - 2], y: xy[i - 1])
        }
        for k in 0..<count {
            switch verbs[k] {
            case 0: path.move(to: next())
            case 1: path.addLine(to: next())
            case 2:
                let c = next()
                path.addQuadCurve(to: next(), control: c)
            case 3:
                let a = next(), b = next()
                path.addCurve(to: next(), control1: a, control2: b)
            default: path.closeSubpath()
            }
        }
    }
}

private let color: @convention(c) (Double, Double, Double, Double) -> Void = { r, g, b, a in
    // Most drawings keep one color for many shapes, and a `Color` is an allocation.
    if let c = pen?.color, c == (r, g, b, a) { return }
    pen?.color = (r, g, b, a)
    pen?.stretch = nil
    pen?.shading = .color(.sRGB, red: r, green: g, blue: b, opacity: a)
}

private let gradient: @convention(c) (Int32, Double, Double, Double, Double, UnsafePointer<Double>, Int) -> Void = { kind, a, b, c, d, stops, count in
    let gradient = Gradient(stops: (0..<count).map { i in
        let s = stops + i * 5
        return .init(color: Color(.sRGB, red: s[1], green: s[2], blue: s[3], opacity: s[4]), location: s[0])
    })
    let start = CGPoint(x: a, y: b)
    pen?.color = nil
    pen?.stretch = kind == 1 && c != d && c > 0 && d > 0 ? (d / c, b) : nil
    switch kind {
    case 0: pen?.shading = .linearGradient(gradient, startPoint: start, endPoint: CGPoint(x: c, y: d))
    case 1: pen?.shading = .radialGradient(gradient, center: start, startRadius: 0, endRadius: c)
    default: pen?.shading = .conicGradient(gradient, center: start, angle: .radians(c))
    }
}

private let fill: @convention(c) (Bool) -> Void = { evenOdd in
    guard let now = pen else { return }
    pen?.ink { now.fill(&$0, now.path, FillStyle(eoFill: evenOdd)) }
}

private let stroke: @convention(c) (Double, Int32, Int32, Double, UnsafePointer<Double>, Int, Double) -> Void = { width, cap, join, miter, dash, count, phase in
    guard let now = pen else { return }
    let style = StrokeStyle(
        lineWidth: width,
        lineCap: cap == 1 ? .round : cap == 2 ? .square : .butt,
        lineJoin: join == 1 ? .round : join == 2 ? .bevel : .miter,
        miterLimit: miter,
        dash: (0..<count).map { CGFloat(dash[$0]) },
        dashPhase: phase)
    pen?.ink { context in
        if now.stretch == nil {
            context.stroke(now.path, with: now.shading, style: style)
        } else {
            now.fill(&context, now.path.strokedPath(style), FillStyle())
        }
    }
}

private let stamp: @convention(c) (UnsafePointer<Double>, Int, Int32, Bool) -> Void = { at, count, kind, evenOdd in
    guard let now = pen else { return }
    let box = now.path.boundingRect
    let solid = now.color != nil
    let style = FillStyle(eoFill: evenOdd)
    pen?.ink { context in
        for i in 0..<count {
            let x = at[i * 2], y = at[i * 2 + 1]
            if solid && kind == 2 {
                context.fill(Path(ellipseIn: box.offsetBy(dx: x, dy: y)), with: now.shading)
            } else if solid && kind == 0 {
                context.fill(Path(box.offsetBy(dx: x, dy: y)), with: now.shading)
            } else {
                var moved = context
                moved.translateBy(x: x, y: y)
                now.fill(&moved, now.path, style)
            }
        }
    }
}

private let clip: @convention(c) (Bool) -> Void = { evenOdd in
    guard let path = pen?.path else { return }
    pen?.context.clip(to: path, style: FillStyle(eoFill: evenOdd))
}

private let shadow: @convention(c) (UnsafePointer<Double>?) -> Void = { s in
    pen?.shadow = s.map { s in
        // Day's blur is the width of the soft edge, twice the deviation SwiftUI calls a radius.
        Shadow(color: Color(.sRGB, red: s[0], green: s[1], blue: s[2], opacity: s[3]), radius: s[4] / 2, dx: s[5], dy: s[6])
    }
}

private let blend: @convention(c) (Int32) -> Void = { mode in
    pen?.context.blendMode = modes.indices.contains(Int(mode)) ? modes[Int(mode)] : .normal
}

private let save: @convention(c) () -> Void = {
    if let now = pen { pen?.saved.append((now.context, now.shadow)) }
}

private let restore: @convention(c) () -> Void = {
    guard let was = pen?.saved.popLast() else { return }
    pen?.context = was.0
    pen?.shadow = was.1
}

private let concat: @convention(c) (Double, Double, Double, Double, Double, Double) -> Void = { a, b, c, d, x, y in
    pen?.context.concatenate(CGAffineTransform(a: a, b: b, c: c, d: d, tx: x, ty: y))
}

/// Draw `body` as a whole at `opacity`. SwiftUI fades a drawing together with its shadow, which
/// then stays hidden behind it; Day casts the shadow of the faded drawing, and it shows through.
private func fade(_ context: inout GraphicsContext, _ opacity: Double, _ shadowed: Bool, _ body: (inout GraphicsContext) -> Void) {
    if shadowed && opacity < 1 {
        context.drawLayer { inner in
            inner.opacity = opacity
            body(&inner)
        }
    } else {
        let was = context.opacity
        context.opacity = opacity
        body(&context)
        context.opacity = was
    }
}

private let image: @convention(c) (UnsafeRawPointer, Double, Double, Double, Double, Double) -> Void = { image, x, y, w, h, opacity in
    guard let resolved = pen?.resolved(image) else { return }
    let rect = CGRect(x: x, y: y, width: w, height: h)
    let shadowed = pen?.shadow != nil
    pen?.ink { context in fade(&context, opacity, shadowed) { $0.draw(resolved, in: rect) } }
}

private let tile: @convention(c) (UnsafeRawPointer, Double, Double, Double, Double, Double, Double) -> Void = { image, x, y, w, h, tw, th in
    let source = Unmanaged<CGImage>.fromOpaque(image).takeUnretainedValue()
    let sx = tw / Double(source.width), sy = th / Double(source.height)
    guard sx > 0, sy > 0 else { return }
    pen?.ink { context in
        // One pixel of the image is one unit here, which allows a copy its own proportions.
        var pixels = context
        pixels.translateBy(x: x, y: y)
        pixels.scaleBy(x: sx, y: sy)
        pixels.fill(Path(CGRect(x: 0, y: 0, width: w / sx, height: h / sy)), with: .tiledImage(plain(image)))
    }
}

private let layer: @convention(c) (Double, Double, Bool, UnsafePointer<Double>?, UnsafeRawPointer, @escaping DrawPart) -> Void = { opacity, blur, mask, matrix, part, draw in
    guard let outer = pen else { return }
    let shadow = mask ? nil : outer.shadow
    var under = outer.context
    if mask { under.blendMode = .destinationIn }
    let content = { (context: inout GraphicsContext) in
        filtered(context, blur: blur / 2, shadow: nil) { context in
            if let matrix { context.addFilter(.colorMatrix(colors(matrix))) }
            context.drawLayer { inner in
                pen = Pen(inner)
                draw(part)
            }
        }
    }
    if shadow == nil {
        fade(&under, opacity, false, content)
    } else {
        filtered(under, shadow: shadow) { fade(&$0, opacity, true, content) }
    }
    pen = outer
}

private func colors(_ m: UnsafePointer<Double>) -> ColorMatrix {
    var colors = ColorMatrix()
    (colors.r1, colors.r2, colors.r3, colors.r4, colors.r5) = (Float(m[0]), Float(m[1]), Float(m[2]), Float(m[3]), Float(m[4]))
    (colors.g1, colors.g2, colors.g3, colors.g4, colors.g5) = (Float(m[5]), Float(m[6]), Float(m[7]), Float(m[8]), Float(m[9]))
    (colors.b1, colors.b2, colors.b3, colors.b4, colors.b5) = (Float(m[10]), Float(m[11]), Float(m[12]), Float(m[13]), Float(m[14]))
    (colors.a1, colors.a2, colors.a3, colors.a4, colors.a5) = (Float(m[15]), Float(m[16]), Float(m[17]), Float(m[18]), Float(m[19]))
    return colors
}

private let coreGraphics: @convention(c) (UnsafeRawPointer, @escaping DrawInto) -> Void = { part, draw in
    pen?.ink { $0.withCGContext { draw(part, $0) } }
}

private let table: UnsafeMutablePointer<UnsafeRawPointer?> = {
    let calls: [UnsafeRawPointer] = [
        unsafeBitCast(shape, to: UnsafeRawPointer.self), unsafeBitCast(path, to: UnsafeRawPointer.self),
        unsafeBitCast(color, to: UnsafeRawPointer.self), unsafeBitCast(gradient, to: UnsafeRawPointer.self),
        unsafeBitCast(fill, to: UnsafeRawPointer.self), unsafeBitCast(stroke, to: UnsafeRawPointer.self),
        unsafeBitCast(stamp, to: UnsafeRawPointer.self), unsafeBitCast(clip, to: UnsafeRawPointer.self),
        unsafeBitCast(shadow, to: UnsafeRawPointer.self), unsafeBitCast(blend, to: UnsafeRawPointer.self),
        unsafeBitCast(save, to: UnsafeRawPointer.self), unsafeBitCast(restore, to: UnsafeRawPointer.self),
        unsafeBitCast(concat, to: UnsafeRawPointer.self), unsafeBitCast(image, to: UnsafeRawPointer.self),
        unsafeBitCast(tile, to: UnsafeRawPointer.self), unsafeBitCast(layer, to: UnsafeRawPointer.self),
        unsafeBitCast(coreGraphics, to: UnsafeRawPointer.self),
    ]
    let table = UnsafeMutablePointer<UnsafeRawPointer?>.allocate(capacity: calls.count + 1)
    table[0] = UnsafeRawPointer(bitPattern: calls.count)
    for (i, call) in calls.enumerated() { table[i + 1] = call }
    return table
}()
