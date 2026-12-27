import SwiftUI

/// Tap to toggle, or hold to talk. Only a deliberate stop can authorize sending.
struct VoicePill: View {
    @ObservedObject var speech: Speech
    let status: String?
    let width: CGFloat
    let compact: Bool
    var sendOnStop = false
    var mode: VoiceRecording.Mode?
    var showLiveWords = false
    var haptics = true
    var unavailable: String?
    var machineTarget: String?
    var prepare: ((PhoneRequest.Intent) -> Bool)?
    var switchToCommand: (() -> Void)?
    var commandOnly = false
    var addressed = false
    var micDisabled = false
    var outcome: LatestOutcome?
    var speakerDrawer: SpeakerDrawer?
    var workDrawer: HomeWorkCards?

    @Environment(\.accessibilityReduceMotion) private var reduced
    private var expanded: Bool { outcome != nil || speakerDrawer != nil || workDrawer != nil }

    private var test: Bool { prepare == nil }

    private enum Press {
        case stop
        case permission(Date)
        case recording(Date)
    }

    @State private var press: Press?
    @State private var switched = false
    @GestureState private var touching = false
    @GestureState private var discard = false

    private var words: String? {
        guard showLiveWords, mode == .dictation, speech.listening, !discard,
              !speech.transcript.isEmpty else { return nil }
        return speech.transcript
    }

    private var canSwitch: Bool {
        !commandOnly && mode != .command && switchToCommand != nil
    }

    private var stopAction: String {
        let canSend = speech.sendOnStop && mode != .unconfirmed && mode != .checking
        let action = speech.meteringOnly ? "stop" : canSend ? "send" : "review"
        if case .recording = press { return "Release to \(action)" }
        return "Tap to \(action)"
    }

    private var label: String {
        if discard { return "Release to cancel" }
        if speech.finalizing { return "Finishing…" }
        if speech.listening {
            let prefix = addressed ? "Follow-up · " : mode.map { "\($0.rawValue) · " } ?? ""
            return prefix + stopAction
        }
        if status == "pending" { return "Working…" }
        if status == "approval" { return "Waiting for approval…" }
        if test { return "Tap to test microphone" }
        if addressed { return "Tap or hold to follow up" }
        if let unavailable { return unavailable }
        if let machineTarget { return "Talk to \(machineTarget)" }
        return commandOnly ? "Tap or hold for Command" : "Tap or hold to dictate"
    }

    private var hint: String {
        if test { return "Test audio input without sending anything." }
        if unavailable != nil { return "" }
        if canSwitch {
            return speech.listening ? "Slide right for Command · Up to cancel" : "Slide right for Command"
        }
        if speech.listening { return "Slide up and release to cancel." }
        return sendOnStop ? "Sends when you stop" : "Review before sending"
    }

    private var mercuryStatus: Mercury.Status {
        switch status {
        case "pending": return .pending
        case "approval": return .approval
        // Remote only accepts these reply kinds on verified results.
        case "verified", "answer", "reply", "discover": return .verified
        case "blocked", "unknown": return .blocked
        case nil: break
        default: return .attention
        }
        if speech.error != nil { return .attention }
        // Remote orders the deck by urgency: needs you, working, then recent.
        switch workDrawer?.items.first?.group {
        case .needsYou: return .attention
        case .working: return .working
        default: return .idle
        }
    }

    var body: some View {
        let height = min(width * 0.265, compact ? 66 : expanded ? 78 : 98)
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
            } else if let workDrawer {
                workDrawer
                    .frame(maxWidth: 492)
                    .transition(reduced ? .identity : .modifier(
                        active: MercuryReveal(progress: 0), identity: MercuryReveal(progress: 1)))
            }
        }
        .frame(minWidth: width)
        .background {
            Mercury(listening: speech.listening, finalizing: speech.finalizing, spectrum: speech.bands,
                    status: mercuryStatus, pillWidth: width, pillHeight: height, expansion: expanded ? 1 : 0,
                    command: addressed || mode == .command, showsWords: words != nil)
        }
        .animation(reduced ? nil : .smooth(duration: expanded ? 0.46 : 0.30), value: expanded)
        .animation(reduced ? nil : .smooth(duration: 0.24), value: status)
    }

    @ViewBuilder private var instructions: some View {
        if speech.listening, !speech.finalizing, !discard, !compact, !expanded, let mode {
            VStack(spacing: 8) {
                Text(mode == .dictation ? "Dictation" : mode.rawValue)
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(mode == .command ? Color.lilac : .porcelain)
                Text(canSwitch ? "Slide right for Command" : stopAction)
                    .font(.callout).foregroundStyle(.secondary)
                Text(canSwitch ? "\(stopAction) · Slide up to cancel" : "Slide up to cancel")
                    .font(.subheadline).foregroundStyle(.secondary)
            }
            .padding(.top, 32)
        } else {
            VStack(spacing: 3) {
                Text(label)
                    .font((compact ? Font.subheadline : .callout).weight(.semibold))
                    .foregroundStyle(discard ? Color.orange : mode == .command ? .lilac : .porcelain)
                    .contentTransition(.opacity)
                if (!expanded || workDrawer != nil || status == "verified") && !test && !speech.finalizing && !discard && unavailable == nil && machineTarget == nil {
                    Text(hint).font(compact ? .caption : .subheadline).foregroundStyle(.secondary)
                }
            }
            .padding(.top, expanded ? Mercury.neck + 12 : compact ? 6 : 16)
            .padding(.horizontal, expanded ? 18 : 0)
        }
    }

    // Keep the same gesture alive as the drawer retreats on touch-down.
    private func microphone(height: CGFloat) -> some View {
        VStack(spacing: 0) {
            Color.clear.frame(height: height)
                .overlay {
                    if let words {
                        Text(words)
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(Color.porcelain)
                            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                            .lineLimit(1).fixedSize(horizontal: true, vertical: false)
                            .frame(width: width * 0.40, alignment: .trailing)
                            .mask(LinearGradient(stops: [.init(color: .clear, location: 0),
                                                        .init(color: .white, location: 0.09)],
                                                 startPoint: .leading, endPoint: .trailing))
                            .offset(x: width * 0.25)
                            .privacySensitive()
                            .allowsHitTesting(false)
                            .transition(.asymmetric(insertion: .opacity, removal: .identity))
                    }
                }
                .animation(reduced || words == nil ? nil : .easeOut(duration: 0.12).delay(0.20), value: words != nil)
            instructions
                .multilineTextAlignment(.center)
                .modifier(MercuryReveal(progress: expanded ? 1 : 0, visibleAtRest: true))
        }
        .frame(width: speech.listening || expanded ? width : min(width, max(218, height * 2.42)))
        .contentShape(.rect)
        .gesture(DragGesture(minimumDistance: 0, coordinateSpace: .global)
            .updating($touching) { _, down, _ in down = true }
            .updating($discard) { value, cancel, _ in cancel = shouldCancel(value) }
            .onChanged { value in
                guard !speech.finalizing else { return }
                if press == nil {
                    switched = false
                    if speech.listening {
                        press = .stop
                    } else if speech.needsPermission(test: test) {
                        press = .permission(value.time)
                    } else {
                        press = .recording(value.time)
                        start()
                    }
                }
                let drag = value.translation
                if !switched, !commandOnly, mode != .command, let switchToCommand,
                   drag.width >= 78, drag.width > abs(drag.height) * 1.5, !shouldCancel(value) {
                    switched = true
                    switchToCommand()
                }
            }
            .onEnded { value in
                defer { press = nil }
                if shouldCancel(value) { return speech.cancel() }
                switch press {
                case .stop:
                    // A swipe on a tap-started recording changes mode, not duration.
                    if !switched { speech.stop() }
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
        .sensoryFeedback(.selection, trigger: switched) { _, new in new && haptics }
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(label)
        .accessibilityValue(words ?? "")
        .accessibilityHint(hint)
        .accessibilityAction {
            if speech.listening {
                speech.stop()
            } else if !speech.finalizing {
                switched = false
                start()
                allowBackground()
            }
        }
        .accessibilityActions {
            if !commandOnly, let switchToCommand, mode != .command, !speech.finalizing {
                Button("Command") {
                    if speech.listening {
                        switchToCommand()
                    } else {
                        start(command: true)
                        allowBackground()
                    }
                }
            }
        }
        .accessibilityIdentifier(test ? "testMicrophone" : "speak")
    }

    private func shouldCancel(_ value: DragGesture.Value) -> Bool {
        value.translation.width < -110 || value.translation.height < -96
    }

    private func allowBackground() {
        if !test && !addressed && speech.listening && !speech.meteringOnly { speech.allowBackground() }
    }

    private func start(prepareOnly: Bool = false, command: Bool = false) {
        // Capture the default at press time. Permission prompts can outlive a
        // connection change, but must not promote dictation to a command.
        let useCommand = command || commandOnly
        let begin = prepare.map { prepare in
            { prepare(useCommand || switched ? .command : .dictation) }
        }
        speech.start(prepare: begin, prepareOnly: prepareOnly, sendOnStop: sendOnStop)
    }
}
