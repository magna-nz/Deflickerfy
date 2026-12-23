// Draws the app icon. usage: swift icon.swift <folder.iconset>
import AppKit
let to = CommandLine.arguments[1]
try! FileManager.default.createDirectory(atPath: to, withIntermediateDirectories: true)
func colour(_ v: Int) -> CGColor { CGColor(srgbRed: Double(v >> 16) / 255, green: Double(v >> 8 & 255) / 255, blue: Double(v & 255) / 255, alpha: 1) }
for size in [16, 32, 128, 256, 512] { for k in [1, 2] {
    let n = size * k
    let c = CGContext(data: nil, width: n, height: n, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    c.scaleBy(x: Double(n) / 104, y: Double(n) / 104)
    c.saveGState()
    c.addPath(CGPath(roundedRect: CGRect(x: 10, y: 10, width: 84, height: 84), cornerWidth: 19, cornerHeight: 19, transform: nil)); c.clip()
    c.drawLinearGradient(CGGradient(colorsSpace: nil, colors: [colour(0x3E5470), colour(0x1B2431)] as CFArray, locations: nil)!, start: CGPoint(x: 10, y: 94), end: CGPoint(x: 94, y: 10), options: [])
    c.addPath(CGPath(roundedRect: CGRect(x: 23, y: 30, width: 58, height: 44), cornerWidth: 6, cornerHeight: 6, transform: nil)); c.clip()
    c.setFillColor(colour(0x4FB8A6)); c.fill(CGRect(x: 23, y: 30, width: 58, height: 44))
    c.setFillColor(colour(0xE6E9EE)); c.fill(CGRect(x: 23, y: 30, width: 29, height: 44))
    c.setFillColor(colour(0x1B2431)); for y in [35, 48.5, 62] { c.fill(CGRect(x: 23, y: y, width: 29, height: 7)) }
    c.restoreGState()
    c.setStrokeColor(colour(0xE2604F)); c.setLineWidth(3.5); c.setLineCap(.round); c.move(to: CGPoint(x: 52, y: 24)); c.addLine(to: CGPoint(x: 52, y: 80)); c.strokePath()
    let png = NSBitmapImageRep(cgImage: c.makeImage()!).representation(using: .png, properties: [:])!
    try! png.write(to: URL(fileURLWithPath: "\(to)/icon_\(size)x\(size)\(k == 2 ? "@2x" : "").png"))
} }
