package ai.pooya.pr3

import android.app.Activity
import android.content.ClipData
import android.content.Intent
import android.net.Uri
import androidx.core.content.FileProvider
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

@InvokeArg
class ShareArgs {
  /** Files in the app's cache folder, which the manifest's FileProvider serves. */
  lateinit var paths: Array<String>
}

@InvokeArg
class WorkbookArgs {
  lateinit var name: String
}

/**
 * Hands an exported task to the share sheet (share.rs): the user picks the app it goes
 * to, and that app gets read access to these files only, through the FileProvider.
 */
@TauriPlugin
class SharePlugin(private val activity: Activity) : Plugin(activity) {
  // Every workbook needs a durable local destination even on phones
  // without a spreadsheet app or a Save target in the share sheet.
  @Command
  fun saveWorkbook(invoke: Invoke) {
    try {
      val workbook = invoke.parseArgs(WorkbookArgs::class.java)
      startActivityForResult(invoke, Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
        addCategory(Intent.CATEGORY_OPENABLE)
        type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        putExtra(Intent.EXTRA_TITLE, workbook.name)
        putExtra(Intent.EXTRA_LOCAL_ONLY, true)
      }, "workbookDestination")
    } catch (e: Exception) {
      invoke.reject(e.message ?: "Could not open the file picker")
    }
  }

  @ActivityCallback
  private fun workbookDestination(invoke: Invoke, result: ActivityResult) {
    val uri = result.data?.data
    if (result.resultCode != Activity.RESULT_OK || uri == null) {
      invoke.resolve(JSObject())
      return
    }
    try {
      require(uri.scheme == "content")
      // "t" cuts a file the user replaces: since Android 10, "w" alone may leave the end
      // of a longer one behind the new workbook.
      val file = activity.contentResolver.openFileDescriptor(uri, "wt")
        ?: error("Could not open the new workbook")
      invoke.resolve(JSObject().apply { put("fd", file.detachFd()) })
    } catch (e: Exception) {
      invoke.reject(e.message ?: "Could not create the new workbook")
    }
  }

  @Command
  fun share(invoke: Invoke) {
    try {
      val args = invoke.parseArgs(ShareArgs::class.java)
      val authority = "${activity.packageName}.fileprovider"
      val uris = ArrayList<Uri>(args.paths.map { FileProvider.getUriForFile(activity, authority, File(it)) })
      if (uris.isEmpty()) {
        invoke.reject("nothing to share")
        return
      }
      val workbook = uris.size == 1 && args.paths[0].endsWith(".xlsx")
      val send = Intent(if (workbook) Intent.ACTION_SEND else Intent.ACTION_SEND_MULTIPLE).apply {
        if (workbook) {
          type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
          putExtra(Intent.EXTRA_STREAM, uris[0])
        } else {
          type = "*/*"
          putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
        }
        // The grant reaches the chosen app through the clip data.
        clipData = ClipData.newRawUri(null, uris[0]).also { clip ->
          uris.drop(1).forEach { clip.addItem(ClipData.Item(it)) }
        }
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      }
      activity.startActivity(Intent.createChooser(send, if (workbook) "Save Excel workbook" else "Export task"))
      invoke.resolve()
    } catch (e: Exception) {
      invoke.reject(e.message ?: e.toString())
    }
  }
}
