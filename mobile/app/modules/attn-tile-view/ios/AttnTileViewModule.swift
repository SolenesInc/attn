import ExpoModulesCore
import QuartzCore
import UIKit

public class AttnTileViewModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnTileView")
    Events("onSave")

    OnCreate { TileHost.onSave = { [weak self] instance, saves in self?.sendEvent("onSave", ["instance": instance, "saves": saves]) } }

    Function("forget") { (instance: String) in
      TileHost.all.removeValue(forKey: instance)?.close()
    }

    Function("feed") { (instance: String, fed: String) in
      DispatchQueue.main.async { TileHost.all[instance]?.feed(fed) }
    }

    AsyncFunction("moduleTiming") { (instance: String) -> String? in
      guard let view = TileHost.all[instance]?.view, let out = attn_tile_view_change_times(view, machineLine()) else { return nil }
      defer { attn_tile_string_free(out) }
      return String(cString: out)
    }
    .runOnQueue(.main)

    AsyncFunction("timing") { (reps: Int) throws -> String in
      let info = ProcessInfo.processInfo
      let machine = "\(machineLine()) at the start"
      DispatchQueue.main.sync { UIApplication.shared.isIdleTimerDisabled = true }
      defer { DispatchQueue.main.async { UIApplication.shared.isIdleTimerDisabled = false } }
      var stopped = false
      guard let out = attn_tile_timing(UInt32(reps), machine, &stopped) else { throw TimingStopped("attn's tile library gave no answer") }
      defer { attn_tile_string_free(out) }
      let text = String(cString: out)
      if stopped { throw TimingStopped(text) }
      return text + "\nThermal state \(thermal(info.thermalState)) at the end.\n"
    }
    .runOnQueue(DispatchQueue(label: "attn.timing", qos: .userInitiated))

    View(AttnTileView.self) {
      Events("onAsk", "onReady")
      Prop("instance") { (view: AttnTileView, instance: String) in view.instance = instance }
      Prop("scriptFile") { (view: AttnTileView, file: String) in view.scriptFile = file }
      Prop("scriptSource") { (view: AttnTileView, source: String) in view.scriptSource = source }
      Prop("given") { (view: AttnTileView, given: String) in view.given = given }
      Prop("moduleName") { (view: AttnTileView, name: String) in view.moduleName = name }
      Prop("moduleEntry") { (view: AttnTileView, entry: String) in view.moduleEntry = entry }
      Prop("moduleFiles") { (view: AttnTileView, files: String) in view.moduleFiles = files }
      Prop("moduleKept") { (view: AttnTileView, kept: String) in view.moduleKept = kept }
    }
  }
}

final class TimingStopped: Exception, @unchecked Sendable {
  private let text: String
  init(_ text: String) {
    self.text = text
    super.init()
  }
  override var reason: String { "The timing run stopped: \(text)" }
}

private func machineLine() -> String {
  var system = utsname()
  uname(&system)
  let model = withUnsafeBytes(of: &system.machine) { bytes in
    String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self)
  }
  let info = ProcessInfo.processInfo
  return "\(model), iOS \(info.operatingSystemVersionString), Low Power Mode \(info.isLowPowerModeEnabled ? "on" : "off"), thermal state \(thermal(info.thermalState))"
}

private func thermal(_ state: ProcessInfo.ThermalState) -> String {
  switch state {
  case .nominal: return "nominal"
  case .fair: return "fair"
  case .serious: return "serious"
  case .critical: return "critical"
  @unknown default: return "unknown"
  }
}

final class Waking {
  weak var host: TileHost?
}

final class TileHost {
  static var all: [String: TileHost] = [:]
  static var onSave: ((String, String) -> Void)?

  let instance: String
  let layer = CAMetalLayer()
  private(set) var view: OpaquePointer?
  private var link: CADisplayLink?
  private var timer: DispatchWorkItem?
  private var wanted = true
  private var size = CGSize.zero
  var onAsk: ((String) -> Void)?
  var shown = false {
    didSet {
      if shown != oldValue {
        attn_tile_view_shown(view, shown)
        giveSaves()
        if shown { want() } else { schedule() }
      }
    }
  }

  init?(instance: String, size: CGSize, scale: CGFloat, dark: Bool) {
    self.instance = instance
    layer.contentsScale = scale
    layer.frame = CGRect(origin: .zero, size: size)
    layer.isOpaque = true
    self.size = size
    let waking = Waking()
    let wakingForRune = Unmanaged.passRetained(waking)
    view = attn_tile_view_new(
      Unmanaged.passUnretained(layer).toOpaque(), Float(size.width), Float(size.height), Float(scale), dark,
      { context in
        guard let context else { return }
        let waking = Unmanaged<Waking>.fromOpaque(context).takeUnretainedValue()
        DispatchQueue.main.async { waking.host?.want() }
      }, wakingForRune.toOpaque())
    if view == nil {
      wakingForRune.release()
      return nil
    }
    waking.host = self
    let link = CADisplayLink(target: self, selector: #selector(tick(_:)))
    link.isPaused = true
    link.add(to: .main, forMode: .common)
    self.link = link
  }

  func close() {
    link?.invalidate()
    link = nil
    timer?.cancel()
    layer.removeFromSuperlayer()
    attn_tile_view_free(view)
    view = nil
  }

  func want() {
    wanted = true
    schedule()
  }

  private func schedule() {
    link?.isPaused = !(shown && wanted)
  }

  func resize(_ size: CGSize, scale: CGFloat) {
    guard size != self.size || layer.contentsScale != scale, size.width > 0, size.height > 0 else { return }
    self.size = size
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    layer.contentsScale = scale
    layer.frame = CGRect(origin: .zero, size: size)
    CATransaction.commit()
    attn_tile_view_resize(view, Float(size.width), Float(size.height), Float(scale))
    want()
  }

  func setScript(file: String, source: String) {
    attn_tile_view_set_script(view, file, source)
    want()
  }

  func setGiven(_ given: String) {
    attn_tile_view_set_given(view, given)
    want()
  }

  func setModule(name: String, entry: String, files: String) {
    attn_tile_view_set_module(view, name, entry, files)
    want()
  }

  func setKept(_ kept: String) {
    attn_tile_view_set_kept(view, kept)
    giveSaves()
    want()
  }

  private func giveSaves() {
    guard let saves = attn_tile_view_take_saves(view) else { return }
    defer { attn_tile_string_free(saves) }
    TileHost.onSave?(instance, String(cString: saves))
  }

  func feed(_ fed: String) {
    attn_tile_view_feed(view, fed)
    want()
  }

  @objc private func tick(_ link: CADisplayLink) {
    guard shown, let view else {
      link.isPaused = true
      return
    }
    let frame = attn_tile_view_frame(view)
    wanted = frame.animating
    timer?.cancel()
    if frame.wake_after >= 0 {
      let item = DispatchWorkItem { [weak self] in self?.want() }
      timer = item
      DispatchQueue.main.asyncAfter(deadline: .now() + frame.wake_after, execute: item)
    }
    if frame.asked {
      if let asks = attn_tile_view_take_asks(view) {
        let json = String(cString: asks)
        attn_tile_string_free(asks)
        onAsk?(json)
      }
      giveSaves()
    }
    schedule()
  }
}

final class TileDrag: UIGestureRecognizer, UIGestureRecognizerDelegate {
  var drags: ((CGPoint) -> Bool)?

  override init(target: Any?, action: Selector?) {
    super.init(target: target, action: action)
    delegate = self
    cancelsTouchesInView = false
    delaysTouchesBegan = false
    delaysTouchesEnded = false
  }

  override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
    guard state == .possible, let touch = touches.first, let view else { return }
    state = drags?(touch.location(in: view)) == true ? .began : .failed
  }

  override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
    if state == .began || state == .changed { state = .changed }
  }

  override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
    state = state == .possible ? .failed : .ended
  }

  override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
    state = state == .possible ? .failed : .cancelled
  }

  func gestureRecognizer(_ g: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
    other.view is UIScrollView
  }
}

public final class AttnTileView: ExpoView {
  let onAsk = EventDispatcher()
  let onReady = EventDispatcher()
  var instance: String? { didSet { if instance != oldValue { attach() } } }
  var moduleName = "" { didSet { if moduleName != oldValue { giveModule() } } }
  var moduleEntry = "" { didSet { if moduleEntry != oldValue { giveModule() } } }
  var moduleFiles = "" { didSet { if moduleFiles != oldValue { giveModule() } } }
  var moduleKept = "" { didSet { if moduleKept != oldValue { giveKept() } } }
  var scriptFile = "" { didSet { if scriptFile != oldValue { giveScript() } } }
  var scriptSource = "" { didSet { if scriptSource != oldValue { giveScript() } } }
  var given = "" { didSet { if given != oldValue { giveGiven() } } }
  private var host: TileHost?
  private var placeWatches: [NSKeyValueObservation] = []
  private var appWatches: [NSObjectProtocol] = []
  private var appActive = UIApplication.shared.applicationState != .background

  public required init(appContext: AppContext? = nil) {
    super.init(appContext: appContext)
    clipsToBounds = true
    isMultipleTouchEnabled = true
    let drag = TileDrag(target: nil, action: nil)
    drag.drags = { [weak self] p in
      guard let view = self?.host?.view else { return false }
      return attn_tile_view_drags(view, Float(p.x), Float(p.y))
    }
    addGestureRecognizer(drag)
    let center = NotificationCenter.default
    appWatches = [
      center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
        self?.appActive = false
        self?.look()
      },
      center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
        self?.appActive = true
        self?.look()
      },
    ]
  }

  deinit {
    appWatches.forEach(NotificationCenter.default.removeObserver)
    if host?.layer.superlayer === layer { host?.shown = false }
  }

  private func attach() {
    guard let instance, bounds.width > 0, bounds.height > 0 else { return }
    if let host, TileHost.all[instance] === host { return }
    host?.shown = false
    host?.onAsk = nil
    host?.layer.removeFromSuperlayer()
    let scale = window?.screen.scale ?? UIScreen.main.scale
    let host = TileHost.all[instance] ?? TileHost(instance: instance, size: bounds.size, scale: scale, dark: traitCollection.userInterfaceStyle == .dark)
    self.host = host
    guard let host else { return }
    TileHost.all[instance] = host
    layer.addSublayer(host.layer)
    host.onAsk = { [weak self] asks in self?.onAsk(["asks": asks]) }
    host.resize(bounds.size, scale: scale)
    giveScript()
    giveGiven()
    giveKept()
    giveModule()
    look()
    onReady([:])
  }

  private func giveModule() {
    guard !moduleName.isEmpty, !moduleEntry.isEmpty, !moduleFiles.isEmpty else { return }
    host?.setModule(name: moduleName, entry: moduleEntry, files: moduleFiles)
  }

  private func giveKept() {
    guard !moduleKept.isEmpty else { return }
    host?.setKept(moduleKept)
  }

  private func giveScript() {
    guard !scriptSource.isEmpty else { return }
    host?.setScript(file: scriptFile, source: scriptSource)
  }

  private func giveGiven() {
    guard !given.isEmpty else { return }
    host?.setGiven(given)
  }

  public override func layoutSubviews() {
    super.layoutSubviews()
    if host == nil { attach() }
    host?.resize(bounds.size, scale: window?.screen.scale ?? UIScreen.main.scale)
    look()
  }

  public override func didMoveToWindow() {
    super.didMoveToWindow()
    placeWatches = []
    var up: UIView? = window == nil ? nil : self
    while let v = up {
      let layer = v.layer
      placeWatches += [
        layer.observe(\.bounds) { [weak self] _, _ in self?.look() },
        layer.observe(\.position) { [weak self] _, _ in self?.look() },
        layer.observe(\.transform) { [weak self] _, _ in self?.look() },
        layer.observe(\.opacity) { [weak self] _, _ in self?.look() },
        layer.observe(\.isHidden) { [weak self] _, _ in self?.look() },
      ]
      up = v.superview
    }
    look()
  }

  public override func traitCollectionDidChange(_ previous: UITraitCollection?) {
    super.traitCollectionDidChange(previous)
    if let view = host?.view {
      attn_tile_view_set_dark(view, traitCollection.userInterfaceStyle == .dark)
      host?.want()
    }
  }

  private func look() {
    guard let host, host.layer.superlayer === layer else { return }
    host.shown = appActive && !visibleRect().isEmpty
  }

  private func visibleRect() -> CGRect {
    guard let window else { return .null }
    var seen = convert(bounds, to: nil).intersection(window.bounds)
    var up: UIView? = self
    while let v = up, !seen.isEmpty {
      if v.isHidden || v.alpha == 0 { return .null }
      if v.clipsToBounds { seen = seen.intersection(v.convert(v.bounds, to: nil)) }
      up = v.superview
    }
    return seen
  }

  private func send(_ touches: Set<UITouch>, _ phase: Int32) {
    guard let view = host?.view else { return }
    for t in touches {
      let p = t.location(in: self)
      attn_tile_view_touch(view, UInt64(UInt(bitPattern: ObjectIdentifier(t).hashValue)), phase, Float(p.x), Float(p.y), t.timestamp)
    }
    host?.want()
  }

  public override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
    becomeFirstResponder()
    send(touches, 0)
  }
  public override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 1) }
  public override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 2) }
  public override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 3) }

  public override var canBecomeFirstResponder: Bool { true }

  private func press(_ presses: Set<UIPress>, down: Bool) -> Bool {
    guard let view = host?.view else { return false }
    var took = false
    for press in presses {
      guard let key = press.key, let name = keyName(key) else { continue }
      attn_tile_view_key(view, name, down, key.modifierFlags.contains(.shift))
      took = true
    }
    if took { host?.want() }
    return took
  }

  public override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !press(presses, down: true) { super.pressesBegan(presses, with: event) }
  }

  public override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !press(presses, down: false) { super.pressesEnded(presses, with: event) }
  }

  public override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !press(presses, down: false) { super.pressesCancelled(presses, with: event) }
  }
}

private func keyName(_ key: UIKey) -> String? {
  switch key.keyCode {
  case .keyboardUpArrow: return "Up"
  case .keyboardDownArrow: return "Down"
  case .keyboardLeftArrow: return "Left"
  case .keyboardRightArrow: return "Right"
  case .keyboardReturnOrEnter, .keypadEnter: return "Enter"
  case .keyboardEscape: return "Escape"
  case .keyboardHome: return "Home"
  case .keyboardEnd: return "End"
  case .keyboardPageUp: return "PageUp"
  case .keyboardPageDown: return "PageDown"
  case .keyboardDeleteOrBackspace: return "Backspace"
  case .keyboardDeleteForward: return "Delete"
  case .keyboardTab: return "Tab"
  case .keyboardSpacebar: return "Space"
  default:
    let text = key.charactersIgnoringModifiers
    return text.count == 1 ? text : nil
  }
}
