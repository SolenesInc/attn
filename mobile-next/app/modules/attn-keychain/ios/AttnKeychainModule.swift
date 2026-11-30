import ExpoModulesCore
import Foundation
import Security

public class AttnKeychainModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnKeychain")

    AsyncFunction("get") { (key: String) throws -> String? in
      var query = try item(key)
      query[kSecReturnData] = true
      query[kSecMatchLimit] = kSecMatchLimitOne
      var found: CFTypeRef?
      let status = SecItemCopyMatching(query as CFDictionary, &found)
      if status == errSecItemNotFound { return nil }
      guard status == errSecSuccess, let data = found as? Data, let value = String(data: data, encoding: .utf8) else {
        throw KeychainFailure("reading \(key) from the Keychain failed with OSStatus \(status)")
      }
      return value
    }

    AsyncFunction("set") { (key: String, value: String) throws in
      try write(key, value)
    }

    AsyncFunction("moveCapacitorPairings") { () throws in
      let defaults = UserDefaults.standard
      guard let capacitorPairings = defaults.string(forKey: capacitorPairingsKey) else { return }
      if SecItemCopyMatching(try item("pairings") as CFDictionary, nil) == errSecItemNotFound {
        try write("pairings", capacitorPairings)
      }
      defaults.removeObject(forKey: capacitorPairingsKey)
    }
  }

  private let capacitorPairingsKey = "CapacitorStorage.pairings"

  private func write(_ key: String, _ value: String) throws {
    let found = try item(key)
    SecItemDelete(found as CFDictionary)
    var attributes = found
    attributes[kSecValueData] = Data(value.utf8)
    attributes[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    let status = SecItemAdd(attributes as CFDictionary, nil)
    guard status == errSecSuccess else {
      throw KeychainFailure("writing \(key) to the Keychain failed with OSStatus \(status)")
    }
  }

  private func item(_ key: String) throws -> [CFString: Any] {
    guard let group = Bundle.main.object(forInfoDictionaryKey: "AttnKeychainGroup") as? String else {
      throw KeychainFailure("Info.plist has no AttnKeychainGroup, so the notification extension could not read the keys")
    }
    return [kSecClass: kSecClassGenericPassword, kSecAttrService: "codes.attn.mobile", kSecAttrAccount: key, kSecAttrAccessGroup: group]
  }
}

final class KeychainFailure: Exception {
  private let text: String
  init(_ text: String) {
    self.text = text
    super.init()
  }
  override var reason: String { text }
}
