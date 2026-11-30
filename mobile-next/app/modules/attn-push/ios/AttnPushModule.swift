import ExpoModulesCore
import Foundation
import UIKit
import UserNotifications

public class AttnPushModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnPush")

    Events("onToken", "onTap")

    OnStartObserving("onTap") { Pushes.shared.listenForTaps { [weak self] tap in self?.sendEvent("onTap", tap) } }
    OnStopObserving("onTap") { Pushes.shared.listenForTaps(nil) }

    AsyncFunction("target") { () -> [String: String] in
      ["platform": "apns", "environment": apnsEnvironment()]
    }

    AsyncFunction("requestPermission") { () async throws -> [String: Bool] in
      ["granted": try await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])]
    }

    AsyncFunction("token") { (promise: Promise) in
      Pushes.shared.awaitToken(promise)
      DispatchQueue.main.async { UIApplication.shared.registerForRemoteNotifications() }
    }

    Function("launchTap") { Pushes.shared.takeLaunchTap() }
  }
}

public class AttnPushAppDelegate: ExpoAppDelegateSubscriber, UNUserNotificationCenterDelegate {
  public func application(_ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
    UNUserNotificationCenter.current().delegate = self
    return true
  }

  public func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
    Pushes.shared.registered(deviceToken.map { String(format: "%02x", $0) }.joined())
  }

  public func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
    Pushes.shared.failed(error)
  }

  public func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
    [.banner, .list, .sound]
  }

  public func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
    let info = response.notification.request.content.userInfo
    let tap = ["home_id", "profile_id", "session_id", "ask_id"].reduce(into: [String: String]()) { tap, field in
      tap[field] = info[field] as? String ?? ""
    }
    guard tap["home_id"] != "" else { return }
    Pushes.shared.tapped(tap)
  }
}

final class Pushes: @unchecked Sendable {
  static let shared = Pushes()

  private let lock = NSLock()
  private var tokenWaiters: [Promise] = []
  private var launchTap: [String: String]?
  private var tapListener: (([String: String]) -> Void)?

  func listenForTaps(_ listener: (([String: String]) -> Void)?) {
    let missed = lock.withLock { () -> [String: String]? in
      tapListener = listener
      guard listener != nil else { return nil }
      defer { launchTap = nil }
      return launchTap
    }
    if let missed { listener?(missed) }
  }

  func awaitToken(_ promise: Promise) {
    lock.withLock { tokenWaiters.append(promise) }
  }

  func registered(_ token: String) {
    let waiters = lock.withLock { defer { tokenWaiters = [] }; return tokenWaiters }
    waiters.forEach { $0.resolve(token) }
  }

  func failed(_ error: Error) {
    let waiters = lock.withLock { defer { tokenWaiters = [] }; return tokenWaiters }
    waiters.forEach { $0.reject(PushFailure("iOS gave attn no push token: \(error.localizedDescription)")) }
  }

  func tapped(_ tap: [String: String]) {
    let listener = lock.withLock { () -> (([String: String]) -> Void)? in
      if tapListener == nil { launchTap = tap }
      return tapListener
    }
    listener?(tap)
  }

  func takeLaunchTap() -> [String: String]? {
    lock.withLock { defer { launchTap = nil }; return launchTap }
  }
}

private func apnsEnvironment() -> String {
  #if targetEnvironment(simulator)
    return "sandbox"
  #else
    guard let url = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision"),
      let data = try? Data(contentsOf: url),
      let text = String(data: data, encoding: .isoLatin1),
      let start = text.range(of: "<?xml"),
      let end = text.range(of: "</plist>"),
      let profile = try? PropertyListSerialization.propertyList(from: Data(text[start.lowerBound..<end.upperBound].utf8), format: nil) as? [String: Any],
      let entitlements = profile["Entitlements"] as? [String: Any],
      entitlements["aps-environment"] as? String == "development"
    else { return "production" }
    return "sandbox"
  #endif
}

final class PushFailure: Exception, @unchecked Sendable {
  private let text: String
  init(_ text: String) {
    self.text = text
    super.init()
  }
  override var reason: String { text }
}
