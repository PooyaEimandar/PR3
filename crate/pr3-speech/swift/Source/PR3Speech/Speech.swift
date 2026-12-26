// The Apple half of pr3-speech. Recognition runs on the device only
// (requiresOnDeviceRecognition): where a language's on-device model is missing, opening
// fails rather than sending audio to a server. Replies are spoken with the system's
// on-device voices.
//
// Functions that answer return a JSON string the caller frees with pr3_speech_free:
// {"ok": …}, {"denied": "<what>"}, {"unavailable": "<why>"} or {"error": "<reason>"}.
// Listening is one session at a time, whose events are read with pr3_speech_next.
// Calls that wait for the user (permission prompts) or for audio are never made on the
// main thread. During a call (pr3_speech_call_begin), listening and speaking share one
// engine with the system's voice processing, which takes PR3's own voice out of what
// the microphone hears. PR3's own speech pack captures the microphone raw instead
// (pr3_speech_capture_*), as 16 kHz mono samples it reads in turn.

import AVFoundation
import Foundation
import Speech

@_cdecl("pr3_speech_free")
public func pr3SpeechFree(_ text: UnsafeMutablePointer<CChar>?) {
    free(text)
}

private let lock = NSLock()
private var recognizer: SFSpeechRecognizer?
private var session: Session?
/// Made on the first reply spoken, so listening alone never sets up audio output.
private var synthesizer: AVSpeechSynthesizer?
/// The call under way, if any.
private var call: Call?
/// Raw capture for the speech pack, if it runs.
private var capture: Capture?

/// Opens the on-device recognizer for `locale` (a BCP 47 tag; empty for the system's
/// language) and answers with the locale it recognizes. Without an on-device model for
/// that language, it tries the same language in another region, then gives up.
@_cdecl("pr3_speech_open")
public func pr3SpeechOpen(_ locale: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar> {
    let wanted = String(cString: locale)
    let preferred = wanted.isEmpty ? Locale.current : Locale(identifier: wanted)
    guard let found = onDeviceRecognizer(for: preferred) else {
        let name = Locale.current.localizedString(forIdentifier: preferred.identifier) ?? preferred.identifier
        return reply(["unavailable": "no on-device speech recognition for \(name) on this device"])
    }
    // Results arrive on this queue, not the main thread, which a host may be blocking.
    found.queue = OperationQueue()
    lock.lock()
    recognizer = found
    lock.unlock()
    return reply(["ok": tag(found.locale.identifier)])
}

/// Every language this device recognizes on the device, as BCP 47 tags: those whose
/// on-device model is installed. Needs no permission.
@_cdecl("pr3_speech_languages")
public func pr3SpeechLanguages() -> UnsafeMutablePointer<CChar> {
    let tags = SFSpeechRecognizer.supportedLocales()
        .filter { SFSpeechRecognizer(locale: $0)?.supportsOnDeviceRecognition == true }
        .map { tag($0.identifier) }
    return reply(["ok": Array(Set(tags)).sorted()])
}

/// The languages of this device's voices, as BCP 47 tags: the ones replies can be
/// spoken in. Needs no permission.
@_cdecl("pr3_speech_voices")
public func pr3SpeechVoices() -> UnsafeMutablePointer<CChar> {
    let tags = AVSpeechSynthesisVoice.speechVoices().filter(isPlain).map { tag($0.language) }
    return reply(["ok": Array(Set(tags)).sorted()])
}

/// Asks for speech recognition and the microphone, the first time with the system's
/// prompts, and waits for the answers.
@_cdecl("pr3_speech_authorize")
public func pr3SpeechAuthorize() -> UnsafeMutablePointer<CChar> {
    if speechStatus() != .authorized {
        return reply(["denied": "speech recognition"])
    }
    if !microphoneAllowed() {
        return reply(["denied": "the microphone"])
    }
    return reply(["ok": ""])
}

/// Starts listening on the microphone.
@_cdecl("pr3_speech_start")
public func pr3SpeechStart() -> UnsafeMutablePointer<CChar> {
    lock.lock()
    let opened = recognizer
    lock.unlock()
    guard let opened = opened else {
        return reply(["error": "speech recognition is not open"])
    }
    guard opened.isAvailable else {
        return reply(["unavailable": "speech recognition is unavailable right now"])
    }
    // Current before it begins, so a voice that stops meanwhile leaves the audio
    // session to it. In a call the voice goes on: its echo is cancelled.
    let during = currentCall()
    let new = Session(call: during)
    lock.lock()
    session = new
    lock.unlock()
    if during == nil {
        stopSpeaking()
    }
    do {
        try new.begin(with: opened)
    } catch {
        new.finish(with: ["error": describe(error)])
        return reply(["error": describe(error)])
    }
    return reply(["ok": ""])
}

/// The listening session's next event, waiting up to `timeoutMs`: {"partial": text} as
/// the user speaks; then one of {"final": text}, {"cancelled": true} or {"error": why},
/// after which the microphone is released; or {"timeout": true}.
@_cdecl("pr3_speech_next")
public func pr3SpeechNext(_ timeoutMs: Int) -> UnsafeMutablePointer<CChar> {
    guard let current = currentSession() else {
        return reply(["error": "not listening"])
    }
    return reply(current.next(timeout: Double(timeoutMs) / 1000))
}

/// Stops listening; the session ends with the final transcript.
@_cdecl("pr3_speech_stop")
public func pr3SpeechStop() {
    currentSession()?.stop()
}

/// Stops listening and discards what was heard.
@_cdecl("pr3_speech_cancel")
public func pr3SpeechCancel() {
    currentSession()?.cancel()
}

/// Speaks `text` with the best installed voice for `locale` (empty for the system's
/// language): after what is still to be spoken if `queue` is not 0, otherwise
/// interrupting it. Answers once speaking starts, with the voice's name.
@_cdecl("pr3_speech_speak")
public func pr3SpeechSpeak(
    _ text: UnsafePointer<CChar>,
    _ locale: UnsafePointer<CChar>,
    _ queue: Int32
) -> UnsafeMutablePointer<CChar> {
    let wanted = String(cString: locale)
    let language = tag(wanted.isEmpty ? Locale.current.identifier : wanted)
    guard let spoken = bestVoice(for: language) else {
        // Another language's voice would read it as gibberish.
        let name = Locale.current.localizedString(forIdentifier: language) ?? language
        return reply(["unavailable": "no voice for \(name) on this device"])
    }
    let utterance = AVSpeechUtterance(string: String(cString: text))
    utterance.voice = spoken
    if let during = currentCall() {
        during.say(utterance, after: queue != 0)
        return reply(["ok": spoken.name])
    }
    #if os(iOS)
        do {
            let audio = AVAudioSession.sharedInstance()
            try audio.setCategory(.playback, mode: .spokenAudio, options: .duckOthers)
            try audio.setActive(true)
        } catch {
            return reply(["error": describe(error)])
        }
    #endif
    let speaker = voice()
    if queue == 0 {
        speaker.stopSpeaking(at: .immediate)
    }
    speaker.speak(utterance)
    return reply(["ok": spoken.name])
}

/// 1 while anything is still being spoken or waits to be, else 0.
@_cdecl("pr3_speech_speaking")
public func pr3SpeechSpeaking() -> Int32 {
    if let during = currentCall() {
        return during.speaking ? 1 : 0
    }
    return speaking() ? 1 : 0
}

@_cdecl("pr3_speech_stop_speaking")
public func pr3SpeechStopSpeaking() {
    stopSpeaking()
}

/// Opens a call: from now until pr3_speech_call_end, listening and speaking share one
/// engine. Answers {"ok": true} where the system cancels the voice's echo, {"ok": false}
/// where it cannot, so the caller listens only while nothing is spoken.
@_cdecl("pr3_speech_call_begin")
public func pr3SpeechCallBegin() -> UnsafeMutablePointer<CChar> {
    pr3SpeechCallEnd()
    stopSpeaking()
    let new = Call()
    do {
        try new.begin()
    } catch {
        new.end()
        return reply(["error": describe(error)])
    }
    lock.lock()
    call = new
    lock.unlock()
    return reply(["ok": new.cancelsEcho])
}

/// Asks for the microphone alone, the first time with the system's prompt, and waits
/// for the answer: all the speech pack needs.
@_cdecl("pr3_speech_microphone")
public func pr3SpeechMicrophone() -> UnsafeMutablePointer<CChar> {
    microphoneAllowed() ? reply(["ok": ""]) : reply(["denied": "the microphone"])
}

/// Starts capturing the microphone as 16 kHz mono for the speech pack, ending any
/// capture before it. In a call it takes the call's audio, without PR3's own voice.
@_cdecl("pr3_speech_capture_start")
public func pr3SpeechCaptureStart() -> UnsafeMutablePointer<CChar> {
    guard microphoneAllowed() else {
        return reply(["denied": "the microphone"])
    }
    pr3SpeechCaptureStop()
    let during = currentCall()
    if during == nil {
        stopSpeaking()
    }
    let new = Capture(call: during)
    do {
        try new.begin()
    } catch {
        new.end()
        return reply(["error": describe(error)])
    }
    lock.lock()
    capture = new
    lock.unlock()
    return reply(["ok": ""])
}

/// Moves up to `capacity` captured samples into `into`, waiting up to `timeoutMs` for
/// some, and answers how many; -1 once capture has ended, as when the microphone was
/// lost.
@_cdecl("pr3_speech_capture_read")
public func pr3SpeechCaptureRead(_ timeoutMs: Int, _ into: UnsafeMutablePointer<Float>, _ capacity: Int) -> Int {
    lock.lock()
    let current = capture
    lock.unlock()
    guard let current = current else {
        return -1
    }
    return current.read(timeout: Double(timeoutMs) / 1000, into: into, capacity: capacity)
}

/// Stops capturing and drops what was not read.
@_cdecl("pr3_speech_capture_stop")
public func pr3SpeechCaptureStop() {
    lock.lock()
    let ended = capture
    capture = nil
    lock.unlock()
    ended?.end()
}

/// Plays `count` samples of PR3's own voice, 24 kHz mono, after what is still to be
/// played: the voice of a call PR3 answers with its own speech model. Answers 1, or 0
/// when no call is under way.
@_cdecl("pr3_speech_call_play")
public func pr3SpeechCallPlay(_ samples: UnsafePointer<Float>, _ count: Int) -> Int32 {
    guard let during = currentCall() else {
        return 0
    }
    during.play(samples, count: count)
    return 1
}

/// Sends a call's sound to the loudspeaker (`on` not 0) or the earpiece, and answers
/// 1 if it could; a Mac has one output and always answers 0.
@_cdecl("pr3_speech_call_loudspeaker")
public func pr3SpeechCallLoudspeaker(_ on: Int32) -> Int32 {
    #if os(iOS)
        do {
            try AVAudioSession.sharedInstance().overrideOutputAudioPort(on != 0 ? .speaker : .none)
            return 1
        } catch {
            return 0
        }
    #else
        return 0
    #endif
}

/// Ends the call, if one is under way.
@_cdecl("pr3_speech_call_end")
public func pr3SpeechCallEnd() {
    lock.lock()
    let ended = call
    call = nil
    lock.unlock()
    ended?.end()
}

private func currentCall() -> Call? {
    lock.lock()
    defer { lock.unlock() }
    return call
}

/// One engine with the system's voice processing for both directions of a call. The
/// voice is written to buffers and played by this engine, so the echo canceller knows
/// what PR3 says and takes it out of what the microphone hears.
private final class Call {
    /// Replaced, with its player, when voice processing will not start.
    private var engine = AVAudioEngine()
    private var player = AVAudioPlayerNode()
    private var observers: [NSObjectProtocol] = []
    private let playing = AVAudioFormat(standardFormatWithSampleRate: 24000, channels: 1)!
    private let writer = AVSpeechSynthesizer()
    private let state = NSLock()
    /// The listening session's request the microphone feeds, if one runs, and the speech
    /// pack's capture.
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var sink: Capture?
    /// Utterances waiting to be written, whether one is being written, and how many
    /// buffers wait to be played.
    private var waiting: [AVSpeechUtterance] = []
    private var writing = false
    private var scheduled = 0
    /// Bumped when speech stops, so buffers of speech already stopped are dropped.
    private var generation = 0
    private(set) var cancelsEcho = false

    func begin() throws {
        #if os(iOS)
            let audio = AVAudioSession.sharedInstance()
            // In phone uses the normal call route. Only an explicit Speaker choice overrides it.
            try audio.setCategory(.playAndRecord, mode: .voiceChat)
            try audio.setActive(true)
        #endif
        do {
            try start(processing: true)
        } catch {
            // Without voice processing the call still runs, half duplex: a new engine,
            // since one that had it keeps the devices it joined.
            stop()
            engine = AVAudioEngine()
            player = AVAudioPlayerNode()
            try start(processing: false)
        }
        // The engine stops when the devices change, as when voice processing joins
        // them or headphones are plugged in; started again, the call goes on, and if it
        // cannot, the call's listener hears that the microphone was lost.
        observers.append(NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { [weak self] _ in
            self?.restart()
        })
        #if os(iOS)
            // A phone call or an alarm takes the audio away and stops the engine. The
            // system does not give it back: PR3 has to activate its session again.
            observers.append(NotificationCenter.default.addObserver(
                forName: AVAudioSession.interruptionNotification, object: audio, queue: nil
            ) { [weak self] note in
                let type = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
                if type == AVAudioSession.InterruptionType.ended.rawValue {
                    try? audio.setActive(true)
                    self?.restart()
                }
            })
        #endif
    }

    private func start(processing: Bool) throws {
        let input = engine.inputNode
        cancelsEcho = false
        if processing {
            try input.setVoiceProcessingEnabled(true)
            cancelsEcho = input.isVoiceProcessingEnabled
        }
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            throw SpeechFailure("no microphone is available")
        }
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self] buffer, _ in
            self?.heard(buffer)
        }
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: playing)
        // Voice processing takes what is played and what is heard in one format: on a
        // Mac the speakers' own (stereo, 48 kHz) against the microphone's mono 44.1 kHz
        // failed with "client-side input and output formats do not match" (-10875).
        if cancelsEcho {
            engine.connect(engine.mainMixerNode, to: engine.outputNode, format: format)
        }
        engine.prepare()
        try engine.start()
        player.play()
    }

    private func restart() {
        guard !engine.isRunning else { return }
        do {
            try engine.start()
            player.play()
        } catch {
            state.lock()
            let captured = sink
            state.unlock()
            captured?.lose()
        }
    }

    func end() {
        stopSpeaking()
        listen(nil)
        state.lock()
        let captured = sink
        sink = nil
        state.unlock()
        captured?.lose()
        stop()
        #if os(iOS)
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        #endif
    }

    /// Stops the engine and lets go of the devices.
    private func stop() {
        observers.forEach(NotificationCenter.default.removeObserver)
        observers.removeAll()
        if engine.isRunning {
            engine.stop()
        }
        engine.inputNode.removeTap(onBus: 0)
        // Voice processing holds the microphone and speakers as one device until it is
        // turned off. Left on, the next call's engine, and the plain one it falls back
        // to, failed to start on a Mac with kAudioHardwareBadDeviceError ('!dev').
        if engine.inputNode.isVoiceProcessingEnabled {
            try? engine.inputNode.setVoiceProcessingEnabled(false)
        }
        engine.reset()
    }

    /// Feeds the microphone to `request` from now on; nil stops feeding it.
    func listen(_ request: SFSpeechAudioBufferRecognitionRequest?) {
        state.lock()
        self.request = request
        state.unlock()
    }

    /// Feeds the microphone to the speech pack's `capture` from now on; nil stops it.
    func capture(_ capture: Capture?) {
        state.lock()
        sink = capture
        state.unlock()
    }

    private func heard(_ buffer: AVAudioPCMBuffer) {
        state.lock()
        let feeding = request
        let captured = sink
        state.unlock()
        let voice = firstChannel(of: buffer)
        feeding?.append(voice)
        captured?.heard(voice)
    }

    var speaking: Bool {
        state.lock()
        defer { state.unlock() }
        return writing || scheduled > 0 || !waiting.isEmpty
    }

    func say(_ utterance: AVSpeechUtterance, after: Bool) {
        if !after {
            stopSpeaking()
        }
        state.lock()
        waiting.append(utterance)
        let start = !writing
        writing = true
        state.unlock()
        if start {
            writeNext()
        }
    }

    /// Queues PR3's own voice, already 24 kHz mono, behind what is still to be played.
    func play(_ samples: UnsafePointer<Float>, count: Int) {
        guard count > 0,
              let buffer = AVAudioPCMBuffer(pcmFormat: playing, frameCapacity: AVAudioFrameCount(count)),
              let channel = buffer.floatChannelData
        else {
            return
        }
        channel[0].update(from: samples, count: count)
        buffer.frameLength = AVAudioFrameCount(count)
        state.lock()
        let current = generation
        scheduled += 1
        state.unlock()
        player.scheduleBuffer(buffer) { [weak self] in
            guard let self = self else { return }
            self.state.lock()
            if self.generation == current {
                self.scheduled -= 1
            }
            self.state.unlock()
        }
    }

    func stopSpeaking() {
        state.lock()
        generation += 1
        waiting.removeAll()
        writing = false
        scheduled = 0
        state.unlock()
        writer.stopSpeaking(at: .immediate)
        player.stop()
        if engine.isRunning {
            player.play()
        }
    }

    private func writeNext() {
        state.lock()
        guard !waiting.isEmpty else {
            writing = false
            state.unlock()
            return
        }
        let utterance = waiting.removeFirst()
        let current = generation
        state.unlock()
        var converter: AVAudioConverter?
        writer.write(utterance) { [weak self] buffer in
            guard let self = self, let pcm = buffer as? AVAudioPCMBuffer, self.isCurrent(current) else {
                return
            }
            // An empty buffer ends the utterance.
            if pcm.frameLength == 0 {
                DispatchQueue.global().async { self.writeNext() }
                return
            }
            if converter?.inputFormat != pcm.format {
                converter = AVAudioConverter(from: pcm.format, to: self.playing)
            }
            guard let converter = converter, let out = converted(pcm, with: converter) else {
                return
            }
            self.state.lock()
            self.scheduled += 1
            self.state.unlock()
            self.player.scheduleBuffer(out) { [weak self] in
                guard let self = self else { return }
                self.state.lock()
                if self.generation == current {
                    self.scheduled -= 1
                }
                self.state.unlock()
            }
        }
    }

    private func isCurrent(_ generation: Int) -> Bool {
        state.lock()
        defer { state.unlock() }
        return generation == self.generation
    }
}

/// The microphone, raw, for the speech pack: 16 kHz mono samples gathered until read.
/// In a call it is fed by the call's engine, which keeps running after it ends.
private final class Capture {
    /// Held weakly, as a listening session holds it.
    private weak var call: Call?
    private let inCall: Bool
    private let engine = AVAudioEngine()
    private let wanted = AVAudioFormat(
        commonFormat: .pcmFormatFloat32, sampleRate: 16000, channels: 1, interleaved: false)!
    /// Used only on the audio thread that delivers buffers.
    private var converter: AVAudioConverter?
    private let condition = NSCondition()
    private var samples: [Float] = []
    private var over = false
    private var observer: NSObjectProtocol?

    init(call: Call?) {
        self.call = call
        inCall = call != nil
    }

    func begin() throws {
        if inCall {
            guard let call = call else {
                throw SpeechFailure("the call ended")
            }
            call.capture(self)
            return
        }
        #if os(iOS)
            let audio = AVAudioSession.sharedInstance()
            try audio.setCategory(.record, mode: .measurement, options: .duckOthers)
            try audio.setActive(true, options: .notifyOthersOnDeactivation)
        #endif
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            throw SpeechFailure("no microphone is available")
        }
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self] buffer, _ in
            self?.heard(buffer)
        }
        // Another microphone, or none, stops the engine: capture ends rather than hear
        // nothing.
        observer = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { [weak self] _ in
            self?.lose()
        }
        engine.prepare()
        try engine.start()
    }

    func heard(_ given: AVAudioPCMBuffer) {
        let buffer = firstChannel(of: given)
        if converter?.inputFormat != buffer.format {
            converter = AVAudioConverter(from: buffer.format, to: wanted)
            converter?.downmix = true
        }
        guard let converter = converter, let out = converted(buffer, with: converter),
              let channel = out.floatChannelData
        else {
            return
        }
        condition.lock()
        samples.append(contentsOf: UnsafeBufferPointer(start: channel[0], count: Int(out.frameLength)))
        // A minute at most waits; a reader that fell behind loses the oldest.
        if samples.count > 16000 * 60 {
            samples.removeFirst(samples.count - 16000 * 60)
        }
        condition.signal()
        condition.unlock()
    }

    func read(timeout: TimeInterval, into: UnsafeMutablePointer<Float>, capacity: Int) -> Int {
        condition.lock()
        defer { condition.unlock() }
        let deadline = Date().addingTimeInterval(timeout)
        while samples.isEmpty && !over {
            if !condition.wait(until: deadline) {
                break
            }
        }
        if samples.isEmpty {
            return over ? -1 : 0
        }
        let count = min(capacity, samples.count)
        samples.withUnsafeBufferPointer { taken in
            if let start = taken.baseAddress {
                into.update(from: start, count: count)
            }
        }
        samples.removeFirst(count)
        return count
    }

    /// Ends capture for its reader, which gets what is left and then -1.
    func lose() {
        condition.lock()
        over = true
        condition.broadcast()
        condition.unlock()
    }

    func end() {
        if inCall {
            call?.capture(nil)
        } else {
            if let observer = observer {
                NotificationCenter.default.removeObserver(observer)
            }
            if engine.isRunning {
                engine.stop()
            }
            engine.inputNode.removeTap(onBus: 0)
            #if os(iOS)
                if !speaking() {
                    try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
                }
            #endif
        }
        condition.lock()
        samples.removeAll()
        condition.unlock()
        lose()
    }
}

/// The first of `buffer`'s channels, alone. A Mac's voice processing gives the
/// microphone as several channels (9 on a MacBook Pro), each the processed voice, and
/// converted down to mono together they came out as silence: a call heard nothing and
/// the recognizer nothing either. A microphone with one channel is given as it is.
private func firstChannel(of buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer {
    guard buffer.format.channelCount > 1,
          let mono = AVAudioFormat(standardFormatWithSampleRate: buffer.format.sampleRate, channels: 1),
          let one = AVAudioPCMBuffer(pcmFormat: mono, frameCapacity: buffer.frameLength),
          let from = buffer.floatChannelData, let to = one.floatChannelData
    else {
        return buffer
    }
    to[0].update(from: from[0], count: Int(buffer.frameLength))
    one.frameLength = buffer.frameLength
    return one
}

/// `buffer` in `converter`'s output format; nil if nothing came of it.
private func converted(_ buffer: AVAudioPCMBuffer, with converter: AVAudioConverter) -> AVAudioPCMBuffer? {
    let ratio = converter.outputFormat.sampleRate / buffer.format.sampleRate
    let capacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 1024
    guard let out = AVAudioPCMBuffer(pcmFormat: converter.outputFormat, frameCapacity: capacity) else {
        return nil
    }
    var given = false
    var failure: NSError?
    converter.convert(to: out, error: &failure) { _, status in
        if given {
            status.pointee = .noDataNow
            return nil
        }
        given = true
        status.pointee = .haveData
        return buffer
    }
    return failure == nil && out.frameLength > 0 ? out : nil
}

private func currentSession() -> Session? {
    lock.lock()
    defer { lock.unlock() }
    return session
}

private func listening() -> Bool {
    currentSession()?.isOver == false
}

/// One push-to-talk session: the microphone feeds the recognizer until stopped. In a
/// call it listens through the call's engine, which keeps running after it ends.
private final class Session {
    /// Held weakly: the last session outlives its call (it stays current until the next
    /// one), and must not keep an ended call's engine, and its voice processing, alive.
    private weak var call: Call?
    private let inCall: Bool
    private let engine = AVAudioEngine()
    private let request = SFSpeechAudioBufferRecognitionRequest()
    private var task: SFSpeechRecognitionTask?
    private let condition = NSCondition()
    private var events: [[String: Any]] = []
    private var latest = ""
    private var stopping = false
    private var over = false

    init(call: Call?) {
        self.call = call
        inCall = call != nil
    }

    var isOver: Bool {
        condition.lock()
        defer { condition.unlock() }
        return over
    }

    func begin(with recognizer: SFSpeechRecognizer) throws {
        request.shouldReportPartialResults = true
        // The audio never leaves the device.
        request.requiresOnDeviceRecognition = true
        if #available(macOS 13, iOS 16, *) {
            request.addsPunctuation = true
        }
        if inCall {
            guard let call = call else {
                throw SpeechFailure("the call ended")
            }
            call.listen(request)
            task = recognizer.recognitionTask(with: request) { [weak self] result, error in
                self?.handle(result, error)
            }
            return
        }
        #if os(iOS)
            let audio = AVAudioSession.sharedInstance()
            try audio.setCategory(.record, mode: .measurement, options: .duckOthers)
            try audio.setActive(true, options: .notifyOthersOnDeactivation)
        #endif
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            throw SpeechFailure("no microphone is available")
        }
        let request = self.request
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
            request.append(firstChannel(of: buffer))
        }
        engine.prepare()
        try engine.start()
        task = recognizer.recognitionTask(with: request) { [weak self] result, error in
            self?.handle(result, error)
        }
    }

    private func handle(_ result: SFSpeechRecognitionResult?, _ error: Error?) {
        if let result = result {
            let text = result.bestTranscription.formattedString
            if result.isFinal {
                finish(with: ["final": text])
            } else {
                condition.lock()
                if !over {
                    latest = text
                    events.append(["partial": text])
                    condition.signal()
                }
                condition.unlock()
            }
        } else if let error = error {
            condition.lock()
            let heard = latest
            let stopped = stopping
            condition.unlock()
            let ns = error as NSError
            // 1110: no speech was detected, which is an empty note, not a failure.
            let silence = ns.domain == "kAFAssistantErrorDomain" && ns.code == 1110
            finish(with: stopped || silence ? ["final": heard] : ["error": ns.localizedDescription])
        }
    }

    /// The recognizer finishes with what it heard; if it has not answered within two
    /// seconds, the last partial transcript stands.
    func stop() {
        condition.lock()
        stopping = true
        condition.unlock()
        detach()
        request.endAudio()
        DispatchQueue.global().asyncAfter(deadline: .now() + 2) { [self] in
            condition.lock()
            let heard = latest
            condition.unlock()
            finish(with: ["final": heard])
        }
    }

    func cancel() {
        task?.cancel()
        finish(with: ["cancelled": true])
    }

    func next(timeout: TimeInterval) -> [String: Any] {
        condition.lock()
        defer { condition.unlock() }
        let deadline = Date().addingTimeInterval(timeout)
        while events.isEmpty {
            if !condition.wait(until: deadline) {
                return ["timeout": true]
            }
        }
        return events.removeFirst()
    }

    /// Ends the session once: releases the microphone, then posts the last event.
    func finish(with event: [String: Any]) {
        condition.lock()
        if over {
            condition.unlock()
            return
        }
        over = true
        condition.unlock()
        release()
        condition.lock()
        events.append(event)
        condition.broadcast()
        condition.unlock()
    }

    private func detach() {
        if inCall {
            call?.listen(nil)
            return
        }
        if engine.isRunning {
            engine.stop()
        }
        engine.inputNode.removeTap(onBus: 0)
    }

    private func release() {
        detach()
        #if os(iOS)
            if !inCall && !speaking() {
                try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
            }
        #endif
    }
}

private func voice() -> AVSpeechSynthesizer {
    lock.lock()
    defer { lock.unlock() }
    if let made = synthesizer {
        return made
    }
    let made = AVSpeechSynthesizer()
    made.delegate = Speaker.shared
    synthesizer = made
    return made
}

private func existingVoice() -> AVSpeechSynthesizer? {
    lock.lock()
    defer { lock.unlock() }
    return synthesizer
}

private func speaking() -> Bool {
    existingVoice()?.isSpeaking == true
}

/// Gives the audio back to other apps once PR3 has finished speaking.
private final class Speaker: NSObject, AVSpeechSynthesizerDelegate {
    static let shared = Speaker()

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish _: AVSpeechUtterance) {
        release(synthesizer)
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel _: AVSpeechUtterance) {
        release(synthesizer)
    }

    private func release(_ synthesizer: AVSpeechSynthesizer) {
        #if os(iOS)
            if !synthesizer.isSpeaking && !listening() {
                try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
            }
        #endif
    }
}

private func stopSpeaking() {
    if let speaker = existingVoice() {
        speaker.stopSpeaking(at: .immediate)
    }
    currentCall()?.stopSpeaking()
}

/// The highest-quality voice installed for `language` (enhanced or premium where the
/// user has downloaded one), never a novelty voice or the user's Personal Voice.
private func bestVoice(for language: String) -> AVSpeechSynthesisVoice? {
    let fallback = AVSpeechSynthesisVoice(language: language)
    let base = language.split(separator: "-").first.map(String.init) ?? language
    let candidates = AVSpeechSynthesisVoice.speechVoices().filter { voice in
        let matches = voice.language == language || (fallback == nil && voice.language.hasPrefix(base + "-"))
        return matches && isPlain(voice)
    }
    let best = candidates.max { $0.quality.rawValue < $1.quality.rawValue }
    if let best = best, best.quality.rawValue > (fallback?.quality.rawValue ?? 0) {
        return best
    }
    return fallback ?? best
}

/// Not a novelty voice or the user's Personal Voice.
private func isPlain(_ voice: AVSpeechSynthesisVoice) -> Bool {
    if #available(macOS 14, iOS 17, *) {
        return !voice.voiceTraits.contains(.isNoveltyVoice) && !voice.voiceTraits.contains(.isPersonalVoice)
    }
    return true
}

private func onDeviceRecognizer(for preferred: Locale) -> SFSpeechRecognizer? {
    if let exact = SFSpeechRecognizer(locale: preferred), exact.supportsOnDeviceRecognition {
        return exact
    }
    guard let language = preferred.languageCode else {
        return nil
    }
    // The same language in another region whose on-device model is present, the
    // language's main region first: English (Canada) gets English (US) when only that
    // is downloaded.
    let main = mainRegion(of: language).map { "\(language)-\($0)" }
    let others = SFSpeechRecognizer.supportedLocales()
        .filter { $0.languageCode == language && $0.identifier != preferred.identifier }
        .sorted { a, b in
            let (ta, tb) = (tag(a.identifier), tag(b.identifier))
            return (ta == main ? 0 : 1, ta) < (tb == main ? 0 : 1, tb)
        }
    for locale in others {
        if let other = SFSpeechRecognizer(locale: locale), other.supportsOnDeviceRecognition {
            return other
        }
    }
    return nil
}

/// Where a language is mainly spoken, from the system's likely-subtags data: `en` → `US`.
private func mainRegion(of language: String) -> String? {
    guard #available(macOS 13, iOS 16, *) else {
        return nil
    }
    let likely = Locale.Language(identifier: language).maximalIdentifier
    return Locale.Language(identifier: likely).region?.identifier
}

private func speechStatus() -> SFSpeechRecognizerAuthorizationStatus {
    let status = SFSpeechRecognizer.authorizationStatus()
    if status != .notDetermined {
        return status
    }
    let done = DispatchSemaphore(value: 0)
    var answer = status
    SFSpeechRecognizer.requestAuthorization { granted in
        answer = granted
        done.signal()
    }
    done.wait()
    return answer
}

private func microphoneAllowed() -> Bool {
    let done = DispatchSemaphore(value: 0)
    var allowed = false
    #if os(macOS)
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized:
            return true
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .audio) { granted in
                allowed = granted
                done.signal()
            }
        default:
            return false
        }
    #else
        if #available(iOS 17, *) {
            switch AVAudioApplication.shared.recordPermission {
            case .granted:
                return true
            case .undetermined:
                AVAudioApplication.requestRecordPermission { granted in
                    allowed = granted
                    done.signal()
                }
            default:
                return false
            }
        } else {
            switch AVAudioSession.sharedInstance().recordPermission {
            case .granted:
                return true
            case .undetermined:
                AVAudioSession.sharedInstance().requestRecordPermission { granted in
                    allowed = granted
                    done.signal()
                }
            default:
                return false
            }
        }
    #endif
    done.wait()
    return allowed
}

private struct SpeechFailure: LocalizedError {
    let errorDescription: String?

    init(_ why: String) {
        errorDescription = why
    }
}

/// `en_US@rg=gbzzzz` → `en-US`.
private func tag(_ identifier: String) -> String {
    let base = identifier.split(separator: "@").first.map(String.init) ?? identifier
    return base.replacingOccurrences(of: "_", with: "-")
}

private func describe(_ error: Error) -> String {
    (error as NSError).localizedDescription
}

private func reply(_ object: [String: Any]) -> UnsafeMutablePointer<CChar> {
    let data = (try? JSONSerialization.data(withJSONObject: object)) ?? Data()
    return strdup(String(decoding: data, as: UTF8.self))!
}
