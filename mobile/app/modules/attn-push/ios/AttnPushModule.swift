import CryptoKit
import ExpoModulesCore
import Foundation
import Security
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

    AsyncFunction("reconcile") { (homeId: String, profileId: String, activeIds: [String]) async in
      let center = UNUserNotificationCenter.current()
      let active = Set(activeIds)
      let delivered = await center.deliveredNotifications()
      let stale = delivered.compactMap { notification -> String? in
        let info = notification.request.content.userInfo
        guard info["home_id"] as? String == homeId,
          info["profile_id"] as? String == profileId,
          let id = info["id"] as? String,
          !active.contains(id)
        else { return nil }
        return notification.request.identifier
      }
      if !stale.isEmpty {
        center.removeDeliveredNotifications(withIdentifiers: stale)
      }
    }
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

  public func application(
    _ application: UIApplication,
    didReceiveRemoteNotification userInfo: [AnyHashable: Any],
    fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void
  ) {
    guard let clear = PushKeychain.openClear(userInfo) else {
      completionHandler(.noData)
      return
    }
    let ids = clear.ids.filter { !$0.isEmpty }
    guard !clear.home_id.isEmpty, !ids.isEmpty else {
      completionHandler(.noData)
      return
    }
    let keys = ids.map { clear.home_id + "/" + $0 }
    PushKeychain.recordTombstones(keys: keys, clearedAtMs: clear.time)
    let wanted = Set(ids)
    let center = UNUserNotificationCenter.current()
    center.getDeliveredNotifications { notifications in
      let stale = notifications.compactMap { notification -> String? in
        let info = notification.request.content.userInfo
        guard info["home_id"] as? String == clear.home_id,
          let id = info["id"] as? String,
          wanted.contains(id)
        else { return nil }
        if let deliveredTime = (info["time"] as? NSNumber)?.int64Value, deliveredTime > clear.time {
          return nil
        }
        return notification.request.identifier
      }
      if stale.isEmpty {
        completionHandler(.noData)
      } else {
        center.removeDeliveredNotifications(withIdentifiers: stale)
        completionHandler(.newData)
      }
    }
  }

  public func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
    let info = notification.request.content.userInfo
    if let homeId = info["home_id"] as? String,
      let id = info["id"] as? String, !id.isEmpty,
      let time = (info["time"] as? NSNumber)?.int64Value,
      let clearedAt = PushKeychain.tombstone(for: homeId + "/" + id),
      clearedAt >= time
    {
      return []
    }
    return [.banner, .list, .sound]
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

private struct StoredPushKey: Decodable {
  let key: String
}

private struct PushClear: Decodable {
  let type: String
  let home_id: String
  let ids: [String]
  let time: Int64
}

private enum PushKeychain {
  private static let keyIDBytes = 8
  private static let service = "codes.attn.mobile"
  private static let pushKeysAccount = "push-keys"
  private static let tombstonesAccount = "push-tombstones"
  private static let tombstoneTTLMs: Int64 = 3_600_000
  private static let maxTombstones = 512
  private static let lock = NSLock()

  private static func query(account: String) -> [CFString: Any]? {
    guard let group = Bundle.main.object(forInfoDictionaryKey: "AttnKeychainGroup") as? String else { return nil }
    return [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
      kSecAttrAccount: account,
      kSecAttrAccessGroup: group,
    ]
  }

  private static func read(account: String) -> Data? {
    guard var q = query(account: account) else { return nil }
    q[kSecReturnData] = true
    q[kSecMatchLimit] = kSecMatchLimitOne
    var found: CFTypeRef?
    guard SecItemCopyMatching(q as CFDictionary, &found) == errSecSuccess, let data = found as? Data else {
      return nil
    }
    return data
  }

  private static func write(account: String, data: Data) {
    guard let q = query(account: account) else { return }
    let update: [CFString: Any] = [
      kSecValueData: data,
      kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
    ]
    let status = SecItemUpdate(q as CFDictionary, update as CFDictionary)
    if status == errSecItemNotFound {
      var add = q
      add[kSecValueData] = data
      add[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
      _ = SecItemAdd(add as CFDictionary, nil)
    }
  }

  private static func nowMs() -> Int64 {
    Int64(Date().timeIntervalSince1970 * 1000)
  }

  private static func bounded(_ entries: [String: Int64]) -> [String: Int64] {
    guard entries.count > maxTombstones else { return entries }
    return Dictionary(uniqueKeysWithValues: entries.sorted { $0.value > $1.value }.prefix(maxTombstones).map { ($0.key, $0.value) })
  }

  static func openClear(_ userInfo: [AnyHashable: Any]) -> PushClear? {
    guard let encoded = userInfo["attn"] as? String,
      let sealed = decodeBase64URL(encoded), sealed.count > keyIDBytes,
      let keysData = read(account: pushKeysAccount),
      let pushKeys = try? JSONDecoder().decode([String: StoredPushKey].self, from: keysData),
      let stored = pushKeys[encodeBase64URL(sealed.prefix(keyIDBytes))],
      let key = decodeBase64URL(stored.key),
      let box = try? ChaChaPoly.SealedBox(combined: sealed.dropFirst(keyIDBytes)),
      let plaintext = try? ChaChaPoly.open(box, using: SymmetricKey(data: key)),
      let clear = try? JSONDecoder().decode(PushClear.self, from: plaintext),
      clear.type == "clear"
    else { return nil }
    return clear
  }

  static func tombstone(for key: String) -> Int64? {
    lock.withLock {
      let now = nowMs()
      guard let data = read(account: tombstonesAccount),
        let raw = try? JSONDecoder().decode([String: Int64].self, from: data),
        let clearedAt = raw[key],
        now - clearedAt <= tombstoneTTLMs
      else { return nil }
      return clearedAt
    }
  }

  static func recordTombstones(keys: [String], clearedAtMs: Int64) {
    lock.withLock {
      let now = nowMs()
      var live: [String: Int64] = [:]
      if let data = read(account: tombstonesAccount),
        let raw = try? JSONDecoder().decode([String: Int64].self, from: data)
      {
        live = raw.filter { now - $0.value <= tombstoneTTLMs }
      }
      for key in keys {
        let merged = max(live[key] ?? Int64.min, clearedAtMs)
        if now - merged <= tombstoneTTLMs {
          live[key] = merged
        }
      }
      if let encoded = try? JSONEncoder().encode(bounded(live)) {
        write(account: tombstonesAccount, data: encoded)
      }
    }
  }

  private static func decodeBase64URL(_ text: String) -> Data? {
    var base64 = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    base64 += String(repeating: "=", count: (4 - base64.count % 4) % 4)
    return Data(base64Encoded: base64)
  }

  private static func encodeBase64URL(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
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
