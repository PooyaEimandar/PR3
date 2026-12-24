package ai.pooya.pr3

import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

// All transitions run on the main looper. A short request can finish before
// Android delivers onStartCommand, or its cleanup can arrive after a new turn.
internal class ActiveAnswers {
  private val active = mutableSetOf<Long>()
  private var next = 0L
  val idle get() = active.isEmpty()

  fun begin(start: () -> Unit): Long {
    if (idle) start()
    return (++next).also { active.add(it) }
  }

  fun finish(id: Long, stop: () -> Unit) {
    if (active.remove(id) && idle) stop()
  }
}

@InvokeArg
class AnswerArgs {
  var id: Long = 0
}

@TauriPlugin
class AnswerPlugin(activity: Activity) : Plugin(activity) {
  private val context = activity.applicationContext
  private val main = Handler(Looper.getMainLooper())

  @Command
  fun begin(invoke: Invoke) {
    main.post {
      try {
        val id = AnswerService.answers.begin {
          checkNotNull(ContextCompat.startForegroundService(context, Intent(context, AnswerService::class.java)))
        }
        invoke.resolve(JSObject().apply { put("id", id) })
      } catch (_: RuntimeException) {
        // Android can deny a start if the app was already in the background.
        // Let the existing Rust turn continue with normal process priority.
        invoke.reject("Android could not protect this request in the background.")
      }
    }
  }

  @Command
  fun finish(invoke: Invoke) {
    val id = invoke.parseArgs(AnswerArgs::class.java).id
    main.post {
      AnswerService.answers.finish(id) { AnswerService.stopActive() }
      invoke.resolve()
    }
  }
}

/** Keeps the existing Rust host in a foreground process. No message, audio or
 * other user data enters an Intent. Restarting the service must never replay work. */
class AnswerService : Service() {
  companion object {
    internal val answers = ActiveAnswers()
    private var active: AnswerService? = null
    private const val CHANNEL = "pr3-answers"
    private const val NOTIFICATION = 3101

    internal fun stopActive() {
      active?.let {
        it.stopForeground(STOP_FOREGROUND_REMOVE)
        it.stopSelf()
        active = null
      }
    }
  }

  override fun onBind(intent: Intent?) = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
        getSystemService(NotificationManager::class.java).createNotificationChannel(
          NotificationChannel(CHANNEL, getString(R.string.answer_channel), NotificationManager.IMPORTANCE_LOW)
        )
      }
      val open = PendingIntent.getActivity(
        this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE
      )
      val notification = NotificationCompat.Builder(this, CHANNEL)
        .setSmallIcon(R.drawable.ic_answer)
        .setContentTitle(getString(R.string.answer_title))
        .setContentText(getString(R.string.answer_return))
        .setContentIntent(open)
        .setCategory(NotificationCompat.CATEGORY_PROGRESS)
        .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        .setSilent(true)
        .setOngoing(true)
        .build()
      val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
      ServiceCompat.startForeground(this, NOTIFICATION, notification, type)
      active = this
      // Even an already completed request has to meet the promotion deadline.
      if (answers.idle) stopActive()
    } catch (_: RuntimeException) {
      Log.w("PR3", "Android declined foreground execution")
      stopSelf(startId)
    }
    return START_NOT_STICKY
  }

  override fun onDestroy() {
    if (active === this) active = null
    super.onDestroy()
  }
}
