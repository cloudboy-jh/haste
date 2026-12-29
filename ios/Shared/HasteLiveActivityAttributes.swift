import ActivityKit
import AppIntents
import Foundation

struct HasteActivityAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        enum Phase: String, Codable, Hashable, CaseIterable {
            case listening, finishing, running, approval, done, error
        }

        enum Recording: String, Codable, Hashable {
            case pearl, command
        }

        let phase: Phase
        var bands: [Double] = []
        var runningStep: Int?
        var recording: Recording?
        var reference: String?
        var plan: Bool?

        var reviewURL: URL? {
            switch phase {
            case .running, .approval, .done, .error: ReviewLink.command.url(reference)
            case .listening, .finishing: nil
            }
        }

        // Only status and visual state cross into WidgetKit, never user or Mac text.
        var label: String {
            switch phase {
            case .listening: "Listening"
            case .finishing: "Finishing…"
            case .running: "Running"
            case .approval: plan == true ? "Plan ready" : reference == nil ? "Review on Mac" : "Needs you"
            case .done: "Done"
            case .error: "Check Haste"
            }
        }
    }

    let sessionID: String
}

// LiveActivityIntent executes in the app process. A button from an old activity
// must never finish a later capture, even after the app has been relaunched.
struct RecordingControlIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "Finish a Haste recording"
    static var isDiscoverable: Bool { false }
    @MainActor static var control: ((String, Bool) -> Void)?

    @Parameter(title: "Recording") var sessionID: String
    @Parameter(title: "Discard") var cancel: Bool

    init() {}
    init(sessionID: String, cancel: Bool) {
        self.sessionID = sessionID
        self.cancel = cancel
    }

    @MainActor func perform() async throws -> some IntentResult {
        Self.control?(sessionID, cancel)
        return .result()
    }
}
