package codes.attn.crypto

import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.security.KeyFactory
import java.security.SecureRandom
import java.security.spec.PKCS8EncodedKeySpec
import java.security.spec.X509EncodedKeySpec
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.spec.IvParameterSpec
import javax.crypto.spec.SecretKeySpec

class AttnCryptoModule : Module() {
  private val random = SecureRandom()

  override fun definition() = ModuleDefinition {
    Name("AttnCrypto")

    Function("randomBytes") { count: Int -> ByteArray(count).also(random::nextBytes) }

    Function("x25519PublicKey") { privateKey: ByteArray -> X25519.agree(privateKey, X25519.basePoint) }

    Function("x25519SharedSecret") { privateKey: ByteArray, publicKey: ByteArray -> X25519.agree(privateKey, publicKey) }

    Function("seal") { key: ByteArray, nonce: ByteArray, ad: ByteArray, plaintext: ByteArray ->
      ChaChaPoly.cipher(Cipher.ENCRYPT_MODE, key, nonce, ad).doFinal(plaintext)
    }

    Function("open") { key: ByteArray, nonce: ByteArray, ad: ByteArray, sealed: ByteArray ->
      try {
        ChaChaPoly.cipher(Cipher.DECRYPT_MODE, key, nonce, ad).doFinal(sealed)
      } catch (error: AEADBadTagException) {
        throw CryptoFailure("the message failed authentication: wrong key, or it was changed in transit")
      }
    }
  }
}

object X25519 {
  private val pkcs8Prefix = hex("302e020100300506032b656e04220420")
  private val x509Prefix = hex("302a300506032b656e032100")
  val basePoint = ByteArray(32).also { it[0] = 9 }

  fun agree(privateKey: ByteArray, publicKey: ByteArray): ByteArray {
    val keys = KeyFactory.getInstance("XDH")
    val agreement = KeyAgreement.getInstance("XDH")
    agreement.init(keys.generatePrivate(PKCS8EncodedKeySpec(pkcs8Prefix + privateKey)))
    agreement.doPhase(keys.generatePublic(X509EncodedKeySpec(x509Prefix + publicKey)), true)
    return agreement.generateSecret()
  }

  private fun hex(text: String) = ByteArray(text.length / 2) { text.substring(it * 2, it * 2 + 2).toInt(16).toByte() }
}

object ChaChaPoly {
  fun cipher(mode: Int, key: ByteArray, nonce: ByteArray, ad: ByteArray): Cipher =
    Cipher.getInstance("ChaCha20/Poly1305/NoPadding").apply {
      init(mode, SecretKeySpec(key, "ChaCha20"), IvParameterSpec(nonce))
      updateAAD(ad)
    }
}

private class CryptoFailure(message: String) : CodedException(message)

object PushSeal {
  private const val keyIdBytes = 8
  private const val nonceBytes = 12

  fun keyId(sealed: ByteArray): ByteArray? = if (sealed.size > keyIdBytes) sealed.copyOfRange(0, keyIdBytes) else null

  fun open(key: ByteArray, sealed: ByteArray): ByteArray? {
    if (sealed.size < keyIdBytes + nonceBytes) return null
    return try {
      ChaChaPoly.cipher(Cipher.DECRYPT_MODE, key, sealed.copyOfRange(keyIdBytes, keyIdBytes + nonceBytes), ByteArray(0))
        .doFinal(sealed, keyIdBytes + nonceBytes, sealed.size - keyIdBytes - nonceBytes)
    } catch (error: java.security.GeneralSecurityException) {
      null
    }
  }
}
