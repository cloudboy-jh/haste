import ActivityKit
import AppIntents
import Foundation

// Identical to the APNs content-state. Only closed states, bounded counts
// and a pairing-scoped revision digest can cross into WidgetKit.
struct WorkLiveAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        enum Phase: String, Codable, Hashable {
            case working, waiting, finished, failed, cancelled, unavailable
        }

        let phase: Phase
        let reference: String?
        let steps, workers: Int
        let passed, failed: Int?
        var plan: Bool?

        var terminal: Bool { phase != .working && phase != .waiting }

        var reviewURL: URL? {
            phase == .unavailable ? nil : ReviewLink.work.url(reference)
        }

        var planReference: String? {
            guard phase == .waiting, plan == true, reviewURL != nil else { return nil }
            return reference
        }
    }

    let nonce: UUID
    let scope: String
    // Local lease restoration only. The tag changes with every nonce and
    // reveals neither a pairing ID nor a stable device identifier to WidgetKit.
    var ownerTag: Data?
}

extension HasteActivityAttributes.ContentState {
    var planReference: String? {
        guard phase == .approval, plan == true, reviewURL != nil else { return nil }
        return reference
    }
}

// Neither a review URL nor a label can encode consent. Only system actions
// carry these two IDs, and the Mac's fresh projection supplies the wire text.
enum PlanAnswer: String {
    case decline = "HASTE_PLAN_DECLINE"
    case accept = "HASTE_PLAN_ACCEPT"

    static let category = "HASTE_PLAN"
    var title: String { self == .accept ? "Accept" : "Decline" }

    static func isCurrent(delivered: Date, now: Date) -> Bool {
        (0..<300).contains(now.timeIntervalSince(delivered))
    }

    static func notification(action: String, category: String, remote: Bool,
                             delivered: Date, now: Date) -> Self? {
        guard remote, category == Self.category, isCurrent(delivered: delivered, now: now) else { return nil }
        return Self(rawValue: action)
    }

    func choice(_ ref: WorkRef, in feed: WorkFeed) -> String? {
        guard let item = feed.item(ref), item.revision == ref.revision, item.isPlan,
              item.operation == .answer, item.choices == ["No, cancel", "Yes, run plan"] else { return nil }
        return item.choices[self == .accept ? 1 : 0]
    }
}

// Foreground execution puts the authenticated app, not WidgetKit or a URL
// handler, in charge of refreshing the task and checking its permissions.
struct PlanDecisionIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "Respond to a Haste plan"
    static var isDiscoverable: Bool { false }
    static var authenticationPolicy: IntentAuthenticationPolicy { .requiresLocalDeviceAuthentication }
    static var supportedModes: IntentModes { .foreground(.immediate) }
    @MainActor static var handle: ((ReviewLink, String, String, PlanAnswer) -> Void)?

    @Parameter(title: "Activity") var session: String
    @Parameter(title: "Source") var source: String
    @Parameter(title: "Revision") var reference: String
    @Parameter(title: "Decision") var action: String

    init() {}

    init(source: ReviewLink, session: String, reference: String, answer: PlanAnswer) {
        self.source = source.rawValue
        self.session = session
        self.reference = reference
        self.action = answer.rawValue
    }

    @MainActor func perform() async throws -> some IntentResult {
        guard let route = ReviewLink(rawValue: source), route.url(reference) != nil,
              let answer = PlanAnswer(rawValue: action), let handle = Self.handle else {
            throw CocoaError(.userCancelled)
        }
        handle(route, session, reference, answer)
        return .result()
    }
}

enum ReviewLink: String {
    case work = "review"
    case command = "decision"

    func url(_ key: String?) -> URL? {
        guard let key, key.utf8.count == 64,
              key.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else { return nil }
        return URL(string: "haste-work://\(rawValue)/\(key)")
    }

    func key(in link: URL) -> String? {
        let key = link.lastPathComponent
        return url(key)?.absoluteString == link.absoluteString ? key : nil
    }
}
