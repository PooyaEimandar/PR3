package ai.pooya.pr3

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognitionSupport
import android.speech.RecognitionSupportCallback
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.util.Base64
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import androidx.annotation.RequiresApi
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Locale
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

@InvokeArg
class LanguageNamesArgs {
  /** BCP 47 tags. */
  lateinit var tags: Array<String>
}

@InvokeArg
class StartArgs {
  /** Receives {"partial": text} while the user speaks, or {"error": why, "code": …}. */
  lateinit var onEvent: Channel
  lateinit var locale: String
}

@InvokeArg
class CaptureArgs {
  /**
   * Receives {"pcm": base64 of 16-bit little-endian samples}, 16 kHz mono, about ten
   * times a second; or {"error": why} once, when capture fails.
   */
  lateinit var onAudio: Channel
  /** For a call: the source meant for voice calls, which evens out the voice's loudness. */
  var call: Boolean = false
}

@InvokeArg
class PlayArgs {
  /** Base64 of 16-bit little-endian samples, 24 kHz mono: PR3's voice in a call. */
  lateinit var pcm: String
}

@InvokeArg
class CallAudioArgs {
  lateinit var onRoute: Channel
}

@InvokeArg
class LoudspeakerArgs {
  var on: Boolean = false
}

@InvokeArg
class SpeakArgs {
  lateinit var text: String
  lateinit var locale: String
  /** After what is still to be spoken, rather than interrupting it. */
  var queue: Boolean = false
}

/**
 * The Android half of pr3-speech (docs Sec. 4.3). Recognition uses only the on-device
 * recognizer (Android 12+); where a phone has none, PR3 offers no voice input rather
 * than send audio to a server. Replies are spoken by TextToSpeech with a voice that
 * needs no network. Both need the activity's main thread, so every call runs there.
 * For PR3's own speech pack, which hears languages the phone's recognizer does not, it
 * also captures the microphone raw (captureStart), and the app transcribes on the phone.
 * In a call it plays PR3's own voice, made by the call model, raw (callPlay), with the
 * phone in its communication mode for the call's length (callAudioBegin, callAudioEnd).
 */
@TauriPlugin(
  permissions = [Permission(strings = [Manifest.permission.RECORD_AUDIO], alias = "microphone")]
)
class SpeechPlugin(private val activity: Activity) : Plugin(activity) {
  private val main = Handler(Looper.getMainLooper())
  private var recognizer: SpeechRecognizer? = null
  private var session: Session? = null
  private var capture: Capture? = null
  /** PR3's voice in a call; commands may come on any thread, so it is used under its lock. */
  private val playerLock = Any()
  private var player: Player? = null
  /** The audio mode before a call put the phone in its communication mode. */
  private var modeBeforeCall: Int? = null
  private var communication: CommunicationAudio? = null
  private var tts: TextToSpeech? = null
  private var nextReply = 0L
  /** Bumped when speech stops, so speech asked for before then is dropped. */
  private var voiceGeneration = 0
  private var ttsReady = false
  private val waitingForTts = mutableListOf<(TextToSpeech?) -> Unit>()
  /** How often to look for an on-device voice, half a second apart. */
  private val voiceTries = 6

  /** Whether this phone recognizes speech on the device, and in which language. */
  @Command
  fun status(invoke: Invoke) {
    val result = JSObject()
    result.put("onDevice", onDeviceRecognition())
    result.put("locale", Locale.getDefault().toLanguageTag())
    invoke.resolve(result)
  }

  /**
   * The languages this phone recognizes on the device: {"installed": [...], "available":
   * [...], "voices": [...]}, BCP 47 tags; available ones download on first use, and
   * voices are the languages replies can be spoken in. Android 13 and later can tell
   * which languages it recognizes; before that, only the phone's own language is offered.
   */
  @Command
  fun languages(invoke: Invoke) {
    main.post {
      withTts { engine ->
        val voices = JSArray(engine?.let { onDeviceVoices(it) }.orEmpty())
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || !onDeviceRecognition()) {
          val result = JSObject()
          result.put("installed", JSArray())
          result.put("available", JSArray())
          result.put("voices", voices)
          invoke.resolve(result)
        } else {
          recognitionLanguages(invoke, voices)
        }
      }
    }
  }

  /** What the phone calls each language, in its own: the web view names only the common ones. */
  @Command
  fun languageNames(invoke: Invoke) {
    val names = JSObject()
    for (tag in invoke.parseArgs(LanguageNamesArgs::class.java).tags) {
      names.put(tag, Locale.forLanguageTag(tag).displayName)
    }
    invoke.resolve(names)
  }

  /** The languages of the voices that run on the phone, none that needs the network. */
  private fun onDeviceVoices(engine: TextToSpeech): List<String> =
    engine.voices.orEmpty()
      .filter {
        !it.isNetworkConnectionRequired &&
          !it.features.orEmpty().contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED)
      }
      .map { it.locale.toLanguageTag() }
      .distinct()
      .sorted()

  @RequiresApi(Build.VERSION_CODES.TIRAMISU)
  private fun recognitionLanguages(invoke: Invoke, voices: JSArray) {
    // A recognizer of its own, so a voice note in progress is not disturbed.
    val probe = SpeechRecognizer.createOnDeviceSpeechRecognizer(activity)
    val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
      .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
    probe.checkRecognitionSupport(
      intent,
      ContextCompat.getMainExecutor(activity),
      object : RecognitionSupportCallback {
        override fun onSupportResult(support: RecognitionSupport) {
          probe.destroy()
          val result = JSObject()
          result.put("installed", JSArray(support.installedOnDeviceLanguages))
          result.put(
            "available",
            JSArray(support.supportedOnDeviceLanguages + support.pendingOnDeviceLanguages)
          )
          result.put("voices", voices)
          invoke.resolve(result)
        }

        override fun onError(error: Int) {
          probe.destroy()
          invoke.reject("could not list the speech languages (error $error)", "failed")
        }
      }
    )
  }

  /** Starts listening, asking for the microphone the first time. */
  @Command
  fun start(invoke: Invoke) {
    if (getPermissionState("microphone") == PermissionState.GRANTED) {
      begin(invoke)
    } else {
      requestPermissionForAlias("microphone", invoke, "microphoneAnswered")
    }
  }

  @PermissionCallback
  private fun microphoneAnswered(invoke: Invoke) {
    if (getPermissionState("microphone") == PermissionState.GRANTED) {
      begin(invoke)
    } else {
      invoke.reject("the microphone", "denied")
    }
  }

  private fun begin(invoke: Invoke) {
    val args = invoke.parseArgs(StartArgs::class.java)
    main.post {
      if (session?.done == false) {
        invoke.reject("already listening", "busy")
        return@post
      }
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S ||
        !SpeechRecognizer.isOnDeviceRecognitionAvailable(activity)
      ) {
        invoke.reject("no on-device speech recognition on this phone", "unavailable")
        return@post
      }
      stopVoice()
      val engine = recognizer
        ?: SpeechRecognizer.createOnDeviceSpeechRecognizer(activity).also { recognizer = it }
      val started = Session(engine, args.onEvent, args.locale)
      session = started
      started.listen()
      invoke.resolve()
    }
  }

  /** Starts capturing the microphone raw for the speech pack, asking for it the first time. */
  @Command
  fun captureStart(invoke: Invoke) {
    if (getPermissionState("microphone") == PermissionState.GRANTED) {
      beginCapture(invoke)
    } else {
      requestPermissionForAlias("microphone", invoke, "captureMicrophoneAnswered")
    }
  }

  @PermissionCallback
  private fun captureMicrophoneAnswered(invoke: Invoke) {
    if (getPermissionState("microphone") == PermissionState.GRANTED) {
      beginCapture(invoke)
    } else {
      invoke.reject("the microphone", "denied")
    }
  }

  private fun beginCapture(invoke: Invoke) {
    val args = invoke.parseArgs(CaptureArgs::class.java)
    main.post {
      capture?.stop()
      capture = null
      stopVoice()
      val started = Capture(args.onAudio, args.call)
      val why = started.start()
      if (why != null) {
        invoke.reject(why, "failed")
        return@post
      }
      capture = started
      val status = JSObject()
      status.put("duplex", started.duplex)
      invoke.resolve(status)
    }
  }

  /** Stops capturing; what was not sent yet is dropped. */
  @Command
  fun captureStop(invoke: Invoke) {
    main.post {
      capture?.stop()
      capture = null
      invoke.resolve()
    }
  }

  /** Open the hands-free link before starting capture or playing the greeting. */
  @Command
  fun callAudioBegin(invoke: Invoke) {
    val args = invoke.parseArgs(CallAudioArgs::class.java)
    main.post {
      val audio = activity.getSystemService(AudioManager::class.java)
      if (modeBeforeCall != null) {
        invoke.reject("call audio is already active", "failed")
        return@post
      }
      try {
        modeBeforeCall = audio.mode
        audio.mode = AudioManager.MODE_IN_COMMUNICATION
        if (Build.VERSION.SDK_INT >= 31) {
          val route = CommunicationAudio(audio, main, activity.mainExecutor) { privateRoute, speaker ->
            val status = JSObject()
            status.put("privateRoute", privateRoute)
            status.put("speaker", speaker)
            // The webview may have closed while the headset connected.
            runCatching { args.onRoute.send(status) }
          }
          communication = route
          route.start { invoke.resolve() }
        } else {
          @Suppress("DEPRECATION")
          audio.isSpeakerphoneOn = false
          invoke.resolve()
        }
      } catch (_: RuntimeException) {
        closeCommunication()
        invoke.reject("could not start call audio", "failed")
      }
    }
  }

  private fun closeCommunication() {
    val previous = modeBeforeCall ?: return
    modeBeforeCall = null
    val audio = activity.getSystemService(AudioManager::class.java)
    if (Build.VERSION.SDK_INT >= 31) {
      communication?.close()
      communication = null
    } else {
      @Suppress("DEPRECATION")
      audio.isSpeakerphoneOn = false
    }
    runCatching { audio.mode = previous }
  }

  override fun onDestroy(activity: AppCompatActivity) {
    closeCommunication()
    super.onDestroy(activity)
  }

  /** The call ended: its voice stops and the phone's audio mode is put back. */
  @Command
  fun callAudioEnd(invoke: Invoke) {
    synchronized(playerLock) {
      player?.stop()
      player = null
    }
    main.post {
      try {
        closeCommunication()
      } finally {
        invoke.resolve()
      }
    }
  }

  /** Queues PR3's voice behind what is still to be played. */
  @Command
  fun callPlay(invoke: Invoke) {
    val args = invoke.parseArgs(PlayArgs::class.java)
    val pcm = try {
      Base64.decode(args.pcm, Base64.NO_WRAP)
    } catch (e: IllegalArgumentException) {
      invoke.reject("the voice could not be read", "failed")
      return
    }
    val why = synchronized(playerLock) {
      val current = player ?: Player().also { player = it }
      current.play(pcm)
    }
    if (why != null) invoke.reject(why, "failed") else invoke.resolve()
  }

  /** Stops PR3's voice at once, dropping what waits. */
  @Command
  fun callStopPlaying(invoke: Invoke) {
    synchronized(playerLock) {
      player?.stop()
      player = null
    }
    invoke.resolve()
  }

  /** A muted call may resume only after the selected output is active. */
  @Command
  fun callLoudspeaker(invoke: Invoke) {
    val args = invoke.parseArgs(LoudspeakerArgs::class.java)
    fun complete(ok: Boolean) {
      val answer = JSObject()
      answer.put("on", ok)
      invoke.resolve(answer)
    }
    main.post {
      if (modeBeforeCall == null) {
        complete(false)
      } else if (Build.VERSION.SDK_INT >= 31) {
        communication?.select(args.on, ::complete) ?: complete(false)
      } else {
        @Suppress("DEPRECATION")
        activity.getSystemService(AudioManager::class.java).isSpeakerphoneOn = args.on
        complete(true)
      }
    }
  }

  /** Stops listening and answers with the transcript: {"text": …}. */
  @Command
  fun stop(invoke: Invoke) {
    main.post {
      val current = session
      if (current == null) {
        invoke.reject("not listening", "idle")
        return@post
      }
      current.stop(invoke)
    }
  }

  /** Stops listening and discards what was heard. */
  @Command
  fun cancel(invoke: Invoke) {
    main.post {
      session?.let {
        it.done = true
        it.engine.cancel()
      }
      session = null
      invoke.resolve()
    }
  }

  /** Speaks a reply, interrupting anything still being spoken, or after it with `queue`. */
  @Command
  fun speak(invoke: Invoke) {
    val args = invoke.parseArgs(SpeakArgs::class.java)
    main.post {
      if (!args.queue) stopVoice()
      val generation = voiceGeneration
      val id = (++nextReply).toString()
      withTts { engine ->
        if (generation != voiceGeneration) {
          invoke.resolve()
        } else if (engine == null) {
          invoke.reject("text-to-speech is unavailable on this phone", "unavailable")
        } else {
          speakWith(engine, args, invoke, voiceTries, generation, id)
        }
      }
    }
  }

  /** Whether anything is still being spoken. */
  @Command
  fun speaking(invoke: Invoke) {
    main.post {
      val result = JSObject()
      result.put("speaking", tts?.isSpeaking == true)
      invoke.resolve(result)
    }
  }

  private fun speakWith(engine: TextToSpeech, args: SpeakArgs, invoke: Invoke, tries: Int, generation: Int, id: String) {
    if (generation != voiceGeneration) {
      invoke.resolve()
      return
    }
    val locale = Locale.forLanguageTag(args.locale)
    // Only a voice that runs on the phone: none that needs the network.
    val voice = engine.voices.orEmpty()
      .filter {
        !it.isNetworkConnectionRequired &&
          it.locale.language == locale.language &&
          !it.features.orEmpty().contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED)
      }
      .sortedWith(compareBy({ it.locale != locale }, { -it.quality }, { it.latency }))
      .firstOrNull()
    if (voice == null) {
      // A freshly started engine may still be installing its voices; wait for them.
      if (tries > 1) {
        main.postDelayed({ speakWith(engine, args, invoke, tries - 1, generation, id) }, 500)
      } else {
        invoke.reject("no on-device voice for ${locale.displayName}", "unavailable")
      }
      return
    }
    engine.voice = voice
    val mode = if (args.queue) TextToSpeech.QUEUE_ADD else TextToSpeech.QUEUE_FLUSH
    if (engine.speak(args.text, mode, null, id) == TextToSpeech.SUCCESS) {
      invoke.resolve()
    } else {
      invoke.reject("could not speak", "failed")
    }
  }

  private fun stopVoice() {
    voiceGeneration++
    tts?.stop()
  }

  @Command
  fun stopSpeaking(invoke: Invoke) {
    main.post {
      stopVoice()
      invoke.resolve()
    }
  }

  private fun onDeviceRecognition(): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
      SpeechRecognizer.isOnDeviceRecognitionAvailable(activity)

  /** Runs `use` once TextToSpeech has started, with null if it cannot; the next use tries again. */
  private fun withTts(use: (TextToSpeech?) -> Unit) {
    if (ttsReady) {
      use(tts)
      return
    }
    waitingForTts.add(use)
    if (tts != null) return
    tts = TextToSpeech(activity) { status ->
      main.post {
        ttsReady = status == TextToSpeech.SUCCESS
        if (!ttsReady) {
          tts?.shutdown()
          tts = null
        }
        // A use may ask again at once, so the list is emptied before any runs.
        val waiting = waitingForTts.toList()
        waitingForTts.clear()
        waiting.forEach { it(tts) }
      }
    }
  }

  /**
   * One push-to-talk session. The recognizer ends a segment on its own after a pause;
   * while the user still holds the button, it starts another and the transcript grows.
   */
  private inner class Session(
    val engine: SpeechRecognizer,
    private val events: Channel,
    private val locale: String
  ) : RecognitionListener {
    var done = false
    private var heard = ""
    private var segment = ""
    private var stopping: Invoke? = null
    private var failure: String? = null
    private var failureCode = "failed"

    private fun intent(): Intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
      .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
      .putExtra(RecognizerIntent.EXTRA_LANGUAGE, locale)
      .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
      .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)

    fun listen() {
      engine.setRecognitionListener(this)
      engine.startListening(intent())
    }

    fun stop(invoke: Invoke) {
      if (done) {
        answer(invoke)
        return
      }
      stopping = invoke
      engine.stopListening()
      // If the recognizer has not answered within two seconds, what it heard stands.
      main.postDelayed({ if (!done) end(null) }, 2000)
    }

    private fun transcript(): String =
      listOf(heard, segment).filter { it.isNotBlank() }.joinToString(" ").trim()

    private fun answer(invoke: Invoke) {
      session = null
      val why = failure
      if (why == null) {
        val result = JSObject()
        result.put("text", transcript())
        invoke.resolve(result)
      } else {
        invoke.reject(why, failureCode)
      }
    }

    /** Ends the session; a failure before the user lets go is reported when they do. */
    private fun end(why: String?, code: String = "failed") {
      if (done) return
      done = true
      failure = why
      failureCode = code
      val waiting = stopping
      if (waiting != null) {
        answer(waiting)
      } else if (why != null) {
        // The user still holds the button: tell them now, not when they let go.
        val event = JSObject()
        event.put("error", why)
        event.put("code", code)
        events.send(event)
      }
    }

    override fun onPartialResults(partial: Bundle) {
      if (done) return
      segment = partial.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull() ?: return
      preview()
    }

    private fun preview() {
      val event = JSObject()
      event.put("partial", transcript())
      events.send(event)
    }

    override fun onResults(results: Bundle) {
      if (done) return
      results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.let { segment = it }
      heard = transcript()
      segment = ""
      if (stopping != null) {
        end(null)
      } else {
        // The final recognition may correct the partial or be the first text.
        // Keep it visible during a pause without submitting a chat turn.
        preview()
        listen()
      }
    }

    override fun onError(code: Int) {
      if (done) return
      when {
        stopping != null -> end(null)
        // A pause while the user still holds the button: keep listening.
        code == SpeechRecognizer.ERROR_NO_MATCH || code == SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> listen()
        // The language's on-device model is not on the phone yet: Android 13+ downloads
        // it on request. Only the model is downloaded; no audio leaves the phone.
        code == SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE &&
          Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU -> {
          engine.triggerModelDownload(intent())
          val language = Locale.forLanguageTag(locale).displayName
          end("Android is downloading the on-device speech model for $language; try again in a minute", "unavailable")
        }
        code == SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED ||
          code == SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> end(describe(code), "unavailable")
        else -> end(describe(code))
      }
    }

    override fun onReadyForSpeech(params: Bundle?) {}
    override fun onBeginningOfSpeech() {}
    override fun onRmsChanged(rmsdB: Float) {}
    override fun onBufferReceived(buffer: ByteArray?) {}
    override fun onEndOfSpeech() {}
    override fun onEvent(eventType: Int, params: Bundle?) {}
  }

  /**
   * The microphone, raw: 16 kHz mono from the source meant for speech recognition, or in
   * a call the one meant for voice calls, sent as it comes on a thread of its own.
   * Nothing is kept here.
   */
  private class Capture(private val events: Channel, private val call: Boolean) {
    @Volatile private var running = true
    private var record: AudioRecord? = null
    private var echo: AcousticEchoCanceler? = null
    val duplex: Boolean get() = echo != null

    // Bind to this recorder's session. VOICE_COMMUNICATION may have enabled it
    // already. Only let the caller interrupt when we can verify echo removal.
    private fun attachEchoCanceler(session: Int) {
      try {
        val effect = AcousticEchoCanceler.create(session) ?: return
        echo = effect
        if (!effect.enabled) effect.setEnabled(true)
        if (!effect.enabled) releaseEchoCanceler()
      } catch (_: RuntimeException) {
        releaseEchoCanceler()
      }
    }

    private fun releaseEchoCanceler() {
      val effect = echo
      echo = null
      effect?.release()
    }

    /** Starts recording; answers why it cannot, or null. */
    @SuppressLint("MissingPermission") // the caller has the microphone permission
    fun start(): String? {
      val least = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
      if (least <= 0) return "the microphone cannot record at 16 kHz"
      val made = try {
        AudioRecord(
          if (call) MediaRecorder.AudioSource.VOICE_COMMUNICATION else MediaRecorder.AudioSource.VOICE_RECOGNITION,
          RATE,
          AudioFormat.CHANNEL_IN_MONO,
          AudioFormat.ENCODING_PCM_16BIT,
          maxOf(least, RATE * 2)
        )
      } catch (e: Exception) {
        return e.message ?: "the microphone failed"
      }
      if (made.state != AudioRecord.STATE_INITIALIZED) {
        made.release()
        return "the microphone is unavailable"
      }
      if (call) attachEchoCanceler(made.audioSessionId)
      try {
        made.startRecording()
      } catch (e: IllegalStateException) {
        releaseEchoCanceler()
        made.release()
        return e.message ?: "the microphone failed"
      }
      record = made
      Thread({ pump(made) }, "pr3-capture").start()
      return null
    }

    private fun pump(record: AudioRecord) {
      val chunk = ShortArray(if (call) RATE / 25 else RATE / 10)
      val bytes = ByteBuffer.allocate(chunk.size * 2).order(ByteOrder.LITTLE_ENDIAN)
      try {
        while (running) {
          val read = record.read(chunk, 0, chunk.size)
          if (read < 0) {
            if (running) {
              val event = JSObject()
              event.put("error", "the microphone stopped (error $read)")
              events.send(event)
            }
            break
          }
          if (read == 0) continue
          bytes.clear()
          for (i in 0 until read) bytes.putShort(chunk[i])
          val event = JSObject()
          event.put("pcm", Base64.encodeToString(bytes.array(), 0, read * 2, Base64.NO_WRAP))
          events.send(event)
        }
      } finally {
        releaseEchoCanceler()
        record.release()
      }
    }

    /** Stops recording; the pump releases the recorder once its last read returns. */
    fun stop() {
      running = false
      try {
        record?.stop()
      } catch (_: IllegalStateException) {
      }
      record = null
    }

    companion object {
      const val RATE = 16000
    }
  }

  /**
   * PR3's voice in a call, 24 kHz mono, written to an AudioTrack on a thread of its own
   * so callPlay returns at once. Stopping releases it; the next answer makes a new one.
   */
  private class Player {
    private val queue = LinkedBlockingQueue<ByteArray>()
    @Volatile private var running = true
    @Volatile private var track: AudioTrack? = null
    /** Why the voice cannot play, set by the pump when the track fails. */
    @Volatile private var failed: String? = null

    init {
      val least = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT)
      try {
        val made = AudioTrack.Builder()
          .setAudioAttributes(
            AudioAttributes.Builder()
              .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
              .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
              .build()
          )
          .setAudioFormat(
            AudioFormat.Builder()
              .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
              .setSampleRate(RATE)
              .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
              .build()
          )
          .setTransferMode(AudioTrack.MODE_STREAM)
          .setBufferSizeInBytes(maxOf(least, RATE * 2 / 5))
          .build()
        // Keep capacity for jitter, but start as soon as the synthesizer's
        // first buffered speech arrives. Some routes have a fixed threshold.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
          runCatching { made.setStartThresholdInFrames(minOf(RATE / 10, made.bufferSizeInFrames)) }
        }
        made.play()
        track = made
        Thread({ pump(made) }, "pr3-call-voice").start()
      } catch (e: Exception) {
        failed = e.message ?: "the speaker is unavailable"
      }
    }

    /** Queues `pcm`; answers why it cannot be played, or null. */
    fun play(pcm: ByteArray): String? {
      failed?.let { return it }
      if (!running) return "the call's voice stopped"
      queue.put(pcm)
      return null
    }

    private fun pump(track: AudioTrack) {
      try {
        while (running) {
          val pcm = queue.poll(100, TimeUnit.MILLISECONDS) ?: continue
          var at = 0
          while (running && at < pcm.size) {
            val wrote = track.write(pcm, at, pcm.size - at)
            if (wrote < 0) {
              failed = "the speaker failed (error $wrote)"
              running = false
              break
            }
            at += wrote
          }
        }
      } finally {
        track.release()
      }
    }

    /** Stops at once; the pump releases the track once its last write returns. */
    fun stop() {
      running = false
      queue.clear()
      try {
        track?.pause()
        track?.flush()
      } catch (_: IllegalStateException) {
      }
      track = null
    }

    companion object {
      const val RATE = 24000
    }
  }

  private fun describe(code: Int): String = when (code) {
    SpeechRecognizer.ERROR_AUDIO -> "the microphone failed"
    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "PR3 may not use the microphone"
    SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "the speech recognizer is busy"
    SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED -> "this language has no on-device speech recognition"
    SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> "this language's on-device speech model is not installed"
    else -> "speech recognition failed (error $code)"
  }
}
