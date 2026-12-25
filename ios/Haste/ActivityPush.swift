#if HASTE_PUSH
import Combine
import UIKit
import UserNotifications

// Only the personal development target carries the sandbox entitlement. The
// delegate owns the same Remote as Home, including on a notification cold start.
@MainActor
final class ActivityPush: NSObject, UIApplicationDelegate, ObservableObject, UNUserNotificationCenterDelegate {
    let remote = Remote()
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
    @Published var notice: String?
    private var pendingTap: String?
    private var fresh = false
    private var deadline: Task<Void, Never>?
    private var milestone: (key: String, expiry: ContinuousClock.Instant)?
    private var handled: [String] = []

    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        remote.push = self
        UNUserNotificationCenter.current().delegate = self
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
        if optedIn { disable() }
        UserDefaults.standard.removeObject(forKey: Self.preference)
        status = nil
        handled.removeAll()
        if pendingTap != nil { finishTap("This notification belongs to a previous pairing.") }
    }

    func disconnected() {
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
            if enabled { status = "Notifications enabled on your Mac." }
            return
        }
        status = desired.isEmpty ? "Removing this iPhone from Mac notifications…" : "Waiting for confirmation from your Mac…"
        remote.sendPushToken(desired)
    }

    func confirmed(enabled: Bool, message: String?) {
        guard registration.acknowledge(enabled: enabled) else { return }
        if !optedIn, !enabled, registration.sent == "" {
            UserDefaults.standard.removeObject(forKey: Self.preference)
            status = message
        } else {
            status = message ?? (self.enabled ? "Notifications enabled on your Mac." : "Notifications unavailable. Check Haste on your Mac.")
        }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        if let key = notification.request.content.userInfo["haste"] as? String {
            await receiveForeground(key)
        }
        // In-app cards own presentation while unlocked, never a second banner.
        return []
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        guard response.actionIdentifier == UNNotificationDefaultActionIdentifier else { return }
        let key = response.notification.request.content.userInfo["haste"] as? String
        await receiveTap(key)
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

    private func receiveTap(_ key: String?) {
        guard let key, key.utf8.count == 64 else {
            finishTap("This notification is invalid. Check Activity on your Mac.")
            return
        }
        guard accept(key) else { return }
        finishTap(nil)
        pendingTap = key
        remote.refreshForNotification()
        checkTap()
    }

    func receivedSnapshot() {
        fresh = true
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
        review = nil
        notice = message
    }
}
#endif
