package codes.attn.push

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.net.Uri
import android.os.Bundle
import android.util.Base64
import androidx.core.app.NotificationCompat
import androidx.core.app.RemoteInput
import codes.attn.crypto.PushSeal
import codes.attn.keychain.SealedFiles
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

class AttnMessagingService : FirebaseMessagingService() {
  override fun onNewToken(token: String) {
    onToken?.invoke(token)
  }

  override fun onMessageReceived(message: RemoteMessage) {
    val payload = message.data["attn"]?.let { PushPayload.open(this, it) }
    if (payload == null) {
      if (message.originalPriority == RemoteMessage.PRIORITY_NORMAL) return
      show(this, message.collapseKey ?: "attn", null)
      return
    }
    if (payload.optString("type") == "clear") {
      PushClear.from(payload)?.let { clear(this, it) }
      return
    }
    val note = try {
      PushNote(payload)
    } catch (error: JSONException) {
      null
    }
    show(this, message.collapseKey ?: "attn", note)
  }

  companion object {
    @Volatile var onToken: ((String) -> Unit)? = null

    private const val channel = "agents"
    private const val extraTime = "codes.attn.push.time"
    private const val extraHomeId = "codes.attn.push.home_id"
    private const val extraProfileId = "codes.attn.push.profile_id"
    private const val extraId = "codes.attn.push.id"

    private const val maxInlineChoices = 3

    fun show(context: Context, tag: String, note: PushNote?) {
      val manager = context.getSystemService(NotificationManager::class.java) ?: return
      val notificationTag = note?.let { n -> n.id?.let { id -> "${n.homeId}/$id" } } ?: tag
      val incomingTime = note?.time
      if (note != null && note.id != null && incomingTime != null) {
        val clearedAt = PushTombstones.get(context, notificationTag)
        if (clearedAt != null && clearedAt >= incomingTime) return
      }
      if (incomingTime != null) {
        val stale = manager.activeNotifications.any { existing ->
          val extras = existing.notification.extras
          existing.tag == notificationTag &&
            existing.id == 0 &&
            extras != null &&
            extras.containsKey(extraTime) &&
            extras.getLong(extraTime) > incomingTime
        }
        if (stale) return
      }
      manager.createNotificationChannel(NotificationChannel(channel, "Agents waiting", NotificationManager.IMPORTANCE_HIGH))
      val open = Intent(context, TapActivity::class.java).apply {
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (note != null) Tap.put(this, note)
      }
      val tap = PendingIntent.getActivity(
        context,
        notificationTag.hashCode(),
        open,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
      val builder = NotificationCompat.Builder(context, channel)
        .setSmallIcon(context.applicationInfo.icon)
        .setContentTitle(note?.title?.ifEmpty { null } ?: "attn")
        .setContentText(note?.body ?: "An agent is waiting")
        .setSubText(note?.subText)
        .setPriority(NotificationCompat.PRIORITY_HIGH)
        .setAutoCancel(true)
        .setContentIntent(tap)
      if (note != null) {
        if (note.expandedBody != note.body || note.chatReply) {
          builder.setStyle(NotificationCompat.BigTextStyle().bigText(note.expandedBody))
        }
        builder.addExtras(
          Bundle().apply {
            putString(extraHomeId, note.homeId)
            putString(extraProfileId, note.profileId)
            note.id?.let { putString(extraId, it) }
            if (incomingTime != null) putLong(extraTime, incomingTime)
          },
        )
        addInlineReplyActions(context, builder, notificationTag, note)
      }
      manager.notify(notificationTag, 0, builder.build())
    }

    private fun addInlineReplyActions(
      context: Context,
      builder: NotificationCompat.Builder,
      notificationTag: String,
      note: PushNote,
    ) {
      if (note.truncated || !note.inlineReply) return
      when (note.kind) {
        "waiting" -> {
          if (note.sessionId.isEmpty()) return
          builder.addAction(textReplyAction(context, notificationTag, note, "waiting_text", ""))
        }
        "needs_approval" -> {
          val approval = note.approval ?: return
          if (note.sessionId.isEmpty()) return
          if (!approval.partial) {
            builder.addAction(approvalAction(context, notificationTag, note, approval, "now", "Now"))
          }
          if (!approval.partial && approval.patterns.isNotEmpty()) {
            builder.addAction(approvalAction(context, notificationTag, note, approval, "always", "Always"))
          }
          builder.addAction(approvalAction(context, notificationTag, note, approval, "refuse", "Refuse"))
        }
        "ask" -> {
          val ask = note.ask ?: return
          if (!ask.inlineReply || note.askId.isEmpty()) return
          if (ask.questionCount == 0) builder.addAction(dismissAction(context, notificationTag, note))
          if (ask.questionCount != 1) return
          val questionKey = ask.questionKey ?: return
          when (ask.questionKind) {
            "text" -> {
              builder.addAction(textReplyAction(context, notificationTag, note, "ask_text", questionKey))
            }
            "one" -> {
              if (ask.choices.isEmpty() || ask.choices.size > maxInlineChoices) return
              for ((index, choice) in ask.choices.withIndex()) {
                val intent = Intent(context, InlineReplyReceiver::class.java).apply {
                  setPackage(context.packageName)
                  data = Uri.parse("attn-push://reply/${Uri.encode(notificationTag)}/choice/$index")
                  InlineReply.putActionExtras(this, notificationTag, note, "ask_choice", questionKey, choice.label)
                }
                val pending = PendingIntent.getBroadcast(
                  context,
                  "$notificationTag#choice#$index".hashCode(),
                  intent,
                  PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                )
                val action = NotificationCompat.Action.Builder(0, choice.label, pending)
                  .setShowsUserInterface(false)
                  .setAuthenticationRequired(true)
                  .build()
                builder.addAction(action)
              }
            }
          }
        }
      }
    }

    private fun dismissAction(
      context: Context,
      notificationTag: String,
      note: PushNote,
    ): NotificationCompat.Action {
      val intent = Intent(context, InlineReplyReceiver::class.java).apply {
        setPackage(context.packageName)
        data = Uri.parse("attn-push://reply/${Uri.encode(notificationTag)}/dismiss")
        InlineReply.putActionExtras(this, notificationTag, note, "ask_dismiss", "", "")
      }
      val pending = PendingIntent.getBroadcast(
        context,
        "$notificationTag#dismiss".hashCode(),
        intent,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
      return NotificationCompat.Action.Builder(0, "Dismiss", pending)
        .setShowsUserInterface(false)
        .setAuthenticationRequired(true)
        .build()
    }

    private fun approvalAction(
      context: Context,
      notificationTag: String,
      note: PushNote,
      approval: PushApproval,
      choice: String,
      title: String,
    ): NotificationCompat.Action {
      val intent = Intent(context, InlineReplyReceiver::class.java).apply {
        setPackage(context.packageName)
        data = Uri.parse("attn-push://reply/${Uri.encode(notificationTag)}/approval/$choice")
        InlineReply.putActionExtras(this, notificationTag, note, "approval", "", choice, approval.call, approval.patternsJson)
      }
      val refuse = choice == "refuse"
      val pending = PendingIntent.getBroadcast(
        context,
        "$notificationTag#approval#$choice".hashCode(),
        intent,
        PendingIntent.FLAG_UPDATE_CURRENT or if (refuse) PendingIntent.FLAG_MUTABLE else PendingIntent.FLAG_IMMUTABLE,
      )
      val action = NotificationCompat.Action.Builder(0, title, pending)
        .setShowsUserInterface(false)
        .setAuthenticationRequired(true)
      if (refuse) {
        action.addRemoteInput(RemoteInput.Builder(InlineReply.remoteInputKey).setLabel("Why (optional)…").setChoices(arrayOf("No reason")).build())
          .setAllowGeneratedReplies(false)
      }
      return action.build()
    }

    private fun textReplyAction(
      context: Context,
      notificationTag: String,
      note: PushNote,
      actionKind: String,
      questionKey: String,
    ): NotificationCompat.Action {
      val intent = Intent(context, InlineReplyReceiver::class.java).apply {
        setPackage(context.packageName)
        data = Uri.parse("attn-push://reply/${Uri.encode(notificationTag)}/text")
        InlineReply.putActionExtras(this, notificationTag, note, actionKind, questionKey, "")
      }
      val pending = PendingIntent.getBroadcast(
        context,
        "$notificationTag#text".hashCode(),
        intent,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
      )
      val remoteInput = RemoteInput.Builder(InlineReply.remoteInputKey)
        .setLabel(if (note.chatReply) "Reply to ${note.title}" else "Reply…")
        .build()
      return NotificationCompat.Action.Builder(0, "Reply", pending)
        .addRemoteInput(remoteInput)
        .setAllowGeneratedReplies(false)
        .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
        .setShowsUserInterface(false)
        .setAuthenticationRequired(true)
        .build()
    }

    fun cancelNotification(context: Context, notificationTag: String) {
      if (notificationTag.isEmpty()) return
      context.getSystemService(NotificationManager::class.java)?.cancel(notificationTag, 0)
    }

    fun showInlineReplyError(context: Context, request: InlineReplyRequest, message: String) {
      val manager = context.getSystemService(NotificationManager::class.java) ?: return
      manager.createNotificationChannel(NotificationChannel(channel, "Agents waiting", NotificationManager.IMPORTANCE_HIGH))
      val open = Intent(context, TapActivity::class.java).apply {
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        Tap.put(this, request.homeId, request.profileId, request.sessionId, request.askId, request.call)
      }
      val tag = request.notificationId.ifEmpty { "attn-reply-error" }
      val tap = PendingIntent.getActivity(
        context,
        tag.hashCode(),
        open,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
      val reason = message.trim()
      val text = if (reason.isEmpty()) "Not sent; open attn to check." else "Not sent: $reason"
      val builder = NotificationCompat.Builder(context, channel)
        .setSmallIcon(context.applicationInfo.icon)
        .setContentTitle(request.title.ifEmpty { "attn" })
        .setContentText(text)
        .setStyle(NotificationCompat.BigTextStyle().bigText(text))
        .setPriority(NotificationCompat.PRIORITY_HIGH)
        .setAutoCancel(true)
        .setContentIntent(tap)
        .addExtras(
          Bundle().apply {
            putString(extraHomeId, request.homeId)
            putString(extraProfileId, request.profileId)
            if (request.noteId.isNotEmpty()) putString(extraId, request.noteId)
          },
        )
      manager.notify(tag, 0, builder.build())
    }

    fun clear(context: Context, clear: PushClear) {
      val tags = clear.ids.asSequence().filter { it.isNotEmpty() }.map { "${clear.homeId}/$it" }.toSet()
      if (tags.isEmpty()) return
      PushTombstones.record(context, tags, clear.time)
      val manager = context.getSystemService(NotificationManager::class.java) ?: return
      for (existing in manager.activeNotifications) {
        val tag = existing.tag ?: continue
        if (existing.id != 0 || tag !in tags) continue
        val extras = existing.notification.extras
        val activeTime = if (extras != null && extras.containsKey(extraTime)) extras.getLong(extraTime) else Long.MIN_VALUE
        if (activeTime <= clear.time) {
          manager.cancel(tag, 0)
        }
      }
    }

    fun reconcile(context: Context, homeId: String, profileId: String, activeIds: List<String>) {
      val manager = context.getSystemService(NotificationManager::class.java) ?: return
      val active = activeIds.toHashSet()
      for (existing in manager.activeNotifications) {
        if (existing.id != 0) continue
        val extras = existing.notification.extras ?: continue
        if (extras.getString(extraHomeId) != homeId) continue
        if (extras.getString(extraProfileId) != profileId) continue
        val id = extras.getString(extraId) ?: continue
        if (id !in active) {
          manager.cancel(existing.tag, 0)
        }
      }
    }
  }
}

internal object PushTombstones {
  private const val prefsName = "codes.attn.push.tombstones"
  private const val ttlMs = 3_600_000L
  private const val maxEntries = 512

  @Synchronized
  fun get(context: Context, key: String, nowMs: Long = System.currentTimeMillis()): Long? {
    val prefs = context.getSharedPreferences(prefsName, Context.MODE_PRIVATE)
    val all = prefs.all
    var editor: SharedPreferences.Editor? = null
    var found: Long? = null
    for ((entryKey, rawValue) in all) {
      val value = rawValue as? Long
      if (value == null || nowMs - value > ttlMs) {
        (editor ?: prefs.edit().also { editor = it }).remove(entryKey)
      } else if (entryKey == key) {
        found = value
      }
    }
    editor?.apply()
    return found
  }

  @Synchronized
  fun record(context: Context, keys: Set<String>, clearedAtMs: Long, nowMs: Long = System.currentTimeMillis()) {
    val prefs = context.getSharedPreferences(prefsName, Context.MODE_PRIVATE)
    val live = HashMap<String, Long>()
    for ((entryKey, rawValue) in prefs.all) {
      val value = rawValue as? Long ?: continue
      if (nowMs - value <= ttlMs) {
        live[entryKey] = value
      }
    }
    for (key in keys) {
      val merged = maxOf(live[key] ?: Long.MIN_VALUE, clearedAtMs)
      if (nowMs - merged <= ttlMs) {
        live[key] = merged
      }
    }
    val kept = if (live.size > maxEntries) {
      live.entries.sortedByDescending { it.value }.take(maxEntries).associate { it.key to it.value }
    } else {
      live
    }
    val editor = prefs.edit().clear()
    for ((entryKey, value) in kept) {
      editor.putLong(entryKey, value)
    }
    editor.apply()
  }
}

internal object PushPayload {
  private const val base64UrlFlags = Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP

  fun open(context: Context, ciphertext: String): JSONObject? = try {
    val sealed = fromBase64Url(ciphertext)
    val pushKeys = SealedFiles(context).read("push-keys")?.let { JSONObject(it.toString(Charsets.UTF_8)) }
    val key = PushSeal.keyId(sealed)?.let { pushKeys?.optJSONObject(toBase64Url(it)) }?.let { fromBase64Url(it.getString("key")) }
    key?.let { PushSeal.open(it, sealed) }?.let { JSONObject(it.toString(Charsets.UTF_8)) }
  } catch (error: JSONException) {
    null
  } catch (error: IllegalArgumentException) {
    null
  }

  private fun fromBase64Url(text: String) = Base64.decode(text, base64UrlFlags)

  private fun toBase64Url(bytes: ByteArray) = Base64.encodeToString(bytes, base64UrlFlags)
}

class PushClear(
  val homeId: String,
  val ids: List<String>,
  val time: Long,
) {
  companion object {
    fun from(json: JSONObject): PushClear? {
      val homeId = json.optionalString("home_id") ?: return null
      val time = json.optionalLong("time") ?: return null
      val rawIds = json.optJSONArray("ids") ?: return null
      val ids = ArrayList<String>(rawIds.length())
      for (i in 0 until rawIds.length()) {
        val id = (rawIds.opt(i) as? String)?.ifEmpty { null } ?: continue
        ids.add(id)
      }
      return PushClear(homeId, ids, time)
    }
  }
}

class PushAskChoice(
  val label: String,
  val description: String?,
)

class PushAskMeta(
  val questionKey: String?,
  val questionKind: String?,
  val prompt: String?,
  val choices: List<PushAskChoice>,
  val recommended: String?,
  val questionCount: Int,
  val inlineReply: Boolean,
) {
  companion object {
    fun from(json: JSONObject?): PushAskMeta? {
      if (json == null) return null
      val rawChoices = json.optJSONArray("choices")
      val choices = ArrayList<PushAskChoice>(rawChoices?.length() ?: 0)
      if (rawChoices != null) {
        for (i in 0 until rawChoices.length()) {
          val item = rawChoices.optJSONObject(i) ?: continue
          val label = item.optionalString("label") ?: continue
          choices.add(PushAskChoice(label = label, description = item.optionalString("description")))
        }
      }
      return PushAskMeta(
        questionKey = json.optionalString("question_key"),
        questionKind = json.optionalString("question_kind"),
        prompt = json.optionalString("prompt"),
        choices = choices,
        recommended = json.optionalString("recommended"),
        questionCount = json.optInt("question_count", 0),
        inlineReply = json.optBoolean("inline_reply", false),
      )
    }
  }
}

class PushApproval(
  val call: String,
  val patterns: List<String>,
  val partial: Boolean,
) {
  val patternsJson: String get() = JSONArray(patterns).toString()

  companion object {
    fun from(json: JSONObject?): PushApproval? {
      val call = json?.optionalString("call") ?: return null
      val raw = json.optJSONArray("patterns")
      val patterns = ArrayList<String>(raw?.length() ?: 0)
      if (raw != null) {
        for (i in 0 until raw.length()) {
          (raw.opt(i) as? String)?.let { patterns.add(it) }
        }
      }
      return PushApproval(call, patterns, json.optBoolean("partial", false))
    }
  }
}

class PushNote(json: JSONObject) {
  val type: String? = json.optionalString("type")
  val id: String? = json.optionalString("id")
  val time: Long? = json.optionalLong("time")
  val truncated: Boolean = json.optBoolean("truncated", false)
  val inlineReply: Boolean = json.optBoolean("inline_reply", false)
  val chatReply: Boolean = json.optBoolean("chat_reply", false)
  val homeId: String = json.getString("home_id")
  val homeName: String = json.getString("home_name")
  val profileId: String = json.getString("profile_id")
  val profileName: String = json.getString("profile_name")
  val sessionId: String = json.getString("session_id")
  val title: String = json.getString("title")
  val kind: String = json.getString("kind")
  val rawText: String = json.getString("text")
  val askId: String = json.optString("ask_id", "")
  val ask: PushAskMeta? = PushAskMeta.from(json.optJSONObject("ask"))
  val approval: PushApproval? = PushApproval.from(json.optJSONObject("approval"))
  val subText: String? = if (chatReply) null else listOf(homeName, profileName).filter { it.isNotEmpty() }.joinToString(" · ").ifEmpty { null }
  private val asks = if (ask?.questionCount == 0) "says" else "asks"
  val body: String = run {
    val label = when (kind) {
      "needs_approval" -> "needs approval"
      "ask" -> asks
      "run_failed" -> "run failed"
      else -> "waiting"
    }
    if (chatReply) rawText else if (rawText.isEmpty()) label else "$label: $rawText"
  }
  val expandedBody: String = run {
    val meta = ask
    if (kind != "ask" || truncated || !inlineReply || meta == null || !meta.inlineReply) {
      return@run body
    }
    val lines = ArrayList<String>()
    val prompt = meta.prompt?.trim().orEmpty()
    if (prompt.isNotEmpty() && prompt != rawText) {
      if (rawText.isEmpty() || (rawText.endsWith("…") && prompt.startsWith(rawText.dropLast(1)))) {
        lines.add("$asks: $prompt")
      } else {
        lines.add(body)
        lines.add(prompt)
      }
    } else {
      lines.add(body)
    }
    for (choice in meta.choices) {
      val desc = choice.description?.trim().orEmpty()
      if (desc.isNotEmpty()) {
        lines.add("${choice.label}: $desc")
      }
    }
    lines.joinToString("\n")
  }
}

private fun JSONObject.optionalString(key: String): String? = (opt(key) as? String)?.ifEmpty { null }

private fun JSONObject.optionalLong(key: String): Long? = (opt(key) as? Number)?.toLong()
