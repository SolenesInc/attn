package codes.attn.turn

import android.animation.ObjectAnimator
import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Rect
import android.os.SystemClock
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
      Prop("hops") { view: AttnTurnView, hops: Float -> view.hops = hops }
      Prop("breathes") { view: AttnTurnView, breathes: Float -> view.breathes = breathes }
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

  /** How far each child hops, one after the other. */
  var hops = 0f
    set(value) {
      field = value
      follow()
    }

  /** The strongest opacity that the view breathes to. */
  var breathes = 0f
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
  private val hopping = Moving(HOP_LASTS, ::hop, ::rest)
  private val breathing = Moving(BREATH, ::breathe, ::holdBreath)
  private var stillAlpha = 1f

  init {
    clipChildren = false
    clipToPadding = false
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

  override fun onViewRemoved(child: View) {
    super.onViewRemoved(child)
    if (hopping.isRunning) still(child)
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
    val moves = (spins || hops > 0 || breathes > 0) && visible &&
      ValueAnimator.areAnimatorsEnabled() && getGlobalVisibleRect(inView)
    val turns = moves && spins
    if (turns != spin.isStarted) if (turns) spin.start() else spin.cancel()
    hopping.follow(moves && hops > 0)
    val breathesNow = moves && breathes > 0
    if (breathesNow && !breathing.isRunning) {
      stillAlpha = alpha
      setLayerType(LAYER_TYPE_HARDWARE, null)
    }
    breathing.follow(breathesNow)
  }

  private fun breathe(at: Float) {
    val up = if (at < 0.5f) at * 2 else 2 - at * 2
    alpha = WEAKEST + (breathes - WEAKEST) * easeInOut.getInterpolation(up)
  }

  private fun holdBreath() {
    setLayerType(LAYER_TYPE_NONE, null)
    alpha = stillAlpha
  }

  private fun hop(at: Float) {
    val height = hops * resources.displayMetrics.density
    for (index in 0 until childCount) {
      val own = (at + 1 - index * HOP_AFTER / HOP_LASTS) % 1
      val up = when {
        own < TOP -> hopEase.getInterpolation(own / TOP)
        own < DOWN -> 1 - hopEase.getInterpolation((own - TOP) / (DOWN - TOP))
        else -> 0f
      }
      val child = getChildAt(index)
      child.translationY = height * (LOW - (1 + LOW) * up)
      child.alpha = DIM + (1 - DIM) * up
    }
  }

  private fun rest() {
    for (index in 0 until childCount) still(getChildAt(index))
  }

  private fun still(child: View) {
    child.translationY = 0f
    child.alpha = STILL
  }

  private companion object {
    val ease = PathInterpolator(0.25f, 0.1f, 0.25f, 1f)
    val easeInOut = PathInterpolator(0.42f, 0f, 0.58f, 1f)
    val hopEase = PathInterpolator(0.4f, 0f, 0.35f, 1f)
    const val HOP_LASTS = 1150f
    const val HOP_AFTER = 140f
    const val TOP = 0.26f
    const val DOWN = 0.56f
    const val LOW = 0.35f
    const val DIM = 0.42f
    const val STILL = 0.8f
    const val BREATH = 2800f
    const val WEAKEST = 0.1f
  }
}

/** A round that repeats on one clock, so that all views on screen move together. */
private class Moving(private val lasts: Float, private val draw: (Float) -> Unit, private val rest: () -> Unit) {
  private val clock = ValueAnimator.ofFloat(0f, 1f).apply {
    duration = lasts.toLong()
    interpolator = LinearInterpolator()
    repeatCount = ValueAnimator.INFINITE
    addUpdateListener { draw(SystemClock.uptimeMillis() % lasts.toLong() / lasts) }
  }

  val isRunning get() = clock.isStarted

  fun follow(runs: Boolean) {
    if (runs == clock.isStarted) return
    if (runs) {
      clock.start()
    } else {
      clock.cancel()
      rest()
    }
  }
}
