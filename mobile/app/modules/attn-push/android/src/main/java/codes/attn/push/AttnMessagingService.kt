package codes.attn.push

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.os.Bundle
import android.util.Base64
import androidx.core.app.NotificationCompat
import codes.attn.crypto.PushSeal
import codes.attn.keychain.SealedFiles
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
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
        builder.addExtras(
          Bundle().apply {
            putString(extraHomeId, note.homeId)
            putString(extraProfileId, note.profileId)
            note.id?.let { putString(extraId, it) }
            if (incomingTime != null) putLong(extraTime, incomingTime)
          },
        )
      }
      manager.notify(notificationTag, 0, builder.build())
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

class PushNote(json: JSONObject) {
  val type: String? = json.optionalString("type")
  val id: String? = json.optionalString("id")
  val time: Long? = json.optionalLong("time")
  val truncated: Boolean = json.optBoolean("truncated", false)
  val homeId: String = json.getString("home_id")
  val homeName: String = json.getString("home_name")
  val profileId: String = json.getString("profile_id")
  val profileName: String = json.getString("profile_name")
  val sessionId: String = json.getString("session_id")
  val title: String = json.getString("title")
  val askId: String = json.optString("ask_id", "")
  val subText: String? = listOf(homeName, profileName).filter { it.isNotEmpty() }.joinToString(" · ").ifEmpty { null }
  val body: String = run {
    val label = when (json.getString("kind")) {
      "needs_approval" -> "needs approval"
      "ask" -> "asks"
      "run_failed" -> "run failed"
      else -> "waiting"
    }
    val text = json.getString("text")
    if (text.isEmpty()) label else "$label: $text"
  }
}

private fun JSONObject.optionalString(key: String): String? = (opt(key) as? String)?.ifEmpty { null }

private fun JSONObject.optionalLong(key: String): Long? = (opt(key) as? Number)?.toLong()
