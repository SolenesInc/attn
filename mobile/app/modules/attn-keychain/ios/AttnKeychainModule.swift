import ExpoModulesCore
import Foundation
import Security

public class AttnKeychainModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnKeychain")

    AsyncFunction("get") { (key: String) throws -> String? in
      try read(key)
    }

    AsyncFunction("set") { (key: String, value: String) throws in
      try write(key, value)
    }

    AsyncFunction("getPairings") { () throws -> String? in
      try moveKeychainPairingsToCapacitorStorage()
      return UserDefaults.standard.string(forKey: capacitorPairingsKey)
    }

    AsyncFunction("setPairings") { (value: String) in
      UserDefaults.standard.set(value, forKey: capacitorPairingsKey)
    }
  }

  private let capacitorPairingsKey = "CapacitorStorage.pairings"
  private let keychainPairingsKey = "pairings"

  private func moveKeychainPairingsToCapacitorStorage() throws {
    guard let keychainPairings = try read(keychainPairingsKey) else { return }
    let defaults = UserDefaults.standard
    if defaults.string(forKey: capacitorPairingsKey) == nil {
      defaults.set(keychainPairings, forKey: capacitorPairingsKey)
    }
    let status = SecItemDelete(try item(keychainPairingsKey) as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw KeychainFailure("deleting \(keychainPairingsKey) from the Keychain failed with OSStatus \(status)")
    }
  }

  private func read(_ key: String) throws -> String? {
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
