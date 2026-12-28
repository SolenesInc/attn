import ExpoModulesCore
import UIKit

public class AttnWindowAppDelegate: ExpoAppDelegateSubscriber {
  public func application(_ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
    guard #available(iOS 26.0, *), UIDevice.current.userInterfaceIdiom == .pad else { return true }
    NotificationCenter.default.addObserver(self, selector: #selector(clearWindowButtons), name: UIWindow.didBecomeKeyNotification, object: nil)
    return true
  }

  @available(iOS 26.0, *)
  @objc private func clearWindowButtons(_ notification: Notification) {
    guard let window = notification.object as? UIWindow,
      let scene = window.windowScene?.delegate as? UIWindowSceneDelegate, scene.window == window,
      !window.subviews.contains(where: { $0 is WindowButtonsSpace })
    else { return }
    window.insertSubview(WindowButtonsSpace(), at: 0)
  }
}

@available(iOS 26.0, *)
private final class WindowButtonsSpace: UIView {
  override func didMoveToWindow() {
    super.didMoveToWindow()
    guard let window else { return }
    isUserInteractionEnabled = false
    translatesAutoresizingMaskIntoConstraints = false
    NSLayoutConstraint.activate([
      topAnchor.constraint(equalTo: window.safeAreaLayoutGuide.topAnchor),
      bottomAnchor.constraint(equalTo: window.layoutGuide(for: .safeArea(cornerAdaptation: .vertical)).topAnchor),
      leadingAnchor.constraint(equalTo: window.leadingAnchor),
      trailingAnchor.constraint(equalTo: window.trailingAnchor),
    ])
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    window?.rootViewController?.additionalSafeAreaInsets.top = bounds.height
  }
}
