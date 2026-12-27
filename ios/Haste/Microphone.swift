import AVFAudio
import Foundation
import os

/// Activation can block for hundreds of milliseconds in Simulator. Serialize it
/// with teardown, even when switching from the pairing check to Home.
final class Microphone {
    private static let queue = DispatchQueue(label: "dev.haste.microphone", qos: .userInitiated)
    private let stopped = OSAllocatedUnfairLock(initialState: false)
    private var engine: AVAudioEngine?
    private var observation: NSObjectProtocol?

    func start(consume: @escaping (AVAudioPCMBuffer) -> Void,
               meter: @escaping @MainActor (VoiceSpectrum.Reading) -> Void,
               failed: @escaping @MainActor (String) -> Void) {
        Self.queue.async { [self] in
            guard !stopped.withLock({ $0 }) else { return }
            let session = AVAudioSession.sharedInstance()
            do {
                // Measurement mode bypasses the phone’s normal input processing,
                // leaving a soft voice far below typical dictation levels.
                if session.category != .record || session.mode != .default {
                    try session.setCategory(.record, mode: .default)
                }
                try session.setActive(true)
                guard !stopped.withLock({ $0 }) else { return }
                let engine = AVAudioEngine()
                let input = engine.inputNode
                let format = input.outputFormat(forBus: 0)
                guard format.sampleRate > 0, format.channelCount > 0 else {
                    Task { @MainActor in failed("No microphone available. Check your audio input.") }
                    return
                }
                let spectrum = VoiceSpectrum(sampleRate: format.sampleRate)
                // Speech needs AVAudioPCMBuffer; a read-only tap would require copying each packet.
                input.installTap(onBus: 0, bufferSize: AVAudioFrameCount(format.sampleRate / 100),
                                 format: format) { buffer, _ in
                    consume(buffer)
                    if let reading = spectrum.measure(buffer) {
                        Task { @MainActor in meter(reading) }
                    }
                }
                self.engine = engine
                observation = NotificationCenter.default.addObserver(
                    forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
                ) { [weak engine] _ in
                    Self.queue.async { [weak engine] in
                        guard let engine, !engine.isRunning else { return }
                        Task { @MainActor in failed("Audio input changed. Tap the pill to record again.") }
                    }
                }
                if !stopped.withLock({ $0 }) { try engine.start() }
            } catch {
                Task { @MainActor in failed("Couldn’t start the microphone. Check your audio input.") }
            }
        }
    }

    func stop(then completion: @escaping () -> Void) {
        stopped.withLock { $0 = true }
        Self.queue.async { [self] in
            if let observation { NotificationCenter.default.removeObserver(observation) }
            if let engine {
                engine.stop()
                engine.inputNode.removeTap(onBus: 0)
                self.engine = nil
            }
            // The tap is drained. Let recognition finish while the session
            // deactivates; the next activation still waits on this queue.
            completion()
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
    }
}
