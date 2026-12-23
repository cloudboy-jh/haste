import SwiftUI

/// Tap to toggle, or hold to talk. Only a deliberate stop can authorize sending.
struct VoicePill: View {
    @ObservedObject var speech: Speech
    let status: String?
    let width: CGFloat
    let compact: Bool
    var sendOnStop = false
    var dictation = false
    var haptics = true
    var unavailable: String?
    var prepare: (() -> Bool)?
    var micDisabled = false
    var outcome: LatestOutcome?
    var speakerDrawer: SpeakerDrawer?

    @Environment(\.accessibilityReduceMotion) private var reduced
    private var expanded: Bool { outcome != nil || speakerDrawer != nil }

    private var test: Bool { prepare == nil }

    private enum Press {
        case stop
        case permission(Date)
        case recording(Date)
    }

    @State private var press: Press?
    @GestureState private var touching = false
    @GestureState private var discard = false

    private var label: String {
        if discard { return "Release to cancel" }
        if speech.finalizing { return "Finishing…" }
        if speech.listening {
            let action = speech.meteringOnly ? "stop" : speech.sendOnStop ? "send" : "review"
            if case .recording = press { return "Release to \(action)" }
            return "Tap to \(action)"
        }
        if status == "pending" { return "Working…" }
        if test { return "Tap to test microphone" }
        if let unavailable { return unavailable }
        if status == "answer" { return dictation ? "Say “Haste” for a follow-up" : "Ask a follow-up" }
        return "Tap or hold to speak"
    }

    private var hint: String {
        if test { return "Test audio input without sending anything." }
        if speech.listening { return "Slide up and release to cancel." }
        if unavailable != nil { return "" }
        return sendOnStop ? "Sends when you stop" : "Review before sending"
    }

    private var mercuryStatus: String? {
        switch status {
        case "answer", "reply", "discover": "verified"
        default: status
        }
    }

    var body: some View {
        let height = min(width * 0.30, compact || expanded ? 66 : 108)
        VStack(spacing: 0) {
            microphone(height: height)
                .disabled(micDisabled)
            if let speakerDrawer {
                speakerDrawer
                    .frame(maxWidth: 430)
                    .transition(reduced ? .opacity : .modifier(
                        active: MercuryReveal(progress: 0), identity: MercuryReveal(progress: 1)))
            } else if let outcome {
                outcome
                    .frame(maxWidth: outcome.wide ? 576 : 430)
                    .id("request")
                    .transition(reduced ? .identity : .modifier(
                        active: MercuryReveal(progress: 0), identity: MercuryReveal(progress: 1)))
            }
        }
        .frame(minWidth: width)
        .background {
            Mercury(listening: speech.listening, finalizing: speech.finalizing, spectrum: speech.bands,
                    status: mercuryStatus, pillWidth: width, pillHeight: height, expansion: expanded ? 1 : 0)
        }
        .animation(reduced ? nil : .smooth(duration: expanded ? 0.46 : 0.30), value: expanded)
        .animation(reduced ? nil : .smooth(duration: 0.24), value: status)
    }

    // Keep the same gesture alive as the drawer retreats on touch-down.
    private func microphone(height: CGFloat) -> some View {
        VStack(spacing: 0) {
            Color.clear.frame(height: height)
            VStack(spacing: 3) {
                Text(label)
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(discard ? Color.orange : .porcelain.opacity(0.85))
                    .contentTransition(.opacity)
                if !expanded && !test && !speech.finalizing && !discard && unavailable == nil {
                    Text(hint).font(.caption).foregroundStyle(.secondary)
                }
            }
            .modifier(MercuryReveal(progress: expanded ? 1 : 0, visibleAtRest: true))
            .padding(.top, expanded ? Mercury.neck + 14 : compact ? 6 : 12)
            .padding(.horizontal, expanded ? 18 : 0)
        }
        .frame(width: speech.listening || expanded ? width : min(width, max(218, height * 2.42)))
        .contentShape(.rect)
        .gesture(DragGesture(minimumDistance: 0, coordinateSpace: .global)
            .updating($touching) { _, down, _ in down = true }
            .updating($discard) { value, cancel, _ in cancel = shouldCancel(value) }
            .onChanged { value in
                guard press == nil, !speech.finalizing else { return }
                if speech.listening {
                    press = .stop
                } else if speech.needsPermission(test: test) {
                    press = .permission(value.time)
                } else {
                    press = .recording(value.time)
                    start()
                }
            }
            .onEnded { value in
                defer { press = nil }
                if shouldCancel(value) { return speech.cancel() }
                switch press {
                case .stop: speech.stop()
                case .permission(let down):
                    let held = value.time.timeIntervalSince(down) >= 0.35
                    start(prepareOnly: held)
                    if !held { allowBackground() }
                case .recording(let down):
                    if value.time.timeIntervalSince(down) >= 0.35 { speech.stop() }
                    else { allowBackground() }
                case nil: break
                }
            })
        .onChange(of: touching) { _, down in
            // A scroll or system interruption can cancel a drag without onEnded.
            if !down, press != nil {
                speech.cancel()
                press = nil
            }
        }
        .sensoryFeedback(.impact(weight: .light), trigger: speech.listening) { _, _ in haptics }
        .sensoryFeedback(.warning, trigger: discard) { _, cancel in haptics && cancel }
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(label)
        .accessibilityHint(hint)
        .accessibilityAction {
            if speech.listening {
                speech.stop()
            } else if !speech.finalizing {
                start()
                allowBackground()
            }
        }
        .accessibilityIdentifier(test ? "testMicrophone" : "speak")
    }

    private func shouldCancel(_ value: DragGesture.Value) -> Bool {
        abs(value.translation.width) > 110 || value.translation.height < -96
    }

    private func allowBackground() {
        if !test && speech.listening && !speech.meteringOnly { speech.allowBackground() }
    }

    private func start(prepareOnly: Bool = false) {
        speech.start(prepare: prepare, prepareOnly: prepareOnly, sendOnStop: sendOnStop)
    }
}
