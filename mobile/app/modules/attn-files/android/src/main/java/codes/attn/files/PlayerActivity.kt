package codes.attn.files

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.widget.FrameLayout
import android.widget.MediaController
import android.widget.VideoView
import expo.modules.kotlin.Promise
import java.io.File

class PlayerActivity : Activity() {
  private lateinit var video: VideoView

  override fun onCreate(state: Bundle?) {
    super.onCreate(state)
    video = VideoView(this)
    val screen = FrameLayout(this)
    screen.addView(video, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.CENTER))
    setContentView(screen)
    val controls = MediaController(this)
    controls.setAnchorView(video)
    video.setMediaController(controls)
    video.setOnPreparedListener {
      told(true)
      video.start()
    }
    video.setOnErrorListener { _, _, _ ->
      told(false)
      finish()
      true
    }
    video.setVideoURI(intent.data)
  }

  override fun onDestroy() {
    told(false)
    super.onDestroy()
  }

  companion object {
    private var asked: Promise? = null

    private fun told(plays: Boolean) {
      asked?.resolve(plays)
      asked = null
    }

    fun play(context: Context, file: File, promise: Promise) {
      told(false)
      asked = promise
      context.startActivity(Intent(context, PlayerActivity::class.java).setData(Uri.fromFile(file)))
    }
  }
}
