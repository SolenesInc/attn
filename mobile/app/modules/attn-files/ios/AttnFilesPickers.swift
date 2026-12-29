import AVFoundation
import CoreGraphics
import ExpoModulesCore
import Foundation
import ImageIO
import PhotosUI
import UIKit
import UniformTypeIdentifiers

enum PickMode: String, Enumerable {
  case chat
  case ask
}

struct PickManyOptions: Record {
  @Field var max: Int = 1
  @Field var mode: PickMode = .chat
}

struct PickOneOptions: Record {
  @Field var mode: PickMode = .chat
}

struct PickedFile: Sendable {
  let path: String
  let uri: String
  let name: String
  let size: Int
  let mediaType: String
  let isImage: Bool
  let width: Int?
  let height: Int?

  func toDictionary() -> [String: Any] {
    var dict: [String: Any] = [
      "path": path,
      "uri": uri,
      "name": name,
      "size": size,
      "mediaType": mediaType,
      "isImage": isImage,
    ]
    if let width, let height {
      dict["width"] = width
      dict["height"] = height
    }
    return dict
  }
}

enum RasterFormat {
  case png
  case jpeg
  case webp
  case gif
  case heic
  case tiff
  case bmp

  var mediaType: String {
    switch self {
    case .png: return "image/png"
    case .jpeg: return "image/jpeg"
    case .webp: return "image/webp"
    case .gif: return "image/gif"
    case .heic: return "image/heic"
    case .tiff: return "image/tiff"
    case .bmp: return "image/bmp"
    }
  }

  var fileExtension: String {
    switch self {
    case .png: return "png"
    case .jpeg: return "jpg"
    case .webp: return "webp"
    case .gif: return "gif"
    case .heic: return "heic"
    case .tiff: return "tiff"
    case .bmp: return "bmp"
    }
  }

  var isWebSafe: Bool {
    switch self {
    case .png, .jpeg, .webp, .gif: return true
    case .heic, .tiff, .bmp: return false
    }
  }
}

private struct ImageFacts {
  let rawWidth: Int
  let rawHeight: Int
  let orientation: CGImagePropertyOrientation

  var displayWidth: Int { orientation.swapsAxes ? rawHeight : rawWidth }
  var displayHeight: Int { orientation.swapsAxes ? rawWidth : rawHeight }
  var longestSide: Int { max(displayWidth, displayHeight) }
}

private extension CGImagePropertyOrientation {
  var swapsAxes: Bool {
    switch self {
    case .left, .leftMirrored, .right, .rightMirrored: return true
    default: return false
    }
  }
}

enum Uploads {
  static let folderName = "uploads"
  static let maxFileBytes = 50 * 1024 * 1024
  static let chatMaxImageSide = 2048
  static let chatMaxImageBytes = 4 * 1024 * 1024
  static let chatJpegQuality: CGFloat = 0.85
  static let chatFallbackQualities: [CGFloat] = [0.70, 0.50]
  static let askConvertMaxSide = 4096
  static let askJpegQuality: CGFloat = 0.90
  static let askHalvings = [1, 2, 4, 8]

  private static let files = FileManager.default

  static func folder() throws -> URL {
    let dir = try Saved.root().appendingPathComponent(folderName, isDirectory: true)
    if !files.fileExists(atPath: dir.path) {
      try files.createDirectory(at: dir, withIntermediateDirectories: true)
    }
    return dir
  }

  static func fileURL(_ path: String) throws -> URL {
    guard !path.isEmpty,
      !path.contains("/"),
      !path.contains("\\"),
      path != ".",
      path != ".."
    else {
      throw FilesFailure("attn keeps no upload at \(path)")
    }
    return try folder().appendingPathComponent(path)
  }

  static func newTempURL() throws -> URL {
    try folder().appendingPathComponent("\(UUID().uuidString.lowercased()).tmp")
  }

  static func readChunk(path: String, offset: Int, length: Int) throws -> String {
    guard offset >= 0, length >= 0 else {
      throw FilesFailure("invalid upload chunk range")
    }
    let url = try fileURL(path)
    guard files.fileExists(atPath: url.path) else {
      throw FilesFailure("upload file not found: \(path)")
    }
    if length == 0 { return "" }
    let fileSize = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    if offset >= fileSize { return "" }
    let toRead = min(length, fileSize - offset)
    let handle = try FileHandle(forReadingFrom: url)
    defer { try? handle.close() }
    try handle.seek(toOffset: UInt64(offset))
    var buffer = Data()
    buffer.reserveCapacity(toRead)
    while buffer.count < toRead {
      guard let piece = try handle.read(upToCount: toRead - buffer.count), !piece.isEmpty else {
        break
      }
      buffer.append(piece)
    }
    return buffer.base64EncodedString()
  }

  static func remove(_ path: String) throws {
    let url = try fileURL(path)
    if files.fileExists(atPath: url.path) {
      try files.removeItem(at: url)
    }
  }

  static func removeAll(_ staged: [PickedFile]) {
    for item in staged {
      try? remove(item.path)
    }
  }

  static func stageFile(
    from sourceURL: URL,
    name: String,
    hintMediaType: String?,
    mode: PickMode,
    allowFileFallback: Bool = false
  ) throws -> PickedFile {
    let cleanName = sanitizeName(name)
    let values = try sourceURL.resourceValues(forKeys: [.isDirectoryKey, .fileSizeKey])
    if values.isDirectory == true {
      throw FilesFailure("\(cleanName) is a folder. attn can send only files.")
    }
    if let size = values.fileSize, size > maxFileBytes {
      throw FilesFailure(tooLargeMessage(cleanName))
    }
    let tempURL = try newTempURL()
    do {
      try files.copyItem(at: sourceURL, to: tempURL)
    } catch {
      try? files.removeItem(at: tempURL)
      throw error
    }
    return try normalizeStagedTemp(
      tempURL,
      name: cleanName,
      hintMediaType: hintMediaType,
      mode: mode,
      allowFileFallback: allowFileFallback
    )
  }

  static func stageData(
    _ data: Data,
    name: String,
    hintMediaType: String?,
    mode: PickMode,
    allowFileFallback: Bool = false
  ) throws -> PickedFile {
    let cleanName = sanitizeName(name)
    if data.count > maxFileBytes {
      throw FilesFailure(tooLargeMessage(cleanName))
    }
    let tempURL = try newTempURL()
    do {
      try data.write(to: tempURL, options: .atomic)
    } catch {
      try? files.removeItem(at: tempURL)
      throw error
    }
    return try normalizeStagedTemp(
      tempURL,
      name: cleanName,
      hintMediaType: hintMediaType,
      mode: mode,
      allowFileFallback: allowFileFallback
    )
  }

  static func stageUIImage(_ image: UIImage, name: String, mode: PickMode, preferJpeg: Bool) throws -> PickedFile {
    let cleanName = sanitizeName(name)
    let pixelWidth = max(1, Int((image.size.width * image.scale).rounded()))
    let pixelHeight = max(1, Int((image.size.height * image.scale).rounded()))
    let longest = max(pixelWidth, pixelHeight)

    if !preferJpeg, (mode == .ask || longest <= chatMaxImageSide) {
      let rendered = renderUpright(image, targetSize: CGSize(width: pixelWidth, height: pixelHeight), opaqueWhite: false)
      if let png = rendered.pngData() {
        if mode == .ask || png.count <= chatMaxImageBytes {
          return try stageData(png, name: replaceExtension(cleanName, with: "png"), hintMediaType: "image/png", mode: mode)
        }
      }
    }

    let maxSide: Int
    if mode == .chat {
      maxSide = chatMaxImageSide
    } else if longest > askConvertMaxSide {
      let factor = askHalvings.first { longest / $0 <= askConvertMaxSide } ?? 8
      maxSide = max(1, longest / factor)
    } else {
      maxSide = longest
    }
    let targetSize = scaledSize(width: pixelWidth, height: pixelHeight, maxSide: maxSide)
    let rendered = renderUpright(image, targetSize: targetSize, opaqueWhite: true)
    guard let cgImage = rendered.cgImage else {
      throw FilesFailure("\(cleanName) could not be read as a picture.")
    }
    return try writeNormalizedJpeg(
      cgImage: cgImage,
      name: replaceExtension(cleanName, with: "jpg"),
      mode: mode
    )
  }

  static func normalizeStagedTemp(
    _ tempURL: URL,
    name: String,
    hintMediaType: String?,
    mode: PickMode,
    allowFileFallback: Bool = false
  ) throws -> PickedFile {
    let cleanName = sanitizeName(name)
    let size = try fileSize(of: tempURL)
    if size > maxFileBytes {
      try? files.removeItem(at: tempURL)
      throw FilesFailure(tooLargeMessage(cleanName))
    }

    let sourceOptions: [CFString: Any] = [kCGImageSourceShouldCache: false]
    let source = CGImageSourceCreateWithURL(tempURL as CFURL, sourceOptions as CFDictionary)
    let format = source.flatMap(detectRasterFormat(source:))
    if let source, let format, let facts = readImageFacts(source: source) {
      return try normalizeRaster(
        tempURL: tempURL,
        source: source,
        format: format,
        facts: facts,
        size: size,
        name: cleanName,
        hintMediaType: hintMediaType,
        mode: mode,
        allowFileFallback: allowFileFallback
      )
    }

    guard allowFileFallback else {
      try? files.removeItem(at: tempURL)
      throw FilesFailure("\(cleanName) could not be read as a picture.")
    }

    return try stageAsFile(
      tempURL: tempURL,
      name: cleanName,
      size: size,
      hintMediaType: hintMediaType ?? format?.mediaType
    )
  }

  private static func stageAsFile(
    tempURL: URL,
    name: String,
    size: Int,
    hintMediaType: String?
  ) throws -> PickedFile {
    let mediaType = resolveNonImageMediaType(name: name, hint: hintMediaType)
    let ext = safeExtension(of: name)
    let stagedName = ext.isEmpty ? UUID().uuidString.lowercased() : "\(UUID().uuidString.lowercased()).\(ext)"
    let finalURL = try folder().appendingPathComponent(stagedName)
    do {
      try files.moveItem(at: tempURL, to: finalURL)
    } catch {
      try? files.removeItem(at: tempURL)
      throw error
    }
    try? files.setAttributes([.modificationDate: Date()], ofItemAtPath: finalURL.path)
    return PickedFile(
      path: stagedName,
      uri: finalURL.absoluteString,
      name: name,
      size: size,
      mediaType: mediaType,
      isImage: false,
      width: nil,
      height: nil
    )
  }

  private static func normalizeRaster(
    tempURL: URL,
    source: CGImageSource,
    format: RasterFormat,
    facts: ImageFacts,
    size: Int,
    name: String,
    hintMediaType: String?,
    mode: PickMode,
    allowFileFallback: Bool
  ) throws -> PickedFile {
    let needsConversion: Bool
    let targetMaxSide: Int

    switch mode {
    case .ask:
      if format.isWebSafe {
        needsConversion = false
        targetMaxSide = facts.longestSide
      } else {
        needsConversion = true
        let factor = askHalvings.first { facts.longestSide / $0 <= askConvertMaxSide } ?? 8
        targetMaxSide = max(1, facts.longestSide / factor)
      }
    case .chat:
      let exceedsBounds = facts.longestSide > chatMaxImageSide || size > chatMaxImageBytes
      let rotatedJpeg = format == .jpeg && facts.orientation != .up
      if format.isWebSafe && !exceedsBounds && !rotatedJpeg {
        needsConversion = false
        targetMaxSide = facts.longestSide
      } else {
        needsConversion = true
        targetMaxSide = min(facts.longestSide, chatMaxImageSide)
      }
    }

    if !needsConversion {
      let stagedName = "\(UUID().uuidString.lowercased()).\(format.fileExtension)"
      let finalURL = try folder().appendingPathComponent(stagedName)
      do {
        try files.moveItem(at: tempURL, to: finalURL)
      } catch {
        try? files.removeItem(at: tempURL)
        throw error
      }
      try? files.setAttributes([.modificationDate: Date()], ofItemAtPath: finalURL.path)
      return PickedFile(
        path: stagedName,
        uri: finalURL.absoluteString,
        name: name,
        size: size,
        mediaType: format.mediaType,
        isImage: true,
        width: facts.displayWidth,
        height: facts.displayHeight
      )
    }

    guard let decoded = decodeUprightThumbnail(source: source, maxPixelSize: targetMaxSide) else {
      if allowFileFallback {
        return try stageAsFile(
          tempURL: tempURL,
          name: name,
          size: size,
          hintMediaType: hintMediaType ?? format.mediaType
        )
      }
      try? files.removeItem(at: tempURL)
      throw FilesFailure("\(name) could not be read as a picture.")
    }
    defer { try? files.removeItem(at: tempURL) }
    let opaque = flattenAlphaOnWhiteIfNeeded(decoded)
    let outputName = jpegDisplayName(from: name)
    return try writeNormalizedJpeg(cgImage: opaque, name: outputName, mode: mode)
  }

  private static func writeNormalizedJpeg(cgImage: CGImage, name: String, mode: PickMode) throws -> PickedFile {
    let qualities: [CGFloat] = mode == .chat ? ([chatJpegQuality] + chatFallbackQualities) : [askJpegQuality]
    let stagedName = "\(UUID().uuidString.lowercased()).jpg"
    let finalURL = try folder().appendingPathComponent(stagedName)

    var lastSize = 0
    for quality in qualities {
      try? files.removeItem(at: finalURL)
      guard let dest = CGImageDestinationCreateWithURL(
        finalURL as CFURL, UTType.jpeg.identifier as CFString, 1, nil
      ) else {
        throw FilesFailure("\(name) could not be saved as a JPEG.")
      }
      let props: [CFString: Any] = [kCGImageDestinationLossyCompressionQuality: quality]
      CGImageDestinationAddImage(dest, cgImage, props as CFDictionary)
      guard CGImageDestinationFinalize(dest) else {
        try? files.removeItem(at: finalURL)
        throw FilesFailure("\(name) could not be saved as a JPEG.")
      }
      lastSize = try fileSize(of: finalURL)
      if mode == .ask || lastSize <= chatMaxImageBytes {
        break
      }
    }

    if lastSize > maxFileBytes {
      try? files.removeItem(at: finalURL)
      throw FilesFailure(tooLargeMessage(name))
    }

    return PickedFile(
      path: stagedName,
      uri: finalURL.absoluteString,
      name: name,
      size: lastSize,
      mediaType: "image/jpeg",
      isImage: true,
      width: cgImage.width,
      height: cgImage.height
    )
  }

  private static func decodeUprightThumbnail(source: CGImageSource, maxPixelSize: Int) -> CGImage? {
    let options: [CFString: Any] = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceThumbnailMaxPixelSize: max(1, maxPixelSize),
      kCGImageSourceShouldCacheImmediately: true,
      kCGImageSourceShouldCache: false,
    ]
    return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
  }

  private static func flattenAlphaOnWhiteIfNeeded(_ image: CGImage) -> CGImage {
    switch image.alphaInfo {
    case .none, .noneSkipFirst, .noneSkipLast:
      return image
    default:
      break
    }
    let width = image.width
    let height = image.height
    guard let space = CGColorSpace(name: CGColorSpace.sRGB),
      let context = CGContext(
        data: nil,
        width: width,
        height: height,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: space,
        bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
      )
    else {
      return image
    }
    context.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    return context.makeImage() ?? image
  }

  private static func renderUpright(_ image: UIImage, targetSize: CGSize, opaqueWhite: Bool) -> UIImage {
    let format = UIGraphicsImageRendererFormat()
    format.scale = 1
    format.opaque = opaqueWhite
    let renderer = UIGraphicsImageRenderer(size: targetSize, format: format)
    return renderer.image { ctx in
      if opaqueWhite {
        UIColor.white.setFill()
        ctx.fill(CGRect(origin: .zero, size: targetSize))
      }
      image.draw(in: CGRect(origin: .zero, size: targetSize))
    }
  }

  private static func scaledSize(width: Int, height: Int, maxSide: Int) -> CGSize {
    let longest = max(width, height)
    if longest <= maxSide {
      return CGSize(width: width, height: height)
    }
    let scale = CGFloat(maxSide) / CGFloat(longest)
    return CGSize(
      width: max(1, (CGFloat(width) * scale).rounded()),
      height: max(1, (CGFloat(height) * scale).rounded())
    )
  }

  private static func detectRasterFormat(source: CGImageSource) -> RasterFormat? {
    guard let id = CGImageSourceGetType(source) as String?, let type = UTType(id) else {
      return nil
    }
    if type.conforms(to: .svg) { return nil }
    if type.conforms(to: .png) { return .png }
    if type.conforms(to: .jpeg) { return .jpeg }
    if type.conforms(to: .webP) { return .webp }
    if type.conforms(to: .gif) { return .gif }
    if type.conforms(to: .heic) || type.conforms(to: .heif) || id == "public.heif" || id == "public.heics" {
      return .heic
    }
    if type.conforms(to: .tiff) { return .tiff }
    if type.conforms(to: .bmp) { return .bmp }
    return nil
  }

  private static func readImageFacts(source: CGImageSource) -> ImageFacts? {
    guard let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
      let width = props[kCGImagePropertyPixelWidth] as? Int,
      let height = props[kCGImagePropertyPixelHeight] as? Int,
      width > 0, height > 0
    else {
      return nil
    }
    let rawOrientation = props[kCGImagePropertyOrientation] as? UInt32
    let orientation = rawOrientation.flatMap(CGImagePropertyOrientation.init) ?? .up
    return ImageFacts(rawWidth: width, rawHeight: height, orientation: orientation)
  }

  private static func resolveNonImageMediaType(name: String, hint: String?) -> String {
    let ext = (name as NSString).pathExtension.lowercased()
    if ext == "svg" { return "image/svg+xml" }
    if !ext.isEmpty, let mime = UTType(filenameExtension: ext)?.preferredMIMEType {
      return mime
    }
    if let hint, !hint.isEmpty { return hint }
    return "application/octet-stream"
  }

  private static func sanitizeName(_ raw: String) -> String {
    let cleaned = raw
      .replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "\0", with: "_")
    let trimmed = cleaned.drop(while: { $0 == "." })
    return trimmed.isEmpty ? "file" : String(trimmed)
  }

  private static func safeExtension(of name: String) -> String {
    let ext = (name as NSString).pathExtension.lowercased()
    guard !ext.isEmpty, ext.count <= 16, ext.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) else {
      return ""
    }
    return ext
  }

  private static func jpegDisplayName(from name: String) -> String {
    let ext = (name as NSString).pathExtension.lowercased()
    if ext == "jpg" || ext == "jpeg" { return name }
    return replaceExtension(name, with: "jpg")
  }

  private static func replaceExtension(_ name: String, with ext: String) -> String {
    let stem = (name as NSString).deletingPathExtension
    return stem.isEmpty ? "image.\(ext)" : "\(stem).\(ext)"
  }

  private static func fileSize(of url: URL) throws -> Int {
    try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
  }

  private static func tooLargeMessage(_ name: String) -> String {
    "\(name) is larger than 50 MB, the most that attn can send."
  }
}

@MainActor
final class PhotoPicker: NSObject, PHPickerViewControllerDelegate, UIAdaptivePresentationControllerDelegate {
  private let mode: PickMode
  private let finished: @Sendable (Result<[PickedFile], Error>) -> Void
  private var done = false

  init(max: Int, mode: PickMode, finished: @escaping @Sendable (Result<[PickedFile], Error>) -> Void) {
    self.mode = mode
    self.finished = finished
    super.init()
    self.maxCount = max
  }

  private var maxCount: Int = 1

  func present(from presenter: UIViewController) -> Bool {
    var config = PHPickerConfiguration()
    config.filter = .images
    config.selectionLimit = maxCount
    config.preferredAssetRepresentationMode = .current
    let controller = PHPickerViewController(configuration: config)
    controller.delegate = self
    controller.presentationController?.delegate = self
    presenter.present(controller, animated: true)
    return controller.presentingViewController != nil
  }

  func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
    complete(.success([]))
  }

  func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
    guard !done else { return }
    done = true
    let finished = self.finished
    guard !results.isEmpty else {
      picker.dismiss(animated: true) {
        finished(.success([]))
      }
      return
    }
    let providers = results.map(\.itemProvider)
    let mode = self.mode
    let staging = Task.detached(priority: .userInitiated) { () -> Result<[PickedFile], Error> in
      var staged: [PickedFile] = []
      do {
        for provider in providers {
          let file = try await Self.stage(provider: provider, mode: mode)
          staged.append(file)
        }
        return .success(staged)
      } catch {
        Uploads.removeAll(staged)
        return .failure(error)
      }
    }
    picker.dismiss(animated: true) {
      Task {
        finished(await staging.value)
      }
    }
  }

  private func complete(_ result: Result<[PickedFile], Error>) {
    guard !done else { return }
    done = true
    finished(result)
  }

  private static let preferredImageTypes: [UTType] = [
    .png, .jpeg, .webP, .gif, .heic, .heif, .tiff, .bmp,
  ]

  private static func stage(provider: NSItemProvider, mode: PickMode) async throws -> PickedFile {
    let registered = provider.registeredTypeIdentifiers.compactMap(UTType.init)
    let chosen = registered.first(where: { reg in
      preferredImageTypes.contains { reg.conforms(to: $0) }
    }) ?? registered.first(where: { $0.conforms(to: .image) && !$0.conforms(to: .svg) })

    if let type = chosen {
      do {
        let (tempURL, name) = try await copyFileRepresentation(provider: provider, type: type)
        return try Uploads.normalizeStagedTemp(
          tempURL,
          name: name,
          hintMediaType: type.preferredMIMEType,
          mode: mode
        )
      } catch let failure as FilesFailure {
        throw failure
      } catch {
        if !provider.canLoadObject(ofClass: UIImage.self) { throw error }
      }
    }

    if provider.canLoadObject(ofClass: UIImage.self) {
      let image = try await loadUIImage(provider: provider)
      let name = "\(provider.suggestedName ?? "Photo").jpg"
      return try Uploads.stageUIImage(image, name: name, mode: mode, preferJpeg: false)
    }

    throw FilesFailure("\(provider.suggestedName ?? "This photo") could not be read.")
  }

  private static func copyFileRepresentation(provider: NSItemProvider, type: UTType) async throws -> (URL, String) {
    let suggestedName = provider.suggestedName
    return try await withCheckedThrowingContinuation { continuation in
      provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, error in
        continuation.resume(with: Result {
          guard let url else {
            throw error ?? FilesFailure("The selected photo could not be read.")
          }
          let suggested = suggestedName ?? url.deletingPathExtension().lastPathComponent
          let ending = url.pathExtension.isEmpty ? (type.preferredFilenameExtension ?? "") : url.pathExtension
          let ownEnding = (suggested as NSString).pathExtension
          let isNamed = ending.isEmpty
            || ownEnding.lowercased() == ending.lowercased()
            || UTType(filenameExtension: ownEnding)?.conforms(to: type) == true
          let finalName = isNamed ? suggested : "\(suggested).\(ending)"
          let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
          if size > Uploads.maxFileBytes {
            throw FilesFailure("\(finalName) is larger than 50 MB, the most that attn can send.")
          }
          let tempURL = try Uploads.newTempURL()
          try FileManager.default.copyItem(at: url, to: tempURL)
          return (tempURL, finalName)
        })
      }
    }
  }

  private static func loadUIImage(provider: NSItemProvider) async throws -> UIImage {
    try await withCheckedThrowingContinuation { continuation in
      _ = provider.loadObject(ofClass: UIImage.self) { object, error in
        if let image = object as? UIImage {
          continuation.resume(returning: image)
        } else {
          continuation.resume(throwing: error ?? FilesFailure("This photo could not be read."))
        }
      }
    }
  }
}

@MainActor
final class CameraPicker: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate, UIAdaptivePresentationControllerDelegate {
  private let mode: PickMode
  private let finished: @Sendable (Result<PickedFile?, Error>) -> Void
  private var done = false

  static var isAvailable: Bool {
    UIImagePickerController.isSourceTypeAvailable(.camera) && AVCaptureDevice.default(for: .video) != nil
  }

  static func requestAccess() async -> Bool {
    switch AVCaptureDevice.authorizationStatus(for: .video) {
    case .authorized: return true
    case .notDetermined: return await AVCaptureDevice.requestAccess(for: .video)
    default: return false
    }
  }

  init(mode: PickMode, finished: @escaping @Sendable (Result<PickedFile?, Error>) -> Void) {
    self.mode = mode
    self.finished = finished
    super.init()
  }

  func present(from presenter: UIViewController) -> Bool {
    let controller = UIImagePickerController()
    controller.sourceType = .camera
    controller.mediaTypes = [UTType.image.identifier]
    controller.delegate = self
    controller.presentationController?.delegate = self
    presenter.present(controller, animated: true)
    return controller.presentingViewController != nil
  }

  func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
    complete(.success(nil))
  }

  func imagePickerControllerDidCancel(_ picker: UIImagePickerController) {
    guard !done else { return }
    done = true
    let finished = self.finished
    picker.dismiss(animated: true) { finished(.success(nil)) }
  }

  func imagePickerController(
    _ picker: UIImagePickerController,
    didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
  ) {
    guard !done else { return }
    done = true
    let image = info[.originalImage] as? UIImage
    let mode = self.mode
    let finished = self.finished
    let staging = Task.detached(priority: .userInitiated) { () -> Result<PickedFile?, Error> in
      guard let image else {
        return .failure(FilesFailure("The camera returned no photo."))
      }
      do {
        return .success(try Uploads.stageUIImage(image, name: "photo.jpg", mode: mode, preferJpeg: true))
      } catch {
        return .failure(error)
      }
    }
    picker.dismiss(animated: true) {
      Task {
        finished(await staging.value)
      }
    }
  }

  private func complete(_ result: Result<PickedFile?, Error>) {
    guard !done else { return }
    done = true
    finished(result)
  }
}

@MainActor
final class DocumentPicker: NSObject, UIDocumentPickerDelegate, UIAdaptivePresentationControllerDelegate {
  private let maxCount: Int
  private let mode: PickMode
  private let finished: @Sendable (Result<[PickedFile], Error>) -> Void
  private var done = false

  init(max: Int, mode: PickMode, finished: @escaping @Sendable (Result<[PickedFile], Error>) -> Void) {
    self.maxCount = max
    self.mode = mode
    self.finished = finished
    super.init()
  }

  func present(from presenter: UIViewController) -> Bool {
    let controller = UIDocumentPickerViewController(forOpeningContentTypes: [.item], asCopy: true)
    controller.allowsMultipleSelection = maxCount > 1
    controller.delegate = self
    controller.presentationController?.delegate = self
    presenter.present(controller, animated: true)
    return controller.presentingViewController != nil
  }

  func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
    complete(.success([]))
  }

  func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
    guard !done else { return }
    done = true
    let finished = self.finished
    if let coordinator = controller.transitionCoordinator {
      var delivered = false
      let deliver: () -> Void = {
        guard !delivered else { return }
        delivered = true
        finished(.success([]))
      }
      if !coordinator.animate(alongsideTransition: nil, completion: { _ in deliver() }) {
        deliver()
      }
      return
    }
    finished(.success([]))
  }

  func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
    guard !done else { return }
    done = true
    let chosen = Array(urls.prefix(maxCount))
    let mode = self.mode
    let finished = self.finished
    let staging = Task.detached(priority: .userInitiated) { () -> Result<[PickedFile], Error> in
      guard !chosen.isEmpty else { return .success([]) }
      var staged: [PickedFile] = []
      do {
        for url in chosen {
          let opened = url.startAccessingSecurityScopedResource()
          defer { if opened { url.stopAccessingSecurityScopedResource() } }
          let file = try Uploads.stageFile(
            from: url,
            name: url.lastPathComponent,
            hintMediaType: nil,
            mode: mode,
            allowFileFallback: true
          )
          staged.append(file)
        }
        return .success(staged)
      } catch {
        Uploads.removeAll(staged)
        return .failure(error)
      }
    }
    if let coordinator = controller.transitionCoordinator {
      var delivered = false
      let deliver: () -> Void = {
        guard !delivered else { return }
        delivered = true
        Task { finished(await staging.value) }
      }
      if !coordinator.animate(alongsideTransition: nil, completion: { _ in deliver() }) {
        deliver()
      }
      return
    }
    Task {
      finished(await staging.value)
    }
  }

  private func complete(_ result: Result<[PickedFile], Error>) {
    guard !done else { return }
    done = true
    finished(result)
  }
}

enum PasteboardPhoto {
  private static let rasterTypes: [(UTType, String)] = [
    (.png, "png"),
    (.jpeg, "jpg"),
    (.webP, "webp"),
    (.gif, "gif"),
    (.heic, "heic"),
    (.heif, "heic"),
    (.tiff, "tiff"),
    (.bmp, "bmp"),
  ]

  private enum ClipboardPayload: Sendable {
    case data(Data, String, String?)
    case image(UIImage)
  }

  static func paste(mode: PickMode) async throws -> PickedFile? {
    let payload: ClipboardPayload? = await MainActor.run {
      let pasteboard = UIPasteboard.general
      let available = pasteboard.types.compactMap(UTType.init)
      for type in available {
        if type.conforms(to: .svg) { continue }
        guard let (_, ext) = rasterTypes.first(where: { type.conforms(to: $0.0) }) else { continue }
        if let data = pasteboard.data(forPasteboardType: type.identifier), !data.isEmpty {
          return .data(data, "pasted-image.\(ext)", type.preferredMIMEType)
        }
      }
      if pasteboard.hasImages, let image = pasteboard.image {
        return .image(image)
      }
      return nil
    }

    guard let payload else { return nil }
    return try await Task.detached(priority: .userInitiated) {
      switch payload {
      case .data(let data, let name, let mime):
        let staged = try Uploads.stageData(data, name: name, hintMediaType: mime, mode: mode)
        guard staged.isImage else {
          try? Uploads.remove(staged.path)
          return nil
        }
        return staged
      case .image(let image):
        return try Uploads.stageUIImage(image, name: "pasted-image.png", mode: mode, preferJpeg: false)
      }
    }.value
  }
}
