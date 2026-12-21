import QuartzCore
import SwiftUI

struct Mercury: View {
    @ObservedObject var speech: Speech
    let status: String?

    var body: some View {
        MercuryAnimation(listening: speech.listening, finalizing: speech.finalizing,
                         spectrum: speech.bands, status: status)
    }
}

private struct MercuryAnimation: View {
    let listening: Bool
    let finalizing: Bool
    let spectrum: SIMD32<Float>
    let status: String?
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.displayScale) private var scale
    @Environment(\.scenePhase) private var scene
    @StateObject private var motion = MercuryMotion()

    var body: some View {
        let active = listening || finalizing || status == "pending"
        TimelineView(.animation(minimumInterval: active ? nil : 1.0 / 30,
                                paused: reduced || scene != .active)) { _ in
            Rectangle().fill(motion.advance(time: CACurrentMediaTime(), listening: listening,
                                            finalizing: finalizing, spectrum: spectrum,
                                            status: status, reduced: reduced).shader(scale: scale))
        }
        .shadow(color: .black.opacity(0.64), radius: 12, y: 8)
        .shadow(color: .mercury.opacity(active ? 0.23 : 0.10), radius: 24)
        .accessibilityHidden(true)
    }
}

private struct MercuryFrame {
    var transfer: Float = 0
    var phase: Float = 0
    var voice: Float = 0
    var reduced = false
    var working: Float = 0
    var result: Float = 0
    var reflection: Float = 0
    var bands = [Float](repeating: 0, count: VoiceSpectrum.columns)

    func shader(scale: CGFloat) -> Shader {
        ShaderLibrary.hasteMercury(
            .boundingRect, .image(Image("Hare").renderingMode(.original)),
            .float4(transfer, phase, voice, reduced ? 1 : 0),
            .float4(working, result, reflection, Float(scale)), .floatArray(bands)
        )
    }
}

/// A presentation clock, local to the artwork. No frame ticks go through Home,
/// and a change of direction retraces the same 280 ms path without a restart.
private final class MercuryMotion: ObservableObject {
    private var last: CFTimeInterval?
    private var previousStatus: String?
    private var frame = MercuryFrame()

    func advance(time: CFTimeInterval, listening: Bool, finalizing: Bool,
                 spectrum: SIMD32<Float>, status: String?, reduced: Bool) -> MercuryFrame {
        let dt = Float(time - (last ?? time))
        let active = listening || finalizing
        let target: Float = active ? 0.280 : 0
        if reduced || last == nil {
            frame.transfer = target
        } else {
            frame.transfer += min(dt, max(-dt, target - frame.transfer))
        }
        last = time
        frame.reduced = reduced
        frame.reflection = reduced ? 0 : 0.23 * Float(sin(time * 0.64))
        frame.working = status == "pending" && !active ? 1 : 0
        if active || reduced || frame.working > 0 {
            frame.result = 0
        } else if previousStatus == "pending" {
            switch status {
            case "verified": frame.result = 1
            case "blocked": frame.result = -1
            default: frame.result = 0
            }
        } else if frame.result != 0 {
            frame.result *= exp(-dt / 0.55)
            if abs(frame.result) < 0.002 { frame.result = 0 }
        }
        previousStatus = status

        // Desktop pill.rs: the matrix follows the actual peak, not a timer.
        // Only the recognition handoff gets the traveling thinking wave.
        let tau = 2 * Float.pi
        if !reduced {
            if finalizing { frame.phase += 4.6 * dt }
            if frame.working > 0 { frame.phase += 2.78 * dt }
        }
        if frame.transfer > 0 || frame.voice > 0 {
            let attack = pow(Float(10), -dt / 0.025)
            let release = pow(Float(10), -dt / 0.160)
            var peak: Float = 0
            for i in frame.bands.indices {
                var goal = spectrum[i]
                if finalizing && !reduced {
                    let angle = tau * Float(i) / Float(VoiceSpectrum.columns) - frame.phase
                    goal = 0.12 + 0.78 * pow(0.5 + 0.5 * cos(angle), 6)
                }
                let prior = frame.bands[i]
                let tail = (prior - goal) * (goal > prior ? attack : release)
                let value = reduced || abs(tail) < 0.002 ? goal : goal + tail
                frame.bands[i] = value
                peak = max(peak, value)
            }
            frame.voice = peak
            if listening && !reduced { frame.phase += peak * dt * 1.8 }
        }
        frame.phase.formTruncatingRemainder(dividingBy: tau)
        return frame
    }
}

#Preview("Mercury · hold and release") {
    @Previewable @State var mode = 0
    VStack(spacing: 30) {
        MercuryAnimation(listening: mode == 1, finalizing: mode == 2,
                         spectrum: .zero, status: mode == 3 ? "pending" : nil)
            .frame(maxWidth: 390, maxHeight: 96)
        Picker("State", selection: $mode) {
            Text("Idle").tag(0)
            Text("Silence").tag(1)
            Text("Finishing").tag(2)
            Text("Working").tag(3)
        }
        .pickerStyle(.segmented)
    }
    .padding()
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(Color(red: 0.035, green: 0.039, blue: 0.055))
    .preferredColorScheme(.dark)
}
