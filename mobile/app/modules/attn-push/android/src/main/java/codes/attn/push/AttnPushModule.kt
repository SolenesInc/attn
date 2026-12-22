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

    Events("onToken", "onTap", "onInlineReply")

    OnCreate { AttnMessagingService.onToken = { token -> sendEvent("onToken", mapOf("token" to token)) } }

    OnDestroy {
      AttnMessagingService.onToken = null
      InlineReply.listen(null)
    }

    OnStartObserving("onTap") { Tap.listen { tap -> sendEvent("onTap", tap) } }

    OnStopObserving("onTap") { Tap.listen(null) }

    OnStartObserving("onInlineReply") { InlineReply.listen { reply -> sendEvent("onInlineReply", reply) } }

    OnStopObserving("onInlineReply") { InlineReply.listen(null) }

    AsyncFunction("target") { mapOf("platform" to "fcm") }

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

    Function("launchTap") { Tap.takeKept() }

    AsyncFunction("completeInlineReply") { replyId: String, status: String, message: String ->
      InlineReply.complete(context, replyId, status, message)
    }

    AsyncFunction("reconcile") { homeId: String, profileId: String, activeIds: List<String> ->
      AttnMessagingService.reconcile(context, homeId, profileId, activeIds)
    }
  }
}

private const val permissionRequest = 0x4174

internal object Tap {
  private val fields = listOf("home_id", "profile_id", "session_id", "ask_id", "call")
  private const val marker = "codes.attn.push.tap"
  private var kept: Map<String, String>? = null
  private var listener: ((Map<String, String>) -> Unit)? = null

  @Synchronized fun listen(next: ((Map<String, String>) -> Unit)?) {
    listener = next
    if (next != null) takeKept()?.let(next)
  }

  @Synchronized fun tapped(tap: Map<String, String>) {
    val current = listener
    if (current == null) kept = tap else current(tap)
  }

  @Synchronized fun takeKept() = kept.also { kept = null }

  fun put(intent: Intent, note: PushNote) {
    put(intent, note.homeId, note.profileId, note.sessionId, note.askId, note.approval?.call ?: "")
  }

  fun put(intent: Intent, homeId: String, profileId: String, sessionId: String, askId: String, call: String) {
    intent.putExtra(marker, true)
    intent.putExtra("home_id", homeId)
    intent.putExtra("profile_id", profileId)
    intent.putExtra("session_id", sessionId)
    intent.putExtra("ask_id", askId)
    intent.putExtra("call", call)
  }

  fun from(intent: Intent): Map<String, String>? {
    if (!intent.getBooleanExtra(marker, false)) return null
    return fields.associateWith { intent.getStringExtra(it) ?: "" }
  }
}
