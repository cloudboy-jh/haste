import Accelerate
import AVFAudio
import Foundation

/// Per-recording, confined to the input tap. The speech request gets the original
/// PCM; only a meter reading crosses to the main actor.
final class VoiceSpectrum {
    static let columns = 27

    struct Reading {
        var bands = SIMD32<Float>.zero
        var amplitude: Float = 0
        var heardInput = false
    }

    private var filters: [vDSP.Biquad<Float>]
    private var mono: [Float]
    private var filtered: [Float]
    private var filled = 0
    private var audibleWindows = 0

    init(sampleRate: Double) {
        // voice/capture/spectrum.rs: unity-gain constant-Q (Q = 4) filters,
        // logarithmically spaced across the usable speech range.
        let upper = min(7200, sampleRate * 0.45)
        let lower = min(85, upper)
        filters = (0..<Self.columns).map { index in
            let fraction = Double(index) / Double(Self.columns - 1)
            let hz = lower * pow(upper / lower, fraction)
            let angle = 2 * Double.pi * hz / sampleRate
            let alpha = sin(angle) / 8
            let norm = 1 / (1 + alpha)
            let gain = alpha * norm
            return vDSP.Biquad(coefficients: [gain, 0, -gain, -2 * cos(angle) * norm, (1 - alpha) * norm],
                               channelCount: 1, sectionCount: 1, ofType: Float.self)!
        }
        let window = max(1, Int(sampleRate / 100))
        mono = Array(repeating: 0, count: window)
        filtered = Array(repeating: 0, count: window)
    }

    func measure(_ buffer: AVAudioPCMBuffer) -> Reading? {
        guard let data = buffer.floatChannelData else { return nil }
        let channels = Int(buffer.format.channelCount)
        let frames = Int(buffer.frameLength)
        let stride = buffer.stride
        let window = mono.count
        var offset = 0
        var reading = Reading()
        var measured = false
        // The OS can coalesce several 10 ms windows or split one across taps.
        // Keep short consonant peaks, not just the very last slice of a packet.
        while offset < frames {
            let count = min(window - filled, frames - offset)
            if channels == 1 && count == window {
                analyze(UnsafeBufferPointer(start: data[0] + offset, count: count), into: &reading)
                measured = true
            } else {
                for i in 0..<count {
                    var sum: Float = 0
                    for channel in 0..<channels { sum += data[channel][(offset + i) * stride] }
                    mono[filled + i] = sum / Float(channels)
                }
                filled += count
                if filled == window {
                    mono.withUnsafeBufferPointer { analyze($0, into: &reading) }
                    measured = true
                    filled = 0
                }
            }
            offset += count
        }
        return measured ? reading : nil
    }

    private func analyze(_ samples: UnsafeBufferPointer<Float>, into reading: inout Reading) {
        let power = vDSP.sumOfSquares(samples)
        let rms = (power / Float(samples.count)).squareRoot()
        let drive = min(1, log1p(max(0, rms - 0.0003) * 1100) / 4.25)
        reading.amplitude = max(reading.amplitude, drive)
        var energy = SIMD32<Float>.zero
        var peak: Float = 1e-12
        for i in filters.indices {
            filters[i].apply(input: samples, output: &filtered)
            energy[i] = vDSP.sumOfSquares(filtered)
            peak = max(peak, energy[i])
        }
        // Confirm 50 ms of speech-band energy, not a single peak from a tap.
        // Columns 4…22 span ~170 Hz–3.6 kHz at phone rates. Require a distinct
        // band above the broadband noise, even for very quiet input.
        if audibleWindows < 5 {
            var speechPeak: Float = 0
            for i in 4...22 { speechPeak = max(speechPeak, energy[i]) }
            if rms > 0.00035 && speechPeak > power * 0.08 {
                audibleWindows += 1
            } else {
                audibleWindows = max(0, audibleWindows - 1)
            }
        }
        reading.heardInput = audibleWindows == 5
        for i in filters.indices {
            let relative = (energy[i] / peak).squareRoot().squareRoot()
            reading.bands[i] = max(reading.bands[i], drive * relative)
        }
    }
}
