// Draws the app icon: a screen with the notch hanging from its top edge.  swift icon.swift OUT.iconset
import AppKit
let out = CommandLine.arguments[1]
try! FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true)
func draw(_ px: Int) -> Data {
    let r = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: r)
    let t = NSAffineTransform(); t.scale(by: CGFloat(px) / 1024); t.concat()
    let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186)
    tile.addClip()
    NSGradient(starting: NSColor(srgbRed: 0.62, green: 0.70, blue: 0.78, alpha: 1), ending: NSColor(srgbRed: 0.36, green: 0.45, blue: 0.55, alpha: 1))!.draw(in: tile, angle: -90)
    NSColor.black.setFill()
    // Notch with outward curves at the top edge.
    let p = NSBezierPath(), l: CGFloat = 232, w: CGFloat = 560, top: CGFloat = 924, bottom: CGFloat = 640, e: CGFloat = 56, c: CGFloat = 116
    p.move(to: NSPoint(x: l - e, y: top))
    p.curve(to: NSPoint(x: l, y: top - e), controlPoint1: NSPoint(x: l - e * 0.45, y: top), controlPoint2: NSPoint(x: l, y: top - e * 0.45))
    p.line(to: NSPoint(x: l, y: bottom + c))
    p.curve(to: NSPoint(x: l + c, y: bottom), controlPoint1: NSPoint(x: l, y: bottom + c * 0.4), controlPoint2: NSPoint(x: l + c * 0.4, y: bottom))
    p.line(to: NSPoint(x: l + w - c, y: bottom))
    p.curve(to: NSPoint(x: l + w, y: bottom + c), controlPoint1: NSPoint(x: l + w - c * 0.4, y: bottom), controlPoint2: NSPoint(x: l + w, y: bottom + c * 0.4))
    p.line(to: NSPoint(x: l + w, y: top - e))
    p.curve(to: NSPoint(x: l + w + e, y: top), controlPoint1: NSPoint(x: l + w, y: top - e * 0.45), controlPoint2: NSPoint(x: l + w + e * 0.45, y: top))
    p.close(); p.fill()
    NSColor(srgbRed: 1, green: 0.62, blue: 0.04, alpha: 1).setFill()
    NSBezierPath(ovalIn: NSRect(x: l + 84, y: 734, width: 84, height: 84)).fill()
    NSColor.white.setFill()
    for (i, h) in [60, 116, 84, 40].enumerated() {
        NSBezierPath(roundedRect: NSRect(x: l + w - 208 + CGFloat(i) * 36, y: 776 - CGFloat(h) / 2, width: 20, height: CGFloat(h)), xRadius: 10, yRadius: 10).fill()
    }
    return r.representation(using: .png, properties: [:])!
}
for s in [16, 32, 128, 256, 512] {
    for k in [1, 2] { try! draw(s * k).write(to: URL(fileURLWithPath: "\(out)/icon_\(s)x\(s)\(k == 2 ? "@2x" : "").png")) }
}
