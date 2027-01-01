package ai.pooya.pr3

import android.app.Activity
import android.content.Intent
import android.graphics.Bitmap
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.util.Base64
import java.io.ByteArrayOutputStream
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import androidx.activity.result.ActivityResult
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import org.json.JSONArray

@InvokeArg
class FolderArgs { lateinit var grant: String; var key: String? = null; var sample: Int = 0 }

@TauriPlugin
class DocumentFoldersPlugin(private val activity: Activity) : Plugin(activity) {
    private val io = java.util.concurrent.Executors.newSingleThreadExecutor()
    private val resolver get() = activity.contentResolver
    private val read = Intent.FLAG_GRANT_READ_URI_PERMISSION

    override fun onDestroy(activity: AppCompatActivity) {
        io.shutdown()
        super.onDestroy(activity)
    }

    @Command fun pick(invoke: Invoke) {
        startActivityForResult(invoke, Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            addFlags(read)
            putExtra(Intent.EXTRA_LOCAL_ONLY, true)
        }, "picked")
    }
    @ActivityCallback private fun picked(invoke: Invoke, result: ActivityResult) {
        val tree = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || tree == null) { invoke.resolve(JSObject()); return }
        try {
            val id = DocumentsContract.getTreeDocumentId(tree)
            val uri = DocumentsContract.buildDocumentUriUsingTree(tree,id)
            val label = resolver.query(uri,arrayOf(Document.COLUMN_DISPLAY_NAME),null,null,null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            } ?: id
            invoke.resolve(JSObject().apply { put("grant",tree.toString()); put("label",label) })
        } catch (e: Exception) { invoke.reject(e.message ?: "Could not access folder") }
    }
    @Command fun children(invoke: Invoke) = io.execute {
        try {
            val a = invoke.parseArgs(FolderArgs::class.java)
            val tree = Uri.parse(a.grant)
            val uri = DocumentsContract.buildChildDocumentsUriUsingTree(tree,a.key ?: DocumentsContract.getTreeDocumentId(tree))
            val entries = JSONArray()
            resolver.query(uri,arrayOf(Document.COLUMN_DOCUMENT_ID,Document.COLUMN_DISPLAY_NAME,Document.COLUMN_MIME_TYPE,Document.COLUMN_SIZE,Document.COLUMN_LAST_MODIFIED),null,null,null)?.use { cursor ->
                while(cursor.moveToNext()) {
                    if(entries.length() >= 100000) error("Choose a smaller directory")
                    val key = cursor.getString(0) ?: continue
                    val name = cursor.getString(1) ?: continue
                    entries.put(JSObject().apply {
                        put("key",key); put("name",name); put("directory",cursor.getString(2) == Document.MIME_TYPE_DIR)
                        if(!cursor.isNull(3) && cursor.getLong(3)>=0) put("size",cursor.getLong(3))
                        if(!cursor.isNull(4) && cursor.getLong(4)>0) put("modified",cursor.getLong(4))
                    })
                }
                if(cursor.extras.getBoolean(DocumentsContract.EXTRA_LOADING,false)) error("Folder provider is still loading")
                cursor.extras.getString(DocumentsContract.EXTRA_ERROR)?.let { error(it) }
            } ?: error("Folder provider is unavailable")
            invoke.resolve(JSObject().apply { put("entries",entries) })
        } catch(e: Exception) { invoke.reject(e.message ?: "Folder access unavailable") }
    }
    @Command fun open(invoke: Invoke) = io.execute {
        try {
            val a=invoke.parseArgs(FolderArgs::class.java)
            val uri=DocumentsContract.buildDocumentUriUsingTree(Uri.parse(a.grant),requireNotNull(a.key))
            val file=resolver.openFileDescriptor(uri,"r") ?: error("Could not open file")
            invoke.resolve(JSObject().apply { put("fd",file.detachFd()) })
        } catch(e: Exception) { invoke.reject(e.message ?: "Could not read document") }
    }
    // Retrieve one downscaled frame at a time so cancellation bounds the work
    // and neither a full video nor decoded frames enter the webview.
    @Command fun frame(invoke: Invoke) = io.execute {
        try {
            if (Build.VERSION.SDK_INT < 27) error("Video indexing requires Android 8.1 or later.")
            val a = invoke.parseArgs(FolderArgs::class.java)
            val uri = DocumentsContract.buildDocumentUriUsingTree(Uri.parse(a.grant), requireNotNull(a.key))
            val result = JSObject()
            resolver.openFileDescriptor(uri, "r")?.use { file ->
                require(file.statSize in 1..(64L * 1024 * 1024))
                val decoder = MediaMetadataRetriever()
                try {
                    decoder.setDataSource(file.fileDescriptor)
                    val ms = decoder.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull()
                        ?: error("Missing video duration")
                    require(ms in 1..86_400_000L)
                    val count = ((ms + 2999) / 3000).coerceIn(1, 12).toInt()
                    require(a.sample in 0 until count)
                    val time = ms * (2 * a.sample + 1) / (2 * count)
                    result.put("count", count)
                    result.put("ms", time)
                    decoder.getScaledFrameAtTime(time * 1000, MediaMetadataRetriever.OPTION_CLOSEST, 1280, 1280)?.let { bitmap ->
                        try {
                            val bytes = ByteArrayOutputStream()
                            if (bitmap.compress(Bitmap.CompressFormat.JPEG, 92, bytes)) {
                                result.put("jpeg", Base64.encodeToString(bytes.toByteArray(), Base64.NO_WRAP))
                            }
                        } finally { bitmap.recycle() }
                    }
                } finally { decoder.release() }
            } ?: error("Video unavailable")
            invoke.resolve(result)
        } catch (e: Exception) { invoke.reject(e.message ?: "Could not read video") }
    }

    @Command fun release(invoke: Invoke) {
        try {
            val tree=Uri.parse(invoke.parseArgs(FolderArgs::class.java).grant)
            if(resolver.persistedUriPermissions.any { it.uri==tree && it.isReadPermission }) resolver.releasePersistableUriPermission(tree,read)
            invoke.resolve(JSObject())
        } catch(e: Exception) { invoke.reject(e.message ?: "Could not revoke permission") }
    }
}
