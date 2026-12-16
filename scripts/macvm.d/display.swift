import CoreGraphics
import Foundation

let usage = "usage: macvm-display WIDTHxHEIGHT [1x|2x]"
let args = CommandLine.arguments
guard args.count >= 2 else { fatalError(usage) }
let size = args[1].split(separator: "x").compactMap { Int($0) }
guard size.count == 2 else { fatalError(usage) }
let scale = args.count > 2 && args[2] == "1x" ? 1 : 2

let display = CGMainDisplayID()
let options = [kCGDisplayShowDuplicateLowResolutionModes: kCFBooleanTrue] as CFDictionary
let modes = (CGDisplayCopyAllDisplayModes(display, options) as? [CGDisplayMode]) ?? []
guard let mode = modes.first(where: {
    $0.width == size[0] && $0.height == size[1] && $0.pixelWidth == size[0] * scale
}) else {
    let offered = modes.map { "\($0.width)x\($0.height)@\($0.pixelWidth / max($0.width, 1))x" }
    FileHandle.standardError.write("no \(args[1]) mode at \(scale)x; offered: \(offered.joined(separator: " "))\n".data(using: .utf8)!)
    exit(1)
}
var config: CGDisplayConfigRef?
CGBeginDisplayConfiguration(&config)
CGConfigureDisplayWithDisplayMode(config, display, mode, nil)
let result = CGCompleteDisplayConfiguration(config, .permanently)
guard result == .success else {
    FileHandle.standardError.write("display change failed: CGError \(result.rawValue)\n".data(using: .utf8)!)
    exit(1)
}
let now = CGDisplayCopyDisplayMode(display)!
print("\(now.width)x\(now.height) points, \(now.pixelWidth)x\(now.pixelHeight) pixels")
