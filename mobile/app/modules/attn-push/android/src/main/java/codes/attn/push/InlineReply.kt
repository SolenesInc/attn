package codes.attn.push

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import androidx.core.app.RemoteInput
import com.facebook.react.HeadlessJsTaskService
import com.facebook.react.bridge.Arguments
import com.facebook.react.bridge.WritableMap
import com.facebook.react.jstasks.HeadlessJsTaskConfig
import java.util.UUID
import java.util.concurrent.CopyOnWriteArraySet

data class InlineReplyRequest(
  val replyId: String,
  val notificationId: String,
  val noteId: String,
  val homeId: String,
  val profileId: String,
  val sessionId: String,
  val askId: String,
  val actionKind: String,
  val questionKey: String,
  val choice: String,
  val call: String,
  val patterns: String,
  val text: String,
  val title: String,
) {
  fun toMap(): Map<String, String> = mapOf(
    "reply_id" to replyId,
    "notification_id" to notificationId,
    "home_id" to homeId,
    "profile_id" to profileId,
    "session_id" to sessionId,
    "ask_id" to askId,
    "action_kind" to actionKind,
    "question_key" to questionKey,
    "choice" to choice,
    "call" to call,
    "patterns" to patterns,
    "text" to text,
    "title" to title,
  )

  fun toWritableMap(): WritableMap = Arguments.createMap().apply {
    putString("reply_id", replyId)
    putString("notification_id", notificationId)
    putString("home_id", homeId)
    putString("profile_id", profileId)
    putString("session_id", sessionId)
    putString("ask_id", askId)
    putString("action_kind", actionKind)
    putString("question_key", questionKey)
    putString("choice", choice)
    putString("call", call)
    putString("patterns", patterns)
    putString("text", text)
    putString("title", title)
  }
}

internal object InlineReply {
  const val taskKey = "AttnInlineReply"
  const val remoteInputKey = "codes.attn.push.reply_text"

  // Above JS's 10 s inlineReplyTimeoutMs so JS handles normal timeouts while capping stalled wake locks and spinners.
  const val taskTimeoutMs = 25_000L

  private const val marker = "codes.attn.push.inline_reply"
  private const val extraReplyId = "codes.attn.push.reply_id"
  private const val extraNotificationId = "codes.attn.push.notification_id"
  private const val extraNoteId = "codes.attn.push.note_id"
  private const val extraHomeId = "codes.attn.push.home_id"
  private const val extraProfileId = "codes.attn.push.profile_id"
  private const val extraSessionId = "codes.attn.push.session_id"
  private const val extraAskId = "codes.attn.push.ask_id"
  private const val extraActionKind = "codes.attn.push.action_kind"
  private const val extraQuestionKey = "codes.attn.push.question_key"
  private const val extraChoice = "codes.attn.push.choice"
  private const val extraCall = "codes.attn.push.call"
  private const val extraPatterns = "codes.attn.push.patterns"
  private const val extraText = "codes.attn.push.text"
  private const val extraTitle = "codes.attn.push.title"
  private const val extraTruncated = "codes.attn.push.truncated"

  private class PendingEntry(
    val request: InlineReplyRequest,
    val watchdog: Runnable,
  )

  private val mainHandler = Handler(Looper.getMainLooper())
  private val pending = HashMap<String, PendingEntry>()
  private var listener: ((Map<String, String>) -> Unit)? = null

  fun listen(next: ((Map<String, String>) -> Unit)?) {
    synchronized(this) {
      listener = next
    }
  }

  fun track(context: Context, request: InlineReplyRequest) {
    val appContext = context.applicationContext
    val watchdog = Runnable {
      complete(
        appContext,
        request.replyId,
        "error",
        "attn did not finish sending your reply in time; open attn to check.",
      )
    }
    synchronized(this) {
      pending.remove(request.replyId)?.let { mainHandler.removeCallbacks(it.watchdog) }
      pending[request.replyId] = PendingEntry(request, watchdog)
    }
    mainHandler.postDelayed(watchdog, taskTimeoutMs)
  }

  fun dispatchIfListening(context: Context, request: InlineReplyRequest): Boolean {
    val appContext = context.applicationContext
    val watchdog = Runnable {
      complete(
        appContext,
        request.replyId,
        "error",
        "attn did not finish sending your reply in time; open attn to check.",
      )
    }
    val current = synchronized(this) {
      val active = listener ?: return false
      pending[request.replyId] = PendingEntry(request, watchdog)
      active
    }
    mainHandler.postDelayed(watchdog, taskTimeoutMs)
    return try {
      current(request.toMap())
      true
    } catch (_: Throwable) {
      val removed = synchronized(this) { pending.remove(request.replyId) }
      removed?.let { mainHandler.removeCallbacks(it.watchdog) }
      false
    }
  }

  fun complete(context: Context, replyId: String, status: String, message: String) {
    val entry = synchronized(this) {
      pending.remove(replyId)
    } ?: return
    mainHandler.removeCallbacks(entry.watchdog)
    val appContext = context.applicationContext
    if (status == "ok" || status == "gone") {
      AttnMessagingService.cancelNotification(appContext, entry.request.notificationId)
    } else {
      AttnMessagingService.showInlineReplyError(appContext, entry.request, message)
    }
  }

  fun failPending(context: Context, replyId: String, message: String) {
    complete(context, replyId, "error", message)
  }

  fun putActionExtras(
    intent: Intent,
    notificationTag: String,
    note: PushNote,
    actionKind: String,
    questionKey: String,
    choice: String,
    call: String = "",
    patterns: String = "",
  ) {
    intent.putExtra(marker, true)
    intent.putExtra(extraTruncated, note.truncated)
    intent.putExtra(extraCall, call)
    intent.putExtra(extraPatterns, patterns)
    intent.putExtra(extraNotificationId, notificationTag)
    intent.putExtra(extraNoteId, note.id ?: "")
    intent.putExtra(extraHomeId, note.homeId)
    intent.putExtra(extraProfileId, note.profileId)
    intent.putExtra(extraSessionId, note.sessionId)
    intent.putExtra(extraAskId, note.askId)
    intent.putExtra(extraActionKind, actionKind)
    intent.putExtra(extraQuestionKey, questionKey)
    intent.putExtra(extraChoice, choice)
    intent.putExtra(extraTitle, note.title)
  }

  fun fromBroadcastIntent(intent: Intent): InlineReplyRequest? {
    if (!intent.getBooleanExtra(marker, false)) return null
    if (intent.getBooleanExtra(extraTruncated, false)) return null
    val actionKind = intent.getStringExtra(extraActionKind) ?: return null
    val choice = intent.getStringExtra(extraChoice) ?: ""
    val text = if (takesText(actionKind, choice) && RemoteInput.getResultsSource(intent) != RemoteInput.SOURCE_CHOICE) {
      RemoteInput.getResultsFromIntent(intent)?.getCharSequence(remoteInputKey)?.toString()?.trim() ?: ""
    } else {
      ""
    }
    val homeId = intent.getStringExtra(extraHomeId) ?: ""
    val profileId = intent.getStringExtra(extraProfileId) ?: ""
    if (homeId.isEmpty() || profileId.isEmpty()) return null
    return InlineReplyRequest(
      replyId = UUID.randomUUID().toString(),
      notificationId = intent.getStringExtra(extraNotificationId) ?: "",
      noteId = intent.getStringExtra(extraNoteId) ?: "",
      homeId = homeId,
      profileId = profileId,
      sessionId = intent.getStringExtra(extraSessionId) ?: "",
      askId = intent.getStringExtra(extraAskId) ?: "",
      actionKind = actionKind,
      questionKey = intent.getStringExtra(extraQuestionKey) ?: "",
      choice = choice,
      call = intent.getStringExtra(extraCall) ?: "",
      patterns = intent.getStringExtra(extraPatterns) ?: "",
      text = text,
      title = intent.getStringExtra(extraTitle) ?: "",
    )
  }

  fun takesText(actionKind: String, choice: String): Boolean =
    actionKind == "waiting_text" || actionKind == "ask_text" || (actionKind == "approval" && choice == "refuse")

  fun putTaskExtras(intent: Intent, request: InlineReplyRequest) {
    intent.putExtra(marker, true)
    intent.putExtra(extraReplyId, request.replyId)
    intent.putExtra(extraNotificationId, request.notificationId)
    intent.putExtra(extraNoteId, request.noteId)
    intent.putExtra(extraHomeId, request.homeId)
    intent.putExtra(extraProfileId, request.profileId)
    intent.putExtra(extraSessionId, request.sessionId)
    intent.putExtra(extraAskId, request.askId)
    intent.putExtra(extraActionKind, request.actionKind)
    intent.putExtra(extraQuestionKey, request.questionKey)
    intent.putExtra(extraChoice, request.choice)
    intent.putExtra(extraCall, request.call)
    intent.putExtra(extraPatterns, request.patterns)
    intent.putExtra(extraText, request.text)
    intent.putExtra(extraTitle, request.title)
  }

  fun fromTaskIntent(intent: Intent?): InlineReplyRequest? {
    if (intent == null || !intent.getBooleanExtra(marker, false)) return null
    val replyId = intent.getStringExtra(extraReplyId) ?: return null
    val actionKind = intent.getStringExtra(extraActionKind) ?: return null
    val homeId = intent.getStringExtra(extraHomeId) ?: ""
    val profileId = intent.getStringExtra(extraProfileId) ?: ""
    if (replyId.isEmpty() || homeId.isEmpty() || profileId.isEmpty()) return null
    return InlineReplyRequest(
      replyId = replyId,
      notificationId = intent.getStringExtra(extraNotificationId) ?: "",
      noteId = intent.getStringExtra(extraNoteId) ?: "",
      homeId = homeId,
      profileId = profileId,
      sessionId = intent.getStringExtra(extraSessionId) ?: "",
      askId = intent.getStringExtra(extraAskId) ?: "",
      actionKind = actionKind,
      questionKey = intent.getStringExtra(extraQuestionKey) ?: "",
      choice = intent.getStringExtra(extraChoice) ?: "",
      call = intent.getStringExtra(extraCall) ?: "",
      patterns = intent.getStringExtra(extraPatterns) ?: "",
      text = intent.getStringExtra(extraText) ?: "",
      title = intent.getStringExtra(extraTitle) ?: "",
    )
  }
}

class InlineReplyReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    val request = InlineReply.fromBroadcastIntent(intent) ?: return
    val needsText = request.actionKind == "waiting_text" || request.actionKind == "ask_text"
    if (needsText && request.text.isEmpty()) {
      AttnMessagingService.showInlineReplyError(context, request, "Reply was empty and was not sent.")
      return
    }
    if (request.actionKind == "ask_choice" && request.choice.trim().isEmpty()) {
      AttnMessagingService.showInlineReplyError(context, request, "No choice was attached to this notification.")
      return
    }
    if (request.actionKind == "approval" && (request.sessionId.isEmpty() || request.call.isEmpty())) {
      AttnMessagingService.showInlineReplyError(context, request, "No call was attached to this notification.")
      return
    }
    if (InlineReply.dispatchIfListening(context, request)) {
      return
    }
    val serviceIntent = Intent(context, InlineReplyTaskService::class.java).apply {
      InlineReply.putTaskExtras(this, request)
    }
    try {
      if (context.startService(serviceIntent) != null) {
        HeadlessJsTaskService.acquireWakeLockNow(context)
      } else {
        AttnMessagingService.showInlineReplyError(
          context,
          request,
          "Could not start background reply; open attn to reply.",
        )
      }
    } catch (_: IllegalStateException) {
      AttnMessagingService.showInlineReplyError(
        context,
        request,
        "Android blocked background reply; open attn to reply.",
      )
    }
  }
}

class InlineReplyTaskService : HeadlessJsTaskService() {
  private val ownedReplyIds = CopyOnWriteArraySet<String>()

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    val taskConfig = getTaskConfig(intent)
    if (taskConfig != null) {
      startTask(taskConfig)
    } else {
      stopSelf(startId)
    }
    return START_NOT_STICKY
  }

  override fun getTaskConfig(intent: Intent?): HeadlessJsTaskConfig? {
    val request = InlineReply.fromTaskIntent(intent) ?: return null
    ownedReplyIds.add(request.replyId)
    InlineReply.track(applicationContext, request)
    return HeadlessJsTaskConfig(
      InlineReply.taskKey,
      request.toWritableMap(),
      InlineReply.taskTimeoutMs,
      true,
    )
  }

  override fun onDestroy() {
    for (replyId in ownedReplyIds) {
      InlineReply.failPending(applicationContext, replyId, "Reply did not finish; open attn to check.")
    }
    ownedReplyIds.clear()
    super.onDestroy()
  }
}
