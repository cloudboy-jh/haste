#if targetEnvironment(simulator) && canImport(HasteVoice)
import AVFAudio
import HasteVoice
import os

/// Apple's Simulator can advertise a local recognizer without a usable model.
/// Keep a bounded, in-memory command and decode it locally on release.
final class SimulatorVoice {
    static let seconds = 30
    private let audio = OSAllocatedUnfairLock<AVAudioPCMBuffer?>(initialState: nil)

    func append(_ buffer: AVAudioPCMBuffer) {
        audio.withLock { stored in
            guard let channels = buffer.floatChannelData else { return }
            let rate = buffer.format.sampleRate
            if stored == nil, let mono = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 1) {
                stored = AVAudioPCMBuffer(pcmFormat: mono, frameCapacity: AVAudioFrameCount(rate) * UInt32(Self.seconds))
            }
            guard let pcm = stored, pcm.format.sampleRate == rate else { return }
            let count = min(buffer.frameLength, pcm.frameCapacity - pcm.frameLength)
            let dest = pcm.floatChannelData![0] + Int(pcm.frameLength)
            let n = Int(buffer.format.channelCount)
            if n == 1 {
                dest.update(from: channels[0], count: Int(count))
            } else {
                for i in 0..<Int(count) {
                    var sum: Float = 0
                    for c in 0..<n { sum += channels[c][i * buffer.stride] }
                    dest[i] = sum / Float(n)
                }
            }
            pcm.frameLength += count
        }
    }

    // Run on a worker, never on the audio tap or the UI thread.
    func transcribe() throws -> String {
        let input = audio.withLock { stored in
            defer { stored = nil }
            return stored
        }
        guard let input, input.frameLength > 0 else { return "" }
        let target = AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1)!
        let capacity = AVAudioFrameCount(ceil(Double(input.frameLength) * target.sampleRate / input.format.sampleRate))
        guard let converter = AVAudioConverter(from: input.format, to: target),
              let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { throw Failure.conversion }
        var sent = false
        let status = converter.convert(to: output, error: nil) { _, state in
            if sent { state.pointee = .endOfStream; return nil }
            sent = true
            state.pointee = .haveData
            return input
        }
        guard status != .error, output.frameLength > 0 else { throw Failure.conversion }
        var session: OpaquePointer?
        guard transcribe_open(HASTE_SIM_MODEL, nil, nil, &session) == TRANSCRIBE_OK, let session else { throw Failure.model }
        defer { transcribe_session_free(session) }
        guard transcribe_run(session, output.floatChannelData![0], Int32(output.frameLength), nil) == TRANSCRIBE_OK,
              let text = transcribe_full_text(session) else { throw Failure.recognition }
        return String(cString: text).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private enum Failure: Error { case conversion, model, recognition }
}
#endif
