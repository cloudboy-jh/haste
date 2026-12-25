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
    @State private var appeared = false
    @State private var inViewport = true
    @State private var sleeping = false

    var body: some View {
        let capturing = listening || finalizing
        let still = reduced || dimmed || scene != .active || !appeared || !inViewport
        let interval = MercuryMotion.interval(capturing: capturing, status: status)
        let layout = SIMD4(Float(pillWidth), Float(pillHeight), Float(expansion), Float(Self.neck))
        TimelineView(.animation(minimumInterval: interval, paused: still || sleeping)) { _ in
            let now = CACurrentMediaTime()
            let frame = motion.advance(time: now, listening: listening,
                                       finalizing: finalizing, spectrum: spectrum,
                                       status: status, reduced: still, command: command,
                                       showsWords: showsWords)
            let wake = motion.wake
            let resting = motion.resting
            Group {
                if resting {
                    // The film has its own clock. Never sample the atlas or run
                    // the speech/pose clock just to move a reflection.
                    TimelineView(.animation(minimumInterval: 1.0 / 30, paused: still)) { _ in
                        let phase = frame.phase + Float(CACurrentMediaTime() - now) * MercuryMotion.drift
                        Rectangle().fill(ShaderLibrary.hasteRestingFilm(
                            .boundingRect, .float(phase), .float(scale),
                            .float4(layout.x, layout.y, layout.z, layout.w)))
                    }
                } else {
                    Rectangle().fill(frame.shader(scale: scale, layout: layout))
                }
            }
            .shadow(color: .black.opacity(0.64), radius: 12, y: 8)
            .shadow(color: .mercury.opacity(capturing || status.running ? 0.23 : 0.10), radius: 24)
            .overlay(alignment: .top) {
                if resting {
                    Rectangle().fill(ShaderLibrary.hasteRestingHare(
                        .boundingRect, .image(Image("HareMotion").renderingMode(.original)),
                        .float(frame.hare.y), .float(scale), .float(pillWidth)))
                        .frame(height: pillHeight)
                }
            }
            // A new pose cancels the sleep without waiting for the next twitch.
            .task(id: wake) {
                sleeping = wake != nil
                guard let wake else { return }
                try? await Task.sleep(for: .seconds(max(0, wake - CACurrentMediaTime())))
                if !Task.isCancelled { sleeping = false }
            }
        }
        .onAppear { appeared = true }
        .onDisappear {
            appeared = false
            motion.suspend()
        }
        .onGeometryChange(for: Bool.self) { geometry in
            guard let viewport = geometry.bounds(of: .scrollView) else { return true }
            return viewport.intersects(CGRect(origin: .zero, size: geometry.size))
        } action: { inViewport = $0 }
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
            case .idle: 0.240
            case .listening: 1.2
            case .command: 0.9
            case .working: 0.456
            case .attention: 2.4
            case .leap: 1.25
            }
        }
    }

    private struct Clip {
        let pose: Pose
        var elapsed: CFTimeInterval = 0

        var tile: Float {
            if pose == .idle {
                // Only the first six steps move the ear, out and back.
                return Float((min(elapsed, pose.duration - elapsed) * 50).rounded())
            }
            return Float(pose.rawValue * 24 + min(23, Int(elapsed / pose.duration * 24)))
        }
    }

    // The microphone follows the display. The run and ear flick need 53 and 50 Hz.
    static func interval(capturing: Bool, status: Mercury.Status) -> TimeInterval? {
        if capturing { return nil }
        return status == .attention || status == .approval || status == .blocked ? 1.0 / 30 : 1.0 / 60
    }

    private var last: CFTimeInterval?
    private var twitch: CFTimeInterval?
    private var previousStatus: Mercury.Status?
    private var leaping = false
    private var frame = MercuryFrame()
    private var source = Clip(pose: .idle)
    private var destination = Clip(pose: .idle)

    static let drift: Float = 0.38
    var resting: Bool { twitch != nil }

    var wake: CFTimeInterval? {
        guard let twitch, let last, last < twitch else { return nil }
        return twitch
    }

    func suspend() {
        last = nil
        twitch = nil
    }

    private func animate(_ next: Pose, at time: CFTimeInterval, step: CFTimeInterval, snap: Bool) {
        var blend = frame.hare.z
        if snap {
            destination = Clip(pose: next)
            blend = 1
        } else {
            // Reverse the actual mix. With a third pose, finish toward the
            // nearer endpoint (at most 60 ms) rather than dropping a layer.
            if next != destination.pose && blend < 1 && (source.pose == next || blend < 0.5) {
                swap(&source, &destination)
                blend = 1 - blend
            }
            blend = min(1, blend + Float(step / 0.120))
            if blend == 1 && next != destination.pose {
                source = destination
                destination = Clip(pose: next)
                blend = 0
            }
        }

        let resting = next == .idle && destination.pose == .idle && blend == 1
            && !frame.reduced && frame.transfer == 0 && frame.voice == 0 && frame.result == 0
        if resting {
            // The OS may coalesce a long sleep. Start on the first visible
            // frame, not partway through a flick whose deadline already passed.
            if let wake, time >= wake { twitch = time }
            if let twitch, time - twitch < Pose.idle.duration {
                destination.elapsed = max(0, time - twitch)
            } else {
                destination.elapsed = 0
                twitch = time + .random(in: 8...15)
            }
        } else {
            twitch = nil
            if destination.pose == .idle {
                let remaining = min(destination.elapsed, Pose.idle.duration - destination.elapsed)
                destination.elapsed = max(0, remaining - step)
            } else if destination.pose == next && blend > 0 {
                destination.elapsed += step
                if destination.elapsed >= next.duration {
                    destination.elapsed -= next.duration
                }
            }
        }
        let tile = destination.tile
        frame.hare = SIMD3(blend == 1 ? tile : source.tile, tile, blend)
    }

    func advance(time: CFTimeInterval, listening: Bool, finalizing: Bool,
                 spectrum: SIMD32<Float>, status: Mercury.Status, reduced: Bool,
                 command: Bool, showsWords: Bool) -> MercuryFrame {
        let snap = reduced || frame.reduced || last == nil
        // Carry the visible film's phase into the first interactive frame,
        // without advancing the hare or the microphone through that sleep.
        if resting, !snap, let last {
            frame.phase += Float(time - last) * Self.drift
        }
        let step = snap || wake != nil ? 0 : min(0.050, max(0, time - (last ?? time)))
        let dt = Float(step)
        let active = listening || finalizing
        let target: Float = active ? 0.280 : 0
        let wasClosed = frame.transfer == 0
        if snap {
            frame.transfer = target
        } else {
            frame.transfer += min(dt, max(-dt, target - frame.transfer))
        }
        // Start in the requested layout, then retrace a 200 ms slide on
        // mode changes. Hold the last layout while the capsule closes.
        if active || frame.transfer == 0 {
            let step: Float = snap || wasClosed || frame.transfer == 0 ? 1 : dt / 0.200
            frame.command = active && command
            frame.compact = min(1, max(0, frame.compact + (frame.command ? step : -step)))
            frame.words = min(1, max(0, frame.words + (active && showsWords && !command ? step : -step)))
        }
        // Only a live request can earn a leap, never an old receipt resurfacing
        // after recording or a work card disappearing from the feed.
        let awaitingResult = !snap && (previousStatus == .pending || previousStatus == .approval)
        if active || snap || status != .verified {
            leaping = false
        } else if awaitingResult {
            leaping = true
        } else if destination.pose == .leap && destination.elapsed + step >= Pose.leap.duration {
            leaping = false
        }
        let next: Pose
        if listening {
            next = command ? .command : .listening
        } else if finalizing || status.running {
            next = .working
        } else if status == .attention || status == .approval || status == .blocked {
            next = .attention
        } else if leaping {
            next = .leap
        } else {
            next = .idle
        }
        frame.reduced = reduced
        frame.working = status.running && !active ? 1 : 0
        if active || snap {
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
        previousStatus = active || reduced ? nil : status

        // Desktop pill.rs: the matrix follows the actual peak, not a timer.
        // Only the recognition handoff gets the traveling thinking wave.
        let tau = 2 * Float.pi
        if reduced {
            frame.phase = 0
        } else if !listening && twitch == nil {
            frame.phase += dt * (finalizing ? 4.6 : frame.working > 0 ? 2.78 : Self.drift)
        }
        if frame.transfer > 0 || frame.voice > 0 {
            let attack = pow(Float(10), -dt / 0.025)
            let release = pow(Float(10), -dt / 0.160)
            var peak: Float = 0
            for i in frame.bands.indices {
                var goal: Float = active ? spectrum[i] : 0
                if finalizing && !reduced {
                    let angle = tau * Float(i) / Float(VoiceSpectrum.columns) - frame.phase
                    goal = 0.12 + 0.78 * pow(0.5 + 0.5 * cos(angle), 6)
                }
                let prior = frame.bands[i]
                let tail = (prior - goal) * (goal > prior ? attack : release)
                let value = snap || abs(tail) < 0.002 ? goal : goal + tail
                frame.bands[i] = value
                peak = max(peak, value)
            }
            frame.voice = peak
            if listening && !reduced { frame.phase += peak * dt * 1.8 }
        }
        frame.phase.formTruncatingRemainder(dividingBy: tau)
        animate(next, at: time, step: step, snap: snap)
        last = time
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
