import CryptoKit
import ExpoModulesCore
import Security

public class AttnCryptoModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnCrypto")

    Function("randomBytes") { (count: Int) throws -> Data in
      var bytes = Data(count: count)
      let status = bytes.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, count, $0.baseAddress!) }
      guard status == errSecSuccess else { throw CryptoFailure("SecRandomCopyBytes failed with OSStatus \(status)") }
      return bytes
    }

    Function("x25519PublicKey") { (privateKey: Data) throws -> Data in
      try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: privateKey).publicKey.rawRepresentation
    }

    Function("x25519SharedSecret") { (privateKey: Data, publicKey: Data) throws -> Data in
      let secret = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: privateKey)
        .sharedSecretFromKeyAgreement(with: Curve25519.KeyAgreement.PublicKey(rawRepresentation: publicKey))
      return secret.withUnsafeBytes { Data($0) }
    }

    Function("seal") { (key: Data, nonce: Data, ad: Data, plaintext: Data) throws -> Data in
      let box = try ChaChaPoly.seal(
        plaintext, using: SymmetricKey(data: key), nonce: ChaChaPoly.Nonce(data: nonce), authenticating: ad)
      return box.ciphertext + box.tag
    }

    Function("open") { (key: Data, nonce: Data, ad: Data, sealed: Data) throws -> Data in
      guard sealed.count >= 16 else {
        throw CryptoFailure("a sealed message is at least 16 bytes (the tag); got \(sealed.count)")
      }
      let box = try ChaChaPoly.SealedBox(
        nonce: ChaChaPoly.Nonce(data: nonce), ciphertext: sealed.dropLast(16), tag: sealed.suffix(16))
      do {
        return try ChaChaPoly.open(box, using: SymmetricKey(data: key), authenticating: ad)
      } catch CryptoKitError.authenticationFailure {
        throw CryptoFailure("the message failed authentication: wrong key, or it was changed in transit")
      }
    }
  }
}

final class CryptoFailure: Exception {
  private let text: String
  init(_ text: String) {
    self.text = text
    super.init()
  }
  override var reason: String { text }
}
