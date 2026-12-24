package codes.attn.files

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.FileProvider
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.File
import java.io.FileOutputStream

class SavedFiles : FileProvider()

class AttnFilesModule : Module() {
  private val context: Context
    get() = appContext.reactContext ?: throw FilesFailure("attn is not running")
  private val activity
    get() = appContext.currentActivity ?: throw FilesFailure("attn has no screen to show the file on")
  private val saved
    get() = Saved(File(context.cacheDir, "attn-files"))
  private val drafts
    get() = Saved(File(context.noBackupFilesDir, "attn-drafts"))

  override fun definition() = ModuleDefinition {
    Name("AttnFiles")

    Function("held") { path: String -> saved.at(path).let { if (it.isFile) it.length() else -1 } }

    Function("append") { path: String, bytes: ByteArray -> saved.append(path, bytes) }

    Function("rename") { path: String, to: String ->
      saved.at(to).parentFile?.mkdirs()
      if (!saved.at(path).renameTo(saved.at(to))) throw FilesFailure("attn could not save the file")
    }

    Function("remove") { path: String -> saved.remove(path) }

    Function("uri") { path: String -> Uri.fromFile(saved.at(path)).toString() }

    Function("openedAt") { folder: String, at: Double -> saved.openedAt(folder, at.toLong()) }

    AsyncFunction("read") { path: String, atMost: Int -> saved.at(path).inputStream().use { it.readNBytes(atMost) } }

    Function("keepDraft") { path: String, draft: String? -> drafts.keep(path, draft) }

    Function("drafts") { drafts.texts() }

    AsyncFunction("prune") { pairings: List<String>, openedBefore: Double ->
      saved.prune(pairings.toSet(), openedBefore.toLong())
      drafts.prune(pairings.toSet(), 0)
    }

    AsyncFunction("play") { path: String, _: String, promise: Promise -> PlayerActivity.play(activity, saved.at(path), promise) }

    AsyncFunction("open") { path: String, mediaType: String ->
      val view = Intent(Intent.ACTION_VIEW).setDataAndType(shared(path), mediaType).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      try {
        activity.startActivity(view)
        true
      } catch (_: ActivityNotFoundException) {
        false
      }
    }

    AsyncFunction("share") { path: String, mediaType: String ->
      val uri = shared(path)
      val send = Intent(Intent.ACTION_SEND).setType(mediaType).putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      send.clipData = ClipData.newRawUri(null, uri)
      activity.startActivity(Intent.createChooser(send, null))
    }
  }

  private fun shared(path: String): Uri = FileProvider.getUriForFile(context, "${context.packageName}.files", saved.at(path))
}

class Saved(private val root: File) {
  fun at(path: String): File {
    if (path.split('/').any { it.isEmpty() || it == "." || it == ".." }) throw FilesFailure("attn saves no file at $path")
    return File(root, path)
  }

  fun append(path: String, bytes: ByteArray) {
    val file = at(path)
    file.parentFile?.mkdirs()
    FileOutputStream(file, true).use { it.write(bytes) }
  }

  fun remove(path: String) {
    val file = at(path)
    if (file.exists() && !file.delete()) throw FilesFailure("attn could not remove the file")
  }

  fun keep(path: String, text: String?) {
    if (text == null) return remove(path)
    val file = at(path)
    file.parentFile?.mkdirs()
    val coming = File("$file.part")
    coming.writeText(text)
    if (!coming.renameTo(file)) throw FilesFailure("attn could not keep the draft")
  }

  fun texts(): List<String> =
    root.listFiles().orEmpty().flatMap { it.listFiles().orEmpty().asList() }.filter { it.extension == "json" }.map { it.readText() }

  fun openedAt(folder: String, at: Long) {
    if (!at(folder).setLastModified(at)) throw FilesFailure("attn could not note when the file was opened")
  }

  fun prune(pairings: Set<String>, openedBefore: Long) {
    for (pairing in root.listFiles().orEmpty()) {
      if (pairing.name !in pairings) pairing.deleteRecursively()
      else pairing.listFiles().orEmpty().filter { it.lastModified() < openedBefore }.forEach { it.deleteRecursively() }
    }
  }
}

class FilesFailure(message: String) : CodedException(message)
