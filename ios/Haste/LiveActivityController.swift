import ActivityKit
import Combine
import Foundation
import UIKit

struct CommandReviewKey: Equatable {
    let key: String
    let finished: Bool
}

extension Remote {
    // The command's result can reach the phone before its Activity projection.
    // Wait for that exact ID rather than attaching the last running revision.
    var commandReviewKey: CommandReviewKey? {
        guard let command = homeCommand,
              command.item.state == "working" || command.item.group == .finished,
              let key = workKey(command.ref, state: command.item.state) else { return nil }
        return CommandReviewKey(key: key, finished: command.item.group == .finished)
    }
}

@MainActor
final class LiveActivityController: ObservableObject {
    typealias State = HasteActivityAttributes.ContentState
    private typealias Live = Activity<HasteActivityAttributes>
    private var activity: Live?
    private var lastUpdate: ContinuousClock.Instant?
    private var peaks = SIMD32<Float>.zero
    private var nextSample = ContinuousClock.now
    // ActivityKit can still be applying an earlier meter or mode change.
    private var state: State?
    private var phase: State.Phase? { state?.phase }
    private var runningStep = 0
    private static let steadyRunningInterval: TimeInterval = 300
    private var update: Task<Void, Never>?
    private var dismissal: Task<Void, Never>?
    private var backgroundTask = UIBackgroundTaskIdentifier.invalid

    init() {
        // No microphone or request survives process termination.
        for orphan in Live.activities { Task { await orphan.end(nil, dismissalPolicy: .immediate) } }
    }

    func listen(speech: Speech, command: Bool = false) {
        endNow()
        peaks = .zero
        nextSample = .now + .milliseconds(250)
        show(.init(phase: .listening, recording: command ? .command : .pearl))
        RecordingControlIntent.control = { [weak self, weak speech] sessionID, cancel in
            guard let self, let speech, self.activity?.attributes.sessionID == sessionID,
                  self.phase == .listening, speech.listening else { return }
            if cancel { speech.cancel() } else { speech.stop() }
        }
    }

    func setCommand(_ command: Bool) {
        let recording: State.Recording = command ? .command : .pearl
        guard activity != nil, var state, state.recording != nil, state.recording != recording else { return }
        state.recording = recording
        show(state)
    }

    func meter(_ spectrum: SIMD32<Float>) {
        guard var state, state.phase == .listening, activity != nil else { return }
        // An ActivityKit refresh can interrupt a button press. Capture short
        // syllables between updates, but don't rebuild controls for meter jitter.
        peaks = pointwiseMax(peaks, spectrum)
        let now = ContinuousClock.now
        guard now >= nextSample else { return }
        nextSample = now + .milliseconds(500)
        let previous = state.bands
        var bands = [Double]()
        bands.reserveCapacity(12)
        var changedRows = 0
        for i in 0..<12 {
            var peak: Float = 0
            for index in (i * VoiceSpectrum.columns / 12)..<((i + 1) * VoiceSpectrum.columns / 12) {
                peak = max(peak, peaks[index])
            }
            let height = min(1, Double(peak))
            let old = previous.isEmpty ? 0 : previous[i]
            changedRows += abs(Int((old * 3).rounded()) - Int((height * 3).rounded()))
            bands.append(height)
        }
        peaks = .zero
        let silenceChanged = ((bands.max() ?? 0) < 1.0 / 6) != ((previous.max() ?? 0) < 1.0 / 6)
        let newPhrase = changedRows >= 8 && due(after: .seconds(2))
        guard previous.isEmpty || silenceChanged || newPhrase || due(after: .seconds(10)) else { return }
        state.bands = bands
        show(state)
    }

    func finishing() {
        guard activity != nil else { return }
        show(.init(phase: .finishing, recording: state?.recording))
    }

    func completed(error: Bool) {
        if error, activity != nil { finish(.error) } else { endNow() }
    }

    func received(_ status: String?, animateRunning: Bool, decision: (key: String, plan: Bool)?, review: CommandReviewKey?) {
        // Suspension closes the socket without resolving the request. Leave
        // the exact route in place; staleDate expires it without app execution.
        if status == "unknown", state?.reviewURL != nil, UIApplication.shared.applicationState != .active { return }
        if let decision, status == "approval" || status == "pending" {
            guard state?.reference != decision.key || due(after: .seconds(6)) else { return }
            show(.init(phase: .approval, reference: decision.key, plan: decision.plan))
            return
        }
        switch status {
        case "pending":
            // Duo shifts both compact icons on every ActivityKit update. Keep a single
            // pose for the Mac's five-minute request window, renewing only on confirmation.
            let interval = animateRunning ? 2 : Self.steadyRunningInterval
            let suspended = UIApplication.shared.applicationState != .active && phase == .running
            let reference = suspended && review == nil ? state?.reference : (review?.finished == false ? review?.key : nil)
            guard phase != .running || state?.reference != reference || due(after: .seconds(interval)) else { return }
            runningStep = phase == .running ? runningStep + 1 : 0
            show(.init(phase: .running, runningStep: animateRunning ? runningStep : nil, reference: reference))
        case "approval":
            guard phase != .approval || state?.reference != nil || due(after: .seconds(6)) else { return }
            show(.init(phase: .approval))
        case "verified", "answer", "reply", "discover": finish(.done, review: review)
        case "unknown", "blocked": finish(.error, review: review)
        default: endNow()
        }
    }

    // Give on-device decoding and the original request a finite handoff after
    // audio stops. If iOS suspends us, resume by lookup only, not by sending.
    func continueBriefly(expiring: @escaping @MainActor () -> Void) {
        guard backgroundTask == .invalid else { return }
        backgroundTask = UIApplication.shared.beginBackgroundTask(withName: "Finish Haste request") { [weak self] in
            expiring()
            if self?.state?.reviewURL == nil { self?.endNow() }
            else { self?.releaseBackgroundTime() }
        }
    }

    func releaseBackgroundTime() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }

    private func due(after interval: Duration) -> Bool {
        guard let lastUpdate else { return true }
        return ContinuousClock.now - lastUpdate >= interval
    }

    private func show(_ state: State) {
        let ttl: TimeInterval = switch state.phase {
        case .listening: 35
        case .approval where state.reference != nil: 300
        case .running where state.runningStep == nil: Self.steadyRunningInterval + 15
        default: 15
        }
        let content = ActivityContent(state: state, staleDate: Date().addingTimeInterval(ttl))
        dismissal?.cancel()
        self.state = state
        lastUpdate = .now
        if let activity {
            let previous = update
            update = Task {
                await previous?.value
                guard !Task.isCancelled else { return }
                await activity.update(content)
            }
        } else if ActivityAuthorizationInfo().areActivitiesEnabled {
            let attributes = HasteActivityAttributes(sessionID: UUID().uuidString)
            activity = try? Live.request(attributes: attributes, content: content, pushType: nil)
        }
    }

    var displayingResult: Bool { phase == .done || phase == .error }

    private func finish(_ terminal: State.Phase, review: CommandReviewKey? = nil) {
        guard activity != nil else { return releaseBackgroundTime() }
        let reference = review?.finished == true ? review?.key : nil
        guard phase != terminal || state?.reference != reference else { return }
        show(.init(phase: terminal, reference: reference))
        dismiss(after: .seconds(4))
    }

    private func dismiss(after delay: Duration) {
        dismissal?.cancel()
        dismissal = Task { [weak self] in
            do { try await Task.sleep(for: delay) } catch { return }
            self?.endNow()
        }
    }

    func endNow() {
        RecordingControlIntent.control = nil
        dismissal?.cancel()
        update?.cancel()
        update = nil
        state = nil
        if let activity {
            self.activity = nil
            Task { await activity.end(nil, dismissalPolicy: .immediate) }
        }
        releaseBackgroundTime()
    }
}
