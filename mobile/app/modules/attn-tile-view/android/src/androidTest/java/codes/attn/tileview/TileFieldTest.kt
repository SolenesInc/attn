package codes.attn.tileview

import android.app.Activity
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.view.inputmethod.EditorInfo
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Test

/** Runs on an emulator: `./gradlew :attn-tile-view:connectedDebugAndroidTest`. */
class TileFieldTest {
  @Test
  fun whatIsTypedRightBehindEnterStaysInTheClearedField() {
    val instrumentation = InstrumentationRegistry.getInstrumentation()
    val main = Handler(Looper.getMainLooper())
    val sent = mutableListOf<String>()
    var held = ""
    lateinit var field: TileField
    val window = Intent().setClassName(instrumentation.targetContext, Activity::class.java.name).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    val activity = instrumentation.startActivitySync(window)
    instrumentation.runOnMainSync {
      field = TileField(activity)
      activity.setContentView(field)
    }
    instrumentation.waitForIdleSync()
    instrumentation.runOnMainSync {
      field.show("""{"text": "", "start": 0, "end": 0}""")
      field.typed = { text, _, _ -> held = text }
      field.entered = {
        sent += held
        held = ""
        field.show("""{"text": "", "start": 0, "end": 0}""")
      }
      val keyboard = field.onCreateInputConnection(EditorInfo())!!
      for (written in listOf("hello", "\n", "T", "h", "e", "\n", "red")) main.post { keyboard.commitText(written, 1) }
    }
    instrumentation.waitForIdleSync()
    var left = ""
    instrumentation.runOnMainSync {
      left = field.text.toString()
      activity.finish()
    }
    assertEquals(listOf("hello", "The"), sent)
    assertEquals("red", held)
    assertEquals("red", left)
  }
}
