import Foundation
import Security
import SwiftUI

@MainActor final class ShareModel: ObservableObject {
  enum Phase: Equatable { case choosing, sending(Double), failed(String), sent(String) }

  @Published var view = ShareView()
  @Published var chosen: String?
  @Published var note = ""
  @Published var search = ""
  @Published var shared: SharedItems?
  @Published var phase = Phase.choosing
  @Published var blocked: String?
  @Published private var isRepeat = false

  private var link: ShareLink?

  var agents: [ShareAgent] {
    view.agents.filter { agent in
      search.isEmpty || [agent.name, agent.detail].contains { $0.localizedCaseInsensitiveContains(search) }
    }
  }
  var isSending: Bool { if case .sending = phase { true } else { false } }
  var isLocked: Bool { isSending || isRepeat }
  var hasContent: Bool { shared.map { !$0.files.isEmpty || !text.isEmpty } ?? false }
  var canSend: Bool { hasContent && !isSending && view.agents.contains { $0.id == chosen } }
  var troubles: [String] { view.homes.map(\.message).filter { !$0.isEmpty } }
  var isConnecting: Bool { view.homes.isEmpty || view.homes.contains { $0.status == "connecting" } }

  private var text: String {
    [note.trimmingCharacters(in: .whitespacesAndNewlines), shared?.text ?? ""].filter { !$0.isEmpty }
      .joined(separator: "\n\n")
  }

  func open(_ items: [NSExtensionItem]) async {
    shared = await SharedItems.read(items)
    do {
      guard let deviceKeys = try Self.keychain("device-keys"), let stored = try Self.keychain("share-pairings"),
        let pairings = try JSONSerialization.jsonObject(with: Data(stored.utf8)) as? [Any], !pairings.isEmpty
      else {
        blocked = "Open attn once and pair it with your computer. Then share again."
        return
      }
      guard let script = Bundle.main.url(forResource: "share", withExtension: "js") else {
        throw ShareFailure("This build of attn has no share link.")
      }
      let link = try ShareLink(script: script)
      link.onView = { [weak self] view in self?.showed(view) }
      link.onProgress = { [weak self] part in if self?.isSending == true { self?.phase = .sending(part) } }
      link.onOutcome = { [weak self] outcome in self?.ended(outcome) }
      self.link = link
      try link.start(pairings: pairings, deviceKeys: deviceKeys, recent: Self.recent())
    } catch {
      blocked = error.localizedDescription
      return
    }
  }

  func send() {
    guard canSend, let chosen, let shared else { return }
    phase = .sending(0)
    do {
      try link?.send(agentId: chosen, text: text, files: shared.files)
    } catch {
      phase = .failed("Not sent. \(error.localizedDescription)")
    }
  }

  func close(_ done: @escaping () -> Void) {
    let finish = {
      try? FileManager.default.removeItem(at: SharedItems.folder)
      done()
    }
    guard let link else { return finish() }
    var isDone = false
    let once = {
      if isDone { return }
      isDone = true
      finish()
    }
    link.close(once)
    DispatchQueue.main.asyncAfter(deadline: .now() + 2, execute: once)
  }

  private func showed(_ next: ShareView) {
    view = next
    if chosen == nil { chosen = next.agents.first?.id }
  }

  private func ended(_ outcome: ShareOutcome) {
    guard outcome.status == "sent" else {
      isRepeat = outcome.mayHaveArrived ?? false
      let message = outcome.message ?? ""
      phase = .failed(isRepeat ? "\(message) attn may already have it. Try again: it arrives only once." : "Not sent. \(message)")
      return
    }
    guard let agent = view.agents.first(where: { $0.id == chosen }) else { return phase = .sent("") }
    try? Self.usedNow(agent)
    phase = .sent(agent.name)
  }

  private static func recent() throws -> [[String: String]] {
    let stored = try keychain("share-recent") ?? "[]"
    return try JSONSerialization.jsonObject(with: Data(stored.utf8)) as? [[String: String]] ?? []
  }

  private static func usedNow(_ agent: ShareAgent) throws {
    let used = ["pairing": agent.pairingId, "used": agent.id]
    let recent = Array(([used] + (try recent()).filter { $0 != used }).prefix(10))
    let stored: [CFString: Any] = [
      kSecValueData: try JSONSerialization.data(withJSONObject: recent),
      kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
    ]
    let item = try item("share-recent")
    if SecItemUpdate(item as CFDictionary, stored as CFDictionary) == errSecItemNotFound {
      SecItemAdd(item.merging(stored) { $1 } as CFDictionary, nil)
    }
  }

  private static func item(_ key: String) throws -> [CFString: Any] {
    guard let group = Bundle.main.object(forInfoDictionaryKey: "AttnKeychainGroup") as? String else {
      throw ShareFailure("This build of attn names no Keychain group.")
    }
    return [
      kSecClass: kSecClassGenericPassword, kSecAttrService: "codes.attn.mobile", kSecAttrAccount: key,
      kSecAttrAccessGroup: group,
    ]
  }

  private static func keychain(_ key: String) throws -> String? {
    let query = try item(key).merging([kSecReturnData: true, kSecMatchLimit: kSecMatchLimitOne]) { $1 }
    var found: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &found)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = found as? Data else {
      throw ShareFailure("attn could not read its keys (\(status)). Unlock this device, then share again.")
    }
    return String(decoding: data, as: UTF8.self)
  }
}
