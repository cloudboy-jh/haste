import ActivityKit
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

        var terminal: Bool { phase != .working && phase != .waiting }

        var reviewURL: URL? {
            guard phase != .unavailable, let reference, reference.utf8.count == 64,
                  reference.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else { return nil }
            return URL(string: "haste-work://review/\(reference)")
        }
    }

    let nonce: UUID
    let scope: String
}
