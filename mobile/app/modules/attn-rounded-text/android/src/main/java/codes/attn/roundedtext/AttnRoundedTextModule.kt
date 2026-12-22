package codes.attn.roundedtext

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.text.Layout
import android.text.Spanned
import android.text.TextPaint
import android.text.style.MetricAffectingSpan
import com.facebook.react.bridge.ReactContext
import com.facebook.react.bridge.ReadableArray
import com.facebook.react.common.annotations.UnstableReactNativeAPI
import com.facebook.react.fabric.FabricUIManager
import com.facebook.react.uimanager.PixelUtil.dpToPx
import com.facebook.react.uimanager.UIManagerHelper
import com.facebook.react.uimanager.common.UIManagerType
import com.facebook.react.views.text.internal.span.CanvasEffectSpan
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.views.ExpoView
import kotlin.math.max
import kotlin.math.min

@OptIn(UnstableReactNativeAPI::class)
class AttnRoundedTextModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("AttnRoundedText")

    OnCreate {
      val react = appContext.reactContext as ReactContext
      val fabric = UIManagerHelper.getUIManager(react, UIManagerType.FABRIC) as FabricUIManager
      fabric.textEffectRegistry.register("attn-rounded") { props -> RoundedText(props!!.getArray("look")!!) }
    }

    View(RoundedBackdrop::class) {}
  }
}

class RoundedBackdrop(context: Context, appContext: AppContext) : ExpoView(context, appContext) {
  override fun generateDefaultLayoutParams() = LayoutParams(0, 0)

  override fun onMeasure(width: Int, height: Int) =
    setMeasuredDimension(MeasureSpec.getSize(width), MeasureSpec.getSize(height))

  override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) = Unit
}

private class RoundedText(look: ReadableArray) : CanvasEffectSpan() {
  private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = look.getDouble(0).toLong().toInt() }
  private val radius = look.getDouble(1).dpToPx()
  private val above = look.getDouble(2).dpToPx()

  override fun onPreDraw(start: Int, end: Int, canvas: Canvas, layout: Layout) {
    val font = tallestFont(layout, start, end)
    val first = layout.getLineForOffset(start)
    val last = layout.getLineForOffset(end - 1)
    val shape = Path()
    for (line in first..last) {
      val from = max(start, layout.getLineStart(line))
      val to = if (line == last) end else layout.getLineVisibleEnd(line)
      val right =
        if (to < layout.getLineEnd(line)) layout.getPrimaryHorizontal(to) else layout.getLineRight(line)
      val baseline = layout.getLineBaseline(line)
      val opens = if (line == first) radius else 0f
      val closes = if (line == last) radius else 0f
      shape.addRoundRect(
        layout.getPrimaryHorizontal(from),
        baseline + font.ascent - above,
        right,
        baseline + font.descent + above,
        floatArrayOf(opens, opens, closes, closes, closes, closes, opens, opens),
        Path.Direction.CW,
      )
    }
    canvas.drawPath(shape, fill)
  }

  private fun tallestFont(layout: Layout, start: Int, end: Int): Paint.FontMetrics {
    val text = layout.text as Spanned
    val tallest = Paint.FontMetrics()
    var at = start
    while (at < end) {
      val next = text.nextSpanTransition(at, end, MetricAffectingSpan::class.java)
      val paint = TextPaint(layout.paint)
      text.getSpans(at, next, MetricAffectingSpan::class.java).forEach { it.updateMeasureState(paint) }
      val font = paint.fontMetrics
      tallest.ascent = min(tallest.ascent, font.ascent)
      tallest.descent = max(tallest.descent, font.descent)
      at = next
    }
    return tallest
  }
}
