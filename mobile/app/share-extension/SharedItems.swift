import ImageIO
import UIKit
import UniformTypeIdentifiers

struct SharedItems {
  var text = ""
  var files: [SharedFile] = []
  var refused: [String] = []

  static let fileBytes = 50 * 1024 * 1024
  static let filesAtMost = 20
  private static let longestSide = 4096
  private static let longestTypedText = 8000
  private static let unchangedPictures: [UTType] = [.png, .jpeg, .gif, .webP, .svg]

  static let folder = FileManager.default.temporaryDirectory.appendingPathComponent("shared")

  static func read(_ items: [NSExtensionItem]) async -> SharedItems {
    var shared = SharedItems()
    try? FileManager.default.removeItem(at: folder)
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    var texts: [String] = []
    for item in items {
      if let words = item.attributedContentText?.string, !words.isEmpty { texts.append(words) }
      for provider in item.attachments ?? [] {
        let name = provider.suggestedName ?? "This item"
        guard shared.files.count < filesAtMost else {
          shared.refused.append("\(name) was left out: attn sends at most \(filesAtMost) files at once.")
          continue
        }
        do {
          switch try await read(provider) {
          case .text(let text): texts.append(text)
          case .file(let file) where file.size > fileBytes:
            shared.refused.append("\(file.name) is larger than 50 MB, the most that attn can send.")
            try? FileManager.default.removeItem(at: file.url)
          case .file(let file): shared.files.append(file)
          }
        } catch let failure as ShareFailure {
          shared.refused.append(failure.localizedDescription)
        } catch {
          shared.refused.append("\(name) could not be read: \(error.localizedDescription)")
        }
      }
    }
    var seen = Set<String>()
    let text = texts.filter { seen.insert($0).inserted }.joined(separator: "\n")
    if text.count > longestTypedText, let file = try? write(Data(text.utf8), named: "Shared text.txt") {
      shared.files.append(file)
    } else {
      shared.text = text
    }
    return shared
  }

  private enum Content {
    case text(String)
    case file(SharedFile)
  }

  private static func read(_ provider: NSItemProvider) async throws -> Content {
    let types = provider.registeredTypeIdentifiers.compactMap { UTType($0) }
    let isFile = types.contains { $0.conforms(to: .fileURL) }
    if let type = types.first(where: { type in unchangedPictures.contains { type.conforms(to: $0) } })
      ?? types.first(where: { $0.conforms(to: .image) })
    {
      if let file = try? await file(provider, type) {
        if type.conforms(to: .svg) { return .file(file) }
        if longestSide(of: file.url) > 0 {
          let isKept = unchangedPictures.contains { type.conforms(to: $0) }
          let photo = isKept ? file : try saved(file) { CGImageDestinationAddImageFromSource($0, $1, 0, $2 as CFDictionary) }
          let isLarge = longestSide(of: photo.url) > longestSide && (!isKept || type.conforms(to: .jpeg))
          return .file(isLarge ? try halved(photo) : photo)
        }
      }
      return .file(try await drawnImage(provider, type))
    }
    if !isFile, types.contains(where: { $0.conforms(to: .url) }), let url = try await url(provider) {
      if !url.isFileURL { return .text(url.absoluteString) }
      return .file(try copy(url, named: url.lastPathComponent))
    }
    if !isFile, types.contains(where: { $0.conforms(to: .text) }), let text = try? await string(provider) {
      return .text(text)
    }
    if let type = types.first(where: { $0.conforms(to: .data) && !$0.conforms(to: .url) }) {
      return .file(try await file(provider, type))
    }
    if isFile, let url = try await url(provider) { return .file(try copy(url, named: url.lastPathComponent)) }
    if provider.canLoadObject(ofClass: UIImage.self) { return .file(try await drawnImage(provider, .image)) }
    throw ShareFailure("attn can’t send \(provider.suggestedName ?? "this item"): it is not a picture, text, a link or a file.")
  }

  private static func file(_ provider: NSItemProvider, _ type: UTType) async throws -> SharedFile {
    var given = provider.suggestedName
    if given == nil, provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
      given = try? await url(provider)?.lastPathComponent
    }
    let name = given
    return try await withCheckedThrowingContinuation { done in
      provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, error in
        done.resume(
          with: Result {
            guard let url else { throw error ?? ShareFailure("The app sent no file.") }
            let suggested = name ?? url.deletingPathExtension().lastPathComponent
            let ending = url.pathExtension.isEmpty ? type.preferredFilenameExtension ?? "" : url.pathExtension
            let ownEnding = (suggested as NSString).pathExtension
            let isNamed = ending.isEmpty || ownEnding.lowercased() == ending.lowercased()
              || UTType(filenameExtension: ownEnding)?.conforms(to: type) == true
            return try copy(url, named: isNamed ? suggested : "\(suggested).\(ending)")
          })
      }
    }
  }

  private static func drawnImage(_ provider: NSItemProvider, _ type: UTType) async throws -> SharedFile {
    let image: UIImage = try await withCheckedThrowingContinuation { done in
      provider.loadItem(forTypeIdentifier: type.identifier) { item, error in
        done.resume(
          with: Result {
            if let image = item as? UIImage { return image }
            if let data = item as? Data, let image = UIImage(data: data) { return image }
            throw error ?? ShareFailure("This picture could not be read.")
          })
      }
    }
    guard let png = image.pngData() else { throw ShareFailure("This picture could not be read.") }
    return try write(png, named: "\(provider.suggestedName ?? "Picture").png")
  }

  private static func url(_ provider: NSItemProvider) async throws -> URL? {
    try await withCheckedThrowingContinuation { done in
      _ = provider.loadObject(ofClass: URL.self) { url, error in
        if let error { done.resume(throwing: error) } else { done.resume(returning: url) }
      }
    }
  }

  private static func string(_ provider: NSItemProvider) async throws -> String {
    try await withCheckedThrowingContinuation { done in
      _ = provider.loadObject(ofClass: String.self) { text, error in
        done.resume(with: Result { try text ?? { throw error ?? ShareFailure("The app sent no text.") }() })
      }
    }
  }

  private static func place(_ name: String) throws -> URL {
    let place = folder.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true)
    return place.appendingPathComponent(name.replacingOccurrences(of: "/", with: "-"))
  }

  private static func shared(_ url: URL) throws -> SharedFile {
    let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    return SharedFile(url: url, name: url.lastPathComponent, size: size)
  }

  private static func copy(_ url: URL, named name: String) throws -> SharedFile {
    let isOpened = url.startAccessingSecurityScopedResource()
    defer { if isOpened { url.stopAccessingSecurityScopedResource() } }
    if try url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true {
      throw ShareFailure("\(name) is a folder. attn can send only files.")
    }
    let copied = try place(name)
    try FileManager.default.copyItem(at: url, to: copied)
    return try shared(copied)
  }

  private static func write(_ data: Data, named name: String) throws -> SharedFile {
    let written = try place(name)
    try data.write(to: written)
    return try shared(written)
  }

  private static func halved(_ photo: SharedFile) throws -> SharedFile {
    guard let (picture, orientation) = picture(photo.url, atMost: longestSide) else { return photo }
    return try saved(photo) { target, _, facts in
      let turned = facts.merging([kCGImagePropertyOrientation: orientation.rawValue]) { $1 }
      CGImageDestinationAddImage(target, picture, turned as CFDictionary)
    }
  }

  private static func saved(
    _ file: SharedFile, _ add: (CGImageDestination, CGImageSource, [CFString: Any]) -> Void
  ) throws -> SharedFile {
    let written = try place("\((file.name as NSString).deletingPathExtension).jpg")
    guard let source = CGImageSourceCreateWithURL(file.url as CFURL, nil),
      let target = CGImageDestinationCreateWithURL(written as CFURL, UTType.jpeg.identifier as CFString, 1, nil)
    else { throw ShareFailure("\(file.name) could not be read as a picture.") }
    add(target, source, [kCGImageDestinationLossyCompressionQuality: 0.9])
    guard CGImageDestinationFinalize(target) else { throw ShareFailure("\(file.name) could not be saved as a JPEG.") }
    try? FileManager.default.removeItem(at: file.url)
    return try shared(written)
  }

  private static func facts(_ source: CGImageSource) -> (side: Int, orientation: CGImagePropertyOrientation) {
    let facts = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] ?? [:]
    let sides = [kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight].compactMap { facts[$0] as? Int }
    let orientation = (facts[kCGImagePropertyOrientation] as? UInt32).flatMap(CGImagePropertyOrientation.init)
    return (sides.max() ?? 0, orientation ?? .up)
  }

  private static func longestSide(of url: URL) -> Int {
    CGImageSourceCreateWithURL(url as CFURL, nil).map { facts($0).side } ?? 0
  }

  static func picture(_ url: URL, atMost side: Int) -> (CGImage, CGImagePropertyOrientation)? {
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
    let facts = facts(source)
    let halvings = [1, 2, 4, 8]
    let options: [CFString: Any] = [
      kCGImageSourceSubsampleFactor: halvings.first { facts.side / $0 <= side } ?? 8,
      kCGImageSourceShouldCache: false,
    ]
    return CGImageSourceCreateImageAtIndex(source, 0, options as CFDictionary).map { ($0, facts.orientation) }
  }
}
