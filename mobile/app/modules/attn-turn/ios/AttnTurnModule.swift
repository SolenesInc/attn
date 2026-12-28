import ExpoModulesCore
import UIKit

public class AttnTurnModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnTurn")

    View(AttnTurnView.self) {
      Prop("spins") { (view: AttnTurnView, spins: Bool) in view.spins = spins }
      Prop("hops") { (view: AttnTurnView, hops: Double) in view.hops = hops }
      Prop("breathes") { (view: AttnTurnView, breathes: Double) in view.breathes = breathes }
      Prop("angle") { (view: AttnTurnView, angle: Double) in view.turn(to: angle) }
    }
  }
}

final class AttnTurnView: ExpoView {
  var spins = false {
    didSet { follow() }
  }

  /// How far each child hops, one after the other.
  var hops = 0.0 {
    didSet { follow() }
  }

  /// The strongest opacity that the view breathes to.
  var breathes = 0.0 {
    didSet {
      if breathes != oldValue { layer.removeAnimation(forKey: "breathe") }
      follow()
    }
  }

  private var angle: Double?
  private weak var scroll: UIScrollView?
  private var scrolled: NSKeyValueObservation?
  private var reduced: NSObjectProtocol?

  func turn(to next: Double) {
    let last = angle
    angle = next
    guard last != next else { return }
    let shown = layer.presentation()?.value(forKeyPath: "transform.rotation.z")
    layer.transform = CATransform3DMakeRotation(radians(next), 0, 0, 1)
    guard let last, window != nil, !UIAccessibility.isReduceMotionEnabled else { return }
    let turn = CABasicAnimation(keyPath: "transform.rotation.z")
    turn.fromValue = shown ?? radians(last)
    turn.toValue = radians(next)
    turn.duration = 0.15
    turn.timingFunction = CAMediaTimingFunction(name: .default)
    layer.add(turn, forKey: "turn")
  }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    scrolled = nil
    reduced = nil
    scroll = window == nil ? nil : enclosingScroll()
    if window != nil, spins || hops > 0 || breathes > 0 {
      scrolled = scroll?.observe(\.contentOffset) { [weak self] _, _ in self?.follow() }
      reduced = NotificationCenter.default.addObserver(
        forName: UIAccessibility.reduceMotionStatusDidChangeNotification, object: nil, queue: .main
      ) { [weak self] _ in self?.follow() }
    }
    follow()
  }

  override func didAddSubview(_ subview: UIView) {
    super.didAddSubview(subview)
    follow()
  }

  override func willRemoveSubview(_ subview: UIView) {
    subview.layer.removeAnimation(forKey: "hop")
    super.willRemoveSubview(subview)
  }

  private func enclosingScroll() -> UIScrollView? {
    var view = superview
    while let next = view {
      if let scroll = next as? UIScrollView { return scroll }
      view = next.superview
    }
    return nil
  }

  private var inView: Bool {
    guard window != nil else { return false }
    guard let scroll else { return true }
    return convert(bounds, to: scroll).intersects(scroll.bounds)
  }

  private func follow() {
    let moves = !UIAccessibility.isReduceMotionEnabled && inView
    run("spin", on: layer, while: moves && spins) { spin() }
    run("breathe", on: layer, while: moves && breathes > 0) { breathe(to: breathes) }
    for (index, child) in subviews.enumerated() {
      run("hop", on: child.layer, while: moves && hops > 0) { hop(by: hops, index: index) }
    }
  }

  private func run(
    _ key: String, on layer: CALayer, while runs: Bool, _ animation: () -> CAAnimation
  ) {
    guard runs != (layer.animation(forKey: key) != nil) else { return }
    guard runs else { return layer.removeAnimation(forKey: key) }
    let added = animation()
    added.repeatCount = .infinity
    added.isRemovedOnCompletion = false
    layer.add(added, forKey: key)
  }
}

private func spin() -> CAAnimation {
  let spin = CABasicAnimation(keyPath: "transform.rotation.z")
  spin.fromValue = 0
  spin.toValue = 2 * Double.pi
  spin.duration = 1
  return spin
}

private let breath = 2.8

private func breathe(to strongest: Double) -> CAAnimation {
  let breathe = CAKeyframeAnimation(keyPath: "opacity")
  breathe.values = [0.1, strongest, 0.1]
  breathe.timingFunctions = [
    CAMediaTimingFunction(name: .easeInEaseOut), CAMediaTimingFunction(name: .easeInEaseOut),
  ]
  breathe.duration = breath
  breathe.timeOffset = CACurrentMediaTime().truncatingRemainder(dividingBy: breath)
  return breathe
}

private let hopLasts = 1.15
private let hopAfter = 0.14

private func hop(by height: Double, index: Int) -> CAAnimation {
  let low = 0.35 * height
  let rise = CAKeyframeAnimation(keyPath: "transform.translation.y")
  rise.values = [low, -height, low, low]
  let shine = CAKeyframeAnimation(keyPath: "opacity")
  shine.values = [0.42, 1, 0.42, 0.42]
  let curve = CAMediaTimingFunction(controlPoints: 0.4, 0, 0.35, 1)
  for part in [rise, shine] {
    part.keyTimes = [0, 0.26, 0.56, 1]
    part.timingFunctions = [curve, curve, curve]
    part.duration = hopLasts
  }
  let hop = CAAnimationGroup()
  hop.animations = [rise, shine]
  hop.duration = hopLasts
  hop.timeOffset = (CACurrentMediaTime() + hopLasts - hopAfter * Double(index))
    .truncatingRemainder(dividingBy: hopLasts)
  return hop
}

private func radians(_ degrees: Double) -> Double { degrees * .pi / 180 }
