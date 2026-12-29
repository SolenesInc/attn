package codes.attn.files

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.media.ExifInterface
import android.net.Uri
import android.util.Base64
import androidx.core.content.FileProvider
import androidx.test.platform.app.InstrumentationRegistry
import mil.nga.tiff.FileDirectory
import mil.nga.tiff.Rasters
import mil.nga.tiff.TIFFImage
import mil.nga.tiff.TiffWriter
import mil.nga.tiff.util.TiffConstants
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.util.concurrent.CompletableFuture
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class AttnFilesPickersTest {
  private val context
    get() = InstrumentationRegistry.getInstrumentation().targetContext
  private val testContext
    get() = InstrumentationRegistry.getInstrumentation().context
  private val cacheRoot
    get() = File(context.cacheDir, "attn-files-test")
  private val fixtureDir
    get() = File(cacheRoot, "fixtures")
  private val saved
    get() = Saved(cacheRoot)
  private val uploads
    get() = Uploads(cacheRoot)

  @Before
  fun cleanCache() {
    cacheRoot.deleteRecursively()
    cacheRoot.mkdirs()
    fixtureDir.mkdirs()
  }

  private fun quadrantBitmap(
    width: Int,
    height: Int,
    alphaHole: Boolean = false,
    noisy: Boolean = false,
  ): Bitmap {
    val bmp = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    val hw = width / 2
    val hh = height / 2
    if (!noisy) {
      val canvas = Canvas(bmp)
      val paint = Paint()
      paint.color = Color.rgb(230, 26, 26)
      canvas.drawRect(0f, 0f, hw.toFloat(), hh.toFloat(), paint)
      paint.color = Color.rgb(26, 204, 51)
      canvas.drawRect(hw.toFloat(), 0f, width.toFloat(), hh.toFloat(), paint)
      paint.color = Color.rgb(26, 51, 230)
      canvas.drawRect(0f, hh.toFloat(), hw.toFloat(), height.toFloat(), paint)
      paint.color = Color.rgb(242, 217, 26)
      canvas.drawRect(hw.toFloat(), hh.toFloat(), width.toFloat(), height.toFloat(), paint)
      if (alphaHole) {
        for (y in (height / 4) until (height * 3 / 4)) {
          for (x in (width / 4) until (width * 3 / 4)) {
            bmp.setPixel(x, y, Color.TRANSPARENT)
          }
        }
      }
      return bmp
    }
    var state = 0x123456789abcdef0L
    val row = IntArray(width)
    for (y in 0 until height) {
      for (x in 0 until width) {
        state = state * 6364136223846793005L + 1442695040888963407L
        val n1 = ((state ushr 56) and 0x3f).toInt()
        val n2 = ((state ushr 48) and 0x3f).toInt()
        val n3 = ((state ushr 40) and 0x3f).toInt()
        val (br, bg, bb) = when {
          y < hh && x < hw -> Triple(190, 20, 20)
          y < hh -> Triple(20, 175, 40)
          x < hw -> Triple(20, 45, 190)
          else -> Triple(190, 170, 20)
        }
        row[x] = Color.rgb(minOf(255, br + n1), minOf(255, bg + n2), minOf(255, bb + n3))
      }
      bmp.setPixels(row, 0, width, 0, y, width, 1)
    }
    return bmp
  }

  private fun writeBitmap(bmp: Bitmap, out: File, format: Bitmap.CompressFormat, quality: Int): File {
    try {
      FileOutputStream(out).use { bmp.compress(format, quality, it) }
    } finally {
      bmp.recycle()
    }
    return out
  }

  private fun writeBmp24(width: Int, height: Int, out: File): File {
    val rowStride = ((width * 3 + 3) / 4) * 4
    val imageBytes = rowStride * height
    val fileSize = 54 + imageBytes
    val header = ByteBuffer.allocate(54).order(ByteOrder.LITTLE_ENDIAN).apply {
      put('B'.code.toByte())
      put('M'.code.toByte())
      putInt(fileSize)
      putInt(0)
      putInt(54)
      putInt(40)
      putInt(width)
      putInt(height)
      putShort(1)
      putShort(24)
      putInt(0)
      putInt(imageBytes)
      putInt(2835)
      putInt(2835)
      putInt(0)
      putInt(0)
    }
    val row = ByteArray(rowStride)
    FileOutputStream(out).use { fos ->
      fos.write(header.array())
      for (y in 0 until height) {
        for (x in 0 until width) {
          row[x * 3] = 40
          row[x * 3 + 1] = 160.toByte()
          row[x * 3 + 2] = 220.toByte()
        }
        fos.write(row)
      }
    }
    return out
  }

  private fun writeTiff(out: File, width: Int, height: Int): File {
    val rasters = Rasters(width, height, 3, 8, TiffConstants.SAMPLE_FORMAT_UNSIGNED_INT)
    val hw = width / 2
    val hh = height / 2
    for (y in 0 until height) {
      for (x in 0 until width) {
        val (r, g, b) = when {
          y < hh && x < hw -> Triple(230, 26, 26)
          y < hh -> Triple(26, 204, 51)
          x < hw -> Triple(26, 51, 230)
          else -> Triple(242, 217, 26)
        }
        rasters.setPixelSample(0, x, y, r)
        rasters.setPixelSample(1, x, y, g)
        rasters.setPixelSample(2, x, y, b)
      }
    }
    val dir = FileDirectory().apply {
      setImageWidth(width)
      setImageHeight(height)
      setBitsPerSample(listOf(8, 8, 8))
      setCompression(TiffConstants.COMPRESSION_NO)
      setPhotometricInterpretation(TiffConstants.PHOTOMETRIC_INTERPRETATION_RGB)
      setSamplesPerPixel(3)
      setRowsPerStrip(rasters.calculateRowsPerStrip(TiffConstants.PLANAR_CONFIGURATION_CHUNKY))
      setPlanarConfiguration(TiffConstants.PLANAR_CONFIGURATION_CHUNKY)
      setSampleFormat(listOf(TiffConstants.SAMPLE_FORMAT_UNSIGNED_INT, TiffConstants.SAMPLE_FORMAT_UNSIGNED_INT, TiffConstants.SAMPLE_FORMAT_UNSIGNED_INT))
      writeRasters = rasters
    }
    TiffWriter.writeTiff(out, TIFFImage(dir))
    return out
  }

  private fun copyAsset(name: String): File {
    val out = File(fixtureDir, name)
    testContext.assets.open(name).use { input ->
      FileOutputStream(out).use { input.copyTo(it) }
    }
    return out
  }

  private fun stageFixture(
    src: File,
    name: String,
    hintMime: String?,
    mode: PickMode,
    allowFileFallback: Boolean = false,
  ): PickedFile {
    val tmp = uploads.newTempFile()
    src.copyTo(tmp, overwrite = true)
    return uploads.normalizeTempFile(tmp, name, hintMime, mode, allowFileFallback)
  }

  private fun sha256Hex(bytes: ByteArray): String =
    MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

  @Test
  fun normalizationChatAndAskModes() {
    val chatMaxBytes = 4L * 1024L * 1024L

    val normalPng = writeBitmap(
      quadrantBitmap(1200, 900, alphaHole = true),
      File(fixtureDir, "normal.png"),
      Bitmap.CompressFormat.PNG,
      100,
    )
    val pngBytes = normalPng.readBytes()
    val pngChat = stageFixture(normalPng, "normal.png", "image/png", PickMode.CHAT)
    assertTrue(pngChat.isImage)
    assertEquals("image/png", pngChat.mediaType)
    assertEquals(1200, pngChat.width)
    assertEquals(900, pngChat.height)
    assertEquals(pngBytes.size.toLong(), pngChat.size)
    assertEquals("normal.png", pngChat.name)
    assertTrue(pngChat.uri.startsWith("file://"))
    assertArrayEquals(pngBytes, uploads.fileFor(pngChat.path).readBytes())
    val pngMap = pngChat.toMap()
    assertEquals(pngChat.path, pngMap["path"])
    assertEquals(pngChat.uri, pngMap["uri"])
    assertEquals(pngChat.name, pngMap["name"])
    assertEquals(pngBytes.size.toLong(), pngMap["size"])
    assertEquals("image/png", pngMap["mediaType"])
    assertEquals(true, pngMap["isImage"])
    assertEquals(1200, pngMap["width"])
    assertEquals(900, pngMap["height"])

    val normalJpg = writeBitmap(
      quadrantBitmap(1600, 1200),
      File(fixtureDir, "normal.jpg"),
      Bitmap.CompressFormat.JPEG,
      88,
    )
    val jpgChat = stageFixture(normalJpg, "normal.jpg", "image/jpeg", PickMode.CHAT)
    assertTrue(jpgChat.isImage)
    assertEquals("image/jpeg", jpgChat.mediaType)
    assertEquals(1600, jpgChat.width)
    assertEquals(1200, jpgChat.height)
    assertEquals(normalJpg.length(), jpgChat.size)

    val heavyPng = writeBitmap(
      quadrantBitmap(1600, 1200, noisy = true),
      File(fixtureDir, "heavy-1600x1200.png"),
      Bitmap.CompressFormat.PNG,
      100,
    )
    assertTrue("fixture must exceed 4 MiB", heavyPng.length() > chatMaxBytes)
    val heavyChat = stageFixture(heavyPng, "heavy-1600x1200.png", "image/png", PickMode.CHAT)
    assertTrue(heavyChat.isImage)
    assertEquals("image/jpeg", heavyChat.mediaType)
    assertEquals("heavy-1600x1200.jpg", heavyChat.name)
    assertEquals(1600, heavyChat.width)
    assertEquals(1200, heavyChat.height)
    assertTrue("expected <= 4 MiB, got ${heavyChat.size}", heavyChat.size <= chatMaxBytes)

    val heavyAsk = stageFixture(heavyPng, "heavy-1600x1200.png", "image/png", PickMode.ASK)
    assertEquals("image/png", heavyAsk.mediaType)
    assertEquals(heavyPng.length(), heavyAsk.size)

    val largeJpg = writeBitmap(
      quadrantBitmap(4032, 3024),
      File(fixtureDir, "large-12mp-exif6.jpg"),
      Bitmap.CompressFormat.JPEG,
      88,
    )
    ExifInterface(largeJpg).apply {
      setAttribute(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_ROTATE_90.toString())
      saveAttributes()
    }
    val largeJpgChat = stageFixture(largeJpg, "large-12mp-exif6.jpg", "image/jpeg", PickMode.CHAT)
    assertTrue(largeJpgChat.isImage)
    assertEquals("image/jpeg", largeJpgChat.mediaType)
    assertEquals(1536, largeJpgChat.width)
    assertEquals(2048, largeJpgChat.height)
    assertTrue(largeJpgChat.size <= chatMaxBytes)
    val stagedLargeJpg = uploads.fileFor(largeJpgChat.path)
    val outOrient = ExifInterface(stagedLargeJpg).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
    assertTrue("expected upright EXIF, got $outOrient", outOrient == ExifInterface.ORIENTATION_NORMAL || outOrient == ExifInterface.ORIENTATION_UNDEFINED)
    val bmpJpg = BitmapFactory.decodeFile(stagedLargeJpg.absolutePath)!!
    val topRight = bmpJpg.getPixel(1400, 150)
    bmpJpg.recycle()
    assertTrue("expected red top-right after 90CW bake, got R=${Color.red(topRight)} G=${Color.green(topRight)}", Color.red(topRight) > 140 && Color.green(topRight) < 110)

    val largeJpgAsk = stageFixture(largeJpg, "large-12mp-exif6.jpg", "image/jpeg", PickMode.ASK)
    assertEquals("image/jpeg", largeJpgAsk.mediaType)
    assertEquals(3024, largeJpgAsk.width)
    assertEquals(4032, largeJpgAsk.height)
    assertEquals(largeJpg.length(), largeJpgAsk.size)

    val heicFile = copyAsset("sample-exif6.heic")
    val heicChat = stageFixture(heicFile, "sample-exif6.heic", "image/heic", PickMode.CHAT)
    assertTrue(heicChat.isImage)
    assertEquals("image/jpeg", heicChat.mediaType)
    assertEquals("sample-exif6.jpg", heicChat.name)
    assertEquals(48, heicChat.width)
    assertEquals(64, heicChat.height)
    val heicBmp = BitmapFactory.decodeFile(uploads.fileFor(heicChat.path).absolutePath)!!
    val heicTopRight = heicBmp.getPixel(40, 8)
    heicBmp.recycle()
    assertTrue("expected red top-right after HEIC 90CW bake, got R=${Color.red(heicTopRight)} G=${Color.green(heicTopRight)}", Color.red(heicTopRight) > 150 && Color.green(heicTopRight) < 100)

    val bmpFile = writeBmp24(320, 240, File(fixtureDir, "sample.bmp"))
    val bmpChat = stageFixture(bmpFile, "sample.bmp", null, PickMode.CHAT, allowFileFallback = true)
    assertTrue(bmpChat.isImage)
    assertEquals("image/jpeg", bmpChat.mediaType)
    assertEquals("sample.jpg", bmpChat.name)
    assertEquals(320, bmpChat.width)
    assertEquals(240, bmpChat.height)

    val rawTiff = writeTiff(File(fixtureDir, "sample.tiff"), 160, 120)
    val rawTiffChat = stageFixture(rawTiff, "sample.tiff", null, PickMode.CHAT, allowFileFallback = true)
    assertTrue("sample.tiff must decode as raster image", rawTiffChat.isImage)
    assertEquals("image/jpeg", rawTiffChat.mediaType)
    assertEquals("sample.jpg", rawTiffChat.name)
    assertEquals(160, rawTiffChat.width)
    assertEquals(120, rawTiffChat.height)

    for (tiffName in listOf("sample-lzw.tiff", "sample-deflate.tiff", "sample-packbits.tiff")) {
      val tiffFile = copyAsset(tiffName)
      val tiffChat = stageFixture(tiffFile, tiffName, null, PickMode.CHAT, allowFileFallback = true)
      assertTrue("$tiffName must decode as raster image", tiffChat.isImage)
      assertEquals("image/jpeg", tiffChat.mediaType)
      assertEquals(tiffName.replace(".tiff", ".jpg"), tiffChat.name)
      assertEquals(64, tiffChat.width)
      assertEquals(48, tiffChat.height)
    }

    val predTiff = copyAsset("sample-lzw-pred2-alpha.tiff")
    val predChat = stageFixture(predTiff, "sample-lzw-pred2-alpha.tiff", null, PickMode.CHAT, allowFileFallback = true)
    assertTrue(predChat.isImage)
    assertEquals("image/jpeg", predChat.mediaType)
    assertEquals(64, predChat.width)
    assertEquals(48, predChat.height)
    val predBmp = BitmapFactory.decodeFile(uploads.fileFor(predChat.path).absolutePath)!!
    val centerTiff = predBmp.getPixel(32, 24)
    predBmp.recycle()
    assertTrue("expected white composited alpha center, got RGB=${Color.red(centerTiff)},${Color.green(centerTiff)},${Color.blue(centerTiff)}", Color.red(centerTiff) > 240 && Color.green(centerTiff) > 240 && Color.blue(centerTiff) > 240)

    val exifTiff = copyAsset("sample-exif6-lzw.tiff")
    val exifChat = stageFixture(exifTiff, "sample-exif6-lzw.tiff", null, PickMode.CHAT, allowFileFallback = true)
    assertTrue(exifChat.isImage)
    assertEquals("image/jpeg", exifChat.mediaType)
    assertEquals(48, exifChat.width)
    assertEquals(64, exifChat.height)
    val stagedExifTiff = uploads.fileFor(exifChat.path)
    val outO = ExifInterface(stagedExifTiff).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
    assertTrue("expected upright EXIF, got $outO", outO == ExifInterface.ORIENTATION_NORMAL || outO == ExifInterface.ORIENTATION_UNDEFINED)
    val bmpTiff = BitmapFactory.decodeFile(stagedExifTiff.absolutePath)!!
    val topRightTiff = bmpTiff.getPixel(40, 8)
    bmpTiff.recycle()
    assertTrue("expected red top-right after 90CW bake, got R=${Color.red(topRightTiff)} G=${Color.green(topRightTiff)}", Color.red(topRightTiff) > 150 && Color.green(topRightTiff) < 100)

    val oversizeTiff = writeTiff(File(fixtureDir, "oversize-4200.tiff"), 4200, 64)
    val oversizeAsk = stageFixture(oversizeTiff, "oversize-4200.tiff", null, PickMode.ASK, allowFileFallback = true)
    assertTrue(oversizeAsk.isImage)
    assertEquals("image/jpeg", oversizeAsk.mediaType)
    assertEquals(2100, oversizeAsk.width)
    assertEquals(32, oversizeAsk.height)

    val g4Tiff = copyAsset("sample-group4.tiff")
    val g4Bytes = g4Tiff.readBytes()
    for (mode in listOf(PickMode.CHAT, PickMode.ASK)) {
      val g4FromFiles = stageFixture(g4Tiff, "sample-group4.tiff", "image/tiff", mode, allowFileFallback = true)
      assertFalse("Group 4 TIFF from pickFiles ($mode) must stay a non-image file", g4FromFiles.isImage)
      assertEquals("image/tiff", g4FromFiles.mediaType)
      assertEquals("sample-group4.tiff", g4FromFiles.name)
      assertEquals(g4Bytes.size.toLong(), g4FromFiles.size)
      assertNull(g4FromFiles.width)
      assertNull(g4FromFiles.height)
      assertArrayEquals(g4Bytes, uploads.fileFor(g4FromFiles.path).readBytes())
      uploads.remove(g4FromFiles.path)

      var photoRejected = false
      try {
        stageFixture(g4Tiff, "sample-group4.tiff", "image/tiff", mode, allowFileFallback = false)
      } catch (_: FilesFailure) {
        photoRejected = true
      }
      assertTrue("Group 4 TIFF from photo-only source ($mode) must reject", photoRejected)
    }

    val corruptTiffBytes = byteArrayOf(0x49, 0x49, 0x2A, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00)
    val corruptFromFiles = uploads.newTempFile("tiff").apply { writeBytes(corruptTiffBytes) }
    val corruptStaged = uploads.normalizeTempFile(corruptFromFiles, "corrupt.tiff", "image/tiff", PickMode.CHAT, allowFileFallback = true)
    assertFalse(corruptStaged.isImage)
    assertEquals("image/tiff", corruptStaged.mediaType)
    assertArrayEquals(corruptTiffBytes, uploads.fileFor(corruptStaged.path).readBytes())
    uploads.remove(corruptStaged.path)

    val corruptFromPhotos = uploads.newTempFile("tiff").apply { writeBytes(corruptTiffBytes) }
    var corruptRejected = false
    try {
      uploads.normalizeTempFile(corruptFromPhotos, "corrupt.tiff", "image/tiff", PickMode.CHAT, allowFileFallback = false)
    } catch (_: FilesFailure) {
      corruptRejected = true
    }
    assertTrue("corrupt TIFF from photo-only source must reject", corruptRejected)
    assertFalse(corruptFromPhotos.exists())

    val gifFile = copyAsset("sample.gif")
    val gifChat = stageFixture(gifFile, "sample.gif", null, PickMode.CHAT, allowFileFallback = true)
    assertTrue(gifChat.isImage)
    assertEquals("image/gif", gifChat.mediaType)
    assertEquals(64, gifChat.width)
    assertEquals(48, gifChat.height)

    val webpFile = writeBitmap(
      quadrantBitmap(320, 240),
      File(fixtureDir, "sample.webp"),
      Bitmap.CompressFormat.WEBP_LOSSY,
      85,
    )
    val webpChat = stageFixture(webpFile, "sample.webp", null, PickMode.CHAT)
    assertTrue(webpChat.isImage)
    assertEquals("image/webp", webpChat.mediaType)
    assertEquals(320, webpChat.width)
    assertEquals(240, webpChat.height)

    val alphaFile = writeBitmap(
      quadrantBitmap(3000, 2000, alphaHole = true),
      File(fixtureDir, "large-alpha.png"),
      Bitmap.CompressFormat.PNG,
      100,
    )
    val alphaChat = stageFixture(alphaFile, "large-alpha.png", null, PickMode.CHAT)
    assertTrue(alphaChat.isImage)
    assertEquals("image/jpeg", alphaChat.mediaType)
    assertEquals(2048, alphaChat.width)
    assertEquals(1365, alphaChat.height)
    val bmpAlpha = BitmapFactory.decodeFile(uploads.fileFor(alphaChat.path).absolutePath)!!
    val center = bmpAlpha.getPixel(1024, 682)
    bmpAlpha.recycle()
    assertTrue("expected white center, got RGB=${Color.red(center)},${Color.green(center)},${Color.blue(center)}", Color.red(center) > 240 && Color.green(center) > 240 && Color.blue(center) > 240)
  }

  @Test
  fun nonImageFilesChunkedReadLimitAndCleanup() {
    val svgFile = File(fixtureDir, "vector.svg").apply {
      writeText("""<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><circle cx="50" cy="50" r="40"/></svg>""")
    }
    val svg = stageFixture(svgFile, "vector.svg", null, PickMode.CHAT, allowFileFallback = true)
    assertFalse(svg.isImage)
    assertEquals("image/svg+xml", svg.mediaType)
    assertNull(svg.width)
    assertNull(svg.height)
    val svgMap = svg.toMap()
    assertEquals(svg.size, svgMap["size"])
    assertEquals(false, svgMap["isImage"])
    assertFalse(svgMap.containsKey("width"))
    assertFalse(svgMap.containsKey("height"))

    val pdfFile = File(fixtureDir, "report.pdf").apply {
      val header = "%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\n".toByteArray()
      val pad = "% attn-picker-fixture-padding-0123456789abcdef0123456789abcdef\n".toByteArray()
      val target = 3 * 1024 * 1024
      FileOutputStream(this).use { fos ->
        fos.write(header)
        var written = header.size
        while (written + pad.size + 16 < target) {
          fos.write(pad)
          written += pad.size
        }
        fos.write("%%EOF\n".toByteArray())
      }
    }
    val pdfOriginal = pdfFile.readBytes()
    val pdf = stageFixture(pdfFile, "report.pdf", null, PickMode.CHAT, allowFileFallback = true)
    assertFalse(pdf.isImage)
    assertEquals("application/pdf", pdf.mediaType)
    assertEquals(pdfOriginal.size.toLong(), pdf.size)
    assertNull(pdf.width)
    assertNull(pdf.height)

    val reassembled = ByteArrayOutputStream()
    var chunks = 0
    var offset = 0
    val sliceSize = 192 * 1024
    while (true) {
      val b64 = uploads.readChunk(pdf.path, offset, sliceSize)
      if (b64.isEmpty()) break
      assertFalse("base64 chunk must not contain newlines", b64.contains('\n'))
      val decoded = Base64.decode(b64, Base64.DEFAULT)
      reassembled.write(decoded)
      offset += decoded.size
      chunks++
    }
    assertEquals(16, chunks)
    val joined = reassembled.toByteArray()
    assertEquals(pdfOriginal.size, joined.size)
    assertEquals(sha256Hex(pdfOriginal), sha256Hex(joined))

    uploads.remove(pdf.path)
    assertFalse(uploads.fileFor(pdf.path).exists())
    uploads.remove(pdf.path)

    val maxAttachmentBytes = 50L * 1024L * 1024L
    val huge = uploads.newTempFile("bin")
    RandomAccessFile(huge, "rw").use { it.setLength(maxAttachmentBytes + 1) }
    var refused = false
    try {
      uploads.normalizeTempFile(huge, "too-large.bin", null, PickMode.ASK, allowFileFallback = true)
    } catch (_: FilesFailure) {
      refused = true
    }
    assertTrue("expected refusal above 50 MiB", refused)
    assertFalse("temp file must be deleted on refusal", huge.exists())
  }

  @Test
  fun clipboardPastePhotoAndPruneF11() {
    val normalPng = writeBitmap(
      quadrantBitmap(320, 240, alphaHole = true),
      File(fixtureDir, "normal.png"),
      Bitmap.CompressFormat.PNG,
      100,
    )
    val svgFile = File(fixtureDir, "vector.svg").apply {
      writeText("""<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><circle cx="50" cy="50" r="40"/></svg>""")
    }

    val instrumentation = InstrumentationRegistry.getInstrumentation()
    val window = Intent().setClassName(context, Activity::class.java.name).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    val activity = instrumentation.startActivitySync(window)
    val focused = CountDownLatch(1)
    instrumentation.runOnMainSync {
      activity.setShowWhenLocked(true)
      activity.setTurnScreenOn(true)
      if (activity.hasWindowFocus()) {
        focused.countDown()
      } else {
        activity.window.decorView.viewTreeObserver.addOnWindowFocusChangeListener { hasFocus ->
          if (hasFocus) focused.countDown()
        }
      }
    }
    assertTrue("activity never gained window focus", focused.await(15, TimeUnit.SECONDS))
    val worker = Executors.newSingleThreadExecutor()
    val pasteSync: () -> PickedFile? = {
      val future = CompletableFuture<Result<PickedFile?>>()
      PasteboardPhoto.pasteAsync(activity, uploads, PickMode.CHAT, worker) { result ->
        future.complete(result)
      }
      future.get().getOrThrow()
    }
    val providerDir = File(context.cacheDir, "attn-files/test-clip").apply { mkdirs() }
    try {
      instrumentation.runOnMainSync {
        val cm = activity.getSystemService(ClipboardManager::class.java)
        cm.setPrimaryClip(ClipData.newPlainText("text", "plain text only"))
      }
      instrumentation.waitForIdleSync()
      assertNull(pasteSync())

      val clipPng = File(providerDir, "clip.png")
      normalPng.copyTo(clipPng, overwrite = true)
      val clipUri = FileProvider.getUriForFile(context, "${context.packageName}.files", clipPng)
      instrumentation.runOnMainSync {
        val cm = activity.getSystemService(ClipboardManager::class.java)
        cm.setPrimaryClip(ClipData.newUri(context.contentResolver, "img", clipUri))
      }
      instrumentation.waitForIdleSync()
      val pasted = pasteSync()
      assertNotNull(pasted)
      assertTrue(pasted!!.isImage)
      assertEquals("image/png", pasted.mediaType)
      assertEquals(320, pasted.width)
      assertEquals(240, pasted.height)
      uploads.remove(pasted.path)

      val clipSvg = File(providerDir, "clip.svg")
      svgFile.copyTo(clipSvg, overwrite = true)
      val svgUri = FileProvider.getUriForFile(context, "${context.packageName}.files", clipSvg)
      instrumentation.runOnMainSync {
        val cm = activity.getSystemService(ClipboardManager::class.java)
        cm.setPrimaryClip(ClipData.newUri(context.contentResolver, "svg", svgUri))
      }
      instrumentation.waitForIdleSync()
      assertNull(pasteSync())

      val svgThenPng = ClipData(
        "mixed",
        arrayOf("image/svg+xml", "image/png"),
        ClipData.Item(svgUri),
      ).apply { addItem(ClipData.Item(clipUri)) }
      instrumentation.runOnMainSync {
        val cm = activity.getSystemService(ClipboardManager::class.java)
        cm.setPrimaryClip(svgThenPng)
      }
      instrumentation.waitForIdleSync()
      val skippedSvg = pasteSync()
      assertNotNull("must skip SVG clip item and paste following PNG", skippedSvg)
      assertEquals("image/png", skippedSvg!!.mediaType)
      uploads.remove(skippedSvg.path)

      val staleImageUri = Uri.parse("content://codes.attn.nonexistent.provider/files/stale.png")
      instrumentation.runOnMainSync {
        val cm = activity.getSystemService(ClipboardManager::class.java)
        cm.setPrimaryClip(ClipData("img", arrayOf("image/png"), ClipData.Item(staleImageUri)))
      }
      instrumentation.waitForIdleSync()
      assertNull(pasteSync())
    } finally {
      worker.shutdown()
      providerDir.deleteRecursively()
      instrumentation.runOnMainSync { activity.finish() }
    }

    val recent = stageFixture(normalPng, "recent.png", "image/png", PickMode.CHAT)
    val old = stageFixture(normalPng, "old.png", "image/png", PickMode.CHAT)
    val nowMs = System.currentTimeMillis()
    val eightDaysMs = 8L * 24 * 60 * 60 * 1000
    val sevenDaysMs = 7L * 24 * 60 * 60 * 1000

    saved.openedAt("uploads/${old.path}", nowMs - eightDaysMs)
    saved.append("pairing-gone/item/file.txt", "gone".toByteArray())
    saved.append("pairing-keep/item/file.txt", "keep".toByteArray())
    saved.openedAt("pairing-keep/item", nowMs)

    saved.prune(setOf("pairing-keep"), nowMs - sevenDaysMs)
    assertTrue(uploads.fileFor(recent.path).exists())
    assertFalse(uploads.fileFor(old.path).exists())
    assertFalse(saved.at("pairing-gone/item/file.txt").exists())
    assertTrue(saved.at("pairing-keep/item/file.txt").exists())

    saved.prune(emptySet(), nowMs - sevenDaysMs)
    assertTrue("recent upload must survive empty pairings prune (F11)", uploads.fileFor(recent.path).exists())
    assertFalse(saved.at("pairing-keep/item/file.txt").exists())
  }
}
