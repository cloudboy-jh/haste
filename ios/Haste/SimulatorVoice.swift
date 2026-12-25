#if targetEnvironment(simulator) && canImport(HasteVoice)
import Accelerate
import AVFAudio
import HasteVoice
import os

/// Apple's Simulator can advertise a local recognizer without a usable model.
/// Queue at most one capture, including the first syllable before confirmation.
final class SimulatorVoice {
    static let seconds = 30
    private static let packetsPerSecond = 5
    private static let maxPackets = seconds * packetsPerSecond
    private let packets = AsyncThrowingStream<AVAudioPCMBuffer, Error>.makeStream(
        bufferingPolicy: .bufferingOldest(SimulatorVoice.maxPackets)
    )
    private struct Capture {
        var format: AVAudioFormat?
        var pending: AVAudioPCMBuffer?
        var remaining = SimulatorVoice.maxPackets
    }
    private let audio = OSAllocatedUnfairLock(initialState: Capture())

    // Tap buffers are borrowed. Hand the worker owned mono packets, never a
    // buffer the tap might write again. The cap also bounds a slow decoder.
    func append(_ buffer: AVAudioPCMBuffer) {
        audio.withLock { capture in
            let rate = buffer.format.sampleRate
            if capture.format == nil {
                capture.format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 1)
            }
            guard let channels = buffer.floatChannelData, let format = capture.format,
                  format.sampleRate == rate else { return packets.continuation.finish(throwing: Failure.conversion) }
            let capacity = AVAudioFrameCount(rate) / UInt32(Self.packetsPerSecond)
            let n = Int(buffer.format.channelCount)
            var offset = 0
            while offset < Int(buffer.frameLength), capture.remaining > 0 {
                if capture.pending == nil {
                    capture.pending = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: capacity)
                }
                guard let pcm = capture.pending else { return packets.continuation.finish(throwing: Failure.conversion) }
                let count = min(Int(buffer.frameLength) - offset, Int(capacity - pcm.frameLength))
                let dest = pcm.floatChannelData![0] + Int(pcm.frameLength)
                if n == 1 {
                    dest.update(from: channels[0] + offset, count: count)
                } else {
                    for i in 0..<count {
                        var sum: Float = 0
                        for c in 0..<n { sum += channels[c][(offset + i) * buffer.stride] }
                        dest[i] = sum / Float(n)
                    }
                }
                offset += count
                pcm.frameLength += AVAudioFrameCount(count)
                if pcm.frameLength == capacity {
                    capture.pending = nil
                    capture.remaining -= 1
                    packets.continuation.yield(pcm)
                }
            }
        }
    }

    func endAudio() {
        audio.withLock { capture in
            if let pending = capture.pending { packets.continuation.yield(pending) }
            capture.pending = nil
            packets.continuation.finish()
        }
    }

    // One detached task owns the session, including model loading and teardown.
    func transcribe(partial: @MainActor (String) -> Void) async throws -> String {
        try Task.checkCancellation()
        var session: OpaquePointer?
        guard transcribe_open(HASTE_SIM_MODEL, nil, nil, &session) == TRANSCRIBE_OK, let session else { throw Failure.model }
        defer { transcribe_session_free(session) }
        try Task.checkCancellation()
        transcribe_set_abort_callback(session, { _ in Task.isCancelled }, nil)
        guard transcribe_stream_begin(session, nil, nil) == TRANSCRIBE_OK else { throw Failure.recognition }
        var resampler: Resampler?
        var previous = ""
        for try await packet in packets.stream {
            try Task.checkCancellation()
            if resampler == nil { resampler = try Resampler(format: packet.format) }
            guard try resampler?.feed(packet, into: session) == true, let text = transcribe_full_text(session) else { continue }
            // Replace the whole hypothesis, just like the phone's partials.
            let words = String(cString: text).trimmingCharacters(in: .whitespacesAndNewlines)
            if words != previous {
                previous = words
                await partial(words)
            }
        }
        try Task.checkCancellation()
        _ = try resampler?.feed(nil, into: session)
        guard transcribe_stream_finalize(session, nil) == TRANSCRIBE_OK,
              let text = transcribe_full_text(session) else { throw Failure.recognition }
        return String(cString: text)
    }

    /// Keep sample-rate conversion continuous between packets. Only release
    /// ends the converter and flushes its remaining frames into Parakeet.
    private final class Resampler {
        let converter: AVAudioConverter
        let output: AVAudioPCMBuffer
        var peak: Float = 0

        init(format: AVAudioFormat) throws {
            let target = AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1)!
            guard let converter = AVAudioConverter(from: format, to: target),
                  let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: 4096) else { throw Failure.conversion }
            self.converter = converter
            self.output = output
        }

        func feed(_ packet: AVAudioPCMBuffer?, into session: OpaquePointer) throws -> Bool {
            var input = packet
            var changed = false
            var status: AVAudioConverterOutputStatus
            repeat {
                output.frameLength = 0
                status = converter.convert(to: output, error: nil) { _, state in
                    if let buffer = input {
                        input = nil
                        state.pointee = .haveData
                        return buffer
                    }
                    state.pointee = packet == nil ? .endOfStream : .noDataNow
                    return nil
                }
                guard status != .error else { throw Failure.conversion }
                guard output.frameLength > 0 else { break }
                // The running peak can reduce gain but never pump it back up in gaps.
                let samples = output.floatChannelData![0]
                let count = vDSP_Length(output.frameLength)
                var maximum: Float = 0
                vDSP_maxmgv(samples, 1, &maximum, count)
                peak = max(peak, maximum)
                if peak > 0, peak < 0.25 {
                    var gain = min(12, 0.25 / peak)
                    vDSP_vsmul(samples, 1, &gain, samples, 1, count)
                }
                var update = transcribe_stream_update()
                transcribe_stream_update_init(&update)
                guard transcribe_stream_feed(session, samples, Int32(output.frameLength), &update) == TRANSCRIBE_OK else {
                    throw Failure.recognition
                }
                changed = changed || update.result_changed
            } while status == .haveData
            return changed
        }
    }

    private enum Failure: Error { case conversion, model, recognition }
}
#endif
