import AppKit

// Render the shared note artwork on a macOS-only tile for the legacy .icns format.
let arguments = CommandLine.arguments
let artwork = NSImage(contentsOfFile: arguments[1])!
let pro = arguments.contains("--pro")
let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 1024, pixelsHigh: 1024,
    bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
NSGraphicsContext.current?.imageInterpolation = .high

func shadow(_ blur: CGFloat, _ offset: CGFloat, _ alpha: CGFloat) {
    let effect = NSShadow()
    effect.shadowColor = NSColor.black.withAlphaComponent(alpha)
    effect.shadowOffset = NSSize(width: 0, height: -offset)
    effect.shadowBlurRadius = blur
    effect.set()
}

let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824),
                        xRadius: 185, yRadius: 185)
NSGraphicsContext.saveGraphicsState()
shadow(20, 10, 0.22)
NSColor.black.setFill()
tile.fill()
NSGraphicsContext.restoreGraphicsState()

let top = pro ? NSColor(srgbRed: 0.24, green: 0.35, blue: 0.53, alpha: 1) : .white
let bottom = pro ? NSColor(srgbRed: 0.035, green: 0.08, blue: 0.19, alpha: 1)
                 : NSColor(srgbRed: 0.65, green: 0.85, blue: 1, alpha: 1)
NSGradient(starting: top, ending: bottom)!.draw(in: tile, angle: -75)
NSGraphicsContext.saveGraphicsState()
tile.addClip()
NSColor.white.withAlphaComponent(0.35).setStroke()
tile.lineWidth = 6
tile.stroke()
NSGraphicsContext.restoreGraphicsState()

shadow(21, 13, pro ? 0.36 : 0.2)
artwork.draw(in: NSRect(x: 152, y: 152, width: 720, height: 720))
try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: arguments[2]))
