#if HASTE_PUSH
import Combine
import UIKit
import UserNotifications

// Only the personal development target carries the sandbox entitlement. The
// delegate owns the same Remote as Home, including on a notification cold start.
@MainActor
final class ActivityPush: NSObject, UIApplicationDelegate, ObservableObject, UNUserNotificationCenterDelegate {
    let remote = Remote()
    lazy var live = WorkLiveController(remote: remote)
    nonisolated private static let reviewAction = "HASTE_REVIEW"
    nonisolated private static let draftAction = "HASTE_DRAFT"
    nonisolated private static let draftCategory = "HASTE_FOLLOW_UP"
    private static let preference = "activityPush"
    @Published private(set) var optedIn = UserDefaults.standard.bool(forKey: ActivityPush.preference)
    @Published private var registration = PushSubscription()
    var enabled: Bool { optedIn && authorized && registration.enabled && token == registration.sent }
    @Published private(set) var status: String?
    @Published private(set) var denied = false
    private var authorization: Task<Void, Never>?
    private var authorized = false
    private var token: String?

    @Published private(set) var review: String?
    private(set) var followUpRequested = false
    @Published var notice: String?
    private var pendingTap: String?
    private var fresh = false
    private var deadline: Task<Void, Never>?
    private var milestone: (key: String, expiry: ContinuousClock.Instant)?
    private var handled: [String] = []

    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        remote.push = self
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        let actionOptions: UNNotificationActionOptions = [.authenticationRequired, .foreground]
        let review = UNNotificationAction(identifier: Self.reviewAction, title: "Review", options: actionOptions)
        let draft = UNNotificationAction(identifier: Self.draftAction, title: "Follow up", options: actionOptions)
        let ids = ["HASTE_QUESTION", "HASTE_MAC", "HASTE_FAILED", "HASTE_FINISHED", "HASTE_WORKERS", Self.draftCategory]
        center.setNotificationCategories(Set(ids.map { id in
            UNNotificationCategory(identifier: id, actions: id == Self.draftCategory ? [review, draft] : [review],
                                   intentIdentifiers: [], options: [])
        }))
        if !optedIn { live.endAll() }
        return true
    }

    func setOptIn(_ value: Bool) {
        guard value != optedIn else { return }
        if value {
            guard remote.supportsPush else { return }
            optedIn = true
            UserDefaults.standard.set(true, forKey: Self.preference)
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
        fresh = false
        milestone = nil
        deadline?.cancel()
        deadline = nil
        review = nil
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
            UIApplication.shared.registerForRemoteNotifications()
            checkTap()
        }
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        guard optedIn, authorized, !deviceToken.isEmpty else { return }
        token = deviceToken.map { String(format: "%02x", $0) }.joined()
        synchronize()
    }

    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        guard optedIn else { return }
        token = nil
        status = "Apple registration failed. Check the development signing profile and network, then reopen Haste."
    }

    private func disable() {
        live.endAll()
        authorization?.cancel()
        authorization = nil
        authorized = false
        optedIn = false
        token = nil
        milestone = nil
        UIApplication.shared.unregisterForRemoteNotifications()
        UNUserNotificationCenter.current().removeAllDeliveredNotifications()
        // False means an explicit removal is owed, even across offline restarts.
        // An absent preference means never enrolled or removal acknowledged.
        UserDefaults.standard.set(false, forKey: Self.preference)
        status = "Off on this iPhone. Waiting for your Mac to remove it."
        synchronize()
        checkTap()
    }

    func forget() {
        if optedIn { disable() } else { live.endAll() }
        UserDefaults.standard.removeObject(forKey: Self.preference)
        status = nil
        handled.removeAll()
        if pendingTap != nil { finishTap("This notification belongs to a previous pairing.") }
    }

    func disconnected() {
        live.disconnected()
        registration = PushSubscription()
        fresh = false
        review = nil
        milestone = nil
    }

    func synchronize() {
        guard remote.supportsPush, UserDefaults.standard.object(forKey: Self.preference) != nil else { return }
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
        else if !enabled { live.endAll() }
        if !optedIn, !enabled, registration.sent == "" {
            UserDefaults.standard.removeObject(forKey: Self.preference)
            status = message
        } else {
            status = message ?? (self.enabled ? "Notifications enabled on your Mac." : "Notifications unavailable. Check Haste on your Mac.")
        }
    }

    // UIKit updates the scene snapshot in the completion handler. The async
    // delegate bridge can resume that handler off the main thread on iOS 27.
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                            withCompletionHandler completion: @escaping @Sendable (UNNotificationPresentationOptions) -> Void) {
        let key = notification.request.content.userInfo["haste"] as? String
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
        let draft = action == Self.draftAction && content.categoryIdentifier == Self.draftCategory
        Task { @MainActor in
            if action == UNNotificationDefaultActionIdentifier || action == Self.reviewAction || draft {
                receiveTap(key, draft: draft)
            }
            completion()
        }
    }

    private func accept(_ key: String) -> Bool {
        guard key.utf8.count == 64, !handled.contains(key) else { return false }
        if handled.count == 32 { handled.removeFirst() }
        handled.append(key)
        return true
    }

    private func receiveForeground(_ key: String) {
        guard optedIn, authorized, remote.supportsPush, accept(key) else { return }
        // A requested worker milestone can arrive on either side of its feed
        // update. Questions, failures and completions already use feed deltas.
        milestone = (key, .now + .seconds(12))
        checkMilestone()
    }

    private func checkMilestone() {
        guard let milestone else { return }
        if milestone.expiry <= .now || remote.showWorkerMilestone(milestone.key) { self.milestone = nil }
    }

    func open(_ url: URL) {
        guard url.scheme == "haste-work", url.host == "review", url.pathComponents.count == 2,
              url.query == nil, url.fragment == nil else { return }
        // An external URL can ask only to review, never to compose or send.
        receiveTap(url.lastPathComponent, draft: false, live: true)
    }

    private func receiveTap(_ key: String?, draft: Bool, live: Bool = false) {
        guard let key, key.utf8.count == 64,
              key.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else {
            finishTap("This notification is invalid. Check Activity on your Mac.")
            return
        }
        guard live || accept(key) else { return }
        finishTap(nil)
        pendingTap = key
        followUpRequested = draft
        remote.refreshForNotification()
        checkTap()
    }

    func receivedSnapshot() {
        live.synchronize()
        fresh = remote.feed != nil && remote.feedError == nil
        checkTap()
        checkMilestone()
    }

    func checkTap() {
        guard let pendingTap, UIApplication.shared.applicationState == .active,
              UIApplication.shared.isProtectedDataAvailable else { return }
        guard optedIn, remote.paired else {
            finishTap("Pair this iPhone and enable notifications to review this update.")
            return
        }
        if remote.connected, !remote.supportsPush || remote.feedError != nil {
            finishTap("Activity is unavailable. Check View Activity and Haste on your Mac.")
            return
        }
        if fresh, authorized, remote.supportsPush {
            if followUpRequested {
                guard let ref = remote.notificationTarget(pendingTap), remote.canRespond(ref),
                      remote.feed?.item(ref)?.operation == .followUp else {
                    finishTap("Follow-up is no longer available. Review the latest task in Activity.")
                    return
                }
            }
            deadline?.cancel()
            deadline = nil
            review = pendingTap
        } else if deadline == nil {
            deadline = Task { [weak self] in
                do { try await Task.sleep(for: .seconds(15)) } catch { return }
                self?.finishTap("Couldn’t verify this update. Reconnect to your Mac and check Activity.")
            }
        }
    }

    func finishTap(_ message: String?) {
        deadline?.cancel()
        deadline = nil
        fresh = false
        pendingTap = nil
        followUpRequested = false
        review = nil
        notice = message
    }
}
#endif
