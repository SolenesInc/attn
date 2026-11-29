package codes.attn.push

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.content.ContextCompat
import com.facebook.react.modules.core.PermissionAwareActivity
import com.google.firebase.messaging.FirebaseMessaging
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

class AttnPushModule : Module() {
  private val context get() = appContext.reactContext ?: throw CodedException("the app has no context yet")

  override fun definition() = ModuleDefinition {
    Name("AttnPush")

    Events("onToken", "onTap")

    OnCreate { AttnMessagingService.onToken = { token -> sendEvent("onToken", mapOf("token" to token)) } }

    OnDestroy { AttnMessagingService.onToken = null }

    OnNewIntent { intent -> Tap.from(intent)?.let { sendEvent("onTap", it) } }

    AsyncFunction("prepare") { noiseSecret: ByteArray ->
      NoiseSecret.save(context, noiseSecret)
      mapOf("platform" to "fcm")
    }

    AsyncFunction("requestPermission") { promise: Promise ->
      val permission = Manifest.permission.POST_NOTIFICATIONS
      val activity = appContext.currentActivity as? PermissionAwareActivity
      if (activity == null || ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED) {
        promise.resolve(mapOf("granted" to (ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED)))
        return@AsyncFunction
      }
      activity.requestPermissions(arrayOf(permission), permissionRequest) { requestCode, _, results ->
        if (requestCode != permissionRequest) return@requestPermissions false
        promise.resolve(mapOf("granted" to (results.firstOrNull() == PackageManager.PERMISSION_GRANTED)))
        true
      }
    }

    AsyncFunction("token") { promise: Promise ->
      FirebaseMessaging.getInstance().token.addOnCompleteListener { task ->
        if (task.isSuccessful) {
          promise.resolve(task.result)
        } else {
          promise.reject(CodedException("Firebase gave attn no push token: ${task.exception?.message ?: "no reason given"}"))
        }
      }
    }

    Function("launchTap") {
      val intent = appContext.currentActivity?.intent ?: return@Function null
      Tap.from(intent)?.also { Tap.clear(intent) }
    }
  }
}

private const val permissionRequest = 0x4174

internal object Tap {
  private val fields = listOf("home_id", "profile_id", "session_id", "ask_id")
  private const val marker = "codes.attn.push.tap"

  fun put(intent: Intent, note: PushNote) {
    intent.putExtra(marker, true)
    intent.putExtra("home_id", note.homeId)
    intent.putExtra("profile_id", note.profileId)
    intent.putExtra("session_id", note.sessionId)
    intent.putExtra("ask_id", note.askId)
  }

  fun from(intent: Intent): Map<String, String>? {
    if (!intent.getBooleanExtra(marker, false)) return null
    return fields.associateWith { intent.getStringExtra(it) ?: "" }
  }

  fun clear(intent: Intent) {
    intent.removeExtra(marker)
    fields.forEach(intent::removeExtra)
  }
}
