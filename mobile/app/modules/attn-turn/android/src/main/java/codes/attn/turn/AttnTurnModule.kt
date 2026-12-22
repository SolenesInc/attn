package codes.attn.turn

import android.animation.ObjectAnimator
import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Rect
import android.view.View
import android.view.ViewTreeObserver
import android.view.animation.LinearInterpolator
import android.view.animation.PathInterpolator
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.views.ExpoView

class AttnTurnModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("AttnTurn")

    View(AttnTurnView::class) {
      Prop("spins") { view: AttnTurnView, spins: Boolean -> view.spins = spins }
      Prop("angle") { view: AttnTurnView, angle: Float -> view.turnTo(angle) }
    }
  }
}

class AttnTurnView(context: Context, appContext: AppContext) :
  ExpoView(context, appContext), ViewTreeObserver.OnPreDrawListener {
  var spins = false
    set(value) {
      field = value
      follow()
    }

  private val inView = Rect()
  private var visible = false
  private var angle: Float? = null
  private val spin = ObjectAnimator.ofFloat(this, View.ROTATION, 0f, 360f).apply {
    duration = 1000
    interpolator = LinearInterpolator()
    repeatCount = ValueAnimator.INFINITE
  }

  fun turnTo(next: Float) {
    val last = angle
    angle = next
    if (last == next) return
    if (last == null || !isAttachedToWindow) {
      rotation = next
      return
    }
    animate().rotation(next).setDuration(150).setInterpolator(ease)
  }

  override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) = Unit

  override fun onAttachedToWindow() {
    super.onAttachedToWindow()
    viewTreeObserver.addOnPreDrawListener(this)
  }

  override fun onDetachedFromWindow() {
    viewTreeObserver.removeOnPreDrawListener(this)
    super.onDetachedFromWindow()
  }

  override fun onVisibilityAggregated(isVisible: Boolean) {
    super.onVisibilityAggregated(isVisible)
    visible = isVisible
    follow()
  }

  override fun onPreDraw(): Boolean {
    follow()
    return true
  }

  private fun follow() {
    val turns = spins && visible && ValueAnimator.areAnimatorsEnabled() && getGlobalVisibleRect(inView)
    if (turns == spin.isStarted) return
    if (turns) spin.start() else spin.cancel()
  }

  private companion object {
    val ease = PathInterpolator(0.25f, 0.1f, 0.25f, 1f)
  }
}
