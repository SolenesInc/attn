package codes.attn.files

import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.media.ExifInterface
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.util.Base64
import android.webkit.MimeTypeMap
import mil.nga.tiff.FieldTagType
import mil.nga.tiff.FileDirectory
import mil.nga.tiff.ImageWindow
import mil.nga.tiff.Rasters
import mil.nga.tiff.TiffReader
import mil.nga.tiff.util.TiffConstants
import java.io.File
import java.io.FileInputStream
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.util.Locale
import java.util.UUID
import java.util.concurrent.Executor
import kotlin.math.roundToInt

internal enum class PickMode(val value: String) {
  CHAT("chat"),
  ASK("ask");

  companion object {
    fun parse(raw: Any?): PickMode = when (raw) {
      "chat" -> CHAT
      "ask" -> ASK
      else -> throw FilesFailure("unsupported pick mode: $raw")
    }
  }
}

internal data class PickManyOptions(val max: Int, val mode: PickMode) {
  companion object {
    fun parse(map: Map<String, Any?>): PickManyOptions {
      val max = (map["max"] as? Number)?.toInt() ?: 0
      val mode = PickMode.parse(map["mode"])
      return PickManyOptions(max, mode)
    }
  }
}

internal data class PickOneOptions(val mode: PickMode) {
  companion object {
    fun parse(map: Map<String, Any?>): PickOneOptions = PickOneOptions(PickMode.parse(map["mode"]))
  }
}

internal data class PickedFile(
  val path: String,
  val uri: String,
  val name: String,
  val size: Long,
  val mediaType: String,
  val isImage: Boolean,
  val width: Int? = null,
  val height: Int? = null,
) {
  fun toMap(): Map<String, Any> {
    val map = mutableMapOf<String, Any>(
      "path" to path,
      "uri" to uri,
      "name" to name,
      "size" to size,
      "mediaType" to mediaType,
      "isImage" to isImage,
    )
    if (width != null && height != null) {
      map["width"] = width
      map["height"] = height
    }
    return map
  }
}

internal enum class RasterFormat(
  val mediaType: String,
  val fileExtension: String,
  val isWebSafe: Boolean,
) {
  PNG("image/png", "png", true),
  JPEG("image/jpeg", "jpg", true),
  WEBP("image/webp", "webp", true),
  GIF("image/gif", "gif", true),
  HEIC("image/heic", "heic", false),
  TIFF("image/tiff", "tiff", false),
  BMP("image/bmp", "bmp", false),
}

private data class ImageFacts(
  val rawWidth: Int,
  val rawHeight: Int,
  val orientation: Int,
) {
  val swapsAxes: Boolean
    get() = orientation == ExifInterface.ORIENTATION_ROTATE_90 ||
      orientation == ExifInterface.ORIENTATION_ROTATE_270 ||
      orientation == ExifInterface.ORIENTATION_TRANSPOSE ||
      orientation == ExifInterface.ORIENTATION_TRANSVERSE

  val isNormalOrientation: Boolean
    get() = orientation == ExifInterface.ORIENTATION_NORMAL ||
      orientation == ExifInterface.ORIENTATION_UNDEFINED

  val displayWidth: Int get() = if (swapsAxes) rawHeight else rawWidth
  val displayHeight: Int get() = if (swapsAxes) rawWidth else rawHeight
  val longestSide: Int get() = maxOf(displayWidth, displayHeight)
}

internal class Uploads(private val cacheRoot: File) {
  private val folder: File
    get() = File(cacheRoot, FOLDER_NAME).also { it.mkdirs() }

  fun fileFor(path: String): File {
    if (path.isEmpty() || path.contains('/') || path.contains('\\') || path == "." || path == "..") {
      throw FilesFailure("attn keeps no upload at $path")
    }
    return File(folder, path)
  }

  fun newTempFile(suffix: String = "tmp"): File =
    File(folder, "${UUID.randomUUID().toString().lowercase(Locale.US)}.$suffix")

  fun readChunk(path: String, offset: Int, length: Int): String {
    if (offset < 0 || length < 0) throw FilesFailure("invalid upload chunk range")
    val file = fileFor(path)
    if (!file.isFile) throw FilesFailure("upload file not found: $path")
    if (length == 0) return ""
    val total = file.length()
    if (offset.toLong() >= total) return ""
    val toRead = minOf(length.toLong(), total - offset.toLong()).toInt()
    val bytes = ByteArray(toRead)
    RandomAccessFile(file, "r").use { raf ->
      raf.seek(offset.toLong())
      raf.readFully(bytes)
    }
    return Base64.encodeToString(bytes, Base64.NO_WRAP)
  }

  fun remove(path: String) {
    val file = fileFor(path)
    if (file.exists() && !file.delete()) {
      throw FilesFailure("attn could not remove the upload")
    }
  }

  fun removeAll(items: List<PickedFile>) {
    for (item in items) {
      runCatching { remove(item.path) }
    }
  }

  fun stageContentUri(
    resolver: ContentResolver,
    uri: Uri,
    mode: PickMode,
    fallbackName: String? = null,
    hintMimeOverride: String? = null,
    allowFileFallback: Boolean = false,
  ): PickedFile {
    val meta = queryMeta(resolver, uri)
    val mime = hintMimeOverride ?: resolver.getType(uri)
    val resolvedName = sanitizeName(meta.name ?: fallbackName ?: inferName(uri, mime))
    if (meta.size != null && meta.size > MAX_FILE_BYTES) {
      throw FilesFailure(tooLargeMessage(resolvedName))
    }
    val tempFile = newTempFile()
    try {
      copyStreamWithLimit(resolver, uri, tempFile, resolvedName)
    } catch (error: Throwable) {
      tempFile.delete()
      throw error
    }
    return normalizeTempFile(tempFile, resolvedName, mime, mode, allowFileFallback)
  }

  fun normalizeTempFile(
    tempFile: File,
    name: String,
    hintMediaType: String?,
    mode: PickMode,
    allowFileFallback: Boolean = false,
  ): PickedFile {
    val cleanName = sanitizeName(name)
    val size = tempFile.length()
    if (size > MAX_FILE_BYTES) {
      tempFile.delete()
      throw FilesFailure(tooLargeMessage(cleanName))
    }

    val format = detectRasterFormat(tempFile, cleanName)
    if (format != null) {
      val tiffDir = if (format == RasterFormat.TIFF) openTiffDirectory(tempFile) else null
      val facts = readImageFacts(tempFile, format, tiffDir)
      if (facts != null) {
        return normalizeRaster(tempFile, format, facts, size, cleanName, hintMediaType, mode, tiffDir, allowFileFallback)
      }
    }

    if (!allowFileFallback) {
      tempFile.delete()
      throw FilesFailure("$cleanName could not be read as a picture.")
    }

    return stageAsFile(tempFile, cleanName, size, hintMediaType ?: format?.mediaType)
  }

  private fun stageAsFile(
    tempFile: File,
    name: String,
    size: Long,
    hintMediaType: String?,
  ): PickedFile {
    val mediaType = resolveNonImageMediaType(name, hintMediaType)
    val ext = safeExtension(name)
    val stagedName = if (ext.isEmpty()) uuid() else "${uuid()}.$ext"
    val finalFile = File(folder, stagedName)
    moveIntoPlace(tempFile, finalFile)
    return PickedFile(
      path = stagedName,
      uri = Uri.fromFile(finalFile).toString(),
      name = name,
      size = size,
      mediaType = mediaType,
      isImage = false,
    )
  }

  private fun normalizeRaster(
    tempFile: File,
    format: RasterFormat,
    facts: ImageFacts,
    size: Long,
    name: String,
    hintMediaType: String?,
    mode: PickMode,
    tiffDir: FileDirectory?,
    allowFileFallback: Boolean,
  ): PickedFile {
    val needsConversion: Boolean
    val targetMaxSide: Int

    when (mode) {
      PickMode.ASK -> {
        if (format.isWebSafe) {
          needsConversion = false
          targetMaxSide = facts.longestSide
        } else {
          needsConversion = true
          val factor = ASK_HALVINGS.firstOrNull { facts.longestSide / it <= ASK_CONVERT_MAX_SIDE } ?: 8
          targetMaxSide = maxOf(1, facts.longestSide / factor)
        }
      }
      PickMode.CHAT -> {
        val exceedsBounds = facts.longestSide > CHAT_MAX_IMAGE_SIDE || size > CHAT_MAX_IMAGE_BYTES
        val rotatedJpeg = format == RasterFormat.JPEG && !facts.isNormalOrientation
        if (format.isWebSafe && !exceedsBounds && !rotatedJpeg) {
          needsConversion = false
          targetMaxSide = facts.longestSide
        } else {
          needsConversion = true
          targetMaxSide = minOf(facts.longestSide, CHAT_MAX_IMAGE_SIDE)
        }
      }
    }

    if (!needsConversion) {
      val stagedName = "${uuid()}.${format.fileExtension}"
      val finalFile = File(folder, stagedName)
      moveIntoPlace(tempFile, finalFile)
      return PickedFile(
        path = stagedName,
        uri = Uri.fromFile(finalFile).toString(),
        name = name,
        size = size,
        mediaType = format.mediaType,
        isImage = true,
        width = facts.displayWidth,
        height = facts.displayHeight,
      )
    }

    val decoded = decodeUprightScaled(tempFile, format, facts, targetMaxSide, tiffDir)
    if (decoded == null) {
      if (allowFileFallback) {
        return stageAsFile(tempFile, name, size, hintMediaType ?: format.mediaType)
      }
      tempFile.delete()
      throw FilesFailure("$name could not be read as a picture.")
    }

    try {
      val opaque = flattenAlphaOnWhiteIfNeeded(decoded)
      try {
        val outputName = jpegDisplayName(name)
        return writeNormalizedJpeg(opaque, outputName, mode)
      } finally {
        if (opaque !== decoded) opaque.recycle()
      }
    } finally {
      decoded.recycle()
      tempFile.delete()
    }
  }

  private fun writeNormalizedJpeg(bitmap: Bitmap, name: String, mode: PickMode): PickedFile {
    val qualities = if (mode == PickMode.CHAT) CHAT_JPEG_QUALITIES else listOf(ASK_JPEG_QUALITY)
    val stagedName = "${uuid()}.jpg"
    val finalFile = File(folder, stagedName)
    var lastSize = 0L

    for (quality in qualities) {
      finalFile.delete()
      val ok = FileOutputStream(finalFile).use { out ->
        bitmap.compress(Bitmap.CompressFormat.JPEG, quality, out)
      }
      if (!ok) {
        finalFile.delete()
        throw FilesFailure("$name could not be saved as a JPEG.")
      }
      lastSize = finalFile.length()
      if (mode == PickMode.ASK || lastSize <= CHAT_MAX_IMAGE_BYTES) break
    }

    if (lastSize > MAX_FILE_BYTES) {
      finalFile.delete()
      throw FilesFailure(tooLargeMessage(name))
    }

    return PickedFile(
      path = stagedName,
      uri = Uri.fromFile(finalFile).toString(),
      name = name,
      size = lastSize,
      mediaType = "image/jpeg",
      isImage = true,
      width = bitmap.width,
      height = bitmap.height,
    )
  }

  private fun decodeUprightScaled(
    file: File,
    format: RasterFormat,
    facts: ImageFacts,
    targetMaxSide: Int,
    tiffDir: FileDirectory?,
  ): Bitmap? {
    val viaDecoder = runCatching {
      val source = ImageDecoder.createSource(file)
      ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        val w = info.size.width
        val h = info.size.height
        val longest = maxOf(w, h)
        if (longest > targetMaxSide) {
          val scale = targetMaxSide.toDouble() / longest.toDouble()
          val tw = maxOf(1, (w * scale).roundToInt())
          val th = maxOf(1, (h * scale).roundToInt())
          decoder.setTargetSize(tw, th)
        }
      }
    }.getOrNull()
    if (viaDecoder != null) return viaDecoder

    if (format == RasterFormat.TIFF && tiffDir != null) {
      val rawTiff = decodeTiffBitmap(tiffDir, targetMaxSide)
      if (rawTiff != null) {
        val oriented = applyExifOrientation(rawTiff, facts.orientation)
        if (oriented !== rawTiff) rawTiff.recycle()
        return oriented
      }
      return null
    }

    return decodeFallbackBitmapFactory(file, facts, targetMaxSide)
  }

  private fun openTiffDirectory(file: File): FileDirectory? = runCatching {
    TiffReader.readTiff(file, false).fileDirectory
  }.getOrNull()

  private fun decodeTiffBitmap(directory: FileDirectory, targetMaxSide: Int): Bitmap? = runCatching {
    val width = directory.imageWidth?.toInt() ?: return null
    val height = directory.imageHeight?.toInt() ?: return null
    if (width <= 0 || height <= 0 || width > TIFF_MAX_DIM || height > TIFF_MAX_DIM) return null
    val photometric = directory.photometricInterpretation ?: TiffConstants.PHOTOMETRIC_INTERPRETATION_RGB
    if (photometric !in setOf(
        TiffConstants.PHOTOMETRIC_INTERPRETATION_WHITE_IS_ZERO,
        TiffConstants.PHOTOMETRIC_INTERPRETATION_BLACK_IS_ZERO,
        TiffConstants.PHOTOMETRIC_INTERPRETATION_RGB,
        TiffConstants.PHOTOMETRIC_INTERPRETATION_PALETTE,
      )
    ) return null
    val spp = directory.samplesPerPixel
    if (photometric == TiffConstants.PHOTOMETRIC_INTERPRETATION_RGB && spp < 3) return null
    val bpsList = directory.bitsPerSample
    val bps = bpsList?.firstOrNull() ?: 8
    if ((bps != 8 && bps != 16) || (bpsList != null && bpsList.any { it != bps })) return null
    val colorMap = if (photometric == TiffConstants.PHOTOMETRIC_INTERPRETATION_PALETTE) {
      directory.colorMap?.takeIf { it.size >= 3 } ?: return null
    } else null
    val extraSample = directory.getIntegerListEntryValue(FieldTagType.ExtraSamples)?.firstOrNull()
      ?: TiffConstants.EXTRA_SAMPLES_UNSPECIFIED
    val premultiplied = extraSample == TiffConstants.EXTRA_SAMPLES_ASSOCIATED_ALPHA
    val hasAlpha = (photometric == TiffConstants.PHOTOMETRIC_INTERPRETATION_RGB && spp >= 4) ||
      ((photometric == TiffConstants.PHOTOMETRIC_INTERPRETATION_WHITE_IS_ZERO ||
        photometric == TiffConstants.PHOTOMETRIC_INTERPRETATION_BLACK_IS_ZERO) && spp >= 2)

    val longest = maxOf(width, height)
    val scale = if (longest > targetMaxSide) targetMaxSide.toDouble() / longest.toDouble() else 1.0
    val dstW = maxOf(1, (width * scale).roundToInt())
    val dstH = maxOf(1, (height * scale).roundToInt())
    val srcXMap = IntArray(dstW) { tx -> ((tx.toLong() * width) / dstW).toInt().coerceIn(0, width - 1) }
    val rowPixels = IntArray(dstW)
    val bitmap = Bitmap.createBitmap(dstW, dstH, Bitmap.Config.ARGB_8888)
    bitmap.setHasAlpha(hasAlpha)

    try {
      val bytesPerRow = maxOf(1L, width.toLong() * spp.toLong() * (bps / 8).toLong())
      val maxBandRows = (TIFF_MAX_BAND_BYTES / bytesPerRow).toInt().coerceAtLeast(1)
      val bandRows = (directory.rowsPerStrip?.toInt() ?: maxBandRows).coerceIn(1, maxBandRows)
      var nextDstY = 0
      var bandStart = 0
      while (bandStart < height && nextDstY < dstH) {
        val bandEnd = minOf(height, bandStart + bandRows)
        val firstDstY = nextDstY
        while (nextDstY < dstH) {
          val srcY = ((nextDstY.toLong() * height) / dstH).toInt().coerceIn(0, height - 1)
          if (srcY >= bandEnd) break
          nextDstY++
        }
        if (firstDstY < nextDstY) {
          val rasters = directory.readRasters(ImageWindow(0, bandStart, width, bandEnd))
          for (ty in firstDstY until nextDstY) {
            val srcY = ((ty.toLong() * height) / dstH).toInt().coerceIn(bandStart, bandEnd - 1)
            val localY = srcY - bandStart
            fillTiffRow(rasters, localY, photometric, spp, bps, premultiplied, colorMap, srcXMap, rowPixels)
            bitmap.setPixels(rowPixels, 0, dstW, 0, ty, dstW, 1)
          }
        }
        bandStart = bandEnd
      }
      bitmap
    } catch (error: Throwable) {
      bitmap.recycle()
      throw error
    }
  }.getOrNull()

  private fun fillTiffRow(
    rasters: Rasters,
    y: Int,
    photometric: Int,
    spp: Int,
    bps: Int,
    premultiplied: Boolean,
    colorMap: List<Int>?,
    srcXMap: IntArray,
    outPixels: IntArray,
  ) {
    val planes = rasters.sampleValues
    val rowBase = y * rasters.width
    val bytesPerSample = bps / 8
    val shift = if (bps == 16) 8 else 0
    val paletteSize = (colorMap?.size ?: 0) / 3

    fun sample8(band: Int, x: Int): Int {
      if (planes != null && band < planes.size) {
        val buf = planes[band]
        val pos = (rowBase + x) * bytesPerSample
        return if (bytesPerSample == 1) {
          buf.get(pos).toInt() and 0xFF
        } else {
          (buf.getShort(pos).toInt() ushr 8) and 0xFF
        }
      }
      return (rasters.getPixelSample(band, x, y).toInt() ushr shift) and 0xFF
    }

    for (i in srcXMap.indices) {
      val x = srcXMap[i]
      outPixels[i] = when (photometric) {
        TiffConstants.PHOTOMETRIC_INTERPRETATION_RGB -> {
          val r = sample8(0, x)
          val g = sample8(1, x)
          val b = sample8(2, x)
          if (spp >= 4) {
            val a = sample8(3, x)
            if (premultiplied && a in 1..254) {
              Color.argb(
                a,
                minOf(255, (r * 255 + a / 2) / a),
                minOf(255, (g * 255 + a / 2) / a),
                minOf(255, (b * 255 + a / 2) / a),
              )
            } else {
              Color.argb(a, r, g, b)
            }
          } else {
            Color.rgb(r, g, b)
          }
        }
        TiffConstants.PHOTOMETRIC_INTERPRETATION_WHITE_IS_ZERO,
        TiffConstants.PHOTOMETRIC_INTERPRETATION_BLACK_IS_ZERO -> {
          val raw = sample8(0, x)
          val v = if (photometric == TiffConstants.PHOTOMETRIC_INTERPRETATION_WHITE_IS_ZERO) 255 - raw else raw
          if (spp >= 2) {
            val a = sample8(1, x)
            Color.argb(a, v, v, v)
          } else {
            Color.rgb(v, v, v)
          }
        }
        TiffConstants.PHOTOMETRIC_INTERPRETATION_PALETTE -> {
          val idx = sample8(0, x).coerceIn(0, paletteSize - 1)
          val r = (colorMap!![idx] ushr 8) and 0xFF
          val g = (colorMap[paletteSize + idx] ushr 8) and 0xFF
          val b = (colorMap[2 * paletteSize + idx] ushr 8) and 0xFF
          Color.rgb(r, g, b)
        }
        else -> Color.BLACK
      }
    }
  }

  private fun decodeFallbackBitmapFactory(file: File, facts: ImageFacts, targetMaxSide: Int): Bitmap? {
    var sampleSize = 1
    while (facts.longestSide / (sampleSize * 2) >= targetMaxSide) {
      sampleSize *= 2
    }
    val opts = BitmapFactory.Options().apply { inSampleSize = sampleSize }
    val raw = BitmapFactory.decodeFile(file.absolutePath, opts) ?: return null
    val oriented = applyExifOrientation(raw, facts.orientation)
    if (oriented !== raw) raw.recycle()
    val longest = maxOf(oriented.width, oriented.height)
    if (longest <= targetMaxSide) return oriented
    val scale = targetMaxSide.toDouble() / longest.toDouble()
    val tw = maxOf(1, (oriented.width * scale).roundToInt())
    val th = maxOf(1, (oriented.height * scale).roundToInt())
    val scaled = Bitmap.createScaledBitmap(oriented, tw, th, true)
    if (scaled !== oriented) oriented.recycle()
    return scaled
  }

  private fun applyExifOrientation(bitmap: Bitmap, orientation: Int): Bitmap {
    val matrix = Matrix()
    when (orientation) {
      ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> matrix.setScale(-1f, 1f)
      ExifInterface.ORIENTATION_ROTATE_180 -> matrix.setRotate(180f)
      ExifInterface.ORIENTATION_FLIP_VERTICAL -> {
        matrix.setRotate(180f)
        matrix.postScale(-1f, 1f)
      }
      ExifInterface.ORIENTATION_TRANSPOSE -> {
        matrix.setRotate(90f)
        matrix.postScale(-1f, 1f)
      }
      ExifInterface.ORIENTATION_ROTATE_90 -> matrix.setRotate(90f)
      ExifInterface.ORIENTATION_TRANSVERSE -> {
        matrix.setRotate(-90f)
        matrix.postScale(-1f, 1f)
      }
      ExifInterface.ORIENTATION_ROTATE_270 -> matrix.setRotate(-90f)
      else -> return bitmap
    }
    return Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
  }

  private fun flattenAlphaOnWhiteIfNeeded(bitmap: Bitmap): Bitmap {
    if (!bitmap.hasAlpha()) return bitmap
    val opaque = Bitmap.createBitmap(bitmap.width, bitmap.height, Bitmap.Config.ARGB_8888)
    val canvas = Canvas(opaque)
    canvas.drawColor(Color.WHITE)
    canvas.drawBitmap(bitmap, 0f, 0f, null)
    return opaque
  }

  private fun detectRasterFormat(file: File, name: String): RasterFormat? {
    if (name.lowercase(Locale.US).endsWith(".svg")) return null
    val header = ByteArray(32)
    val count = runCatching {
      FileInputStream(file).use { it.read(header) }
    }.getOrDefault(0)
    if (count < 4) return null

    if (count >= 8 &&
      header[0] == 0x89.toByte() && header[1] == 0x50.toByte() &&
      header[2] == 0x4E.toByte() && header[3] == 0x47.toByte() &&
      header[4] == 0x0D.toByte() && header[5] == 0x0A.toByte() &&
      header[6] == 0x1A.toByte() && header[7] == 0x0A.toByte()
    ) return RasterFormat.PNG

    if (header[0] == 0xFF.toByte() && header[1] == 0xD8.toByte() && header[2] == 0xFF.toByte()) {
      return RasterFormat.JPEG
    }

    if (count >= 6 &&
      header[0] == 'G'.code.toByte() && header[1] == 'I'.code.toByte() && header[2] == 'F'.code.toByte() &&
      header[3] == '8'.code.toByte() && (header[4] == '7'.code.toByte() || header[4] == '9'.code.toByte()) &&
      header[5] == 'a'.code.toByte()
    ) return RasterFormat.GIF

    if (count >= 12 &&
      header[0] == 'R'.code.toByte() && header[1] == 'I'.code.toByte() &&
      header[2] == 'F'.code.toByte() && header[3] == 'F'.code.toByte() &&
      header[8] == 'W'.code.toByte() && header[9] == 'E'.code.toByte() &&
      header[10] == 'B'.code.toByte() && header[11] == 'P'.code.toByte()
    ) return RasterFormat.WEBP

    if (count >= 12 &&
      header[4] == 'f'.code.toByte() && header[5] == 't'.code.toByte() &&
      header[6] == 'y'.code.toByte() && header[7] == 'p'.code.toByte()
    ) {
      val brand = String(header, 8, 4, Charsets.US_ASCII)
      if (brand in HEIF_BRANDS) return RasterFormat.HEIC
      var pos = 16
      while (pos + 4 <= count) {
        val compat = String(header, pos, 4, Charsets.US_ASCII)
        if (compat in HEIF_BRANDS) return RasterFormat.HEIC
        pos += 4
      }
    }

    if ((header[0] == 0x49.toByte() && header[1] == 0x49.toByte() && header[2] == 0x2A.toByte() && header[3] == 0x00.toByte()) ||
      (header[0] == 0x4D.toByte() && header[1] == 0x4D.toByte() && header[2] == 0x00.toByte() && header[3] == 0x2A.toByte())
    ) return RasterFormat.TIFF

    if (count >= 18 && file.length() >= 26 &&
      header[0] == 'B'.code.toByte() && header[1] == 'M'.code.toByte() &&
      header[6] == 0.toByte() && header[7] == 0.toByte() &&
      header[8] == 0.toByte() && header[9] == 0.toByte()
    ) {
      val dibSize = (header[14].toInt() and 0xFF) or
        ((header[15].toInt() and 0xFF) shl 8) or
        ((header[16].toInt() and 0xFF) shl 16) or
        ((header[17].toInt() and 0xFF) shl 24)
      if (dibSize in BMP_DIB_SIZES) return RasterFormat.BMP
    }

    return null
  }

  private fun readImageFacts(file: File, format: RasterFormat, tiffDir: FileDirectory?): ImageFacts? {
    val orientation = runCatching {
      ExifInterface(file).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
    }.getOrDefault(ExifInterface.ORIENTATION_NORMAL)

    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.absolutePath, bounds)
    if (bounds.outWidth > 0 && bounds.outHeight > 0) {
      return ImageFacts(bounds.outWidth, bounds.outHeight, orientation)
    }

    if (format == RasterFormat.TIFF && tiffDir != null) {
      val w = tiffDir.imageWidth?.toInt() ?: 0
      val h = tiffDir.imageHeight?.toInt() ?: 0
      if (w > 0 && h > 0) {
        val tiffOrient = tiffDir.getIntegerEntryValue(FieldTagType.Orientation) ?: orientation
        return ImageFacts(w, h, tiffOrient)
      }
    }

    if (format == RasterFormat.HEIC || format == RasterFormat.TIFF || format == RasterFormat.WEBP) {
      val probed = runCatching {
        var w = 0
        var h = 0
        val source = ImageDecoder.createSource(file)
        val bmp = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
          w = info.size.width
          h = info.size.height
          decoder.setTargetSize(1, 1)
        }
        bmp.recycle()
        if (w > 0 && h > 0) ImageFacts(w, h, ExifInterface.ORIENTATION_NORMAL) else null
      }.getOrNull()
      if (probed != null) return probed
    }

    return null
  }

  private fun copyStreamWithLimit(resolver: ContentResolver, uri: Uri, dest: File, name: String) {
    val input = resolver.openInputStream(uri)
      ?: throw FilesFailure("$name could not be opened.")
    input.use { stream ->
      FileOutputStream(dest).use { out ->
        val buffer = ByteArray(64 * 1024)
        var total = 0L
        while (true) {
          val read = stream.read(buffer)
          if (read <= 0) break
          total += read
          if (total > MAX_FILE_BYTES) {
            throw FilesFailure(tooLargeMessage(name))
          }
          out.write(buffer, 0, read)
        }
      }
    }
  }

  private data class ContentMeta(val name: String?, val size: Long?)

  private fun queryMeta(resolver: ContentResolver, uri: Uri): ContentMeta {
    var name: String? = null
    var size: Long? = null
    runCatching {
      resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { cursor ->
        if (cursor.moveToFirst()) {
          val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
          if (nameIdx >= 0 && !cursor.isNull(nameIdx)) name = cursor.getString(nameIdx)
          val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
          if (sizeIdx >= 0 && !cursor.isNull(sizeIdx)) size = cursor.getLong(sizeIdx)
        }
      }
    }
    return ContentMeta(name, size)
  }

  private fun inferName(uri: Uri, mime: String?): String {
    val last = uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() } ?: "file"
    if (last.contains('.')) return last
    val ext = mime?.let { MimeTypeMap.getSingleton().getExtensionFromMimeType(it) }
    return if (ext.isNullOrEmpty()) last else "$last.$ext"
  }

  private fun resolveNonImageMediaType(name: String, hint: String?): String {
    val ext = name.substringAfterLast('.', "").lowercase(Locale.US)
    if (ext == "svg") return "image/svg+xml"
    if (!hint.isNullOrBlank() && hint != "application/octet-stream") return hint
    if (ext.isNotEmpty()) {
      val mapped = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
      if (!mapped.isNullOrBlank()) return mapped
    }
    return "application/octet-stream"
  }

  private fun moveIntoPlace(from: File, to: File) {
    if (from.renameTo(to)) return
    try {
      from.copyTo(to, overwrite = true)
    } finally {
      from.delete()
    }
  }

  private fun sanitizeName(raw: String): String {
    val cleaned = raw.replace('/', '_').replace('\u0000', '_').trimStart('.')
    return cleaned.ifEmpty { "file" }
  }

  private fun safeExtension(name: String): String {
    val dot = name.lastIndexOf('.')
    if (dot < 0 || dot == name.length - 1) return ""
    val ext = name.substring(dot + 1).lowercase(Locale.US)
    if (ext.length > 16 || !ext.all { it in 'a'..'z' || it in '0'..'9' }) return ""
    return ext
  }

  private fun jpegDisplayName(name: String): String {
    val ext = name.substringAfterLast('.', "").lowercase(Locale.US)
    if (ext == "jpg" || ext == "jpeg") return name
    val stem = name.substringBeforeLast('.', name)
    return if (stem.isEmpty()) "image.jpg" else "$stem.jpg"
  }

  private fun uuid(): String = UUID.randomUUID().toString().lowercase(Locale.US)

  private fun tooLargeMessage(name: String): String =
    "$name is larger than 50 MB, the most that attn can send."

  companion object {
    const val FOLDER_NAME = "uploads"
    const val MAX_FILE_BYTES = 50L * 1024L * 1024L
    const val CHAT_MAX_IMAGE_SIDE = 2048
    const val CHAT_MAX_IMAGE_BYTES = 4L * 1024L * 1024L
    const val ASK_CONVERT_MAX_SIDE = 4096
    const val ASK_JPEG_QUALITY = 90
    val CHAT_JPEG_QUALITIES = listOf(85, 70, 50)
    val ASK_HALVINGS = listOf(1, 2, 4, 8)
    val TIFF_MAX_DIM = ASK_CONVERT_MAX_SIDE * ASK_HALVINGS.max()
    private const val TIFF_MAX_BAND_BYTES = CHAT_MAX_IMAGE_BYTES
    private val HEIF_BRANDS = setOf("heic", "heix", "hevc", "hevx", "mif1", "msf1", "heif")
    private val BMP_DIB_SIZES = setOf(12, 40, 52, 56, 64, 108, 124)
  }
}

internal object PasteboardPhoto {
  internal data class ClipCandidate(val uri: Uri, val mimeType: String?)

  fun readPrimaryImageCandidate(context: Context): ClipCandidate? {
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    val clip = clipboard?.primaryClip
    if (clip == null || clip.itemCount == 0) return null
    val desc = clip.description
    val descHasRasterImage = desc != null && (0 until desc.mimeTypeCount).any { idx ->
      val mime = desc.getMimeType(idx)
      mime.startsWith("image/") && mime != "image/svg+xml"
    }
    for (i in 0 until clip.itemCount) {
      val uri = clip.getItemAt(i)?.uri ?: continue
      val resolvedMime = runCatching { context.contentResolver.getType(uri) }.getOrNull()
      if (resolvedMime == "image/svg+xml") continue
      val isImageHint = resolvedMime?.startsWith("image/") == true ||
        ((resolvedMime == null || resolvedMime == "application/octet-stream") && descHasRasterImage)
      if (isImageHint) return ClipCandidate(uri, resolvedMime)
    }
    return null
  }

  fun stageCandidate(context: Context, uploads: Uploads, candidate: ClipCandidate, mode: PickMode): PickedFile? {
    val staged = try {
      uploads.stageContentUri(
        resolver = context.contentResolver,
        uri = candidate.uri,
        mode = mode,
        fallbackName = "pasted-image",
        hintMimeOverride = candidate.mimeType,
      )
    } catch (_: FileNotFoundException) {
      return null
    } catch (error: SecurityException) {
      throw FilesFailure("attn could not read the image from the clipboard: ${error.message ?: "permission denied"}")
    }
    if (!staged.isImage) {
      runCatching { uploads.remove(staged.path) }
      return null
    }
    return staged
  }

  fun pasteAsync(
    context: Context,
    uploads: Uploads,
    mode: PickMode,
    worker: Executor,
    onResult: (Result<PickedFile?>) -> Unit,
  ) {
    val readAndStage = {
      val candidateResult = runCatching { readPrimaryImageCandidate(context) }
      candidateResult.fold(
        onSuccess = { candidate ->
          if (candidate == null) {
            onResult(Result.success(null))
          } else {
            try {
              worker.execute {
                onResult(runCatching { stageCandidate(context, uploads, candidate, mode) })
              }
            } catch (error: Throwable) {
              onResult(Result.failure(error))
            }
          }
        },
        onFailure = { error -> onResult(Result.failure(error)) },
      )
    }
    if (Looper.myLooper() == Looper.getMainLooper()) {
      readAndStage()
    } else if (!Handler(Looper.getMainLooper()).post(readAndStage)) {
      onResult(Result.failure(FilesFailure("attn could not reach the clipboard on the main thread")))
    }
  }
}
