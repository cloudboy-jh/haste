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
    @Environment(\.colorScheme) private var scheme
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
        let light = scheme == .light
        let layout = SIMD4(Float(pillWidth), Float(pillHeight), Float(expansion), Float(Self.neck))
        TimelineView(.animation(minimumInterval: capturing ? nil : 1.0 / 60, paused: still || sleeping)) { _ in
            let frame = motion.advance(time: CACurrentMediaTime(), listening: listening,
                                       finalizing: finalizing, spectrum: spectrum,
                                       status: status, reduced: still, command: command,
                                       showsWords: showsWords)
            let wake = motion.wake
            let resting = motion.resting
            Group {
                if resting {
                    // Cache the entire glass deck and its shadow between gestures.
                    // An occasional ear flick only changes the small overlay.
                    Rectangle().fill(ShaderLibrary.hasteRestingFilm(
                        .boundingRect, .float(frame.phase), .float(scale), .float(light ? 1.0 : 0.0),
                        .float4(layout.x, layout.y, layout.z, layout.w)))
                } else {
                    Rectangle().fill(frame.shader(scale: scale, layout: layout, light: light))
                }
            }
            .shadow(color: light ? Color.indigo.opacity(0.09) : .black.opacity(0.32), radius: 3, y: 2)
            .shadow(color: light ? Color.black.opacity(0.10) : .mercury.opacity(capturing || status.running ? 0.12 : 0.07),
                    radius: light ? 12 : 22, y: 8)
            .overlay(alignment: .top) {
                if resting {
                    Rectangle().fill(ShaderLibrary.hasteRestingHare(
                        .boundingRect, .image(Image("HareLayers").renderingMode(.original)),
                        .float(frame.hare[5]), .float(scale), .float(pillWidth)))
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
    var result: Float = 0
    // Head offset, stretch, tilt; lower and upper ear angles, eye stretch, glow boost.
    var hare = SIMD8<Float>.zero
    var bands = [Float](repeating: 0, count: VoiceSpectrum.columns)

    func shader(scale: CGFloat, layout: SIMD4<Float>, light: Bool) -> Shader {
        ShaderLibrary.hasteMercury(
            .boundingRect, .image(Image("HareLayers").renderingMode(.original)),
            .float4(hare[0], hare[1], hare[2], hare[3]),
            .float4(hare[4], hare[5], hare[6], hare[7]),
            .float4(transfer, phase, voice, reduced ? 1 : 0),
            .float3(result, Float(scale), light ? 1 : 0),
            .float4(layout.x, layout.y, layout.z, layout.w),
            .float3(compact, words, command ? 1 : 0), .floatArray(bands)
        )
    }
}

/// A presentation clock, local to the artwork. No frame ticks go through Home,
/// and a change of direction retraces the same 280 ms path without a restart.
private final class MercuryMotion: ObservableObject {
    private enum Pose {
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

        // Match hare.rs. Offsets are fractions of visible height, angles clockwise degrees.
        func sample(_ elapsed: CFTimeInterval, reduced: Bool) -> SIMD8<Float> {
            let t = reduced ? 0 : Float(elapsed)
            let phase = 2 * Float.pi * t / Float(duration)
            switch self {
            case .idle:
                guard t > 0 && t < Float(duration) else { return .zero }
                let flick = sin(phase * 0.5)
                return SIMD8(0, 0, 0, 0, 0, 8 * flick * flick, 0, 0)
            case .listening:
                let bob = sin(phase)
                return SIMD8(0, -0.03 * bob, 0.02 * bob, 0, 6, 6, 0.08, 0)
            case .command:
                let snap = pow(0.5 + 0.5 * cos(phase), 3)
                let ear = 6 + 4 * snap
                return SIMD8(0.04 * snap, 0.04, 0, 2 + 2 * snap, ear, ear, -0.25, 0)
            case .working:
                let bounce = sin(phase)
                let ear = -4 + 4 * sin(2 * Float.pi * (t - 0.080) / Float(duration))
                return SIMD8(0, -0.04 * bounce, 0.03 * bounce, -2, ear, ear, 0, 0)
            case .attention:
                return SIMD8(0, 0, 0, -8, 0, 0, 0.18, 0.34 + 0.30 * cos(phase))
            case .leap:
                if reduced { return SIMD8(0, 0, 0, -4, 5, 5, -0.4, 0.3) }
                guard t < Float(duration) else { return .zero }
                let hop = max(0, sin(Float.pi * min(1, t / 0.86)))
                let land = max(0, sin(Float.pi * min(1, max(0, (t - 0.76) / 0.49))))
                let stretch = 0.03 * hop - 0.04 * land
                return SIMD8(0, -0.10 * hop + 0.02 * land, stretch, -5 * hop,
                             -6 * hop, -6 * hop, -0.5 * land, 0.3 * hop)
            }
        }
    }

    private var last: CFTimeInterval?
    private var twitch: CFTimeInterval?
    private var previousStatus: Mercury.Status?
    private var reaction: Pose?
    private var frame = MercuryFrame()
    private var source = SIMD8<Float>.zero
    private var pose = Pose.idle
    private var elapsed: CFTimeInterval = 0
    private var blend: Float = 1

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
        if snap || (pose == .leap && next != pose) {
            elapsed = 0
            blend = 1
        } else if next != pose {
            source = frame.hare
            elapsed = 0
            blend = 0
        } else {
            blend = min(1, blend + Float(step / 0.180))
            if next != .idle { elapsed += step }
        }
        pose = next
        let resting = next == .idle && blend == 1
            && !frame.reduced && frame.transfer == 0 && frame.voice == 0 && frame.result == 0
        if resting {
            // The OS may coalesce a long sleep. Start on the first visible
            // frame, not partway through a flick whose deadline already passed.
            if let wake, time >= wake { twitch = time }
            if let twitch, time - twitch < Pose.idle.duration {
                elapsed = max(0, time - twitch)
            } else {
                elapsed = 0
                twitch = time + .random(in: 8...15)
            }
        } else {
            twitch = nil
            if next == .idle { elapsed = 0 }
        }
        let target = pose.sample(elapsed, reduced: frame.reduced)
        let weight = blend * blend * (3 - 2 * blend)
        frame.hare = blend == 1 ? target : source + (target - source) * weight
    }

    func advance(time: CFTimeInterval, listening: Bool, finalizing: Bool,
                 spectrum: SIMD32<Float>, status: Mercury.Status, reduced: Bool,
                 command: Bool, showsWords: Bool) -> MercuryFrame {
        let snap = reduced || frame.reduced || last == nil
        let step = snap || wake != nil ? 0 : max(0, time - (last ?? time))
        let dt = Float(min(0.050, step))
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
        if active || snap || previousStatus == nil {
            reaction = nil
        } else if previousStatus != status {
            switch status {
            case .verified where awaitingResult: reaction = .leap
            case .attention, .approval, .blocked: reaction = .attention
            default: reaction = nil
            }
        } else if reaction == pose, elapsed + step >= pose.duration {
            reaction = nil
        }
        // The card carries ongoing progress. Only recognition itself runs;
        // a change that needs attention gets one look, then settles.
        let next: Pose
        if listening {
            next = command ? .command : .listening
        } else if finalizing {
            next = .working
        } else if reduced {
            switch status {
            case .attention, .approval, .blocked: next = .attention
            case .verified: next = .leap
            default: next = .idle
            }
        } else {
            next = reaction ?? .idle
        }
        frame.reduced = reduced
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
            frame.phase += dt * (finalizing ? 4.6 : 0.38)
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
    .background(Color.obsidian)
}
