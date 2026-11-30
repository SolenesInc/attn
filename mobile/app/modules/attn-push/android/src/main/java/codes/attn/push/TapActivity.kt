package codes.attn.push

import android.app.Activity
import android.os.Bundle

class TapActivity : Activity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    Tap.from(intent)?.let(Tap::tapped)
    packageManager.getLaunchIntentForPackage(packageName)?.let(::startActivity)
    finish()
  }
}
