package codes.attn.tileview

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.text.Editable
import android.text.InputFilter
import android.text.InputType
import android.text.TextWatcher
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
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.ScrollView
import com.facebook.react.uimanager.ReactOverflowView
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.viewevent.EventDispatcher
import expo.modules.kotlin.views.ExpoView
import org.json.JSONObject
import kotlin.math.abs

object TileNative {
  init { System.loadLibrary("attn_tile_mobile") }
  @JvmStatic external fun create(surface: Surface, w: Float, h: Float, scale: Float, dark: Boolean, waker: Any): Long
  @JvmStatic external fun attach(handle: Long, surface: Surface, w: Float, h: Float, scale: Float): Boolean
  @JvmStatic external fun detach(handle: Long)
  @JvmStatic external fun resize(handle: Long, w: Float, h: Float, scale: Float)
  @JvmStatic external fun frame(handle: Long): Long
  @JvmStatic external fun touch(handle: Long, id: Int, phase: Int, x: Float, y: Float, timeMs: Long, pen: Boolean, size: Float)
  @JvmStatic external fun key(handle: Long, name: String, down: Boolean, shift: Boolean)
  @JvmStatic external fun drags(handle: Long, x: Float, y: Float): Boolean
  @JvmStatic external fun setFits(handle: Long, fits: Boolean, viewOnly: Boolean)
  @JvmStatic external fun height(handle: Long): Float
  @JvmStatic external fun editor(handle: Long): String?
  @JvmStatic external fun typed(handle: Long, now: String, start: Int, end: Int)
  @JvmStatic external fun leaveField(handle: Long)
  @JvmStatic external fun caret(handle: Long): Long
  @JvmStatic external fun shown(handle: Long, shown: Boolean)
  @JvmStatic external fun setDark(handle: Long, dark: Boolean)
  @JvmStatic external fun setModule(handle: Long, name: String, entry: String, files: String, subject: String)
  @JvmStatic external fun feed(handle: Long, fed: String)
  @JvmStatic external fun answer(handle: Long, answer: String)
  @JvmStatic external fun act(handle: Long, action: String)
  @JvmStatic external fun takeAsks(handle: Long): String?
  @JvmStatic external fun takeWrites(handle: Long): String?
  @JvmStatic external fun free(handle: Long)
}

class AttnTileViewModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("AttnTileView")
    Events("hiddenWrites")

    OnCreate {
      TileHost.onHiddenWrites = { instance, writes ->
        sendEvent("hiddenWrites", mapOf("instance" to instance, "writes" to writes))
      }
    }

    Function("forget") { instance: String ->
      Handler(Looper.getMainLooper()).post { TileHost.all.remove(instance)?.close() }
    }

    Function("feed") { instance: String, fed: String ->
      Handler(Looper.getMainLooper()).post { TileHost.all[instance]?.feed(fed) }
    }

    Function("answer") { instance: String, answer: String ->
      Handler(Looper.getMainLooper()).post { TileHost.all[instance]?.answer(answer) }
    }

    Function("act") { instance: String, action: String ->
      Handler(Looper.getMainLooper()).post { TileHost.all[instance]?.act(action) }
    }

    View(AttnTileView::class) {
      Events("onAsk", "onReady", "onHeight", "onKeyboard")
      Prop("fits") { view: AttnTileView, fits: Boolean -> view.fits = fits }
      Prop("changes") { view: AttnTileView, changes: Boolean -> view.changes = changes }
      Prop("instance") { view: AttnTileView, instance: String -> view.instance = instance }
      Prop("moduleName") { view: AttnTileView, name: String -> view.moduleName = name }
      Prop("moduleEntry") { view: AttnTileView, entry: String -> view.moduleEntry = entry }
      Prop("moduleFiles") { view: AttnTileView, files: String -> view.moduleFiles = files }
      Prop("moduleSubject") { view: AttnTileView, subject: String -> view.moduleSubject = subject }
    }
  }
}

private class Shown(val name: String, val entry: String, val files: String, val subject: String)

/**
 * Creates the Rune views of cards one at a time, the lowest on the screen first. A card is one line
 * high until it draws, so each waits until the one before it has its height, which may push it out of view.
 */
private object CardTurns {
  private val main = Handler(Looper.getMainLooper())
  private val waiting = LinkedHashSet<AttnTileView>()
  private var taking: AttnTileView? = null
  private val turn = Runnable { take() }

  fun wait(view: AttnTileView) {
    if (view !== taking && waiting.add(view)) next()
  }

  fun done(view: AttnTileView) {
    waiting.remove(view)
    if (view !== taking) return
    taking = null
    next()
  }

  private fun next() {
    main.removeCallbacks(turn)
    if (taking == null && waiting.isNotEmpty()) main.post(turn)
  }

  private fun take() {
    val view = waiting.maxByOrNull { it.top() } ?: return
    waiting.remove(view)
    taking = view
    if (!view.start()) done(view)
  }
}

class TileHost : Choreographer.FrameCallback {
  companion object {
    val all = HashMap<String, TileHost>()
    /** Takes what a hidden view saves, because its React view may be gone. */
    var onHiddenWrites: ((String, String) -> Unit)? = null
  }

  var handle = 0L
    private set
  private val main = Handler(Looper.getMainLooper())
  private var posted = false
  private var wanted = true
  private var surface = false
  private var module: Shown? = null
  private val fed = mutableListOf<String>()
  private var action: String? = null
  var onAsk: ((String) -> Unit)? = null
  var onEditor: ((String?) -> Unit)? = null
  var onHeight: ((Float) -> Unit)? = null
  var onFrame: (() -> Unit)? = null
  var height = 0f
    private set
  /** Whether the script has what it reads, so a card with no height now draws nothing. */
  var heard = false
    private set
  private var fits = false
  private var changes = false
  var shown = false
    set(value) {
      if (field != value) {
        field = value
        if (handle != 0L) TileNative.shown(handle, value)
        if (value) want() else {
          schedule()
          giveWrites()
        }
      }
    }
  private val timer = Runnable { want() }

  fun surfaceReady(s: Surface, w: Float, h: Float, scale: Float, dark: Boolean): Boolean {
    surface = if (handle == 0L) {
      handle = TileNative.create(s, w, h, scale, dark, this)
      if (handle != 0L) {
        TileNative.setFits(handle, fits, !fits && !changes)
        TileNative.shown(handle, shown)
        fed.forEach { TileNative.feed(handle, it) }
        fed.clear()
        giveModule()
        action?.let { TileNative.act(handle, it) }
        action = null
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

  fun setModule(name: String, entry: String, files: String, subject: String) {
    module = Shown(name, entry, files, subject)
    if (handle != 0L) giveModule()
    want()
  }

  private fun giveModule() {
    module?.let { TileNative.setModule(handle, it.name, it.entry, it.files, it.subject) }
  }

  fun setFits(value: Boolean, mayChange: Boolean) {
    fits = value
    changes = mayChange
    if (handle != 0L) TileNative.setFits(handle, value, !value && !mayChange)
    want()
  }

  fun feed(value: String) {
    heard = true
    if (handle != 0L) TileNative.feed(handle, value) else fed.add(value)
    want()
  }

  fun answer(value: String) {
    if (handle != 0L) TileNative.answer(handle, value)
    want()
    if (!shown && handle != 0L) {
      TileNative.shown(handle, false)
      giveWrites()
    }
  }

  private fun giveWrites() {
    if (handle == 0L) return
    val instance = all.entries.firstOrNull { it.value === this }?.key ?: return
    TileNative.takeWrites(handle)?.let { onHiddenWrites?.invoke(instance, it) }
  }

  fun act(value: String) {
    if (handle != 0L) TileNative.act(handle, value) else action = value
    want()
  }

  @Suppress("unused")
  fun wake() {
    if (Looper.myLooper() == Looper.getMainLooper()) want() else main.post { want() }
  }

  fun want() {
    wanted = true
    schedule()
  }

  /** Draws at once, so what a script does with a key shows before the next key arrives. */
  fun now() {
    if (!(shown && surface) || handle == 0L) return
    frameNow()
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
    now()
  }

  private fun frameNow() {
    wanted = false
    val out = TileNative.frame(handle)
    if (out and 2L != 0L) wanted = true
    if (out and 4L != 0L) TileNative.takeAsks(handle)?.let { asks -> onAsk?.invoke(asks) }
    if (out and 8L != 0L) onEditor?.invoke(TileNative.editor(handle))
    val now = TileNative.height(handle)
    if (now != height) {
      height = now
      onHeight?.invoke(now)
    }
    onFrame?.invoke()
    main.removeCallbacks(timer)
    val wake = out shr 4
    if (wake > 0) main.postDelayed(timer, wake - 1)
  }

  fun close() {
    shown = false
    main.removeCallbacks(timer)
    if (handle != 0L) TileNative.free(handle)
    handle = 0L
  }
}

class TileField(context: Context) : EditText(context) {
  var typed: ((String, Int, Int) -> Unit)? = null
  var entered: (() -> Unit)? = null
  var left: (() -> Unit)? = null
  private var showing = false
  private val main = Handler(Looper.getMainLooper())

  init {
    setTextColor(Color.TRANSPARENT)
    background = null
    isCursorVisible = false
    setPadding(0, 0, 0, 0)
    importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
    inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
      InputType.TYPE_TEXT_FLAG_AUTO_CORRECT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
    imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN
    filters = arrayOf(InputFilter { written, from, to, _, _, _ ->
      if (!showing && to - from == 1 && written[from] == '\n') {
        main.postAtFrontOfQueue { entered?.invoke() }
        ""
      } else {
        null
      }
    })
    addTextChangedListener(object : TextWatcher {
      override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
      override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
      override fun afterTextChanged(s: Editable?) = tell()
    })
  }

  private fun keyboard() = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager

  fun show(editor: String) {
    val shown = JSONObject(editor)
    showing = true
    val now = shown.getString("text")
    if (text.toString() != now) text.replace(0, text.length, now)
    setSelection(shown.getInt("start"), shown.getInt("end"))
    showing = false
    if (!isFocused) {
      requestFocus()
      raise()
    }
  }

  fun raise() {
    post { keyboard().showSoftInput(this, 0) }
  }

  fun leave() {
    showing = true
    setText("")
    if (isFocused) {
      keyboard().hideSoftInputFromWindow(windowToken, 0)
      clearFocus()
    }
    showing = false
  }

  @Suppress("UNNECESSARY_SAFE_CALL")
  private fun tell() {
    if (!showing && isFocused) typed?.invoke(text.toString(), minOf(selectionStart, selectionEnd), maxOf(selectionStart, selectionEnd))
  }

  override fun bringPointIntoView(offset: Int) = false

  override fun onSelectionChanged(start: Int, end: Int) {
    super.onSelectionChanged(start, end)
    tell()
  }

  override fun onFocusChanged(focused: Boolean, direction: Int, previous: Rect?) {
    super.onFocusChanged(focused, direction, previous)
    if (!focused && !showing) left?.invoke()
  }
}

private const val ABOVE_FIELD = 24

/** Clears the round buttons that `Floats` in `src/chat/ChatScreen.ts` draws 10 to 54 above the chat's lower edge, and the field's own frame. */
private const val BELOW_FIELD = 72

class AttnTileView(context: Context, appContext: AppContext) : ExpoView(context, appContext), SurfaceHolder.Callback {
  private val onAsk by EventDispatcher()
  private val onReady by EventDispatcher<Map<String, String>>()
  private val onHeight by EventDispatcher<Map<String, Float>>()
  private val onKeyboard by EventDispatcher<Map<String, String>>()
  var fits = false
    set(value) {
      field = value
      host?.setFits(value, changes)
      surfaceView.setZOrderMediaOverlay(!value)
    }
  var changes = false
    set(value) {
      field = value
      host?.setFits(fits, value)
    }
  private var editing = false
  private var tapped = false
  private var room = 0
  var instance: String? = null
    set(value) { if (field != value) { field = value; attach() } }
  var moduleName = ""
    set(value) { if (field != value) { field = value; giveModule() } }
  var moduleEntry = ""
    set(value) { if (field != value) { field = value; giveModule() } }
  var moduleFiles = ""
    set(value) { if (field != value) { field = value; giveModule() } }
  var moduleSubject = ""
    set(value) { if (field != value) { field = value; giveModule() } }

  private val surfaceView = SurfaceView(context)
  private val typing = TileField(context)
  private var host: TileHost? = null
  private var holderReady = false
  private val seen = Rect()
  /** An empty surface is black, and an empty clip hides nothing, so a card with no view yet shows one pixel. */
  private val corner = Rect(0, 0, 1, 1)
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
    addView(typing, LayoutParams(1, LayoutParams.WRAP_CONTENT))
    surfaceView.holder.addCallback(this)
    typing.typed = { text, start, end -> onHost { TileNative.typed(it.handle, text, start, end) } }
    typing.entered = {
      onHost {
        TileNative.key(it.handle, "Enter", true, false)
        TileNative.key(it.handle, "Enter", false, false)
        it.now()
      }
    }
    typing.left = { onHost { TileNative.leaveField(it.handle) } }
    isFocusable = true
    isFocusableInTouchMode = true
  }

  private fun onHost(act: (TileHost) -> Unit) {
    val h = host ?: return
    if (h.handle == 0L) return
    act(h)
    h.want()
  }

  private fun edit(editor: String?) {
    if (editor != null && !editing) onKeyboard(emptyMap())
    editing = editor != null
    if (editor != null) typing.show(editor) else typing.leave()
  }

  private fun hasItsHeight(h: Float) = host.let { it != null && it.height > 0 && abs(h - it.height) < 1 }

  private fun placeField() {
    if (!editing) return
    val caret = TileNative.caret(host?.handle ?: return)
    if (caret == -1L) return
    val top = Float.fromBits((caret shr 32).toInt()) * density
    if (typing.translationY != top) {
      typing.translationY = top
      showField()
    }
  }

  private fun showField() {
    val scroll = scroll() ?: return
    if (!editing) return
    val seen = Rect(0, typing.translationY.toInt(), 1, typing.translationY.toInt() + typing.height)
    scroll.offsetDescendantRectToMyCoords(this, seen)
    val over = seen.top - (ABOVE_FIELD * density).toInt() - scroll.scrollY
    val under = seen.bottom + (BELOW_FIELD * density).toInt() - scroll.scrollY - scroll.height
    if (under > 0) scroll.smoothScrollBy(0, under) else if (over < 0) scroll.smoothScrollBy(0, over)
  }

  private fun scroll(): ScrollView? {
    var up = parent
    while (up != null && up !is ScrollView) up = up.parent
    return up as? ScrollView
  }

  private fun attach() {
    val key = instance ?: return
    val next = TileHost.all.getOrPut(key) { TileHost() }
    if (next === host) return
    host?.let { it.shown = false; it.onAsk = null; it.surfaceGone() }
    host = next
    next.onAsk = { asks -> onAsk(mapOf("asks" to asks)) }
    next.onHeight = { height -> onHeight(mapOf("height" to height)) }
    next.onEditor = { editor -> edit(editor) }
    next.onFrame = {
      placeField()
      takeKeys()
      if (next.heard && next.height == 0f) CardTurns.done(this)
    }
    next.setFits(fits, changes)
    giveModule()
    if (holderReady) giveSurface()
    look()
    onReady(emptyMap())
  }

  private fun giveModule() {
    if (moduleName.isEmpty() || moduleEntry.isEmpty() || moduleFiles.isEmpty()) return
    host?.setModule(moduleName, moduleEntry, moduleFiles, moduleSubject)
  }

  fun top(): Int {
    getLocationInWindow(at)
    return at[1]
  }

  /** Creates the card's Rune view, in its turn. */
  fun start(): Boolean = holderReady && host?.handle == 0L && surfaceTaken()

  private fun giveSurface() {
    if (host?.handle != 0L) surfaceTaken()
  }

  private fun surfaceTaken(): Boolean {
    val h = host ?: return false
    if (!h.surfaceReady(surfaceView.holder.surface, width / density, height / density, density, dark)) {
      Log.w("attn-tile", "no host for ${instance}")
      return false
    }
    return true
  }

  override fun surfaceCreated(holder: SurfaceHolder) {}

  override fun surfaceChanged(holder: SurfaceHolder, format: Int, w: Int, h: Int) {
    if (!holderReady) {
      holderReady = true
      giveSurface()
    } else {
      host?.resize(w / density, h / density, density)
      if (hasItsHeight(h / density)) CardTurns.done(this)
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
    CardTurns.done(this)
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

  private fun followRoom() {
    val now = scroll()?.height ?: return
    if (now != room) {
      room = now
      showField()
    }
  }

  private fun look() {
    followRoom()
    val h = host ?: return
    val visible = findVisible()
    h.shown = visible
    if (!visible) CardTurns.done(this) else if (holderReady && h.handle == 0L) CardTurns.wait(this)
    surfaceView.visibility = if (visible) VISIBLE else INVISIBLE
    surfaceView.clipBounds = when {
      h.handle == 0L -> corner
      !visible || (seen.width() == width && seen.height() == height) -> null
      else -> seen
    }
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
      if (TileNative.drags(h.handle, e.x / density, e.y / density)) parent?.requestDisallowInterceptTouchEvent(true)
    }
    fun tell(i: Int, x: Float, y: Float, time: Long) {
      val tool = e.getToolType(i)
      val pen = tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER
      TileNative.touch(h.handle, e.getPointerId(i), phase, x / density, y / density, time, pen, e.getTouchMajor(i) / density)
    }
    if (phase == 1 || phase == 3) {
      if (phase == 1) {
        for (at in 0 until e.historySize) {
          for (i in 0 until e.pointerCount) tell(i, e.getHistoricalX(i, at), e.getHistoricalY(i, at), e.getHistoricalEventTime(at))
        }
      }
      for (i in 0 until e.pointerCount) tell(i, e.getX(i), e.getY(i), e.eventTime)
    } else {
      tell(e.actionIndex, e.getX(e.actionIndex), e.getY(e.actionIndex), e.eventTime)
    }
    if (phase == 2) tapped = true
    h.want()
    return true
  }

  private fun takeKeys() {
    if (tapped) {
      if (editing) typing.raise() else requestFocus()
    }
    tapped = false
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
