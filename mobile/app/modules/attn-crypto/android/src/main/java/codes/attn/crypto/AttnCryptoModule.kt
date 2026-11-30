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
import javax.crypto.Mac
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

object Hpke {
  private const val nEnc = 32
  private val kemSuite = "KEM".toByteArray() + i2osp(0x0020, 2)
  private val suite = "HPKE".toByteArray() + i2osp(0x0020, 2) + i2osp(0x0001, 2) + i2osp(0x0003, 2)

  fun open(privateKey: ByteArray, info: ByteArray, sealed: ByteArray): ByteArray? {
    if (sealed.size <= nEnc) return null
    val enc = sealed.copyOfRange(0, nEnc)
    return try {
      val dh = X25519.agree(privateKey, enc)
      val kemContext = enc + X25519.agree(privateKey, X25519.basePoint)
      val sharedSecret = labeledExpand(kemSuite, labeledExtract(kemSuite, ByteArray(0), "eae_prk", dh), "shared_secret", kemContext, 32)
      val context = byteArrayOf(0) +
        labeledExtract(suite, ByteArray(0), "psk_id_hash", ByteArray(0)) +
        labeledExtract(suite, ByteArray(0), "info_hash", info)
      val secret = labeledExtract(suite, sharedSecret, "secret", ByteArray(0))
      val key = labeledExpand(suite, secret, "key", context, 32)
      val nonce = labeledExpand(suite, secret, "base_nonce", context, 12)
      ChaChaPoly.cipher(Cipher.DECRYPT_MODE, key, nonce, ByteArray(0)).doFinal(sealed, nEnc, sealed.size - nEnc)
    } catch (error: java.security.GeneralSecurityException) {
      null
    }
  }

  private fun labeledExtract(suiteId: ByteArray, salt: ByteArray, label: String, ikm: ByteArray) =
    hmac(if (salt.isEmpty()) ByteArray(32) else salt, "HPKE-v1".toByteArray() + suiteId + label.toByteArray() + ikm)

  private fun labeledExpand(suiteId: ByteArray, prk: ByteArray, label: String, info: ByteArray, length: Int): ByteArray {
    val labeled = i2osp(length, 2) + "HPKE-v1".toByteArray() + suiteId + label.toByteArray() + info
    var block = ByteArray(0)
    var out = ByteArray(0)
    var counter = 1
    while (out.size < length) {
      block = hmac(prk, block + labeled + byteArrayOf(counter.toByte()))
      out += block
      counter++
    }
    return out.copyOf(length)
  }

  private fun hmac(key: ByteArray, data: ByteArray): ByteArray =
    Mac.getInstance("HmacSHA256").apply { init(SecretKeySpec(key, "HmacSHA256")) }.doFinal(data)

  private fun i2osp(value: Int, length: Int) = ByteArray(length) { (value shr (8 * (length - 1 - it))).toByte() }
}
