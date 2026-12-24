package ai.pooya.pr3

import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Handler
import androidx.annotation.RequiresApi
import java.util.concurrent.Executor

/** Owns Android's communication route for one call. Selecting an output also
 * selects its matching input. Never pair, scan for or read device names. */
@RequiresApi(31)
internal class CommunicationAudio(
  private val audio: AudioManager,
  private val main: Handler,
  private val executor: Executor,
  report: (String, Boolean) -> Unit,
) {
  private var timeout: Runnable? = null
  private val routes = CallRoutes(
    available = { devicesForCalls().map { CallDevice(it.id, it.type) } },
    active = { runCatching { audio.communicationDevice?.id }.getOrNull() },
    select = { id ->
      // A device may have gone away between enumeration and the request.
      val device = devicesForCalls().find { it.id == id }
      device != null && runCatching { audio.setCommunicationDevice(device) }.getOrDefault(false)
    },
    clear = { runCatching { audio.clearCommunicationDevice() } },
    timer = { next ->
      timeout?.let { main.removeCallbacks(it) }
      timeout = next
      if (next != null) main.postDelayed(next, 6000L)
    },
    report = report,
  )
  private val devices = object : AudioDeviceCallback() {
    override fun onAudioDevicesAdded(added: Array<AudioDeviceInfo>) = routes.devicesChanged()
    override fun onAudioDevicesRemoved(removed: Array<AudioDeviceInfo>) = routes.devicesChanged()
  }
  private val changed = AudioManager.OnCommunicationDeviceChangedListener { routes.routed() }

  private fun devicesForCalls(): List<AudioDeviceInfo> =
    runCatching { audio.availableCommunicationDevices }.getOrDefault(emptyList())

  fun start(ready: () -> Unit) {
    audio.registerAudioDeviceCallback(devices, main)
    audio.addOnCommunicationDeviceChangedListener(executor, changed)
    // Android's default is still usable on devices with no earpiece.
    routes.request(false) { ready() }
  }

  fun select(speaker: Boolean, done: (Boolean) -> Unit) = routes.request(speaker, done)

  fun close() {
    runCatching { audio.unregisterAudioDeviceCallback(devices) }
    runCatching { audio.removeOnCommunicationDeviceChangedListener(changed) }
    routes.close()
  }
}
