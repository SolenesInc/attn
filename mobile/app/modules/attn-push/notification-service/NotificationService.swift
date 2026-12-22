import CryptoKit
import Foundation
import Security
import UserNotifications

struct PushAskChoice: Decodable {
  let label: String
  let description: String?
}

struct PushAskMeta: Decodable {
  let question_key: String?
  let question_kind: String?
  let prompt: String?
  let choices: [PushAskChoice]?
  let recommended: String?
  let question_count: Int?
  let inline_reply: Bool?
}

struct PushApproval: Decodable {
  let call: String
  let patterns: [String]?
  let partial: Bool?
}

struct PushNote: Decodable {
  let type: String?
  let id: String?
  let time: Int64?
  let truncated: Bool?
  let inline_reply: Bool?
  let chat_reply: Bool?
  let home_id: String
  let home_name: String
  let profile_id: String
  let profile_name: String
  let session_id: String
  let title: String
  let kind: String
  let text: String
  let ask_id: String?
  let ask: PushAskMeta?
  let approval: PushApproval?
}

struct StoredPushKey: Decodable {
  let key: String
}

enum SealedNote {
  static let keyIDBytes = 8
  static let service = "codes.attn.mobile"
  static let pushKeysAccount = "push-keys"
  static let tombstonesAccount = "push-tombstones"
  static let tombstoneTTLMs: Int64 = 3_600_000

  private static func keychainQuery(account: String) -> [CFString: Any]? {
    guard let group = Bundle.main.object(forInfoDictionaryKey: "AttnKeychainGroup") as? String else { return nil }
    return [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
      kSecAttrAccount: account,
      kSecAttrAccessGroup: group,
    ]
  }

  private static func readKeychain(account: String) -> Data? {
    guard var query = keychainQuery(account: account) else { return nil }
    query[kSecReturnData] = true
    query[kSecMatchLimit] = kSecMatchLimitOne
    var found: CFTypeRef?
    guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let data = found as? Data else {
      return nil
    }
    return data
  }

  static func pushKeys() -> [String: StoredPushKey] {
    guard let data = readKeychain(account: pushKeysAccount),
      let keys = try? JSONDecoder().decode([String: StoredPushKey].self, from: data)
    else { return [:] }
    return keys
  }

  static func tombstone(for key: String, nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) -> Int64? {
    guard let data = readKeychain(account: tombstonesAccount),
      let raw = try? JSONDecoder().decode([String: Int64].self, from: data),
      let clearedAt = raw[key],
      nowMs - clearedAt <= tombstoneTTLMs
    else { return nil }
    return clearedAt
  }

  static func open(_ userInfo: [AnyHashable: Any], pushKeys: [String: StoredPushKey]) -> PushNote? {
    guard let encoded = userInfo["attn"] as? String,
      let sealed = Data(base64URL: encoded), sealed.count > keyIDBytes,
      let stored = pushKeys[sealed.prefix(keyIDBytes).base64URLEncodedString()],
      let key = Data(base64URL: stored.key),
      let box = try? ChaChaPoly.SealedBox(combined: sealed.dropFirst(keyIDBytes)),
      let plaintext = try? ChaChaPoly.open(box, using: SymmetricKey(data: key))
    else { return nil }
    return try? JSONDecoder().decode(PushNote.self, from: plaintext)
  }
}

class NotificationService: UNNotificationServiceExtension {
  private static let categoryTextReply = "ATTN_TEXT_REPLY"
  private static let categoryAskYesNo = "ATTN_ASK_YES_NO"
  private static let categoryAskRecommended = "ATTN_ASK_RECOMMENDED"
  private static let categoryAskDismiss = "ATTN_ASK_DISMISS"
  private static let categoryApproval = "ATTN_APPROVAL"
  private static let categoryApprovalOnce = "ATTN_APPROVAL_ONCE"
  private static let categoryApprovalRefuse = "ATTN_APPROVAL_REFUSE"
  private static let maxInlineChoices = 3

  override func didReceive(_ request: UNNotificationRequest, withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void) {
    guard let note = SealedNote.open(request.content.userInfo, pushKeys: SealedNote.pushKeys()),
      let content = request.content.mutableCopy() as? UNMutableNotificationContent
    else { return contentHandler(request.content) }
    content.title = note.title.isEmpty ? "attn" : note.title
    content.subtitle = note.chat_reply == true ? "" : [note.home_name, note.profile_name].filter { !$0.isEmpty }.joined(separator: " · ")
    content.threadIdentifier = note.home_id + "/" + note.profile_id
    content.categoryIdentifier = ""
    var userInfo: [AnyHashable: Any] = [
      "home_id": note.home_id,
      "profile_id": note.profile_id,
      "session_id": note.session_id,
      "ask_id": note.ask_id ?? "",
      "call": note.approval?.call ?? "",
      "truncated": note.truncated ?? false,
    ]
    if let type = note.type, !type.isEmpty { userInfo["type"] = type }
    if let id = note.id, !id.isEmpty { userInfo["id"] = id }
    if let time = note.time { userInfo["time"] = time }
    let tombstoned: Bool = {
      guard let id = note.id, !id.isEmpty, let time = note.time,
        let clearedAt = SealedNote.tombstone(for: note.home_id + "/" + id)
      else { return false }
      return clearedAt >= time
    }()
    if tombstoned {
      content.sound = nil
      content.interruptionLevel = .passive
    } else {
      Self.configureInlineReply(note: note, content: content, userInfo: &userInfo)
    }
    content.body = Self.body(note, categoryIdentifier: content.categoryIdentifier)
    content.userInfo = userInfo
    contentHandler(content)
  }

  static func configureInlineReply(
    note: PushNote,
    content: UNMutableNotificationContent,
    userInfo: inout [AnyHashable: Any]
  ) {
    content.categoryIdentifier = ""
    guard note.truncated != true, note.inline_reply == true else { return }
    switch note.kind {
    case "waiting":
      guard !note.session_id.isEmpty else { return }
      content.categoryIdentifier = categoryTextReply
      userInfo["inline_action_kind"] = "waiting_text"
    case "needs_approval":
      guard !note.session_id.isEmpty, let approval = note.approval, !approval.call.isEmpty else { return }
      let patterns = approval.patterns ?? []
      content.categoryIdentifier = approval.partial == true ? categoryApprovalRefuse : patterns.isEmpty ? categoryApprovalOnce : categoryApproval
      userInfo["inline_action_kind"] = "approval"
      if !patterns.isEmpty, let encoded = try? JSONEncoder().encode(patterns) {
        userInfo["patterns"] = String(decoding: encoded, as: UTF8.self)
      }
    case "ask":
      guard let askId = note.ask_id, !askId.isEmpty,
        let ask = note.ask,
        ask.inline_reply == true
      else { return }
      if ask.question_count == 0 {
        content.categoryIdentifier = categoryAskDismiss
        userInfo["inline_action_kind"] = "ask_dismiss"
        return
      }
      guard ask.question_count == 1,
        let questionKey = ask.question_key, !questionKey.isEmpty,
        let questionKind = ask.question_kind
      else { return }
      switch questionKind {
      case "text":
        content.categoryIdentifier = categoryTextReply
        userInfo["inline_action_kind"] = "ask_text"
        userInfo["question_key"] = questionKey
      case "one":
        let choices = ask.choices ?? []
        guard !choices.isEmpty, choices.count <= maxInlineChoices else { return }
        if let pair = yesNoLabels(choices) {
          content.categoryIdentifier = categoryAskYesNo
          userInfo["inline_action_kind"] = "ask_choice"
          userInfo["question_key"] = questionKey
          userInfo["yes_label"] = pair.yes
          userInfo["no_label"] = pair.no
        } else if let recommended = recommendedChoiceLabel(ask.recommended, in: choices) {
          content.categoryIdentifier = categoryAskRecommended
          userInfo["inline_action_kind"] = "ask_choice"
          userInfo["question_key"] = questionKey
          userInfo["recommended_label"] = recommended
        }
      default:
        return
      }
    default:
      return
    }
  }

  private static func yesNoLabels(_ choices: [PushAskChoice]) -> (yes: String, no: String)? {
    guard choices.count == 2 else { return nil }
    var yesLabel: String?
    var noLabel: String?
    for choice in choices {
      switch choice.label.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
      case "yes": yesLabel = choice.label
      case "no": noLabel = choice.label
      default: return nil
      }
    }
    guard let yes = yesLabel, let no = noLabel else { return nil }
    return (yes, no)
  }

  private static func recommendedChoiceLabel(_ recommended: String?, in choices: [PushAskChoice]) -> String? {
    guard let raw = recommended?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
      return nil
    }
    return choices.first {
      $0.label.trimmingCharacters(in: .whitespacesAndNewlines).caseInsensitiveCompare(raw) == .orderedSame
    }?.label
  }

  static func body(_ note: PushNote, categoryIdentifier: String = "") -> String {
    if note.chat_reply == true { return note.text }
    let label: String
    switch note.kind {
    case "needs_approval": label = "needs approval"
    case "ask": label = note.ask?.question_count == 0 ? "says" : "asks"
    case "run_failed": label = "run failed"
    default: label = "waiting"
    }
    guard note.kind == "ask",
      note.truncated != true,
      note.inline_reply == true,
      let ask = note.ask,
      ask.inline_reply == true
    else {
      return note.text.isEmpty ? label : label + ": " + note.text
    }
    var lines: [String] = []
    let prompt = ask.prompt?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    if !prompt.isEmpty && prompt != note.text {
      if note.text.isEmpty || (note.text.hasSuffix("…") && prompt.hasPrefix(String(note.text.dropLast()))) {
        lines.append(label + ": " + prompt)
      } else {
        lines.append(label + ": " + note.text)
        lines.append(prompt)
      }
    } else {
      lines.append(note.text.isEmpty ? label : label + ": " + note.text)
    }
    if let choices = ask.choices {
      for choice in choices {
        if let desc = choice.description?.trimmingCharacters(in: .whitespacesAndNewlines), !desc.isEmpty {
          lines.append("\(choice.label): \(desc)")
        }
      }
    }
    if categoryIdentifier == categoryAskRecommended,
      let choices = ask.choices,
      let recommended = recommendedChoiceLabel(ask.recommended, in: choices)
    {
      lines.append("Recommended: \(recommended)")
    }
    return lines.joined(separator: "\n")
  }
}

extension Data {
  init?(base64URL text: String) {
    var base64 = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    base64 += String(repeating: "=", count: (4 - base64.count % 4) % 4)
    self.init(base64Encoded: base64)
  }

  func base64URLEncodedString() -> String {
    base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }
}
