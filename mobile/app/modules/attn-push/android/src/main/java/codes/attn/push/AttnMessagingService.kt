package codes.attn.push

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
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
    val note = message.data["attn"]?.let { PushNote.open(this, it) }
    show(this, message.collapseKey ?: "attn", note)
  }

  companion object {
    @Volatile var onToken: ((String) -> Unit)? = null

    private const val channel = "agents"
    private const val extraTime = "codes.attn.push.time"

    fun show(context: Context, tag: String, note: PushNote?) {
      val manager = context.getSystemService(NotificationManager::class.java)
      val notificationTag = note?.let { n -> n.id?.let { id -> "${n.homeId}/$id" } } ?: tag
      val incomingTime = note?.time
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
      if (incomingTime != null) {
        builder.addExtras(Bundle().apply { putLong(extraTime, incomingTime) })
      }
      manager.notify(notificationTag, 0, builder.build())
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

  companion object {
    fun open(context: Context, ciphertext: String): PushNote? = try {
      val sealed = fromBase64Url(ciphertext)
      val pushKeys = SealedFiles(context).read("push-keys")?.let { JSONObject(it.toString(Charsets.UTF_8)) }
      val key = PushSeal.keyId(sealed)?.let { pushKeys?.optJSONObject(toBase64Url(it)) }?.let { fromBase64Url(it.getString("key")) }
      key?.let { PushSeal.open(it, sealed) }?.let { PushNote(JSONObject(it.toString(Charsets.UTF_8))) }
    } catch (error: JSONException) {
      null
    } catch (error: IllegalArgumentException) {
      null
    }

    private const val base64UrlFlags = Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP

    private fun fromBase64Url(text: String) = Base64.decode(text, base64UrlFlags)

    private fun toBase64Url(bytes: ByteArray) = Base64.encodeToString(bytes, base64UrlFlags)
  }
}

private fun JSONObject.optionalString(key: String): String? = (opt(key) as? String)?.ifEmpty { null }

private fun JSONObject.optionalLong(key: String): Long? = (opt(key) as? Number)?.toLong()
