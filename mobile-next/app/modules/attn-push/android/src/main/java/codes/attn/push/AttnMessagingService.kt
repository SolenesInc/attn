package codes.attn.push

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.util.Base64
import androidx.core.app.NotificationCompat
import codes.attn.crypto.Hpke
import codes.attn.keychain.SealedFiles
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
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

    fun show(context: Context, tag: String, note: PushNote?) {
      val manager = context.getSystemService(NotificationManager::class.java)
      manager.createNotificationChannel(NotificationChannel(channel, "Agents waiting", NotificationManager.IMPORTANCE_HIGH))
      val open = context.packageManager.getLaunchIntentForPackage(context.packageName)!!.apply {
        addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        if (note != null) Tap.put(this, note)
      }
      val tap = PendingIntent.getActivity(
        context,
        tag.hashCode(),
        open,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
      val notification = NotificationCompat.Builder(context, channel)
        .setSmallIcon(context.applicationInfo.icon)
        .setContentTitle(note?.title ?: "attn")
        .setContentText(note?.body ?: "An agent is waiting")
        .setSubText(note?.let { "${it.homeName} · ${it.profileName}" })
        .setPriority(NotificationCompat.PRIORITY_HIGH)
        .setAutoCancel(true)
        .setContentIntent(tap)
        .build()
      manager.notify(tag, 0, notification)
    }
  }
}

class PushNote(json: JSONObject) {
  val homeId: String = json.getString("home_id")
  val homeName: String = json.getString("home_name")
  val profileId: String = json.getString("profile_id")
  val profileName: String = json.getString("profile_name")
  val sessionId: String = json.getString("session_id")
  val title: String = json.getString("title")
  val askId: String = json.optString("ask_id", "")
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
    private val info = "attn push v1".toByteArray()

    fun open(context: Context, ciphertext: String): PushNote? {
      val secret = NoiseSecret.read(context) ?: return null
      val sealed = try {
        Base64.decode(ciphertext, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
      } catch (error: IllegalArgumentException) {
        return null
      }
      val plaintext = Hpke.open(secret, info, sealed) ?: return null
      return try {
        PushNote(JSONObject(plaintext.toString(Charsets.UTF_8)))
      } catch (error: org.json.JSONException) {
        null
      }
    }
  }
}

internal object NoiseSecret {
  private fun files(context: Context) = SealedFiles(context, "attn-push", "codes.attn.push")

  fun save(context: Context, secret: ByteArray) = files(context).write("noise-secret", secret)

  fun read(context: Context): ByteArray? = try {
    files(context).read("noise-secret")
  } catch (error: java.security.GeneralSecurityException) {
    null
  }
}
