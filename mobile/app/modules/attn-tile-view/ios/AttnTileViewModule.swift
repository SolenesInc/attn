import ExpoModulesCore
import QuartzCore
import UIKit

public class AttnTileViewModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnTileView")

    Function("forget") { (instance: String) in
      DispatchQueue.main.async { TileHost.all.removeValue(forKey: instance)?.close() }
    }

    Function("feed") { (instance: String, fed: String) in
      DispatchQueue.main.async { TileHost.all[instance]?.feed(fed) }
    }

    Function("answer") { (instance: String, answer: String) in
      DispatchQueue.main.async { TileHost.all[instance]?.answer(answer) }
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
      Events("onAsk", "onReady", "onHeight", "onKeyboard")
      Prop("fits") { (view: AttnTileView, fits: Bool) in view.fits = fits }
      Prop("changes") { (view: AttnTileView, changes: Bool) in view.changes = changes }
      Prop("instance") { (view: AttnTileView, instance: String) in view.instance = instance }
      Prop("moduleName") { (view: AttnTileView, name: String) in view.moduleName = name }
      Prop("moduleEntry") { (view: AttnTileView, entry: String) in view.moduleEntry = entry }
      Prop("moduleFiles") { (view: AttnTileView, files: String) in view.moduleFiles = files }
      Prop("moduleSubject") { (view: AttnTileView, subject: String) in view.moduleSubject = subject }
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

/// Creates the Rune views of cards one at a time, the lowest on the screen first. A card is one line
/// high until it draws, so each waits until the one before it has its height, which may push it out of view.
final class CardTurns {
  static let shared = CardTurns()
  private let waiting = NSHashTable<AttnTileView>.weakObjects()
  private weak var taking: AttnTileView?
  private var posted = false

  func wait(_ view: AttnTileView) {
    guard view !== taking, !waiting.contains(view) else { return }
    waiting.add(view)
    next()
  }

  func done(_ view: AttnTileView) {
    waiting.remove(view)
    guard view === taking else { return }
    taking = nil
    next()
  }

  private func next() {
    guard !posted, taking == nil, waiting.anyObject != nil else { return }
    posted = true
    DispatchQueue.main.async { [self] in
      posted = false
      take()
    }
  }

  private func take() {
    guard taking == nil, let view = waiting.allObjects.max(by: { $0.top < $1.top }) else { return }
    waiting.remove(view)
    taking = view
    if !view.attach() { done(view) }
  }
}

/// How long a line takes to follow the hand, from the newest sample of the touch to the screen
/// refresh that first shows it, and how long drawing it took.
struct InkTimes {
  private var newest: TimeInterval?
  private var isDrawing = false
  private var delays: [Double] = []
  private var costs: [Double] = []
  private var refreshes: [Double] = []
  private var samples = 0
  private var lasted = 0.0
  private var began = 0.0
  private var strokes = 0
  private var pens = 0
  private var measures = false

  mutating func heard(_ touch: UITouch, phase: Int32, count: Int) {
    if phase == 0 {
      began = touch.timestamp
      isDrawing = true
    }
    if phase == 1 || phase == 2 { samples += count }
    newest = touch.timestamp
    guard phase > 1 else { return }
    isDrawing = false
    lasted += touch.timestamp - began
    strokes += 1
    if touch.type == .pencil { pens += 1 }
  }

  mutating func shows(at refresh: TimeInterval, every: TimeInterval) {
    measures = newest != nil
    guard let newest else { return }
    delays.append((refresh - newest) * 1000)
    refreshes.append(every * 1000)
    self.newest = nil
  }

  mutating func drew(in cost: TimeInterval) {
    if measures { costs.append(cost * 1000) }
    measures = false
  }

  var isWorthTelling: Bool { !isDrawing && strokes > 0 && strokes % 10 == 0 && !delays.isEmpty }

  func told() -> [String: Any] {
    func at(_ share: Double, _ all: [Double]) -> Double {
      let sorted = all.sorted()
      guard !sorted.isEmpty else { return 0 }
      return (sorted[Int(Double(sorted.count - 1) * share)] * 100).rounded() / 100
    }
    let late = zip(costs, refreshes).filter { $0 > $1 }.count
    return [
      "strokes": strokes, "pen_strokes": pens, "frames": delays.count, "late_frames": late,
      "delay_median_ms": at(0.5, delays), "delay_p95_ms": at(0.95, delays),
      "draw_median_ms": at(0.5, costs), "draw_p95_ms": at(0.95, costs), "draw_worst_ms": at(1, costs),
      "refresh_ms": at(0.5, refreshes), "samples_a_second": lasted > 0 ? (Double(samples) / lasted).rounded() : 0,
      "machine": machineLine(),
    ]
  }
}

final class TileHost {
  static var all: [String: TileHost] = [:]

  let layer = CAMetalLayer()
  private(set) var view: OpaquePointer?
  private var link: CADisplayLink?
  private var timer: DispatchWorkItem?
  private var wanted = true
  private var size = CGSize.zero
  var onAsk: ((String) -> Void)?
  var onEditor: ((String?) -> Void)?
  var onHeight: ((CGFloat) -> Void)?
  var onFrame: (() -> Void)?
  var ink = InkTimes()
  private(set) var height: CGFloat = 0
  /// Whether the script has what it reads, so a card with no height now draws nothing.
  private(set) var heard = false
  var shown = false {
    didSet {
      if shown != oldValue {
        attn_tile_view_shown(view, shown)
        if shown { want() } else { schedule() }
      }
    }
  }

  init?(size: CGSize, scale: CGFloat, dark: Bool) {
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
    link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
    link.add(to: .main, forMode: .common)
    self.link = link
  }

  func close() {
    shown = false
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

  func setModule(name: String, entry: String, files: String, subject: String) {
    attn_tile_view_set_module(view, name, entry, files, subject)
    want()
  }

  func setFits(_ fits: Bool, changes: Bool) {
    attn_tile_view_set_fits(view, fits, !fits && !changes)
    want()
  }

  private func editor() -> String? {
    guard let editor = attn_tile_view_editor(view) else { return nil }
    defer { attn_tile_string_free(editor) }
    return String(cString: editor)
  }

  func feed(_ fed: String) {
    heard = true
    attn_tile_view_feed(view, fed)
    want()
  }

  func tellInk(to module: String) {
    guard ink.isWorthTelling,
      let told = try? JSONSerialization.data(withJSONObject: [
        "module": module, "changes": [["path": [module, "phone", "ink"], "value": ink.told()]],
      ] as [String: Any])
    else { return }
    attn_tile_view_feed(view, String(decoding: told, as: UTF8.self))
  }

  func answer(_ answer: String) {
    attn_tile_view_answer(view, answer)
    want()
  }

  @objc private func tick(_ link: CADisplayLink) {
    guard shown else {
      link.isPaused = true
      return
    }
    ink.shows(at: link.targetTimestamp, every: link.targetTimestamp - link.timestamp)
    let start = CACurrentMediaTime()
    now()
    ink.drew(in: CACurrentMediaTime() - start)
  }

  /// Draws at once, so what a script does with a key shows before the next key arrives.
  func now() {
    guard shown, let view else { return }
    let frame = attn_tile_view_frame(view)
    wanted = frame.animating
    timer?.cancel()
    if frame.wake_after >= 0 {
      let item = DispatchWorkItem { [weak self] in self?.want() }
      timer = item
      DispatchQueue.main.asyncAfter(deadline: .now() + frame.wake_after, execute: item)
    }
    if frame.asked, let asks = attn_tile_view_take_asks(view) {
      let json = String(cString: asks)
      attn_tile_string_free(asks)
      onAsk?(json)
    }
    if frame.edited { onEditor?(editor()) }
    if CGFloat(frame.height) != height {
      height = CGFloat(frame.height)
      onHeight?(height)
    }
    onFrame?()
    schedule()
  }
}

final class TileField: UITextView, UITextViewDelegate {
  var typed: ((String, NSRange) -> Void)?
  var entered: (() -> Void)?
  var left: (() -> Void)?
  private var showing = false

  init() {
    super.init(frame: .zero, textContainer: nil)
    delegate = self
    backgroundColor = .clear
    textColor = .clear
    tintColor = .clear
    isUserInteractionEnabled = false
  }

  required init?(coder: NSCoder) { nil }

  func show(_ editor: String) {
    guard let editor = try? JSONSerialization.jsonObject(with: Data(editor.utf8)) as? [String: Any],
      let shown = editor["text"] as? String, let start = editor["start"] as? Int, let end = editor["end"] as? Int
    else { return }
    showing = true
    if text != shown { text = shown }
    selectedRange = NSRange(location: start, length: end - start)
    showing = false
    if !isFirstResponder { becomeFirstResponder() }
  }

  func leave() {
    showing = true
    text = ""
    resignFirstResponder()
    showing = false
  }

  private func tell() {
    if !showing && isFirstResponder { typed?(text, selectedRange) }
  }

  func textView(_ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText written: String) -> Bool {
    if written == "\n" {
      entered?()
      return false
    }
    return true
  }

  func textViewDidChange(_ textView: UITextView) { tell() }
  func textViewDidChangeSelection(_ textView: UITextView) { tell() }
  func textViewDidEndEditing(_ textView: UITextView) { if !showing { left?() } }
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

private let aboveField: CGFloat = 24
/// Clears the round buttons that `Floats` in `src/chat/ChatScreen.ts` draws 10 to 54 above the chat's lower edge, and the field's own frame.
private let belowField: CGFloat = 72

public final class AttnTileView: ExpoView {
  let onAsk = EventDispatcher()
  let onReady = EventDispatcher()
  let onHeight = EventDispatcher()
  let onKeyboard = EventDispatcher()
  var fits = false { didSet { host?.setFits(fits, changes: changes) } }
  var changes = false { didSet { host?.setFits(fits, changes: changes) } }
  private let field = TileField()
  private var editing = false
  private var tapped = false
  private var room: CGFloat = 0
  var instance: String? { didSet { if instance != oldValue { letGo() } } }
  var moduleName = "" { didSet { if moduleName != oldValue { giveModule() } } }
  var moduleEntry = "" { didSet { if moduleEntry != oldValue { giveModule() } } }
  var moduleFiles = "" { didSet { if moduleFiles != oldValue { giveModule() } } }
  var moduleSubject = "" { didSet { if moduleSubject != oldValue { giveModule() } } }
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
      center.addObserver(forName: UIResponder.keyboardDidShowNotification, object: nil, queue: .main) { [weak self] _ in
        self?.showField()
      },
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

  var top: CGFloat { convert(bounds, to: nil).minY }

  private func letGo() {
    host?.shown = false
    host?.onAsk = nil
    host?.layer.removeFromSuperlayer()
    host = nil
    look()
  }

  /// Takes the card's Rune view, which it creates when there is none yet.
  @discardableResult
  func attach() -> Bool {
    guard let instance, host == nil, bounds.width > 0, bounds.height > 0 else { return false }
    let scale = window?.screen.scale ?? UIScreen.main.scale
    let host = TileHost.all[instance] ?? TileHost(size: bounds.size, scale: scale, dark: traitCollection.userInterfaceStyle == .dark)
    self.host = host
    guard let host else { return false }
    TileHost.all[instance] = host
    layer.addSublayer(host.layer)
    host.onAsk = { [weak self] asks in self?.onAsk(["asks": asks]) }
    host.onHeight = { [weak self] height in self?.onHeight(["height": height]) }
    host.onEditor = { [weak self] editor in self?.edit(editor) }
    host.onFrame = { [weak self] in
      self?.placeField()
      self?.takeKeys()
      self?.drewNothing()
    }
    host.setFits(fits, changes: changes)
    host.resize(bounds.size, scale: scale)
    giveModule()
    look()
    onReady([:])
    return true
  }

  private func drewNothing() {
    if let host, host.heard, host.height == 0 { CardTurns.shared.done(self) }
  }

  private func edit(_ editor: String?) {
    if field.superview == nil {
      insertSubview(field, at: 0)
      field.typed = { [weak self] text, range in
        guard let host = self?.host else { return }
        attn_tile_view_typed(host.view, text, UInt32(range.location), UInt32(range.location + range.length))
        host.want()
      }
      field.entered = { [weak self] in
        guard let host = self?.host else { return }
        attn_tile_view_key(host.view, "Enter", true, false)
        attn_tile_view_key(host.view, "Enter", false, false)
        host.now()
      }
      field.left = { [weak self] in
        guard let host = self?.host else { return }
        attn_tile_view_leave_field(host.view)
        host.want()
      }
    }
    if editor != nil && !editing { onKeyboard([:]) }
    editing = editor != nil
    if let editor { field.show(editor) } else { field.leave() }
  }

  private func placeField() {
    guard editing, let view = host?.view else { return }
    var caret: (Float, Float, Float, Float) = (0, 0, 0, 0)
    let found = withUnsafeMutablePointer(to: &caret) { attn_tile_view_caret(view, $0) }
    let at = CGRect(x: CGFloat(caret.0), y: CGFloat(caret.1), width: 1, height: CGFloat(caret.3))
    if found && field.frame != at {
      field.frame = at
      showField()
    }
  }

  private func takeKeys() {
    if tapped && !editing { becomeFirstResponder() }
    tapped = false
  }

  private var scroll: UIScrollView? {
    var up = superview
    while let view = up {
      if let scroll = view as? UIScrollView { return scroll }
      up = view.superview
    }
    return nil
  }

  private func showField() {
    guard editing, let scroll else { return }
    let room = UIEdgeInsets(top: -aboveField, left: 0, bottom: -belowField, right: 0)
    scroll.scrollRectToVisible(convert(field.frame.inset(by: room), to: scroll), animated: true)
  }

  private func followRoom() {
    guard let now = scroll?.bounds.height, now != room else { return }
    room = now
    showField()
  }

  private func giveModule() {
    guard !moduleName.isEmpty, !moduleEntry.isEmpty, !moduleFiles.isEmpty else { return }
    host?.setModule(name: moduleName, entry: moduleEntry, files: moduleFiles, subject: moduleSubject)
  }

  public override func layoutSubviews() {
    super.layoutSubviews()
    host?.resize(bounds.size, scale: window?.screen.scale ?? UIScreen.main.scale)
    if let host, host.height > 0, abs(bounds.height - host.height) < 1 { CardTurns.shared.done(self) }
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
    followRoom()
    let visible = appActive && !visibleRect().isEmpty
    if !visible { CardTurns.shared.done(self) }
    guard let host else {
      guard visible, let instance else { return }
      if TileHost.all[instance] == nil { CardTurns.shared.wait(self) } else { attach() }
      return
    }
    if host.layer.superlayer === layer { host.shown = visible }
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

  private func send(_ touches: Set<UITouch>, _ phase: Int32, _ event: UIEvent?) {
    guard let host, let view = host.view else { return }
    for t in touches {
      let id = UInt64(UInt(bitPattern: ObjectIdentifier(t).hashValue)) & ~(1 << 63)
      let among = phase == 1 || phase == 2 ? event?.coalescedTouches(for: t) ?? [] : []
      let steps = among.isEmpty ? [t] : among
      for (i, step) in steps.enumerated() {
        let p = step.preciseLocation(in: self)
        attn_tile_view_touch(
          view, id, i == steps.count - 1 ? phase : 1, Float(p.x), Float(p.y), step.timestamp, t.type == .pencil, Float(step.majorRadius * 2))
      }
      if changes { host.ink.heard(t, phase: phase, count: steps.count) }
    }
    if changes && phase > 1 { host.tellInk(to: moduleName) }
    host.want()
  }

  public override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
    send(touches, 0, event)
  }
  public override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 1, event) }
  public override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
    tapped = true
    send(touches, 2, event)
  }
  public override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 3, event) }

  public override var canBecomeFirstResponder: Bool { true }

  private func press(_ presses: Set<UIPress>, down: Bool) -> Bool {
    guard !editing, let view = host?.view else { return false }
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
