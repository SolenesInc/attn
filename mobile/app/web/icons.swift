import AppKit

let pixels = Int(CommandLine.arguments[1])!
let sources = try JSONDecoder().decode([String: String].self, from: FileHandle.standardInput.readDataToEndOfFile())
var images: [String: String] = [:]
for (name, svg) in sources {
  guard let image = NSImage(data: Data(svg.utf8)) else { fatalError("\(name) is not an image") }
  let bitmap = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8, samplesPerPixel: 4,
    hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
  NSGraphicsContext.saveGraphicsState()
  NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
  image.draw(in: NSRect(x: 0, y: 0, width: pixels, height: pixels))
  NSGraphicsContext.restoreGraphicsState()
  images[name] = bitmap.representation(using: .png, properties: [:])!.base64EncodedString()
}
print(String(data: try JSONEncoder().encode(images), encoding: .utf8)!)
