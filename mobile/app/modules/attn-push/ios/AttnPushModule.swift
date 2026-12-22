import CryptoKit
import ExpoModulesCore
import Foundation
import Security
import UIKit
import UserNotifications

public class AttnPushModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnPush")

    Events("onToken", "onTap", "onInlineReply")

    OnStartObserving("onTap") { Pushes.shared.listenForTaps { [weak self] tap in self?.sendEvent("onTap", tap) } }
    OnStopObserving("onTap") { Pushes.shared.listenForTaps(nil) }

    OnStartObserving("onInlineReply") {
      Pushes.shared.listenForInlineReplies { [weak self] reply in self?.sendEvent("onInlineReply", reply) }
    }
    OnStopObserving("onInlineReply") { Pushes.shared.listenForInlineReplies(nil) }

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

    Function("takePendingInlineReplies") { Pushes.shared.takePendingInlineReplies() }

    AsyncFunction("completeInlineReply") { (replyId: String, status: String, message: String) in
      Pushes.shared.completeInlineReply(replyId: replyId, status: status, message: message)
    }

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
    let center = UNUserNotificationCenter.current()
    center.delegate = self
    registerNotificationCategories(center)
    return true
  }

  private func registerNotificationCategories(_ center: UNUserNotificationCenter) {
    let replyAction = UNTextInputNotificationAction(
      identifier: PushAction.textReply,
      title: "Reply",
      options: [.authenticationRequired],
      textInputButtonTitle: "Send",
      textInputPlaceholder: "Reply…"
    )
    let textReplyCategory = UNNotificationCategory(
      identifier: PushCategory.textReply,
      actions: [replyAction],
      intentIdentifiers: [],
      options: []
    )
    let yesAction = UNNotificationAction(
      identifier: PushAction.askYes,
      title: "Yes",
      options: [.authenticationRequired]
    )
    let noAction = UNNotificationAction(
      identifier: PushAction.askNo,
      title: "No",
      options: [.authenticationRequired]
    )
    let yesNoCategory = UNNotificationCategory(
      identifier: PushCategory.askYesNo,
      actions: [yesAction, noAction],
      intentIdentifiers: [],
      options: []
    )
    let recommendedAction = UNNotificationAction(
      identifier: PushAction.askRecommended,
      title: "Accept recommended",
      options: [.authenticationRequired]
    )
    let recommendedCategory = UNNotificationCategory(
      identifier: PushCategory.askRecommended,
      actions: [recommendedAction],
      intentIdentifiers: [],
      options: []
    )
    let dismissAction = UNNotificationAction(
      identifier: PushAction.askDismiss,
      title: "Dismiss",
      options: [.authenticationRequired]
    )
    let dismissCategory = UNNotificationCategory(
      identifier: PushCategory.askDismiss,
      actions: [dismissAction],
      intentIdentifiers: [],
      options: []
    )
    let nowAction = UNNotificationAction(
      identifier: PushAction.approveNow,
      title: "Now",
      options: [.authenticationRequired]
    )
    let alwaysAction = UNNotificationAction(
      identifier: PushAction.approveAlways,
      title: "Always",
      options: [.authenticationRequired]
    )
    let refuseAction = UNNotificationAction(
      identifier: PushAction.approveRefuse,
      title: "Refuse",
      options: [.authenticationRequired, .destructive]
    )
    let approvalCategory = UNNotificationCategory(
      identifier: PushCategory.approval,
      actions: [nowAction, alwaysAction, refuseAction],
      intentIdentifiers: [],
      options: []
    )
    let approvalOnceCategory = UNNotificationCategory(
      identifier: PushCategory.approvalOnce,
      actions: [nowAction, refuseAction],
      intentIdentifiers: [],
      options: []
    )
    let approvalRefuseCategory = UNNotificationCategory(
      identifier: PushCategory.approvalRefuse,
      actions: [refuseAction],
      intentIdentifiers: [],
      options: []
    )
    center.setNotificationCategories([
      textReplyCategory, yesNoCategory, recommendedCategory, dismissCategory, approvalCategory, approvalOnceCategory, approvalRefuseCategory,
    ])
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

  public func userNotificationCenter(
    _ center: UNUserNotificationCenter,
    didReceive response: UNNotificationResponse,
    withCompletionHandler completionHandler: @escaping () -> Void
  ) {
    if response.actionIdentifier == UNNotificationDismissActionIdentifier {
      completionHandler()
      return
    }
    if PushAction.all.contains(response.actionIdentifier) {
      handleInlineAction(response: response, completionHandler: completionHandler)
      return
    }
    let info = response.notification.request.content.userInfo
    let tap = tapInfo(from: info)
    if tap["home_id"] != "" {
      Pushes.shared.tapped(tap)
    }
    completionHandler()
  }

  private func tapInfo(from info: [AnyHashable: Any]) -> [String: String] {
    ["home_id", "profile_id", "session_id", "ask_id", "call"].reduce(into: [String: String]()) { tap, field in
      tap[field] = info[field] as? String ?? ""
    }
  }

  private func handleInlineAction(
    response: UNNotificationResponse,
    completionHandler: @escaping () -> Void
  ) {
    let request = response.notification.request
    let content = request.content
    let info = content.userInfo
    let tap = tapInfo(from: info)
    let notificationId = request.identifier
    let noteId = info["id"] as? String ?? ""
    let title = content.title
    let fail = { (message: String) in
      postInlineReplyError(
        notificationId: notificationId,
        noteId: noteId,
        title: title,
        tap: tap,
        message: message,
        completion: completionHandler
      )
    }

    guard (info["truncated"] as? NSNumber)?.boolValue != true else {
      completionHandler()
      return
    }
    let homeId = tap["home_id"] ?? ""
    let profileId = tap["profile_id"] ?? ""
    let sessionId = tap["session_id"] ?? ""
    let askId = tap["ask_id"] ?? ""
    let actionKind = info["inline_action_kind"] as? String ?? ""
    let questionKey = info["question_key"] as? String ?? ""
    let call = info["call"] as? String ?? ""
    let patterns = info["patterns"] as? String ?? ""
    guard !homeId.isEmpty, !profileId.isEmpty else {
      fail("Could not send reply from this notification; open attn to reply.")
      return
    }

    var choice = ""
    var text = ""
    switch response.actionIdentifier {
    case PushAction.textReply:
      guard let textResponse = response as? UNTextInputNotificationResponse else {
        fail("Could not read reply text; open attn to reply.")
        return
      }
      text = textResponse.userText.trimmingCharacters(in: .whitespacesAndNewlines)
      if text.isEmpty {
        fail("Reply was empty and was not sent.")
        return
      }
      let validWaiting = actionKind == "waiting_text" && !sessionId.isEmpty
      let validAsk = actionKind == "ask_text" && !askId.isEmpty && !questionKey.isEmpty
      guard validWaiting || validAsk else {
        fail("Could not send reply from this notification; open attn to reply.")
        return
      }
    case PushAction.askYes:
      choice = info["yes_label"] as? String ?? ""
      guard actionKind == "ask_choice", !askId.isEmpty, !questionKey.isEmpty, !choice.isEmpty else {
        fail("Could not send reply from this notification; open attn to reply.")
        return
      }
    case PushAction.askNo:
      choice = info["no_label"] as? String ?? ""
      guard actionKind == "ask_choice", !askId.isEmpty, !questionKey.isEmpty, !choice.isEmpty else {
        fail("Could not send reply from this notification; open attn to reply.")
        return
      }
    case PushAction.askRecommended:
      choice = info["recommended_label"] as? String ?? ""
      guard actionKind == "ask_choice", !askId.isEmpty, !questionKey.isEmpty, !choice.isEmpty else {
        fail("Could not send reply from this notification; open attn to reply.")
        return
      }
    case PushAction.askDismiss:
      guard actionKind == "ask_dismiss", !askId.isEmpty else {
        fail("Could not dismiss this from the notification; open attn to dismiss it.")
        return
      }
    case PushAction.approveNow, PushAction.approveAlways, PushAction.approveRefuse:
      choice = [
        PushAction.approveNow: "now", PushAction.approveAlways: "always", PushAction.approveRefuse: "refuse",
      ][response.actionIdentifier] ?? ""
      guard actionKind == "approval", !sessionId.isEmpty, !call.isEmpty, choice != "always" || !patterns.isEmpty else {
        fail("Could not answer from this notification; open attn to answer.")
        return
      }
    default:
      completionHandler()
      return
    }

    let replyId = UUID().uuidString
    let payload: [String: String] = [
      "reply_id": replyId,
      "notification_id": notificationId,
      "home_id": homeId,
      "profile_id": profileId,
      "session_id": sessionId,
      "ask_id": askId,
      "action_kind": actionKind,
      "question_key": questionKey,
      "choice": choice,
      "call": call,
      "patterns": patterns,
      "text": text,
      "title": title,
    ]
    Pushes.shared.enqueueInlineReply(
      replyId: replyId,
      notificationId: notificationId,
      noteId: noteId,
      title: title,
      tap: tap,
      payload: payload,
      completionHandler: completionHandler
    )
  }
}

private enum PushCategory {
  static let textReply = "ATTN_TEXT_REPLY"
  static let askYesNo = "ATTN_ASK_YES_NO"
  static let askRecommended = "ATTN_ASK_RECOMMENDED"
  static let askDismiss = "ATTN_ASK_DISMISS"
  static let approval = "ATTN_APPROVAL"
  static let approvalOnce = "ATTN_APPROVAL_ONCE"
  static let approvalRefuse = "ATTN_APPROVAL_REFUSE"
}

private enum PushAction {
  static let textReply = "ATTN_ACTION_TEXT_REPLY"
  static let askYes = "ATTN_ACTION_ASK_YES"
  static let askNo = "ATTN_ACTION_ASK_NO"
  static let askRecommended = "ATTN_ACTION_ASK_RECOMMENDED"
  static let askDismiss = "ATTN_ACTION_ASK_DISMISS"
  static let approveNow = "ATTN_ACTION_APPROVE_NOW"
  static let approveAlways = "ATTN_ACTION_APPROVE_ALWAYS"
  static let approveRefuse = "ATTN_ACTION_APPROVE_REFUSE"
  static let all: Set<String> = [textReply, askYes, askNo, askRecommended, askDismiss, approveNow, approveAlways, approveRefuse]
}

// Below iOS's 30 s UNUserNotificationCenter background callback window and above JS's 10 s inlineReplyTimeoutMs.
private let inlineReplyWatchdogSeconds: TimeInterval = 25.0

private struct PendingInlineReply {
  let notificationId: String
  let noteId: String
  let title: String
  let tap: [String: String]
  let completionHandler: () -> Void
  let watchdog: DispatchWorkItem
}

private func postInlineReplyError(
  notificationId: String,
  noteId: String,
  title: String,
  tap: [String: String],
  message: String,
  completion: @escaping () -> Void
) {
  let content = UNMutableNotificationContent()
  content.title = title.isEmpty ? "attn" : title
  let reason = message.trimmingCharacters(in: .whitespacesAndNewlines)
  content.body = reason.isEmpty ? "Not sent; open attn to check." : "Not sent: \(reason)"
  content.sound = .default
  content.categoryIdentifier = ""
  if let homeId = tap["home_id"], !homeId.isEmpty, let profileId = tap["profile_id"], !profileId.isEmpty {
    content.threadIdentifier = homeId + "/" + profileId
  }
  var userInfo: [AnyHashable: Any] = tap
  if !noteId.isEmpty {
    userInfo["id"] = noteId
  }
  content.userInfo = userInfo
  let identifier = notificationId.isEmpty ? "attn-reply-error-" + UUID().uuidString : notificationId
  let request = UNNotificationRequest(identifier: identifier, content: content, trigger: nil)
  UNUserNotificationCenter.current().add(request) { _ in
    DispatchQueue.main.async { completion() }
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
  private var queuedInlineReplies: [[String: String]] = []
  private var inlineReplyListener: (([String: String]) -> Void)?
  private var pendingInlineReplies: [String: PendingInlineReply] = [:]

  func listenForTaps(_ listener: (([String: String]) -> Void)?) {
    let missed = lock.withLock { () -> [String: String]? in
      tapListener = listener
      guard listener != nil else { return nil }
      defer { launchTap = nil }
      return launchTap
    }
    if let missed { listener?(missed) }
  }

  func listenForInlineReplies(_ listener: (([String: String]) -> Void)?) {
    let missed = lock.withLock { () -> [[String: String]] in
      inlineReplyListener = listener
      guard listener != nil else { return [] }
      defer { queuedInlineReplies = [] }
      return queuedInlineReplies
    }
    for reply in missed {
      listener?(reply)
    }
  }

  func takePendingInlineReplies() -> [[String: String]] {
    lock.withLock {
      defer { queuedInlineReplies = [] }
      return queuedInlineReplies
    }
  }

  func enqueueInlineReply(
    replyId: String,
    notificationId: String,
    noteId: String,
    title: String,
    tap: [String: String],
    payload: [String: String],
    completionHandler: @escaping () -> Void
  ) {
    let watchdog = DispatchWorkItem { [weak self] in
      self?.completeInlineReply(
        replyId: replyId,
        status: "error",
        message: "attn did not finish sending this in time; open attn to check."
      )
    }
    let listener = lock.withLock { () -> (([String: String]) -> Void)? in
      pendingInlineReplies[replyId] = PendingInlineReply(
        notificationId: notificationId,
        noteId: noteId,
        title: title,
        tap: tap,
        completionHandler: completionHandler,
        watchdog: watchdog
      )
      if inlineReplyListener == nil {
        queuedInlineReplies.append(payload)
      }
      return inlineReplyListener
    }
    DispatchQueue.global(qos: .userInitiated).asyncAfter(
      deadline: .now() + inlineReplyWatchdogSeconds,
      execute: watchdog
    )
    listener?(payload)
  }

  func completeInlineReply(replyId: String, status: String, message: String) {
    let entry = lock.withLock { () -> PendingInlineReply? in
      queuedInlineReplies.removeAll { $0["reply_id"] == replyId }
      return pendingInlineReplies.removeValue(forKey: replyId)
    }
    guard let entry else { return }
    entry.watchdog.cancel()
    if status == "ok" || status == "gone" {
      if !entry.notificationId.isEmpty {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [entry.notificationId])
      }
      DispatchQueue.main.async { entry.completionHandler() }
      return
    }
    postInlineReplyError(
      notificationId: entry.notificationId,
      noteId: entry.noteId,
      title: entry.title,
      tap: entry.tap,
      message: message,
      completion: entry.completionHandler
    )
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
