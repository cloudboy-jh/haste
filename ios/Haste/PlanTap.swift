import ActivityKit
import Combine
import UIKit

extension MachineFleet {
    func openCommandReview(_ key: String, plan: PlanTap? = nil) {
        reviewRouter.open(key, on: self, plan: plan)
    }

    // The locator is salted with the pairing credential. Machine names, the
    // selected destination and the order in which Macs reconnect are not IDs.
    func reviewOwner(_ key: String) -> Remote? {
        var owner: Remote?
        for remote in machines where remote.reviewTarget(key) != nil {
            guard owner == nil else { return nil }
            owner = remote
        }
        return owner
    }
}

// A cold-start link can precede Keychain access, activation and every feed.
// Resolve it locally first. Only the matching Mac gets the refresh barrier;
// Remote then checks the exact revision again *after* that barrier.
@MainActor
final class ReviewRouter {
    private weak var fleet: MachineFleet?
    private var pending: String?
    private var plan: PlanTap?
    private var observation: AnyCancellable?
    private var deadline: Task<Void, Never>?
    var notice: String? {
        willSet { fleet?.objectWillChange.send() }
    }

    func open(_ key: String, on fleet: MachineFleet, plan: PlanTap?) {
        guard ReviewLink.command.url(key) != nil else { return }
        clear()
        self.fleet = fleet
        notice = nil
        pending = key
        self.plan = plan
        check()
        guard pending != nil else { return }

        let center = NotificationCenter.default
        observation = fleet.objectWillChange
            .merge(with: center.publisher(for: UIApplication.didBecomeActiveNotification).map { _ in () },
                   center.publisher(for: UIApplication.protectedDataDidBecomeAvailableNotification).map { _ in () })
            .receive(on: DispatchQueue.main)
            .sink { [weak self] in self?.check() }
        deadline = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(15)) } catch { return }
            guard let self else { return }
            clear()
            notice = "Couldn’t verify this update. Reconnect and check Activity."
        }
    }

    func check() {
        guard let key = pending, let owner = fleet?.reviewOwner(key) else { return }
        let tap = plan
        clear()
        owner.openCommandReview(key, plan: tap)
    }

    func suspend() {
        // A subsequent unlock may still navigate, but must not replay consent.
        plan = nil
    }

    private func clear() {
        observation = nil
        deadline?.cancel()
        deadline = nil
        pending = nil
        plan = nil
    }
}

// A short-lived, in-memory handoff from an authenticated system control. The
// source must still own the displayed revision after the Mac's refresh barrier.
@MainActor
struct PlanTap {
    enum Source {
        case command(String)
        #if HASTE_PUSH
        case notification(delivered: Date)
        case tracked(UUID)
        #endif
    }

    let key: String
    let answer: PlanAnswer
    let source: Source
    private let expires = ContinuousClock.now + .seconds(15)

    init(key: String, answer: PlanAnswer, source: Source) {
        self.key = key
        self.answer = answer
        self.source = source
    }

    static func install(on fleet: MachineFleet) {
        PlanDecisionIntent.handle = { [weak fleet] route, session, key, answer in
            guard let fleet else { return }
            switch route {
            case .command:
                let tap = Self(key: key, answer: answer, source: .command(session))
                fleet.openCommandReview(key, plan: tap.currentCommand(session) ? tap : nil)
            case .work:
                #if HASTE_PUSH
                if let id = UUID(uuidString: session),
                   let push = fleet.machines.lazy.compactMap(\.push).first(where: { $0.live.currentPlan(id, key: key) }) {
                    push.openPlan(Self(key: key, answer: answer, source: .tracked(id)))
                    return
                }
                #endif
                fleet.openCommandReview(key)
            }
        }
    }

    private func currentCommand(_ session: String) -> Bool {
        guard ActivityAuthorizationInfo().areActivitiesEnabled else { return false }
        return Activity<HasteActivityAttributes>.activities.contains { activity in
            guard activity.attributes.sessionID == session, activity.activityState == .active else { return false }
            let content = activity.content
            return content.state.planReference == key && (content.staleDate ?? .distantPast) > Date()
        }
    }

    // The caller opens the exact task for review regardless of the outcome.
    // Never queue or retry a decision when the app is locked, busy or offline.
    func submit(to remote: Remote, ref: WorkRef) {
        guard ContinuousClock.now < expires, UIApplication.shared.applicationState == .active,
              UIApplication.shared.isProtectedDataAvailable, remote.feedError == nil,
              ref.pairingID == remote.pairingID, let feed = remote.feed, let text = answer.choice(ref, in: feed),
              remote.workKey(ref, state: "waiting") == key else { return }
        switch source {
        case .command(let session):
            guard let item = remote.commandItem, feed.ref(item) == ref, currentCommand(session) else { return }
        #if HASTE_PUSH
        case .notification(let delivered):
            guard remote.supportsPush, remote.push?.enabled == true,
                  PlanAnswer.isCurrent(delivered: delivered, now: Date()) else { return }
        case .tracked(let id):
            guard remote.supportsWorkLive, let push = remote.push, push.enabled,
                  push.live.currentPlan(id, key: key, confirmed: ref) else { return }
        #endif
        }
        remote.respond(ref, action: .answer, text: text)
    }
}
