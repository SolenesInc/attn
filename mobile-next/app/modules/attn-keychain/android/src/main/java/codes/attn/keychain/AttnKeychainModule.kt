package codes.attn.keychain

import android.content.Context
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
  private val files by lazy {
    SealedFiles(appContext.reactContext ?: throw CodedException("the app has no context yet"), "attn-keychain", "codes.attn.keychain")
  }

  override fun definition() = ModuleDefinition {
    Name("AttnKeychain")

    AsyncFunction("get") { key: String -> files.read(key)?.toString(Charsets.UTF_8) }

    AsyncFunction("set") { key: String, value: String ->
      try {
        files.write(key, value.toByteArray(Charsets.UTF_8))
      } catch (error: Exception) {
        throw CodedException("writing $key to the app's storage failed: ${error.message}")
      }
    }
  }
}

class SealedFiles(context: Context, directoryName: String, private val alias: String) {
  private val directory = File(context.noBackupFilesDir, directoryName).apply { mkdirs() }

  fun read(key: String): ByteArray? {
    val file = AtomicFile(File(directory, key))
    if (!file.baseFile.exists()) return null
    val sealed = file.readFully()
    val cipher = Cipher.getInstance(transformation)
    cipher.init(Cipher.DECRYPT_MODE, secretKey(), GCMParameterSpec(128, sealed, 0, ivBytes))
    return cipher.doFinal(sealed, ivBytes, sealed.size - ivBytes)
  }

  fun write(key: String, value: ByteArray) {
    val cipher = Cipher.getInstance(transformation)
    cipher.init(Cipher.ENCRYPT_MODE, secretKey())
    val sealed = cipher.iv + cipher.doFinal(value)
    val file = AtomicFile(File(directory, key))
    val out = file.startWrite()
    try {
      out.write(sealed)
      file.finishWrite(out)
    } catch (error: Exception) {
      file.failWrite(out)
      throw error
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
    const val transformation = "AES/GCM/NoPadding"
    const val ivBytes = 12
  }
}
