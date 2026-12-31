#if HASTE_PUSH
import Combine
import UIKit
import UserNotifications

// Apple registers one phone, but each authenticated stream has its own
// opt-in, acknowledgements and leases. Only the app delegate receives taps.
@MainActor
final class ActivityPush: NSObject, UIApplicationDelegate, ObservableObject, UNUserNotificationCenterDelegate {
    let fleet: MachineFleet
    private var clients: [UUID: ActivityPush] = [:]
    private weak var delegate: ActivityPush?
    private let machine: Remote?
    private var remote: Remote {
        guard let machine else { preconditionFailure("A push subscription must belong to one Mac") }
        return machine
    }
    lazy var live = WorkLiveController(remote: remote)
    private var deviceToken: String?
    private var registering = false
    nonisolated private static let reviewAction = "HASTE_REVIEW"
    nonisolated private static let draftAction = "HASTE_DRAFT"
    nonisolated private static let draftCategory = "HASTE_FOLLOW_UP"
    private var preference: String { "activityPush.\(remote.pairingID.uuidString)" }
    @Published private(set) var optedIn = false
    @Published private var registration = PushSubscription()
    var enabled: Bool { optedIn && authorized && registration.enabled && token == registration.sent }
    @Published private(set) var status: String?
    @Published private(set) var denied = false
    private var authorization: Task<Void, Never>?
    private var authorized = false
    private var token: String?

    @Published private(set) var review: WorkRef?
    private weak var reviewClient: ActivityPush?
    private var followUpRequested = false
    @Published var notice: String?
    private var pendingTap: String?
    private var pendingPlan: PlanTap?
    private var fresh = false
    private var deadline: Task<Void, Never>?
    private var milestones: [String: ContinuousClock.Instant] = [:]
    private var handled: [String] = []

    override init() {
        fleet = MachineFleet()
        machine = nil
        super.init()
        fleet.onMachinesChanged = { [weak self] in self?.attach($0) }
        attach(fleet.machines)
    }

    private init(remote: Remote, delegate: ActivityPush) {
        fleet = delegate.fleet
        machine = remote
        self.delegate = delegate
        super.init()
        let defaults = UserDefaults.standard
        if remote.legacyPairing, remote.paired, let old = defaults.object(forKey: "activityPush") as? Bool {
            // False is an outstanding removal. Never transfer either value to
            // a newly paired Mac, even when it has the same display name.
            if defaults.object(forKey: preference) == nil { defaults.set(old, forKey: preference) }
            defaults.removeObject(forKey: "activityPush")
        }
        optedIn = defaults.bool(forKey: preference)
        remote.push = self
        if !optedIn { live.endAll() }
    }

    private func attach(_ machines: [Remote]) {
        for (id, client) in clients where !machines.contains(where: { $0 === client.machine }) {
            clients[id] = nil
            client.authorization?.cancel()
            client.remote.push = nil
            client.live.detach()
            if reviewClient === client { finishTap("This notification belongs to a previous pairing.") }
        }
        for remote in machines where clients[remote.pairingID] == nil {
            clients[remote.pairingID] = ActivityPush(remote: remote, delegate: self)
        }
    }

    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        let actionOptions: UNNotificationActionOptions = [.authenticationRequired, .foreground]
        let review = UNNotificationAction(identifier: Self.reviewAction, title: "Review", options: actionOptions,
                                          icon: .init(systemImageName: "doc.text.magnifyingglass"))
        let draft = UNNotificationAction(identifier: Self.draftAction, title: "Follow up", options: actionOptions,
                                         icon: .init(systemImageName: "arrowshape.turn.up.left"))
        let ids = ["HASTE_QUESTION", "HASTE_MAC", "HASTE_FAILED", "HASTE_FINISHED", "HASTE_WORKERS", Self.draftCategory]
        var categories = Set(ids.map { id in
            UNNotificationCategory(identifier: id, actions: id == Self.draftCategory ? [review, draft] : [review],
                                   intentIdentifiers: [], hiddenPreviewsBodyPlaceholder: "Unlock to review", options: [])
        })
        let decisions = [PlanAnswer.decline, .accept].map {
            UNNotificationAction(identifier: $0.rawValue, title: $0.title, options: actionOptions)
        }
        categories.insert(UNNotificationCategory(identifier: PlanAnswer.category, actions: decisions + [review],
                                                 intentIdentifiers: [], options: []))
        center.setNotificationCategories(categories)
        return true
    }

    func setOptIn(_ value: Bool) {
        guard machine != nil, value != optedIn else { return }
        if value {
            guard remote.supportsPush else { return }
            optedIn = true
            UserDefaults.standard.set(true, forKey: preference)
            authorize(prompt: true)
        } else {
            disable()
        }
    }

    func activated() {
        live.activated()
        if optedIn, remote.paired { authorize(prompt: false) }
        else { synchronize() }
        checkTap()
    }

    func suspended() {
        authorized = false
        guard let delegate else { return }
        delegate.deviceToken = nil
        delegate.registering = false
        delegate.milestones.removeAll()
        if delegate.reviewClient == nil || delegate.reviewClient === self {
            delegate.pendingPlan = nil
            delegate.fresh = false
            delegate.deadline?.cancel()
            delegate.deadline = nil
            delegate.review = nil
        }
    }

    private func authorize(prompt: Bool) {
        guard authorization == nil else { return }
        authorized = false
        token = nil
        status = "Checking notification permission…"
        authorization = Task { [weak self] in
            let center = UNUserNotificationCenter.current()
            if prompt {
                do { _ = try await center.requestAuthorization(options: [.alert, .sound]) }
                catch {
                    guard let self, !Task.isCancelled else { return }
                    disable()
                    status = "Couldn’t request notification permission. Try again."
                    return
                }
            }
            let settings = await center.notificationSettings()
            guard let self, !Task.isCancelled, optedIn else { return }
            authorization = nil
            denied = settings.authorizationStatus == .denied
            guard settings.authorizationStatus == .authorized else {
                disable()
                return
            }
            authorized = true
            status = "Registering this iPhone with Apple…"
            delegate?.register(self)
            checkTap()
        }
    }

    private func register(_ client: ActivityPush) {
        if let deviceToken {
            client.token = deviceToken
            client.synchronize()
        } else if !registering {
            registering = true
            UIApplication.shared.registerForRemoteNotifications()
        }
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        registering = false
        guard !deviceToken.isEmpty else { return }
        let value = deviceToken.map { String(format: "%02x", $0) }.joined()
        self.deviceToken = value
        for client in clients.values where client.optedIn && client.authorized {
            client.token = value
            client.synchronize()
        }
        checkTap()
    }

    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        registering = false
        deviceToken = nil
        for client in clients.values where client.optedIn && client.authorized {
            client.token = nil
            client.status = "Apple registration failed. Check the development signing profile and network, then reopen Haste."
        }
        pendingPlan = nil
        checkTap()
    }

    private func unregisterIfUnused() {
        guard !fleet.keychainUnavailable, !clients.values.contains(where: \.optedIn) else { return }
        deviceToken = nil
        registering = false
        UIApplication.shared.unregisterForRemoteNotifications()
        UNUserNotificationCenter.current().removeAllDeliveredNotifications()
    }

    private func disable() {
        authorization?.cancel()
        authorization = nil
        authorized = false
        optedIn = false
        token = nil
        live.endAll()
        delegate?.unregisterIfUnused()
        // False means an explicit removal is owed, even across offline restarts.
        // An absent preference means never enrolled or removal acknowledged.
        UserDefaults.standard.set(false, forKey: preference)
        status = "Off on this iPhone. Waiting for your Mac to remove it."
        synchronize()
        checkTap()
    }

    func forget() {
        if delegate?.reviewClient === self { delegate?.finishTap("This notification belongs to a previous pairing.") }
        if optedIn { disable() } else { live.endAll() }
        UserDefaults.standard.removeObject(forKey: preference)
        registration = PushSubscription()
        status = nil
    }

    func disconnected() {
        live.disconnected()
        registration = PushSubscription()
        if let delegate, delegate.reviewClient === self {
            delegate.pendingPlan = nil
            delegate.fresh = false
            delegate.review = nil
        }
    }

    func synchronize() {
        guard remote.supportsPush, UserDefaults.standard.object(forKey: preference) != nil else { return }
        let desired: String
        if optedIn {
            guard authorized, let token else { return }
            desired = token
        } else {
            desired = ""
        }
        guard registration.submit(desired) else {
            if enabled {
                status = "Notifications enabled on your Mac."
                live.synchronize()
            }
            return
        }
        status = desired.isEmpty ? "Removing this iPhone from Mac notifications…" : "Waiting for confirmation from your Mac…"
        remote.sendPushToken(desired)
    }

    func confirmed(enabled: Bool, message: String?) {
        guard registration.acknowledge(enabled: enabled) else { return }
        if self.enabled { live.synchronize() }
        else if !enabled {
            if delegate?.reviewClient === self { delegate?.pendingPlan = nil }
            live.endAll()
        }
        checkTap()
        if !optedIn, !enabled, registration.sent == "" {
            UserDefaults.standard.removeObject(forKey: preference)
            status = message
        } else {
            status = message ?? (self.enabled ? "Notifications enabled on your Mac." : "Notifications unavailable. Check Haste on your Mac.")
        }
    }

    // UIKit updates the scene snapshot in the completion handler. The async
    // delegate bridge can resume that handler off the main thread on iOS 27.
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                            withCompletionHandler completion: @escaping @Sendable (UNNotificationPresentationOptions) -> Void) {
        let content = notification.request.content
        let key = content.categoryIdentifier == "HASTE_WORKERS" ? content.userInfo["haste"] as? String : nil
        Task { @MainActor in
            if let key { receiveForeground(key) }
            completion([]) // In-app cards already present the update.
        }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                            withCompletionHandler completion: @escaping @Sendable () -> Void) {
        let content = response.notification.request.content
        let key = content.userInfo["haste"] as? String
        let action = response.actionIdentifier
        let draft = action == Self.draftAction && content.categoryIdentifier == Self.draftCategory &&
            response.notification.request.trigger is UNPushNotificationTrigger
        let delivered = response.notification.date
        let plan = PlanAnswer.notification(action: action, category: content.categoryIdentifier,
                                           remote: response.notification.request.trigger is UNPushNotificationTrigger,
                                           delivered: delivered, now: Date())
        Task { @MainActor in
            if let plan, let key {
                openPlan(PlanTap(key: key, answer: plan, source: .notification(delivered: delivered)))
            } else if let key, PlanAnswer(rawValue: action) != nil {
                // An expired action can still navigate, never submit.
                fleet.openCommandReview(key)
            } else if action == UNNotificationDefaultActionIdentifier || action == Self.reviewAction || draft {
                receiveTap(key, draft: draft)
            }
            completion()
        }
    }

    private func accept(_ key: String) -> Bool {
        guard ReviewLink.work.url(key) != nil, !handled.contains(key) else { return false }
        if handled.count == 32 { handled.removeFirst() }
        handled.append(key)
        return true
    }

    private func receiveForeground(_ key: String) {
        guard accept(key) else { return }
        // A milestone can arrive on either side of its feed update, including
        // simultaneous updates from two Macs. Keep only the opaque locators.
        milestones[key] = .now + .seconds(12)
        checkMilestones()
    }

    private func checkMilestones() {
        for (key, expiry) in milestones {
            if expiry <= .now {
                milestones[key] = nil
            } else if let owner = fleet.reviewOwner(key), let client = owner.push,
                      client.optedIn, client.authorized, owner.showWorkerMilestone(key) {
                milestones[key] = nil
            }
        }
    }

    func open(_ key: String) {
        // An external URL can ask only to review, never to compose or send.
        receiveTap(key, draft: false, live: true)
    }

    func openPlan(_ tap: PlanTap) {
        (delegate ?? self).receiveTap(tap.key, draft: false, plan: tap)
    }

    private func receiveTap(_ key: String?, draft: Bool, live: Bool = false, plan: PlanTap? = nil) {
        guard let key, ReviewLink.work.url(key) != nil else {
            finishTap("This notification is invalid. Check Activity on your Mac.")
            return
        }
        guard live || accept(key) else {
            if plan != nil {
                finishTap(nil)
                fleet.openCommandReview(key)
            }
            return
        }
        finishTap(nil)
        pendingTap = key
        pendingPlan = plan
        followUpRequested = draft
        checkTap()
    }

    func receivedSnapshot() {
        // Remote calls this only after that socket's refresh barrier. Never
        // count a snapshot that merely identified the owner as its refresh.
        if let delegate, delegate.reviewClient === self {
            delegate.fresh = remote.feed != nil && remote.feedError == nil
        }
        live.synchronize()
        checkTap()
        delegate?.checkMilestones()
    }

    private func awaitingRegistration(_ plan: PlanTap?, ref: WorkRef) -> Bool {
        guard let plan, remote.canRespond(ref), let feed = remote.feed,
              plan.answer.choice(ref, in: feed) != nil else { return false }
        if !enabled { return true }
        if case .tracked(let id) = plan.source { return live.connecting(id) }
        return false
    }

    func checkTap() {
        if let delegate { return delegate.checkTap() }
        guard let key = pendingTap, UIApplication.shared.applicationState == .active,
              UIApplication.shared.isProtectedDataAvailable else { return }
        if deadline == nil, review == nil {
            deadline = Task { [weak self] in
                do { try await Task.sleep(for: .seconds(15)) } catch { return }
                guard let self else { return }
                if pendingPlan != nil, fresh, let owner = reviewClient?.machine {
                    finishTap(nil)
                    owner.openCommandReview(key)
                } else {
                    let paired = clients.values.filter { $0.remote.paired }
                    if paired.isEmpty || paired.allSatisfy({ $0.remote.connected && $0.remote.activityAccess == false }) {
                        finishTap(WorkOpening.revoked.problem)
                    } else if paired.allSatisfy({ $0.remote.feed != nil }) {
                        finishTap(WorkOpening.changed.problem)
                    } else {
                        finishTap("Couldn’t verify this update. Reconnect to the original computer and check Activity.")
                    }
                }
            }
        }

        if reviewClient == nil {
            guard let owner = fleet.reviewOwner(key), let client = owner.push else { return }
            reviewClient = client
            if client.optedIn, owner.supportsPush {
                if pendingPlan != nil { client.authorize(prompt: false) }
                owner.refreshForNotification()
                return
            }
        }
        guard let client = reviewClient else { return }
        let owner = client.remote
        if pendingPlan != nil, owner.paired, !client.optedIn || (owner.connected && !owner.supportsPush) {
            finishTap(nil)
            owner.openCommandReview(key)
            return
        }
        guard client.optedIn, owner.paired else {
            finishTap("Pair this iPhone and enable notifications to review this update.")
            return
        }
        if owner.connected, !owner.supportsPush || owner.feedError != nil {
            finishTap("Activity is unavailable. Check View Activity and Haste on your Mac.")
            return
        }
        guard fresh, client.authorized, owner.supportsPush else { return }
        guard let ref = owner.notificationTarget(key) else {
            finishTap(WorkOpening.changed.problem)
            return
        }
        guard !client.awaitingRegistration(pendingPlan, ref: ref) else { return }
        deadline?.cancel()
        deadline = nil
        review = ref
    }

    // A grant, session or even the pending tap can change between publishing
    // review and SwiftUI presenting the screen. Re-resolve the opaque locator.
    func opening(_ ref: WorkRef) -> WorkOpening {
        guard let client = reviewClient, let key = pendingTap, fresh, review == ref else { return .changed }
        let owner = client.remote
        return .resolve(ref, current: owner.notificationTarget(key),
                        viewingAllowed: client.optedIn && client.authorized && owner.supportsPush,
                        followUp: followUpRequested,
                        canFollowUp: owner.feed?.item(ref)?.operation == .followUp && owner.canRespond(ref))
    }

    // Home calls this only after checking the scene, drafts and exact target.
    func finishReview(_ ref: WorkRef) {
        let plan = pendingPlan
        let client = reviewClient
        let ready = fresh && review == ref && client?.enabled == true
        finishTap(nil)
        if ready, let client, let plan, client.remote.notificationTarget(plan.key) == ref {
            plan.submit(to: client.remote, ref: ref)
        }
    }

    func finishTap(_ message: String?) {
        deadline?.cancel()
        deadline = nil
        fresh = false
        reviewClient = nil
        pendingTap = nil
        pendingPlan = nil
        followUpRequested = false
        review = nil
        notice = message
    }
}
#endif
