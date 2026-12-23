package codes.attn.tileview

import android.content.Context
import android.content.res.Configuration
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Choreographer
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import android.view.ViewTreeObserver
import com.facebook.react.uimanager.ReactOverflowView
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.viewevent.EventDispatcher
import expo.modules.kotlin.views.ExpoView

object TileNative {
  init { System.loadLibrary("attn_tile_mobile") }
  @JvmStatic external fun create(surface: Surface, w: Float, h: Float, scale: Float, dark: Boolean, waker: Any): Long
  @JvmStatic external fun attach(handle: Long, surface: Surface, w: Float, h: Float, scale: Float): Boolean
  @JvmStatic external fun detach(handle: Long)
  @JvmStatic external fun resize(handle: Long, w: Float, h: Float, scale: Float)
  @JvmStatic external fun frame(handle: Long): Long
  @JvmStatic external fun touch(handle: Long, id: Int, phase: Int, x: Float, y: Float, timeMs: Long)
  @JvmStatic external fun key(handle: Long, name: String, down: Boolean, shift: Boolean)
  @JvmStatic external fun drags(handle: Long, x: Float, y: Float): Boolean
  @JvmStatic external fun shown(handle: Long, shown: Boolean)
  @JvmStatic external fun setDark(handle: Long, dark: Boolean)
  @JvmStatic external fun setModule(handle: Long, name: String, entry: String, files: String)
  @JvmStatic external fun setKept(handle: Long, kept: String)
  @JvmStatic external fun feed(handle: Long, fed: String)
  @JvmStatic external fun takeAsks(handle: Long): String?
  @JvmStatic external fun takeSaves(handle: Long): String?
  @JvmStatic external fun free(handle: Long)
}

class AttnTileViewModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("AttnTileView")
    Events("onSave")

    OnCreate { TileHost.onSave = { instance, saves -> sendEvent("onSave", mapOf("instance" to instance, "saves" to saves)) } }

    Function("forget") { instance: String ->
      TileHost.all.remove(instance)?.close()
    }

    Function("feed") { instance: String, fed: String ->
      Handler(Looper.getMainLooper()).post { TileHost.all[instance]?.feed(fed) }
    }

    View(AttnTileView::class) {
      Events("onAsk", "onReady")
      Prop("instance") { view: AttnTileView, instance: String -> view.instance = instance }
      Prop("moduleName") { view: AttnTileView, name: String -> view.moduleName = name }
      Prop("moduleEntry") { view: AttnTileView, entry: String -> view.moduleEntry = entry }
      Prop("moduleFiles") { view: AttnTileView, files: String -> view.moduleFiles = files }
      Prop("moduleKept") { view: AttnTileView, kept: String -> view.moduleKept = kept }
    }
  }
}

class TileHost(private val instance: String) : Choreographer.FrameCallback {
  companion object {
    val all = HashMap<String, TileHost>()
    var onSave: ((String, String) -> Unit)? = null
  }

  var handle = 0L
    private set
  private val main = Handler(Looper.getMainLooper())
  private var posted = false
  private var wanted = true
  private var surface = false
  private var module: Triple<String, String, String>? = null
  private var kept: String? = null
  private val fed = mutableListOf<String>()
  var onAsk: ((String) -> Unit)? = null
  var shown = false
    set(value) {
      if (field != value) {
        field = value
        if (handle != 0L) {
          TileNative.shown(handle, value)
          giveSaves()
        }
        if (value) want() else schedule()
      }
    }
  private val timer = Runnable { want() }

  fun surfaceReady(s: Surface, w: Float, h: Float, scale: Float, dark: Boolean): Boolean {
    surface = if (handle == 0L) {
      handle = TileNative.create(s, w, h, scale, dark, this)
      if (handle != 0L) {
        TileNative.shown(handle, shown)
        kept?.let { TileNative.setKept(handle, it) }
        fed.forEach { TileNative.feed(handle, it) }
        fed.clear()
        module?.let { TileNative.setModule(handle, it.first, it.second, it.third) }
      }
      handle != 0L
    } else {
      TileNative.attach(handle, s, w, h, scale)
    }
    if (surface) frameNow()
    want()
    return surface
  }

  fun surfaceGone() {
    surface = false
    if (handle != 0L) TileNative.detach(handle)
    schedule()
  }

  fun resize(w: Float, h: Float, scale: Float) {
    if (handle != 0L && surface) {
      TileNative.resize(handle, w, h, scale)
      want()
    }
  }

  fun setModule(name: String, entry: String, files: String) {
    module = Triple(name, entry, files)
    if (handle != 0L) TileNative.setModule(handle, name, entry, files)
    want()
  }

  fun setKept(value: String) {
    kept = value
    if (handle != 0L) {
      TileNative.setKept(handle, value)
      giveSaves()
    }
    want()
  }

  fun feed(value: String) {
    if (handle != 0L) TileNative.feed(handle, value) else fed.add(value)
    want()
  }

  private fun giveSaves() {
    TileNative.takeSaves(handle)?.let { saves -> onSave?.invoke(instance, saves) }
  }

  @Suppress("unused")
  fun wake() {
    if (Looper.myLooper() == Looper.getMainLooper()) want() else main.post { want() }
  }

  fun want() {
    wanted = true
    schedule()
  }

  private fun schedule() {
    val run = shown && surface && wanted && handle != 0L
    if (run && !posted) {
      posted = true
      Choreographer.getInstance().postFrameCallback(this)
    } else if (!run && posted) {
      posted = false
      Choreographer.getInstance().removeFrameCallback(this)
    }
  }

  override fun doFrame(frameTimeNanos: Long) {
    posted = false
    if (!(shown && surface) || handle == 0L) return
    frameNow()
    schedule()
  }

  private fun frameNow() {
    wanted = false
    val out = TileNative.frame(handle)
    if (out and 2L != 0L) wanted = true
    if (out and 4L != 0L) {
      TileNative.takeAsks(handle)?.let { asks -> onAsk?.invoke(asks) }
      giveSaves()
    }
    main.removeCallbacks(timer)
    val wake = out shr 3
    if (wake > 0) main.postDelayed(timer, wake - 1)
  }

  fun close() {
    shown = false
    main.removeCallbacks(timer)
    if (handle != 0L) TileNative.free(handle)
    handle = 0L
  }
}

class AttnTileView(context: Context, appContext: AppContext) : ExpoView(context, appContext), SurfaceHolder.Callback {
  private val onAsk by EventDispatcher()
  private val onReady by EventDispatcher<Map<String, String>>()
  var instance: String? = null
    set(value) { if (field != value) { field = value; attach() } }
  var moduleName = ""
    set(value) { if (field != value) { field = value; giveModule() } }
  var moduleEntry = ""
    set(value) { if (field != value) { field = value; giveModule() } }
  var moduleFiles = ""
    set(value) { if (field != value) { field = value; giveModule() } }
  var moduleKept = ""
    set(value) { if (field != value) { field = value; giveKept() } }

  private val surfaceView = SurfaceView(context)
  private var host: TileHost? = null
  private var holderReady = false
  private val seen = Rect()
  private val at = IntArray(2)
  private val drawing = ViewTreeObserver.OnPreDrawListener {
    look()
    true
  }
  private val density get() = resources.displayMetrics.density
  private val dark get() = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES

  override val shouldUseAndroidLayout = true

  init {
    addView(surfaceView, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
    surfaceView.holder.addCallback(this)
    isFocusable = true
    isFocusableInTouchMode = true
  }

  private fun attach() {
    val key = instance ?: return
    val next = TileHost.all.getOrPut(key) { TileHost(key) }
    if (next === host) return
    host?.let { it.shown = false; it.onAsk = null; it.surfaceGone() }
    host = next
    next.onAsk = { asks -> onAsk(mapOf("asks" to asks)) }
    giveKept()
    giveModule()
    if (holderReady) giveSurface()
    look()
    onReady(emptyMap())
  }

  private fun giveModule() {
    if (moduleName.isEmpty() || moduleEntry.isEmpty() || moduleFiles.isEmpty()) return
    host?.setModule(moduleName, moduleEntry, moduleFiles)
  }

  private fun giveKept() {
    if (moduleKept.isNotEmpty()) host?.setKept(moduleKept)
  }

  private fun giveSurface() {
    val h = host ?: return
    if (!h.surfaceReady(surfaceView.holder.surface, width / density, height / density, density, dark)) {
      Log.w("attn-tile", "no host for ${instance}")
    }
  }

  override fun surfaceCreated(holder: SurfaceHolder) {}

  override fun surfaceChanged(holder: SurfaceHolder, format: Int, w: Int, h: Int) {
    if (!holderReady) {
      holderReady = true
      giveSurface()
    } else {
      host?.resize(w / density, h / density, density)
    }
    look()
  }

  override fun surfaceDestroyed(holder: SurfaceHolder) {
    holderReady = false
    host?.surfaceGone()
  }

  override fun onAttachedToWindow() {
    super.onAttachedToWindow()
    viewTreeObserver.addOnPreDrawListener(drawing)
    look()
  }

  override fun onDetachedFromWindow() {
    viewTreeObserver.removeOnPreDrawListener(drawing)
    host?.shown = false
    super.onDetachedFromWindow()
  }

  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    val h = host ?: return
    if (h.handle != 0L) {
      TileNative.setDark(h.handle, dark)
      h.want()
    }
  }

  override fun onVisibilityChanged(changedView: View, visibility: Int) {
    super.onVisibilityChanged(changedView, visibility)
    look()
  }

  override fun onWindowVisibilityChanged(visibility: Int) {
    super.onWindowVisibilityChanged(visibility)
    look()
  }

  private fun look() {
    val h = host ?: return
    val visible = findVisible()
    h.shown = visible
    surfaceView.visibility = if (visible) VISIBLE else INVISIBLE
    surfaceView.clipBounds = if (!visible || (seen.width() == width && seen.height() == height)) null else seen
  }

  private fun findVisible(): Boolean {
    if (!isAttachedToWindow || windowVisibility != VISIBLE || !isShown) return false
    getLocationInWindow(at)
    seen.set(at[0], at[1], at[0] + width, at[1] + height)
    val window = rootView
    if (!seen.intersect(0, 0, window.width, window.height)) return false
    var up: View? = this
    while (up != null) {
      if (up.alpha == 0f) return false
      if (up !== this && clips(up)) {
        up.getLocationInWindow(at)
        if (!seen.intersect(at[0], at[1], at[0] + up.width, at[1] + up.height)) return false
      }
      up = up.parent as? View
    }
    getLocationInWindow(at)
    seen.offset(-at[0], -at[1])
    return true
  }

  private fun clips(view: View) = when (view) {
    is ReactOverflowView -> view.overflow.let { it != null && it != "visible" }
    is ViewGroup -> view.clipChildren
    else -> false
  }

  override fun onInterceptTouchEvent(ev: MotionEvent) = true

  override fun onTouchEvent(e: MotionEvent): Boolean {
    val h = host ?: return false
    if (h.handle == 0L) return false
    val phase = when (e.actionMasked) {
      MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> 0
      MotionEvent.ACTION_MOVE -> 1
      MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> 2
      MotionEvent.ACTION_CANCEL -> 3
      else -> return false
    }
    if (e.actionMasked == MotionEvent.ACTION_DOWN) {
      requestFocus()
      if (TileNative.drags(h.handle, e.x / density, e.y / density)) parent?.requestDisallowInterceptTouchEvent(true)
    }
    if (phase == 1 || phase == 3) {
      for (i in 0 until e.pointerCount) {
        TileNative.touch(h.handle, e.getPointerId(i), phase, e.getX(i) / density, e.getY(i) / density, e.eventTime)
      }
    } else {
      val i = e.actionIndex
      TileNative.touch(h.handle, e.getPointerId(i), phase, e.getX(i) / density, e.getY(i) / density, e.eventTime)
    }
    h.want()
    return true
  }

  private fun press(keyCode: Int, event: KeyEvent, down: Boolean): Boolean {
    val h = host ?: return false
    val name = keyName(keyCode, event) ?: return false
    if (h.handle == 0L) return false
    TileNative.key(h.handle, name, down, event.isShiftPressed)
    h.want()
    return true
  }

  override fun onKeyDown(keyCode: Int, event: KeyEvent) = press(keyCode, event, true) || super.onKeyDown(keyCode, event)

  override fun onKeyUp(keyCode: Int, event: KeyEvent) = press(keyCode, event, false) || super.onKeyUp(keyCode, event)
}

private fun keyName(keyCode: Int, event: KeyEvent): String? = when (keyCode) {
  KeyEvent.KEYCODE_DPAD_UP -> "Up"
  KeyEvent.KEYCODE_DPAD_DOWN -> "Down"
  KeyEvent.KEYCODE_DPAD_LEFT -> "Left"
  KeyEvent.KEYCODE_DPAD_RIGHT -> "Right"
  KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> "Enter"
  KeyEvent.KEYCODE_ESCAPE -> "Escape"
  KeyEvent.KEYCODE_MOVE_HOME -> "Home"
  KeyEvent.KEYCODE_MOVE_END -> "End"
  KeyEvent.KEYCODE_PAGE_UP -> "PageUp"
  KeyEvent.KEYCODE_PAGE_DOWN -> "PageDown"
  KeyEvent.KEYCODE_DEL -> "Backspace"
  KeyEvent.KEYCODE_FORWARD_DEL -> "Delete"
  KeyEvent.KEYCODE_TAB -> "Tab"
  KeyEvent.KEYCODE_SPACE -> "Space"
  else -> event.getUnicodeChar(0).takeIf { it != 0 }?.let { String(Character.toChars(it)) }
}
