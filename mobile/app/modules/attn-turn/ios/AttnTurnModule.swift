import ExpoModulesCore
import UIKit

public class AttnTurnModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnTurn")

    View(AttnTurnView.self) {
      Prop("spins") { (view: AttnTurnView, spins: Bool) in view.spins = spins }
      Prop("angle") { (view: AttnTurnView, angle: Double) in view.turn(to: angle) }
    }
  }
}

final class AttnTurnView: ExpoView {
  var spins = false {
    didSet { follow() }
  }

  private var angle: Double?
  private weak var scroll: UIScrollView?
  private var scrolled: NSKeyValueObservation?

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
    scroll = window == nil ? nil : enclosingScroll()
    if spins { scrolled = scroll?.observe(\.contentOffset) { [weak self] _, _ in self?.follow() } }
    follow()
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
    let turns = spins && !UIAccessibility.isReduceMotionEnabled && inView
    guard turns != (layer.animation(forKey: "spin") != nil) else { return }
    guard turns else { return layer.removeAnimation(forKey: "spin") }
    let spin = CABasicAnimation(keyPath: "transform.rotation.z")
    spin.fromValue = 0
    spin.toValue = 2 * Double.pi
    spin.duration = 1
    spin.repeatCount = .infinity
    spin.isRemovedOnCompletion = false
    layer.add(spin, forKey: "spin")
  }
}

private func radians(_ degrees: Double) -> Double { degrees * .pi / 180 }
