import AVFAudio
import Combine
import os
import Speech

/// Each capture owns its permission callbacks, audio tap and recognition task.
@MainActor
final class Speech: ObservableObject {
    struct Transcription {
        let text: String
        let send: Bool
    }

    // A final transcript or cancellation is an event, never replayed on layout changes.
    let completed = PassthroughSubject<Transcription?, Never>()
    @Published private(set) var sendOnStop = false
    @Published private(set) var listening = false
    @Published private(set) var finalizing = false
    @Published private(set) var transcript = ""
    @Published private(set) var level = 0.0
    @Published private(set) var error: String?
    private(set) var bands = SIMD32<Float>.zero

    private lazy var recognizer = SFSpeechRecognizer(locale: Locale(identifier: "en_US"))
    private(set) var meteringOnly = false
    private var heardInput = false
    private var microphone: Microphone?
    #if targetEnvironment(simulator) && canImport(HasteVoice)
    private var localVoice: SimulatorVoice?
    private var localRecognition: Task<String?, Never>?
    #endif
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var recognition: SFSpeechRecognitionTask?
    private var interruption: AnyCancellable?
    private var timeout: Task<Void, Never>?
    private var deadline: ContinuousClock.Instant?
    private var generation = 0
    private var tapped = false
    var canContinue: Bool { tapped && !meteringOnly && (microphone != nil || finalizing) }

    func allowBackground() {
        tapped = listening && !meteringOnly
    }

    #if DEBUG
    private(set) var demonstrating = false
    private static let sample = """
    I looked over the designs this morning and left a few notes in the document. The new layout is much easier to read on a small screen, especially when the keyboard is open. I’ll send you the updated screenshots after lunch so we can go through them together before tomorrow’s meeting.
    """

    func demonstrate(listening: Bool, send: Bool, sample: String? = nil) {
        demonstrating = true
        sendOnStop = send
        tapped = true
        meteringOnly = false
        error = nil
        let sample = sample ?? Self.sample
        let words = sample.split(separator: " ")
        let opening = words.prefix(4)
        transcript = listening ? opening.joined(separator: " ") : sample
        self.listening = listening
        finalizing = !listening
        timeout = Task { [weak self] in
            var remaining = words.dropFirst(opening.count)
            for frame in 0..<300 {
                guard let self, !Task.isCancelled else { return }
                if listening {
                    if frame > 0, frame.isMultiple(of: 3), let word = remaining.popFirst() {
                        transcript += " \(word)"
                    }
                    for i in 0..<VoiceSpectrum.columns {
                        let wave = sin(Float(frame) * 0.28 + Float(i) * 0.4)
                        let envelope = cos(Float(frame) * 0.08 + Float(i) * 0.14)
                        bands[i] = (0.2 + 0.75 * abs(wave)) * (0.65 + 0.35 * envelope)
                    }
                    level = Double(bands[10])
                }
                do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
            }
            self?.cancel()
        }
    }
    #endif
    private let endedInput = OSAllocatedUnfairLock(initialState: 0)

    private var localSpeechAvailable: Bool {
        guard let recognizer else { return false }
        return recognizer.supportsOnDeviceRecognition && recognizer.isAvailable
    }

    // A system sheet can interrupt a touch. Ask after the first tap instead
    // of showing a sheet between touch-down and release.
    func needsPermission(test: Bool) -> Bool {
        if AVAudioApplication.shared.recordPermission != .granted { return true }
        #if targetEnvironment(simulator) && canImport(HasteVoice)
        return false
        #else
        return !test && SFSpeechRecognizer.authorizationStatus() != .authorized
        #endif
    }

    func start(prepare: (() -> Bool)?, prepareOnly: Bool = false, sendOnStop: Bool = false) {
        guard !listening, !finalizing else { return }
        let test = prepare == nil
        generation += 1
        let id = generation
        self.sendOnStop = sendOnStop && !test && !prepareOnly
        error = nil
        transcript = ""
        heardInput = false
        meteringOnly = test
        listening = true
        Task {
            let microphone: Bool
            switch AVAudioApplication.shared.recordPermission {
            case .undetermined: microphone = await AVAudioApplication.requestRecordPermission()
            case .granted: microphone = true
            default: microphone = false
            }
            guard id == generation else { return }
            guard microphone else {
                finish("In the iPhone Settings app, open Privacy & Security → Microphone and allow Haste.")
                return
            }
            #if !(targetEnvironment(simulator) && canImport(HasteVoice))
            if !test {
                if localSpeechAvailable {
                    var permission = SFSpeechRecognizer.authorizationStatus()
                    if permission == .notDetermined {
                        permission = await withCheckedContinuation { continuation in
                            SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0) }
                        }
                    }
                    guard id == generation else { return }
                    guard permission == .authorized else {
                        finish("In the iPhone Settings app, open Privacy & Security → Speech Recognition and allow Haste, or type your command.")
                        return
                    }
                } else {
                    #if targetEnvironment(simulator)
                    meteringOnly = true
                    requireReview()
                    error = Self.meterNotice
                    #else
                    finish("On-device English speech is unavailable. Type your command instead.")
                    return
                    #endif
                }
            }
            #endif
            guard !prepareOnly else {
                finish("Microphone ready. Tap or hold the pill to start.")
                return
            }
            // Permission sheets, meter tests and cancelled gestures must not
            // capture a Mac field. Never wait for the reply to start audio.
            if !meteringOnly && prepare?() != true {
                finish("Couldn’t start recording. Please try again.")
                return
            }
            record(id: id)
        }
    }

    #if targetEnvironment(simulator)
    private static let meterNotice = "Microphone only. Local speech is unavailable in Simulator. Type to send a command."
    #endif

    private func record(id: Int) {
        let microphone = Microphone()
        self.microphone = microphone
        interruption = NotificationCenter.default.publisher(for: AVAudioSession.didBecomeInactiveNotification)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] notification in
                guard let self, id == self.generation,
                      let context = notification.userInfo?[AVAudioSession.deactivationContextKey] as? AVAudioSession.DeactivationContext,
                      context.source == .system else { return }
                self.finish("Recording interrupted. Please try again.")
            }
        let consume: (AVAudioPCMBuffer) -> Void
        #if targetEnvironment(simulator) && canImport(HasteVoice)
        let voice = meteringOnly ? nil : SimulatorVoice()
        localVoice = voice
        consume = { voice?.append($0) }
        limit(id: id, seconds: SimulatorVoice.seconds)
        #else
        if !meteringOnly {
            let request = SFSpeechAudioBufferRecognitionRequest()
            request.requiresOnDeviceRecognition = true
            request.shouldReportPartialResults = true
            request.taskHint = .dictation
            request.contextualStrings = ["Haste", "Dictate", "Brave", "Spotify", "Apple Music"]
            self.request = request
            limit(id: id, seconds: 60)
        } else {
            limit(id: id)
        }
        consume = { [weak request] in request?.append($0) }
        #endif
        // Overlap session activation with the on-device recognizer’s startup.
        // Feed every packet to the request, including the first soft consonant.
        microphone.start(consume: consume, meter: { [weak self] reading in
            guard let self, id == self.generation else { return }
            if reading.heardInput && !self.heardInput {
                self.heardInput = true
                #if targetEnvironment(simulator) && canImport(HasteVoice)
                if let voice = self.localVoice {
                    self.localRecognition = Task.detached(priority: .userInitiated) { [weak self] in
                        try? await voice.transcribe { [weak self] words in
                            guard let self, id == self.generation, self.listening else { return }
                            self.transcript = words
                        }
                    }
                }
                #endif
            }
            guard self.listening else { return }
            self.bands = reading.bands
            self.level = Double(reading.amplitude)
        }, failed: { [weak self] message in
            guard let self, id == self.generation else { return }
            self.finish(message)
        })
        if let request, let recognizer {
            recognize(request, using: recognizer, id: id)
        }
    }

    // A capture can lose permission to send, but never regain it on reconnect.
    func requireReview() {
        if sendOnStop { sendOnStop = false }
    }

    func interrupt() {
        #if DEBUG
        if demonstrating { return }
        #endif
        if canContinue { return }
        // A permission sheet can deactivate the scene before audio starts.
        if microphone != nil || finalizing { cancel() } else { requireReview() }
    }

    private var expired: Bool { deadline.map { ContinuousClock.now >= $0 } ?? false }

    private func limit(id: Int, seconds: Int = 30) {
        timeout?.cancel()
        let until = ContinuousClock.now.advanced(by: .seconds(seconds))
        deadline = until
        timeout = Task { [weak self] in
            do { try await Task.sleep(until: until, clock: .continuous) } catch { return }
            guard let self, !Task.isCancelled, id == self.generation else { return }
            if self.finalizing {
                self.finish("Speech recognition timed out. Try again or type.")
            } else {
                self.requireReview()
                self.stop()
            }
        }
    }

    private func recognize(_ request: SFSpeechAudioBufferRecognitionRequest,
                           using recognizer: SFSpeechRecognizer, id: Int) {
        recognition = recognizer.recognitionTask(with: request) { [weak self, endedInput] result, failure in
            let words = result?.bestTranscription.formattedString
            let done = result?.isFinal == true
            // Check at callback time: an unsolicited final queued before release
            // must not turn into a user-requested final on the main actor.
            let requested = done && endedInput.withLock { $0 == id }
            Task { @MainActor in
                guard let self, id == self.generation, !self.meteringOnly else { return }
                if let words { self.transcript = words }
                #if targetEnvironment(simulator)
                // Some runtimes report an installed model but fail to load it.
                // The recognition service doesn't own the microphone.
                if self.listening, self.transcript.isEmpty, failure != nil || done {
                    self.meteringOnly = true
                    self.recognition = nil
                    self.request = nil
                    self.error = Self.meterNotice
                    self.requireReview()
                    self.limit(id: id)
                    return
                }
                #endif
                if failure != nil {
                    self.finish("Couldn’t finish recognizing speech. Try again or type.")
                } else if done, let words {
                    self.complete(words, requested: requested)
                }
            }
        }
    }

    func stop() {
        guard listening else { return }
        #if DEBUG
        if demonstrating {
            finish(result: Transcription(text: transcript, send: sendOnStop))
            return
        }
        #endif
        guard microphone != nil else { return finish() }
        if meteringOnly {
            #if targetEnvironment(simulator)
            let silence = "No sound detected. In Simulator, choose Device → Sound → Sound Input → System."
            #else
            let silence = "No sound detected. Check your microphone input."
            #endif
            let result = heardInput ? "Microphone input detected." : silence
            return finish(error.map { "\(result) \($0)" } ?? result)
        }
        if expired { requireReview() }
        finalizing = true
        listening = false
        let id = generation
        #if targetEnvironment(simulator) && canImport(HasteVoice)
        guard let voice = localVoice else { return finish() }
        limit(id: id)
        endAudio { [weak self] in
            voice.endAudio()
            Task { @MainActor in
                // Include readings queued by the last packet before release.
                guard let self, id == self.generation else { return }
                guard let recognition = self.localRecognition else {
                    return self.finish("No sound detected. Check Simulator’s Sound Input.")
                }
                self.completeLocal(await recognition.value, id: id)
            }
        }
        #else
        endAudio()
        limit(id: id, seconds: 3)
        #endif
    }

    #if targetEnvironment(simulator) && canImport(HasteVoice)
    private func completeLocal(_ text: String?, id: Int) {
        guard id == generation else { return }
        guard let text else { return finish("Couldn’t run Haste Voice. Check the Simulator model.") }
        complete(text, requested: true)
    }
    #endif

    private func complete(_ text: String, requested: Bool) {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard heardInput, !words.isEmpty else { return finish("No speech recognized. Try again.") }
        let send = requested && finalizing && sendOnStop && !expired
        finish(result: Transcription(text: words, send: send))
    }

    func cancel() {
        finish()
    }

    private func endAudio(then completion: @escaping () -> Void = {}) {
        microphone?.stop { [request, endedInput, generation] in
            if let request {
                endedInput.withLock { $0 = generation }
                request.endAudio()
            }
            completion()
        }
        microphone = nil
        request = nil
        bands = .zero
        level = 0
    }

    private func finish(_ message: String? = nil, result: Transcription? = nil) {
        #if DEBUG
        demonstrating = false
        #endif
        tapped = false
        generation += 1
        timeout?.cancel()
        timeout = nil
        deadline = nil
        interruption = nil
        requireReview()
        endAudio()
        #if targetEnvironment(simulator) && canImport(HasteVoice)
        localRecognition?.cancel()
        localRecognition = nil
        localVoice = nil
        #endif
        recognition?.cancel()
        recognition = nil
        error = message
        listening = false
        finalizing = false
        transcript = ""
        completed.send(result)
    }
}
