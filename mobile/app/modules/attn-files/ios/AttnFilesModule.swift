import AVKit
import ExpoModulesCore
import QuickLook

public class AttnFilesModule: Module {
  private var preview: Preview?
  @MainActor private var activePicker: AnyObject?

  public func definition() -> ModuleDefinition {
    Name("AttnFiles")

    Function("held") { (path: String) throws -> Int in try Saved.bytes(path) ?? -1 }

    Function("append") { (path: String, bytes: Data) throws in try Saved.append(path, bytes) }

    Function("rename") { (path: String, to: String) throws in try Saved.rename(path, to) }

    Function("remove") { (path: String) throws in try Saved.remove(path) }

    Function("uri") { (path: String) throws -> String in try Saved.url(path).absoluteString }

    Function("openedAt") { (folder: String, at: Double) throws in try Saved.openedAt(folder, at) }

    AsyncFunction("read") { (path: String, atMost: Int) throws -> Data in try Saved.read(path, atMost) }

    Function("keepDraft") { (path: String, draft: String?) throws in try Drafts.keep(path, draft) }

    Function("drafts") { () throws -> [String] in try Drafts.texts() }

    AsyncFunction("prune") { (pairings: [String], openedBefore: Double) throws in
      try Saved.prune(keeping: Set(pairings), openedBefore: openedBefore)
      try Drafts.prune(keeping: Set(pairings))
    }

    AsyncFunction("play") { (path: String, _: String) async throws -> Bool in
      let asset = AVURLAsset(url: try Saved.url(path))
      guard (try? await asset.load(.isPlayable)) == true else { return false }
      try await self.present(asset)
      return true
    }

    AsyncFunction("open") { (path: String, _: String) async throws -> Bool in
      try await self.show(try Saved.url(path))
    }

    AsyncFunction("share") { (path: String, _: String) async throws in
      try await self.offer(try Saved.url(path))
    }

    AsyncFunction("pickPhotos") { (options: PickManyOptions, promise: Promise) in
      Task { @MainActor in
        await self.startPickPhotos(options: options, promise: promise)
      }
    }

    AsyncFunction("takePhoto") { (options: PickOneOptions, promise: Promise) in
      Task { @MainActor in
        await self.startTakePhoto(options: options, promise: promise)
      }
    }

    AsyncFunction("pickFiles") { (options: PickManyOptions, promise: Promise) in
      Task { @MainActor in
        await self.startPickFiles(options: options, promise: promise)
      }
    }

    AsyncFunction("pastePhoto") { (options: PickOneOptions) async throws -> [String: Any]? in
      try await PasteboardPhoto.paste(mode: options.mode)?.toDictionary()
    }

    AsyncFunction("readUploadChunk") { (path: String, offset: Int, length: Int) throws -> String in
      try Uploads.readChunk(path: path, offset: offset, length: length)
    }

    Function("removeUpload") { (path: String) throws in
      try Uploads.remove(path)
    }
  }

  @MainActor
  private func presenter() throws -> UIViewController {
    guard let presenter = appContext?.utilities?.currentViewController() else {
      throw FilesFailure("attn has no screen to show the file on")
    }
    return presenter
  }

  @MainActor
  private func readyPresenter() async throws -> UIViewController {
    let host = try presenter()
    if let presented = host.presentedViewController {
      guard presented.isBeingDismissed, let coordinator = presented.transitionCoordinator else {
        throw FilesFailure("another sheet is currently open")
      }
      await waitForDismissal(of: coordinator)
    }
    let refreshed = try presenter()
    guard refreshed.viewIfLoaded?.window != nil else {
      throw FilesFailure("attn has no screen to show the file on")
    }
    if refreshed.presentedViewController != nil {
      throw FilesFailure("another sheet is currently open")
    }
    return refreshed
  }

  @MainActor
  private func waitForDismissal(of coordinator: UIViewControllerTransitionCoordinator) async {
    await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
      var resumed = false
      let finish: () -> Void = {
        guard !resumed else { return }
        resumed = true
        continuation.resume()
      }
      if !coordinator.animate(alongsideTransition: nil, completion: { _ in finish() }) {
        finish()
      }
    }
  }

  @MainActor
  private func startPickPhotos(options: PickManyOptions, promise: Promise) async {
    guard options.max >= 0 else {
      promise.reject(FilesFailure("max must not be negative"))
      return
    }
    guard activePicker == nil else {
      promise.reject(FilesFailure("a picker is already open"))
      return
    }
    let reservation = NSObject()
    activePicker = reservation
    do {
      let host = try await readyPresenter()
      let picker = PhotoPicker(max: options.max, mode: options.mode) { [weak self] result in
        Task { @MainActor in
          self?.activePicker = nil
          switch result {
          case .success(let files): promise.resolve(files.map { $0.toDictionary() })
          case .failure(let error): promise.reject(FilesFailure.wrapping(error))
          }
        }
      }
      activePicker = picker
      if !picker.present(from: host) {
        activePicker = nil
        promise.reject(FilesFailure("attn could not open the photo picker"))
      }
    } catch {
      if activePicker === reservation { activePicker = nil }
      promise.reject(FilesFailure.wrapping(error))
    }
  }

  @MainActor
  private func startTakePhoto(options: PickOneOptions, promise: Promise) async {
    guard activePicker == nil else {
      promise.reject(FilesFailure("a picker is already open"))
      return
    }
    guard CameraPicker.isAvailable else {
      promise.reject(FilesFailure("this device has no camera"))
      return
    }
    let reservation = NSObject()
    activePicker = reservation
    guard await CameraPicker.requestAccess() else {
      if activePicker === reservation { activePicker = nil }
      promise.reject(FilesFailure("camera access is off; turn it on in Settings → attn"))
      return
    }
    do {
      let host = try await readyPresenter()
      let picker = CameraPicker(mode: options.mode) { [weak self] result in
        Task { @MainActor in
          self?.activePicker = nil
          switch result {
          case .success(let file): promise.resolve(file?.toDictionary())
          case .failure(let error): promise.reject(FilesFailure.wrapping(error))
          }
        }
      }
      activePicker = picker
      if !picker.present(from: host) {
        activePicker = nil
        promise.reject(FilesFailure("attn could not open the camera"))
      }
    } catch {
      if activePicker === reservation { activePicker = nil }
      promise.reject(FilesFailure.wrapping(error))
    }
  }

  @MainActor
  private func startPickFiles(options: PickManyOptions, promise: Promise) async {
    guard options.max >= 0 else {
      promise.reject(FilesFailure("max must not be negative"))
      return
    }
    guard activePicker == nil else {
      promise.reject(FilesFailure("a picker is already open"))
      return
    }
    let reservation = NSObject()
    activePicker = reservation
    do {
      let host = try await readyPresenter()
      let picker = DocumentPicker(max: options.max, mode: options.mode) { [weak self] result in
        Task { @MainActor in
          self?.activePicker = nil
          switch result {
          case .success(let files): promise.resolve(files.map { $0.toDictionary() })
          case .failure(let error): promise.reject(FilesFailure.wrapping(error))
          }
        }
      }
      activePicker = picker
      if !picker.present(from: host) {
        activePicker = nil
        promise.reject(FilesFailure("attn could not open the file picker"))
      }
    } catch {
      if activePicker === reservation { activePicker = nil }
      promise.reject(FilesFailure.wrapping(error))
    }
  }

  @MainActor
  private func present(_ asset: AVURLAsset) throws {
    try AVAudioSession.sharedInstance().setCategory(.playback)
    let player = Player()
    player.player = AVPlayer(playerItem: AVPlayerItem(asset: asset))
    try presenter().present(player, animated: true) { player.player?.play() }
  }

  @MainActor
  private func show(_ url: URL) throws -> Bool {
    guard QLPreviewController.canPreview(url as NSURL) else { return false }
    let preview = Preview(url)
    self.preview = preview
    let controller = QLPreviewController()
    controller.dataSource = preview
    try presenter().present(controller, animated: true)
    return true
  }

  @MainActor
  private func offer(_ url: URL) throws {
    let sheet = UIActivityViewController(activityItems: [url], applicationActivities: nil)
    let presenter = try presenter()
    sheet.popoverPresentationController?.sourceView = presenter.view
    sheet.popoverPresentationController?.sourceRect = CGRect(
      x: presenter.view.bounds.midX, y: presenter.view.bounds.midY, width: 0, height: 0)
    presenter.present(sheet, animated: true)
  }
}

final class Player: AVPlayerViewController {
  @MainActor static var showing = 0

  override func viewWillAppear(_ animated: Bool) {
    super.viewWillAppear(animated)
    if isBeingPresented { Player.showing += 1 }
  }

  override func viewDidDisappear(_ animated: Bool) {
    super.viewDidDisappear(animated)
    guard isBeingDismissed else { return }
    Player.showing -= 1
    turnBackUpright()
  }

  private func turnBackUpright() {
    for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
      scene.keyWindow?.rootViewController?.setNeedsUpdateOfSupportedInterfaceOrientations()
    }
  }
}

public class PlayerOrientation: ExpoAppDelegateSubscriber {
  public func application(
    _ application: UIApplication, supportedInterfaceOrientationsFor window: UIWindow?
  ) -> UIInterfaceOrientationMask {
    if UIDevice.current.userInterfaceIdiom == .pad { return .all }
    return Player.showing > 0 ? .allButUpsideDown : .portrait
  }
}

final class Preview: NSObject, QLPreviewControllerDataSource {
  private let url: URL

  init(_ url: URL) { self.url = url }

  func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }

  func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> QLPreviewItem {
    url as NSURL
  }
}

enum Saved {
  private static let files = FileManager.default

  static func root() throws -> URL {
    try files.url(for: .cachesDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
      .appendingPathComponent("attn-files", isDirectory: true)
  }

  static func url(_ path: String) throws -> URL {
    let parts = path.split(separator: "/", omittingEmptySubsequences: false)
    guard !parts.contains(where: { $0.isEmpty || $0 == "." || $0 == ".." }) else {
      throw FilesFailure("attn saves no file at \(path)")
    }
    return try root().appendingPathComponent(path)
  }

  static func bytes(_ path: String) throws -> Int? {
    try? files.attributesOfItem(atPath: try url(path).path)[.size] as? Int
  }

  static func append(_ path: String, _ bytes: Data) throws {
    let file = try url(path)
    if !files.fileExists(atPath: file.path) {
      try files.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
      try Data().write(to: file)
    }
    let handle = try FileHandle(forWritingTo: file)
    defer { try? handle.close() }
    try handle.seekToEnd()
    try handle.write(contentsOf: bytes)
  }

  static func rename(_ path: String, _ to: String) throws {
    let saved = try url(to)
    try files.createDirectory(at: saved.deletingLastPathComponent(), withIntermediateDirectories: true)
    try files.moveItem(at: try url(path), to: saved)
  }

  static func remove(_ path: String) throws {
    let file = try url(path)
    if files.fileExists(atPath: file.path) { try files.removeItem(at: file) }
  }

  static func read(_ path: String, _ atMost: Int) throws -> Data {
    let handle = try FileHandle(forReadingFrom: try url(path))
    defer { try? handle.close() }
    return try handle.read(upToCount: atMost) ?? Data()
  }

  static func openedAt(_ folder: String, _ at: Double) throws {
    try files.setAttributes(
      [.modificationDate: Date(timeIntervalSince1970: at / 1000)], ofItemAtPath: try url(folder).path)
  }

  static func prune(keeping pairings: Set<String>, openedBefore: Double) throws {
    let cutoff = Date(timeIntervalSince1970: openedBefore / 1000)
    for entry in folders(in: try root()) {
      if entry.lastPathComponent == Uploads.folderName {
        for staged in folders(in: entry) {
          let modified = try staged.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate
          if let modified, modified < cutoff { try files.removeItem(at: staged) }
        }
        continue
      }
      guard pairings.contains(entry.lastPathComponent) else {
        try files.removeItem(at: entry)
        continue
      }
      for held in folders(in: entry) {
        let opened = try held.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate
        if let opened, opened < cutoff { try files.removeItem(at: held) }
      }
    }
  }

  private static func folders(in folder: URL) -> [URL] {
    (try? files.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
  }
}

enum Drafts {
  private static let files = FileManager.default

  private static func root() throws -> URL {
    try files.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
      .appendingPathComponent("attn-drafts", isDirectory: true)
  }

  static func keep(_ path: String, _ draft: String?) throws {
    let file = try root().appendingPathComponent(path)
    guard let draft else {
      if files.fileExists(atPath: file.path) { try files.removeItem(at: file) }
      return
    }
    try files.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(draft.utf8).write(to: file, options: .atomic)
  }

  static func texts() throws -> [String] {
    try entries(of: root()).flatMap(entries).filter { $0.pathExtension == "json" }
      .map { try String(contentsOf: $0, encoding: .utf8) }
  }

  static func prune(keeping pairings: Set<String>) throws {
    for pairing in entries(of: try root()) where !pairings.contains(pairing.lastPathComponent) {
      try files.removeItem(at: pairing)
    }
  }

  private static func entries(of folder: URL) -> [URL] {
    (try? files.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
  }
}

final class FilesFailure: Exception, @unchecked Sendable {
  private let text: String
  init(_ text: String) {
    self.text = text
    super.init()
  }
  override var reason: String { text }

  static func wrapping(_ error: Error) -> Exception {
    if let failure = error as? Exception { return failure }
    return FilesFailure(error.localizedDescription)
  }
}
