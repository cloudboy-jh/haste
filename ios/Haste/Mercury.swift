import QuartzCore
import SwiftUI

/// The SwiftUI stack owns the natural height, including Dynamic Type and
/// scroll limits. Interpolate the anchor and neck in the same transaction.
struct Mercury: View, Animatable {
    static let neck: CGFloat = 10

    enum Status {
        case idle, working, attention
        case pending, approval, verified, blocked

        var running: Bool { self == .working || self == .pending }
    }

    let listening: Bool
    let finalizing: Bool
    let spectrum: SIMD32<Float>
    let status: Status
    let pillWidth: CGFloat
    var pillHeight: CGFloat
    var expansion: CGFloat
    var command: Bool = false
    var showsWords: Bool = false

    var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { .init(pillHeight, expansion) }
        set { (pillHeight, expansion) = (newValue.first, newValue.second) }
    }

    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.isLuminanceReduced) private var dimmed
    @Environment(\.displayScale) private var scale
    @Environment(\.scenePhase) private var scene
    @StateObject private var motion = MercuryMotion()

    var body: some View {
        let capturing = listening || finalizing
        let still = reduced || dimmed || scene != .active
        // Keep the mic at native cadence. The fastest loop needs 53 frames/s.
        let interval: TimeInterval? = capturing ? nil : 1.0 / (status.running ? 60 : 30)
        let layout = SIMD4(Float(pillWidth), Float(pillHeight), Float(expansion), Float(Self.neck))
        TimelineView(.animation(minimumInterval: interval, paused: still)) { _ in
            Rectangle().fill(motion.advance(time: CACurrentMediaTime(), listening: listening,
                                            finalizing: finalizing, spectrum: spectrum,
                                            status: status, reduced: still, command: command,
                                            showsWords: showsWords).shader(scale: scale, layout: layout))
        }
        .shadow(color: .black.opacity(0.64), radius: 12, y: 8)
        .shadow(color: .mercury.opacity(capturing || status.running ? 0.23 : 0.10), radius: 24)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// Keep text off the moving shoulders. On reversal it disappears back into
/// the same lip, while the microphone instructions return below the capsule.
struct MercuryReveal: ViewModifier, Animatable {
    var progress: CGFloat
    var visibleAtRest = false

    var animatableData: CGFloat {
        get { progress }
        set { progress = newValue }
    }

    func body(content: Content) -> some View {
        let opening = (progress - 0.76) / 0.24
        let closing = visibleAtRest ? 1 - progress / 0.22 : 0
        let t = min(1, max(0, opening, closing))
        content.opacity(Double(t * t * (3 - 2 * t)))
    }
}

private struct MercuryFrame {
    var transfer: Float = 0
    var compact: Float = 0
    var words: Float = 0
    var command = false
    var phase: Float = 0
    var voice: Float = 0
    var reduced = false
    var working: Float = 0
    var result: Float = 0
    // Previous tile, current tile, crossfade progress.
    var hare = SIMD3<Float>(0, 0, 1)
    var bands = [Float](repeating: 0, count: VoiceSpectrum.columns)

    func shader(scale: CGFloat, layout: SIMD4<Float>) -> Shader {
        ShaderLibrary.hasteMercury(
            .boundingRect, .image(Image("HareMotion").renderingMode(.original)),
            .float3(hare.x, hare.y, hare.z),
            .float4(transfer, phase, voice, reduced ? 1 : 0),
            .float3(working, result, Float(scale)),
            .float4(layout.x, layout.y, layout.z, layout.w),
            .float3(compact, words, command ? 1 : 0), .floatArray(bands)
        )
    }
}

/// A presentation clock, local to the artwork. No frame ticks go through Home,
/// and a change of direction retraces the same 280 ms path without a restart.
private final class MercuryMotion: ObservableObject {
    // Each clip occupies two consecutive rows in the 12 × 12 atlas.
    private enum Pose: Int {
        case idle, listening, command, working, attention, leap

        var duration: CFTimeInterval {
            switch self {
            case .idle: 3
            case .listening: 1.2
            case .command: 0.9
            case .working: 0.456
            case .attention: 2.4
            case .leap: 1.25
            }
        }
    }

    private var last: CFTimeInterval?
    private var previousStatus: Mercury.Status = .idle
    private var frame = MercuryFrame()
    private var pose = Pose.idle
    private var poseStart: CFTimeInterval = 0

    private func animate(_ next: Pose, at time: CFTimeInterval, still: Bool) {
        let snap = still || frame.reduced || last == nil
        if snap || pose != next {
            // On a quick reversal, fade from the more visible of the two tiles.
            if frame.hare.z >= 0.5 { frame.hare.x = frame.hare.y }
            frame.hare.z = snap ? 1 : 0
            pose = next
            poseStart = time
        }
        let elapsed = time - poseStart
        let phase = elapsed.truncatingRemainder(dividingBy: pose.duration) / pose.duration
        frame.hare.y = Float(pose.rawValue * 24 + min(23, Int(phase * 24)))
        if frame.hare.z < 1 { frame.hare.z = min(1, Float(elapsed / 0.12)) }
    }

    func advance(time: CFTimeInterval, listening: Bool, finalizing: Bool,
                 spectrum: SIMD32<Float>, status: Mercury.Status, reduced: Bool,
                 command: Bool, showsWords: Bool) -> MercuryFrame {
        let dt = Float(time - (last ?? time))
        let active = listening || finalizing
        let target: Float = active ? 0.280 : 0
        let wasClosed = frame.transfer == 0
        if reduced || last == nil {
            frame.transfer = target
        } else {
            frame.transfer += min(dt, max(-dt, target - frame.transfer))
        }
        // Start in the requested layout, then retrace a 200 ms slide on
        // mode changes. Hold the last layout while the capsule closes.
        if active || frame.transfer == 0 {
            let step: Float = reduced || wasClosed || frame.transfer == 0 ? 1 : dt / 0.200
            frame.command = active && command
            frame.compact = min(1, max(0, frame.compact + (frame.command ? step : -step)))
            frame.words = min(1, max(0, frame.words + (active && showsWords && !command ? step : -step)))
        }
        // Only a live request can earn a leap, never an old receipt resurfacing
        // after recording or a work card disappearing from the feed.
        let awaitingResult = previousStatus == .pending || previousStatus == .approval
        let leaping = pose == .leap && time - poseStart < Pose.leap.duration
        let next: Pose
        if listening {
            next = command ? .command : .listening
        } else if finalizing || status.running {
            next = .working
        } else if status == .attention || status == .approval || status == .blocked {
            next = .attention
        } else if status == .verified && !reduced && (awaitingResult || leaping) {
            next = .leap
        } else {
            next = .idle
        }
        animate(next, at: time, still: reduced)
        last = time
        frame.reduced = reduced
        frame.working = status.running && !active ? 1 : 0
        if active || reduced {
            frame.result = 0
        } else if previousStatus != status {
            switch status {
            case .verified where awaitingResult: frame.result = 1
            case .blocked where awaitingResult: frame.result = -1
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
        if reduced {
            frame.phase = 0
        } else if !listening {
            frame.phase += dt * (finalizing ? 4.6 : frame.working > 0 ? 2.78 : 0.38)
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
        Mercury(listening: mode == 1, finalizing: mode == 2, spectrum: .zero,
                status: mode == 3 ? .pending : .idle, pillWidth: 360,
                pillHeight: mode == 3 ? 66 : 96, expansion: mode == 3 ? 1 : 0)
            .frame(maxWidth: 390)
            .frame(height: mode == 3 ? 310 : 96)
            .animation(.smooth(duration: 0.46), value: mode)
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
