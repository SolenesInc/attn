package codes.attn.keychain

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class AttnKeychainModule : Module() {
  private val directory by lazy {
    val context = appContext.reactContext ?: throw CodedException("the app has no context yet")
    File(context.noBackupFilesDir, "attn-keychain").apply { mkdirs() }
  }

  private fun entry(key: String) = AtomicFile(File(directory, key))

  override fun definition() = ModuleDefinition {
    Name("AttnKeychain")

    AsyncFunction("get") { key: String ->
      val file = entry(key)
      if (!file.baseFile.exists()) return@AsyncFunction null
      val sealed = file.readFully()
      val cipher = Cipher.getInstance(transformation)
      cipher.init(Cipher.DECRYPT_MODE, secretKey(), GCMParameterSpec(128, sealed, 0, ivBytes))
      String(cipher.doFinal(sealed, ivBytes, sealed.size - ivBytes), Charsets.UTF_8)
    }

    AsyncFunction("set") { key: String, value: String ->
      val cipher = Cipher.getInstance(transformation)
      cipher.init(Cipher.ENCRYPT_MODE, secretKey())
      val sealed = cipher.iv + cipher.doFinal(value.toByteArray(Charsets.UTF_8))
      val file = entry(key)
      val out = file.startWrite()
      try {
        out.write(sealed)
        file.finishWrite(out)
      } catch (error: Exception) {
        file.failWrite(out)
        throw CodedException("writing $key to the app's storage failed: ${error.message}")
      }
    }
  }

  private fun secretKey(): SecretKey {
    val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (store.getKey(alias, null) as SecretKey?)?.let { return it }
    return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
      init(
        KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
          .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
          .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
          .build(),
      )
    }.generateKey()
  }

  private companion object {
    const val alias = "codes.attn.keychain"
    const val transformation = "AES/GCM/NoPadding"
    const val ivBytes = 12
  }
}
