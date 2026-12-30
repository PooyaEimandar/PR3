package ai.pooya.pr3

import android.app.Activity
import android.app.ActivityManager
import android.app.ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE
import android.os.Build
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

/**
 * Why Android ended PR3 before, such as too little memory or a fault, for PR3's log on
 * the device (event_log.rs). Android 11 and later keep the last few, and tell an app only
 * about itself. Its description and trace stay out: they may quote what PR3 handled.
 */
@TauriPlugin
class EndedPlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun list(invoke: Invoke) {
    val ends = JSArray()
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      val manager = activity.getSystemService(ActivityManager::class.java)
      for (end in manager?.getHistoricalProcessExitReasons(null, 0, MOST).orEmpty()) {
        // Only the app's own process, not the web view's helpers.
        if (end.processName != activity.packageName) continue
        ends.put(JSObject().apply {
          put("at", end.timestamp)
          put("reason", end.reason)
          put("status", end.status)
          put("mb", maxOf(end.rss, end.pss) / 1024)
          put("inFront", end.importance <= IMPORTANCE_FOREGROUND_SERVICE)
        })
      }
    }
    invoke.resolve(JSObject().apply { put("ends", ends) })
  }

  private companion object {
    const val MOST = 8
  }
}
