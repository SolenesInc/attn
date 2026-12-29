package codes.attn.files

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.MediaStore
import androidx.core.content.FileProvider
import expo.modules.kotlin.Promise
import expo.modules.kotlin.events.OnActivityResultPayload
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.Executors

class SavedFiles : FileProvider()

private const val REQUEST_PICK_PHOTOS = 0x4175
private const val REQUEST_TAKE_PHOTO = 0x4176
private const val REQUEST_PICK_FILES = 0x4177

private sealed class PendingPick(val requestCode: Int, val promise: Promise) {
  class Photos(val max: Int, val mode: PickMode, promise: Promise) : PendingPick(REQUEST_PICK_PHOTOS, promise)
  class Camera(val captureFile: File, val mode: PickMode, promise: Promise) : PendingPick(REQUEST_TAKE_PHOTO, promise)
  class Files(val max: Int, val mode: PickMode, promise: Promise) : PendingPick(REQUEST_PICK_FILES, promise)
}

class AttnFilesModule : Module() {
  private val context: Context
    get() = appContext.reactContext ?: throw FilesFailure("attn is not running")
  private val activity
    get() = appContext.currentActivity ?: throw FilesFailure("attn has no screen to show the file on")
  private val saved
    get() = Saved(File(context.cacheDir, "attn-files"))
  private val uploads
    get() = Uploads(File(context.cacheDir, "attn-files"))
  private val drafts
    get() = Saved(File(context.noBackupFilesDir, "attn-drafts"))
  private val worker = Executors.newSingleThreadExecutor()
  private val pickLock = Any()
  private var pendingPick: PendingPick? = null

  override fun definition() = ModuleDefinition {
    Name("AttnFiles")

    OnDestroy {
      cancelPendingPick()
      worker.shutdown()
    }

    OnActivityResult { _, payload -> handleActivityResult(payload) }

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

    AsyncFunction("pickPhotos") { options: Map<String, Any?>, promise: Promise ->
      startPickPhotos(PickManyOptions.parse(options), promise)
    }

    AsyncFunction("takePhoto") { options: Map<String, Any?>, promise: Promise ->
      startTakePhoto(PickOneOptions.parse(options), promise)
    }

    AsyncFunction("pickFiles") { options: Map<String, Any?>, promise: Promise ->
      startPickFiles(PickManyOptions.parse(options), promise)
    }

    AsyncFunction("pastePhoto") { options: Map<String, Any?>, promise: Promise ->
      startPastePhoto(PickOneOptions.parse(options), promise)
    }

    AsyncFunction("readUploadChunk") { path: String, offset: Int, length: Int ->
      uploads.readChunk(path, offset, length)
    }

    Function("removeUpload") { path: String ->
      uploads.remove(path)
    }
  }

  private fun shared(path: String): Uri = FileProvider.getUriForFile(context, "${context.packageName}.files", saved.at(path))

  private fun startPastePhoto(options: PickOneOptions, promise: Promise) {
    val appContextRef = try {
      context
    } catch (error: FilesFailure) {
      promise.reject(error)
      return
    }
    val clipContext = appContext.currentActivity ?: appContextRef
    val uploadsRef = Uploads(File(appContextRef.cacheDir, "attn-files"))
    PasteboardPhoto.pasteAsync(clipContext, uploadsRef, options.mode, worker) { result ->
      result.fold(
        onSuccess = { staged -> promise.resolve(staged?.toMap()) },
        onFailure = { error -> promise.reject(FilesFailure.wrapping(error)) },
      )
    }
  }

  private fun startPickPhotos(options: PickManyOptions, promise: Promise) {
    if (options.max < 0) {
      promise.reject(FilesFailure("max must not be negative"))
      return
    }
    val host = try {
      activity
    } catch (error: FilesFailure) {
      promise.reject(error)
      return
    }
    val pending = PendingPick.Photos(options.max, options.mode, promise)
    if (!claimPick(pending)) {
      promise.reject(FilesFailure("a picker is already open"))
      return
    }
    val platformLimit = MediaStore.getPickImagesMaxLimit()
    val intent = Intent(MediaStore.ACTION_PICK_IMAGES).apply {
      type = "image/*"
      val limit = when {
        options.max == 0 -> platformLimit
        options.max > 1 -> minOf(options.max, platformLimit)
        else -> 1
      }
      if (limit > 1) putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, limit)
    }
    launchPicker(host, intent, pending, "this device has no photo picker")
  }

  private fun startTakePhoto(options: PickOneOptions, promise: Promise) {
    val host = try {
      activity
    } catch (error: FilesFailure) {
      promise.reject(error)
      return
    }
    val captureFile = try {
      uploads.newTempFile("capture.jpg")
    } catch (error: Throwable) {
      promise.reject(FilesFailure.wrapping(error))
      return
    }
    val captureUri = try {
      FileProvider.getUriForFile(context, "${context.packageName}.files", captureFile)
    } catch (error: Throwable) {
      captureFile.delete()
      promise.reject(FilesFailure.wrapping(error))
      return
    }
    val pending = PendingPick.Camera(captureFile, options.mode, promise)
    if (!claimPick(pending)) {
      captureFile.delete()
      promise.reject(FilesFailure("a picker is already open"))
      return
    }
    val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE).apply {
      putExtra(MediaStore.EXTRA_OUTPUT, captureUri)
      clipData = ClipData.newRawUri(null, captureUri)
      addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    launchPicker(host, intent, pending, "this device has no camera") {
      captureFile.delete()
    }
  }

  private fun startPickFiles(options: PickManyOptions, promise: Promise) {
    if (options.max < 0) {
      promise.reject(FilesFailure("max must not be negative"))
      return
    }
    val host = try {
      activity
    } catch (error: FilesFailure) {
      promise.reject(error)
      return
    }
    val pending = PendingPick.Files(options.max, options.mode, promise)
    if (!claimPick(pending)) {
      promise.reject(FilesFailure("a picker is already open"))
      return
    }
    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
      addCategory(Intent.CATEGORY_OPENABLE)
      type = "*/*"
      putExtra(Intent.EXTRA_ALLOW_MULTIPLE, options.max != 1)
    }
    launchPicker(host, intent, pending, "this device has no file picker")
  }

  private fun launchPicker(
    host: Activity,
    intent: Intent,
    pending: PendingPick,
    missingMessage: String,
    onFailure: () -> Unit = {},
  ) {
    host.runOnUiThread {
      try {
        @Suppress("DEPRECATION")
        host.startActivityForResult(intent, pending.requestCode)
      } catch (_: ActivityNotFoundException) {
        releasePick(pending)
        onFailure()
        pending.promise.reject(FilesFailure(missingMessage))
      } catch (error: Throwable) {
        releasePick(pending)
        onFailure()
        pending.promise.reject(FilesFailure.wrapping(error))
      }
    }
  }

  private fun handleActivityResult(payload: OnActivityResultPayload) {
    val pending = takePick(payload.requestCode) ?: return
    val appContextRef = try {
      context
    } catch (error: FilesFailure) {
      if (pending is PendingPick.Camera) pending.captureFile.delete()
      pending.promise.reject(error)
      return
    }
    val uploadsRef = Uploads(File(appContextRef.cacheDir, "attn-files"))

    when (pending) {
      is PendingPick.Camera -> {
        if (payload.resultCode != Activity.RESULT_OK || !pending.captureFile.isFile || pending.captureFile.length() == 0L) {
          pending.captureFile.delete()
          pending.promise.resolve(null)
          return
        }
        worker.execute {
          try {
            val staged = uploadsRef.normalizeTempFile(
              tempFile = pending.captureFile,
              name = "photo.jpg",
              hintMediaType = "image/jpeg",
              mode = pending.mode,
            )
            pending.promise.resolve(staged.toMap())
          } catch (error: Throwable) {
            pending.captureFile.delete()
            pending.promise.reject(FilesFailure.wrapping(error))
          }
        }
      }

      is PendingPick.Photos -> {
        val intent = payload.data
        if (payload.resultCode != Activity.RESULT_OK || intent == null) {
          pending.promise.resolve(emptyList<Map<String, Any>>())
          return
        }
        val uris = extractUris(intent, pending.max)
        if (uris.isEmpty()) {
          pending.promise.resolve(emptyList<Map<String, Any>>())
          return
        }
        worker.execute {
          stageContentUris(appContextRef, uploadsRef, uris, pending.mode, allowFileFallback = false, pending.promise)
        }
      }

      is PendingPick.Files -> {
        val intent = payload.data
        if (payload.resultCode != Activity.RESULT_OK || intent == null) {
          pending.promise.resolve(emptyList<Map<String, Any>>())
          return
        }
        val uris = extractUris(intent, pending.max)
        if (uris.isEmpty()) {
          pending.promise.resolve(emptyList<Map<String, Any>>())
          return
        }
        worker.execute {
          stageContentUris(appContextRef, uploadsRef, uris, pending.mode, allowFileFallback = true, pending.promise)
        }
      }
    }
  }

  private fun stageContentUris(
    appContextRef: Context,
    uploadsRef: Uploads,
    uris: List<Uri>,
    mode: PickMode,
    allowFileFallback: Boolean,
    promise: Promise,
  ) {
    val staged = mutableListOf<PickedFile>()
    try {
      for (uri in uris) {
        staged += uploadsRef.stageContentUri(
          resolver = appContextRef.contentResolver,
          uri = uri,
          mode = mode,
          allowFileFallback = allowFileFallback,
        )
      }
      promise.resolve(staged.map { it.toMap() })
    } catch (error: Throwable) {
      uploadsRef.removeAll(staged)
      promise.reject(FilesFailure.wrapping(error))
    }
  }

  private fun extractUris(intent: Intent, max: Int): List<Uri> {
    val clip = intent.clipData
    if (clip != null && clip.itemCount > 0) {
      val count = if (max > 0) minOf(clip.itemCount, max) else clip.itemCount
      val list = ArrayList<Uri>(count)
      for (i in 0 until count) {
        clip.getItemAt(i)?.uri?.let { list += it }
      }
      return list
    }
    val single = listOfNotNull(intent.data)
    return if (max > 0) single.take(max) else single
  }

  private fun claimPick(pending: PendingPick): Boolean = synchronized(pickLock) {
    if (pendingPick != null) return false
    pendingPick = pending
    true
  }

  private fun releasePick(pending: PendingPick) = synchronized(pickLock) {
    if (pendingPick === pending) pendingPick = null
  }

  private fun takePick(requestCode: Int): PendingPick? = synchronized(pickLock) {
    val current = pendingPick
    if (current != null && current.requestCode == requestCode) {
      pendingPick = null
      current
    } else {
      null
    }
  }

  private fun cancelPendingPick() {
    val current = synchronized(pickLock) {
      pendingPick.also { pendingPick = null }
    } ?: return
    if (current is PendingPick.Camera) {
      current.captureFile.delete()
      current.promise.resolve(null)
    } else {
      current.promise.resolve(emptyList<Map<String, Any>>())
    }
  }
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
    for (entry in root.listFiles().orEmpty()) {
      when {
        entry.name == Uploads.FOLDER_NAME ->
          entry.listFiles().orEmpty().filter { it.lastModified() < openedBefore }.forEach { it.deleteRecursively() }
        entry.name !in pairings -> entry.deleteRecursively()
        else ->
          entry.listFiles().orEmpty().filter { it.lastModified() < openedBefore }.forEach { it.deleteRecursively() }
      }
    }
  }
}

class FilesFailure(message: String) : CodedException(message) {
  companion object {
    fun wrapping(error: Throwable): CodedException =
      error as? CodedException ?: FilesFailure(error.message ?: error.toString())
  }
}
