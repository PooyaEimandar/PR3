package ai.pooya.pr3

import android.media.AudioDeviceInfo

/** Only endpoints offered for two-way communication can be selected. A music-only
 * Bluetooth connection does not provide a microphone for the call. */
internal data class CallDevice(val id: Int, val type: Int) {
  val route: String? get() = when (type) {
    AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET -> "bluetooth"
    AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_USB_HEADSET,
    AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_HEARING_AID -> "headset"
    AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> "phone"
    AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> "speaker"
    else -> null
  }
}

/** All events run on the main thread. Selecting a device is asynchronous. In particular,
 * an accepted Bluetooth request doesn't mean the hands-free link is ready for speech. */
internal class CallRoutes(
  private val available: () -> List<CallDevice>,
  private val active: () -> Int?,
  private val select: (Int) -> Boolean,
  private val clear: () -> Unit,
  private val timer: (Runnable?) -> Unit,
  private val report: (String, Boolean) -> Unit,
) {
  private var ports = emptyList<CallDevice>()
  // Android may briefly choose speaker while a car disconnects. Only an
  // explicit user choice should pin the call to speaker on a device change.
  private var speakerRequested = false
  private var pending: CallDevice? = null
  private var completion: ((Boolean) -> Unit)? = null
  private var closed = false
  private val failed = mutableSetOf<Int>()

  private fun privateDevice(allowNewLink: Boolean = true): CallDevice? {
    val current = active()
    val external = ports.filter {
      it.id !in failed && (it.route == "bluetooth" || it.route == "headset") &&
        (allowNewLink || it.id == current)
    }
    return external.find { it.id == current } ?: external.firstOrNull()
      ?: ports.find { it.route == "phone" }
  }

  fun request(loudspeaker: Boolean, done: (Boolean) -> Unit) {
    if (closed || completion != null) {
      done(false)
      return
    }
    ports = available().filter { it.route != null }
    failed.clear()
    completion = done
    val target = if (loudspeaker) ports.find { it.route == "speaker" } else privateDevice()
    switch(target)
  }

  private fun switch(target: CallDevice?) {
    pending = target
    timer(null)
    if (target == null) {
      finish(false)
    } else if (!select(target.id)) {
      rejected(target)
    } else if (active() == target.id) {
      finish(true)
    } else {
      timer(Runnable {
        if (!closed && pending == target) {
          if (active() == target.id) finish(true) else rejected(target, timedOut = true)
        }
      })
    }
  }

  private fun rejected(target: CallDevice, timedOut: Boolean = false) {
    // A car can refuse hands-free audio even while it is connected for music.
    // Cancel the delayed request before it can steal audio back from the phone.
    clear()
    if (target.route == "bluetooth" || target.route == "headset") {
      // A removed accessory may be reconnected with the same ID. Skip only
      // devices that are still present and already refused this request.
      if (target in ports) failed.add(target.id)
      // After a timeout use an active alternative or the handset immediately.
      switch(privateDevice(allowNewLink = !timedOut))
    } else {
      finish(false)
    }
  }

  private fun finish(ok: Boolean) {
    if (ok) speakerRequested = pending?.route == "speaker"
    timer(null)
    pending = null
    val done = completion
    completion = null
    reportActive()
    done?.invoke(ok)
  }

  private fun reportActive() {
    val current = active()
    val device = ports.find { it.id == current } ?: return
    val speaker = device.route == "speaker"
    val label = if (speaker) privateDevice()?.route else device.route
    report(label ?: "phone", speaker)
  }

  fun routed() {
    if (closed) return
    val target = pending
    if (target == null) reportActive()
    else if (active() == target.id) finish(true)
  }

  fun devicesChanged() {
    if (closed) return
    val next = available().filter { it.route != null }
    if (next.toSet() == ports.toSet()) return
    ports = next
    failed.retainAll(ports.map { it.id }.toSet())
    val target = pending
    when {
      target != null && target !in ports -> rejected(target)
      target != null && target.route != "phone" -> return
      speakerRequested && target == null -> reportActive()
      else -> {
        val preferred = privateDevice()
        if (preferred != target) switch(preferred)
      }
    }
  }

  fun close() {
    if (closed) return
    closed = true
    timer(null)
    pending = null
    clear()
    completion?.invoke(false)
    completion = null
  }
}
