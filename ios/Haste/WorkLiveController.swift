import SwiftUI

extension View {
    // Home keeps the app delegate for global taps. Controls inside settings
    // and details observe only the original Mac, not the dispatch selection.
    @MainActor @ViewBuilder func machinePush(_ remote: Remote) -> some View {
        #if HASTE_PUSH
        if let push = remote.push {
            environmentObject(push).environmentObject(push.live)
        } else {
            self
        }
        #else
        self
        #endif
    }
}

#if HASTE_PUSH
import ActivityKit
import Combine
import CryptoKit
import UIKit

@MainActor
final class WorkLiveController: ObservableObject {
    private typealias Live = Activity<WorkLiveAttributes>
    private typealias State = WorkLiveAttributes.ContentState

    // The initial request pins a revision. Every later registration is only
    // a rotation/resume of this nonce, never a new subscription by task ID.
    private final class Lease {
        let activity: Live
        var id: UUID { activity.attributes.nonce }
        var start: WorkRef?
        var ref: WorkRef?
        var token: Data?
        var submitted: Data?
        var confirmed = false
        var deadline: Task<Void, Never>?
        var tokens: Task<Void, Never>?
        var states: Task<Void, Never>?
        var update: Task<Void, Never>?
        var content: State
        var renew = ContinuousClock.now + .seconds(120)

        init(_ activity: Live, start: WorkRef?) {
            self.activity = activity
            self.start = start
            ref = start
            token = activity.pushToken
            content = activity.content.state
        }
    }

    private let remote: Remote
    @Published private var leases: [UUID: Lease] = [:]
    @Published private var issue: (scope: String, message: String)?
    private var authorization: Task<Void, Never>?
    var ids: [UUID] { Array(leases.keys) }

    private static func ownerTag(_ remote: Remote, nonce: UUID) -> Data {
        Data(SHA256.hash(data: Data((remote.pairingID.uuidString + nonce.uuidString).utf8)))
    }

    init(remote: Remote) {
        self.remote = remote
        for activity in Live.activities where activity.activityState == .active || activity.activityState == .stale {
            let attributes = activity.attributes
            if let tag = attributes.ownerTag {
                guard tag == Self.ownerTag(remote, nonce: attributes.nonce) else { continue }
            } else {
                // Before multiple pairings, only the original Mac could own a lease.
                guard remote.legacyPairing, ReviewLink.work.url(attributes.scope) != nil else { continue }
            }
            observe(activity, start: nil)
        }
        authorization = Task { [weak self] in
            for await enabled in ActivityAuthorizationInfo().activityEnablementUpdates {
                if !enabled { self?.endAll() }
            }
        }
    }

    func detach() {
        authorization?.cancel()
        endAll()
    }

    func activated() {
        guard ActivityAuthorizationInfo().areActivitiesEnabled else { return endAll() }
        for lease in leases.values {
            let activity = lease.activity
            if activity.activityState == .ended || activity.activityState == .dismissed {
                remove(lease.id)
            } else if let token = activity.pushToken {
                lease.token = token
            }
        }
    }

    func disconnected() {
        // The Mac keeps observing without this socket. Do not restart, renew
        // stale content, or forget ActivityKit token changes while offline.
        for lease in leases.values {
            lease.deadline?.cancel()
            lease.deadline = nil
            lease.submitted = nil
            lease.confirmed = false
        }
    }

    private func observe(_ activity: Live, start: WorkRef?) {
        let lease = Lease(activity, start: start)
        let id = lease.id
        leases[id] = lease
        lease.tokens = Task { [weak self] in
            for await token in activity.pushTokenUpdates {
                guard !Task.isCancelled, let self, let lease = leases[id] else { return }
                lease.token = token
                synchronize()
            }
        }
        lease.states = Task { [weak self] in
            for await state in activity.activityStateUpdates {
                guard !Task.isCancelled else { return }
                if state == .ended || state == .dismissed {
                    self?.remove(id)
                    return
                }
            }
        }
    }

    private func arm(_ lease: Lease) {
        let id = lease.id
        lease.deadline?.cancel()
        lease.deadline = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(15)) } catch { return }
            guard let self, let lease = leases[id] else { return }
            fail(lease, "Couldn’t confirm Live Activity updates. Check your connection and try again.")
        }
    }

    private func lease(for ref: WorkRef) -> Lease? {
        guard !leases.isEmpty, let key = remote.workKey(ref) else { return nil }
        return leases.values.first { $0.activity.attributes.scope == key }
    }

    func tracking(_ ref: WorkRef) -> Bool { lease(for: ref) != nil }

    func connecting(_ id: UUID) -> Bool { leases[id]?.confirmed == false }

    func currentPlan(_ id: UUID, key: String, confirmed ref: WorkRef? = nil) -> Bool {
        guard ActivityAuthorizationInfo().areActivitiesEnabled, let lease = leases[id],
              lease.activity.activityState == .active else { return false }
        let content = lease.activity.content
        guard content.state.planReference == key, (content.staleDate ?? .distantPast) > Date() else { return false }
        guard let ref else { return true }
        return lease.confirmed && lease.submitted == lease.token && lease.ref == ref &&
            lease.activity.attributes.scope == remote.workKey(ref)
    }

    func status(_ ref: WorkRef) -> String? {
        if let lease = lease(for: ref) {
            return lease.confirmed ? "Task details stay private. Unlock to review or respond to a plan." : "Connecting Live Activity…"
        }
        if let issue, remote.workKey(ref) == issue.scope { return issue.message }
        return nil
    }

    func toggle(_ ref: WorkRef) {
        guard UIApplication.shared.applicationState == .active, UIApplication.shared.isProtectedDataAvailable else { return }
        if let lease = lease(for: ref) { return end(lease) }
        guard remote.supportsWorkLive, remote.push?.enabled == true,
              let item = remote.feed?.item(ref), item.revision == ref.revision,
              let scope = remote.workKey(ref), let state = state(item, ref: ref), !state.terminal else { return }
        guard ActivityAuthorizationInfo().areActivitiesEnabled else {
            issue = (scope, "Allow Live Activities in iPhone Settings → Apps → Haste.")
            return
        }
        guard leases.count < 4 else {
            issue = (scope, "End another Live Activity before tracking this task.")
            return
        }
        do {
            let nonce = UUID()
            let attributes = WorkLiveAttributes(nonce: nonce, scope: scope, ownerTag: Self.ownerTag(remote, nonce: nonce))
            let activity = try Live.request(attributes: attributes,
                                            content: ActivityContent(state: state, staleDate: Date().addingTimeInterval(300)),
                                            pushType: .token)
            issue = nil
            observe(activity, start: ref)
            synchronize()
        } catch {
            issue = (scope, "Couldn’t start a Live Activity. Check Live Activities in iPhone Settings.")
        }
    }

    private func state(_ item: WorkItem, ref: WorkRef) -> State? {
        guard let phase = State.Phase(rawValue: item.state), phase != .unavailable,
              let reference = remote.workKey(ref, state: item.state) else { return nil }
        return State(phase: phase, reference: reference, steps: min(4, item.evidence?.steps.count ?? 0),
                     workers: item.workers.count { $0.state == "working" },
                     passed: item.evidence?.passed, failed: item.evidence?.failed,
                     plan: item.isPlan && item.operation == .answer && remote.direct)
    }

    func synchronize() {
        guard !leases.isEmpty, remote.supportsWorkLive, remote.push?.enabled == true,
              UIApplication.shared.applicationState == .active, UIApplication.shared.isProtectedDataAvailable else { return }
        if remote.feedError != nil { return endAll() }
        guard let feed = remote.feed else { return }
        for lease in leases.values {
            let item: WorkItem?
            if let ref = lease.ref {
                item = feed.item(ref)
            } else {
                item = feed.items.first { remote.workKey(feed.ref($0)) == lease.activity.attributes.scope }
            }
            guard let item else { end(lease); continue }
            let ref = feed.ref(item)
            guard let content = state(item, ref: ref) else { end(lease); continue }
            if let start = lease.start, start != ref {
                fail(lease, "The task changed. Review it before starting a Live Activity.")
                continue
            }
            lease.ref = ref
            if content.terminal {
                end(lease, final: lease.confirmed ? content : nil)
                continue
            }
            // Only one registration outstanding per nonce. If Apple rotates
            // during a request, send the newest token when the reply arrives.
            if lease.submitted == nil || (lease.confirmed && lease.token != lease.submitted) {
                guard let token = lease.token, !token.isEmpty else {
                    if lease.deadline == nil { arm(lease) }
                    continue
                }
                lease.submitted = token
                lease.confirmed = false
                arm(lease)
                remote.sendWorkLive(id: lease.id, token: token.map { String(format: "%02x", $0) }.joined(), start: lease.start)
                lease.start = nil
            }
            guard lease.confirmed, content != lease.content || ContinuousClock.now >= lease.renew
                    || lease.activity.activityState == .stale else { continue }
            lease.content = content
            lease.renew = .now + .seconds(120)
            let previous = lease.update
            let activity = lease.activity
            lease.update = Task {
                await previous?.value
                guard !Task.isCancelled else { return }
                await activity.update(ActivityContent(state: content, staleDate: Date().addingTimeInterval(300)))
            }
        }
    }

    func confirmed(id: UUID, enabled: Bool, message: String?) {
        guard let lease = leases[id], lease.submitted != nil, !lease.confirmed else { return }
        guard enabled else { return fail(lease, message ?? "Live Activity ended. Check your Mac.") }
        lease.deadline?.cancel()
        lease.deadline = nil
        objectWillChange.send()
        lease.confirmed = true
        synchronize()
        remote.push?.checkTap()
    }

    private func fail(_ lease: Lease, _ message: String) {
        issue = (lease.activity.attributes.scope, message)
        end(lease)
    }

    private func remove(_ id: UUID) {
        guard let lease = leases.removeValue(forKey: id) else { return }
        lease.deadline?.cancel()
        lease.tokens?.cancel()
        lease.states?.cancel()
        lease.update?.cancel()
        remote.sendWorkLive(id: id, token: "")
        remote.push?.checkTap()
    }

    private func end(_ lease: Lease, final: State? = nil) {
        remove(lease.id)
        let content = final.map { ActivityContent(state: $0, staleDate: nil) }
        Task {
            await lease.activity.end(content, dismissalPolicy: final == nil ? .immediate : .after(Date().addingTimeInterval(90)))
        }
    }

    func endAll() {
        issue = nil
        for lease in leases.values { end(lease) }
    }
}

struct WorkLiveControl: View {
    @EnvironmentObject private var push: ActivityPush
    @EnvironmentObject private var remote: Remote
    @EnvironmentObject private var live: WorkLiveController
    let ref: WorkRef
    let locked: Bool

    var body: some View {
        if remote.supportsWorkLive, let item = remote.feed?.item(ref), item.state == "working" || item.state == "waiting" {
            let tracking = live.tracking(ref)
            VStack(alignment: .leading, spacing: 7) {
                if tracking || push.enabled {
                    Button(tracking ? "End Live Activity" : "Track on Lock Screen", systemImage: tracking ? "eye.slash" : "lock.iphone") {
                        live.toggle(ref)
                    }
                    .buttonStyle(.glass)
                    .disabled(locked || (!tracking && item.revision != ref.revision))
                    .accessibilityIdentifier("trackWorkLive")
                    Text(live.status(ref) ?? "Show task status, progress and counts without names or text.")
                } else {
                    Text("Enable Lock Screen notifications in Haste Settings to track this task with a Live Activity.")
                }
            }
            .font(.footnote)
            .foregroundStyle(.secondary)
        }
    }
}
#endif
