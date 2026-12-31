import CryptoKit
import Foundation

// Replace the snapshot as a whole. Never persist the feed or send it to the
// Lock Screen. Live Activities use a separate, limited status projection.
struct WorkFeed: Codable, Equatable {
    static let version = 1
    let machine: String
    var items: [WorkItem]
    let sources, unavailable: [String]
    var cleanup: Bool?
    // Missing on older Macs. An explicit empty list means no retained results,
    // even if another source is still showing the same turn in Activity.
    var history: [WorkItem]?

    // Local only. The same machine name, task and revision can be advertised
    // by unrelated Macs. Never accept a pairing ID from the wire.
    var pairingID: UUID? = nil

    private enum CodingKeys: String, CodingKey {
        case machine, items, sources, unavailable, cleanup, history
    }

    func ref(_ item: WorkItem) -> WorkRef {
        WorkRef(machine: machine, id: item.id, revision: item.revision, pairingID: pairingID)
    }

    var valid: Bool {
        func validItems(_ rows: [WorkItem], readOnly: Bool) -> Bool {
            var ids = Set<String>()
            return rows.allSatisfy {
                (1...96).contains($0.id.utf8.count) && (1...96).contains($0.revision.utf8.count)
                    && !$0.id.utf8.contains(0) && !$0.revision.utf8.contains(0) && !$0.state.utf8.contains(0)
                    && $0.evidence?.valid != false && ids.insert($0.id).inserted
                    && (!readOnly || ($0.group == .finished && $0.action == nil && $0.choices.isEmpty))
            }
        }
        return !machine.isEmpty && !machine.utf8.contains(0) && validItems(items, readOnly: false)
            && validItems(history ?? [], readOnly: true)
    }

    var recentResults: [WorkItem] {
        if let history { return history }
        return items.compactMap { item in
            guard item.group == .finished else { return nil }
            var result = item
            result.action = nil
            result.choices = []
            return result
        }
    }

    // A saved receipt cannot redirect to the next turn of a live session.
    func reviewTarget(for result: WorkItem) -> WorkRef? {
        let ref = ref(result)
        guard result.group == .finished, let live = item(ref),
              live.revision == ref.revision, live.state == result.state else { return nil }
        return ref
    }

    func item(_ ref: WorkRef) -> WorkItem? {
        guard machine == ref.machine, ref.pairingID == nil || ref.pairingID == pairingID else { return nil }
        return items.first { $0.id == ref.id }
    }

    // A notification carries only this opaque locator. Resolve against a
    // validated snapshot, never a title, the current selection or a newer turn.
    func notificationTarget(_ key: String, pairingToken: String) -> WorkRef? {
        guard key.utf8.count == 64 else { return nil }
        let expected = Array(key.utf8)
        let hex = Array("0123456789abcdef".utf8)
        var prefix = SHA256()
        let pairing = SHA256.hash(data: Data(pairingToken.utf8))
        pairing.withUnsafeBytes { prefix.update(bufferPointer: $0) }
        prefix.update(data: Data("\0\(machine)\0".utf8))
        for item in items {
            var hash = prefix
            hash.update(data: Data("\(item.id)\0\(item.revision)\0\(item.state)".utf8))
            let matches = hash.finalize().enumerated().allSatisfy { index, byte in
                expected[2 * index] == hex[Int(byte >> 4)] && expected[2 * index + 1] == hex[Int(byte & 15)]
            }
            if matches { return ref(item) }
        }
        return nil
    }

    func permits(_ ref: WorkRef, action: WorkAction, text: String, direct: Bool) -> Bool {
        guard direct, ref.pairingID == pairingID, let item = item(ref), item.revision == ref.revision,
              Self.validText(text) else { return false }
        switch action {
        case .answer:
            return item.operation == .answer && item.choices.contains { $0.utf8.elementsEqual(text.utf8) }
        case .followUp: return item.operation == .followUp
        case .stop: return item.operation == .stop && text == "stop"
        case .dismiss: return cleanup == true && text == "dismiss"
        case .clear:
            guard cleanup == true, let pairs = try? JSONDecoder().decode([[String]].self, from: Data(text.utf8)),
                  pairs.first == [ref.id, ref.revision] else { return false }
            var results = Dictionary(uniqueKeysWithValues: items.lazy.filter { $0.group == .finished }.map { ($0.id, $0.revision) })
            return pairs.allSatisfy { $0.count == 2 && results.removeValue(forKey: $0[0]) == $0[1] }
        }
    }

    // Freeze just the results the user saw, not a query that could match new
    // work by the time a later chunk reaches the Mac. Count JSON bytes, not
    // Swift characters. Leave space for escaping in the outer wire frame.
    static func resultBatches(_ displayed: [WorkItem], on machine: String, pairingID: UUID? = nil) -> [(ref: WorkRef, text: String)] {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .withoutEscapingSlashes
        var batches: [(WorkRef, String)] = []
        var first: WorkRef?
        var text = "["
        var escaped = 2
        for item in displayed where item.group == .finished {
            guard let data = try? encoder.encode([item.id, item.revision]) else { return [] }
            let bytes = data.count + data.count { $0 == 34 || $0 == 92 || $0 == 47 }
            if let ref = first, text.utf8.count + data.count + 2 > 4096 || escaped + bytes + 1 > 6700 {
                text.append("]")
                batches.append((ref, text))
                first = nil
                text = "["
                escaped = 2
            }
            if first == nil {
                first = WorkRef(machine: machine, id: item.id, revision: item.revision, pairingID: pairingID)
            } else {
                text.append(",")
                escaped += 1
            }
            text += String(decoding: data, as: UTF8.self)
            escaped += bytes
        }
        if let first {
            text.append("]")
            batches.append((first, text))
        }
        return batches
    }

    static func validText(_ text: String) -> Bool {
        text.utf8.count <= 4096 && !text.utf8.contains(0) && text.contains { !$0.isWhitespace }
    }

    // The first snapshot after subscription is a baseline. Worker and model
    // changes, including a new revision of the same progress, are quiet.
    func alert(comparedTo previous: WorkFeed?, viewing: WorkRef?) -> WorkAlert? {
        guard let previous, previous.machine == machine, previous.pairingID == pairingID else { return nil }
        let prior = Dictionary(uniqueKeysWithValues: previous.items.indices.map { (previous.items[$0].id, $0) })
        let viewedID = viewing?.machine == machine && viewing?.pairingID == pairingID ? viewing?.id : nil
        var finished: WorkAlert?
        for item in items where item.id != viewedID {
            let old = prior[item.id].map { previous.items[$0] }
            if old == nil && previous.unavailable.contains(item.source) { continue }
            if old?.state == item.state {
                guard item.state == "waiting", item.detail != old?.detail || item.choices != old?.choices else { continue }
            }
            switch item.state {
            case "waiting", "failed": return WorkAlert(ref: ref(item), state: item.state)
            case "finished" where old != nil: finished = WorkAlert(ref: ref(item), state: item.state)
            default: break
            }
        }
        return finished
    }
}

// Push acknowledgements have no request IDs. Count replies on just this
// authenticated stream; a superseded registration cannot enable a watch.
struct PushSubscription {
    private(set) var sent: String?
    private(set) var enabled = false
    private var outstanding = 0

    mutating func submit(_ token: String) -> Bool {
        guard token != sent || (!enabled && outstanding == 0) else { return false }
        sent = token
        enabled = false
        outstanding += 1
        return true
    }

    mutating func acknowledge(enabled: Bool) -> Bool {
        guard outstanding > 0 else { return false }
        outstanding -= 1
        guard outstanding == 0 else { return false }
        self.enabled = enabled && sent != ""
        return true
    }
}

struct WorkAlert: Equatable {
    let ref: WorkRef
    let state: String
    var needsAttention: Bool { state == "waiting" || state == "failed" }

    var summary: String {
        switch state {
        case "waiting": "A task needs you"
        case "failed": "A task failed"
        case "working": "Workers finished"
        case "finished": "A task finished"
        default: "Activity changed"
        }
    }
}

// A tap can open an exact task or an empty draft. It has no send path.
enum WorkOpening: Equatable {
    case review, draft, changed, revoked, cannotReply

    static func resolve(_ original: WorkRef, current: WorkRef?, viewingAllowed: Bool,
                        followUp: Bool, canFollowUp: Bool) -> Self {
        guard viewingAllowed else { return .revoked }
        guard original.pairingID != nil, current == original else { return .changed }
        guard followUp else { return .review }
        return canFollowUp ? .draft : .cannotReply
    }

    var problem: String? {
        switch self {
        case .changed: "This task changed or ended. Check Activity for the latest update."
        case .revoked: "This task is no longer shared. Check View Activity on the original computer."
        case .cannotReply: "Follow-up is unavailable. Check Direct work and the original session."
        case .review, .draft: nil
        }
    }
}

struct WorkEvidence: Codable, Equatable {
    struct Changes: Codable, Equatable {
        let files, added, removed: UInt32
    }

    struct FileActivity: Codable, Equatable {
        let name: String
        let edited: Bool
        var added, removed: UInt32?

        private static let sensitive = [
            "credential", "secret", "password", "token", "private", "id_rsa", "id_dsa", "id_ecdsa",
            "id_ed25519", "sk-", "ghp_", "github_pat_", "xoxb-", ".env"
        ]

        var valid: Bool {
            guard (1...96).contains(name.utf8.count), name.first != ".", name.first != " ", name.last != " ",
                  !name.contains(".."), name.utf8.allSatisfy({ byte in
                      switch byte {
                      case 65...90, 97...122, 48...57, 32, 95, 46, 45: true // A-Z a-z 0-9 space _ . -
                      default: false
                      }
                  }) else { return false }
            let lower = name.lowercased()
            guard lower != "passwd", lower != "shadow",
                  !Self.sensitive.contains(where: { lower.contains($0) }) else { return false }
            let suffix = lower.lastIndex(of: ".").map { lower.index(after: $0) } ?? lower.startIndex
            switch lower[suffix...] {
            case "env", "pem", "key", "p12", "pfx", "jks", "keychain", "kdbx": return false
            default: break
            }
            if let added, let removed { return edited && added <= 1_000_000 && removed <= 1_000_000 }
            return added == nil && removed == nil
        }
    }

    let steps: [String]
    var passed: Int?
    var failed: Int?
    var artifact: String?
    var changes: Changes?
    var files: [FileActivity]?
    var more_files: Bool?

    var hasFiles: Bool { files?.isEmpty == false }

    // Never turn a session-supplied string into an arbitrary app or web link.
    var pullRequest: URL? {
        guard let artifact, artifact.utf8.count <= 180,
              artifact.range(of: #"\Ahttps://github\.com/[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}/(?!\.{1,2}/)[A-Za-z0-9_.-]{1,100}/pull/[1-9][0-9]{0,9}\z"#,
                             options: .regularExpression) != nil else { return nil }
        return URL(string: artifact)
    }

    var valid: Bool {
        guard steps.count <= 4, steps.allSatisfy({ !$0.isEmpty && $0.utf8.count <= 80 && !$0.contains(where: \.isNewline) }),
              artifact == nil || pullRequest != nil, more_files != true || hasFiles else { return false }
        if let files, files.count > 24 || !files.allSatisfy(\.valid) { return false }
        if let passed, let failed {
            return (0...1_000_000).contains(passed) && (0...1_000_000).contains(failed)
        }
        return passed == nil && failed == nil
    }
}

struct WorkItem: Codable, Equatable, Identifiable {
    struct Worker: Codable, Equatable {
        let name: String
        let model: String?
        let state: String
        var harness: String?
    }

    let id: String
    var revision: String
    let title, source, harness: String
    let model, project: String?
    var state, detail: String
    let updated_ms: UInt64
    let workers: [Worker]
    var action: String?
    var choices: [String]
    var evidence: WorkEvidence?

    enum Group: String, CaseIterable {
        case needsYou = "Needs you"
        case working = "Working"
        case finished = "Recently finished"
        case unknown = "Status unknown"
        case idle = "Idle sessions"
    }

    var group: Group {
        switch state {
        case "waiting": .needsYou
        case "working": .working
        case "finished", "failed", "cancelled", "unknown": .finished
        case "idle": .idle
        default: .unknown
        }
    }

    var isChoice: Bool { source == "Haste" && state == "waiting" && revision.hasSuffix("-choice") }
    var isPlan: Bool { !isChoice && state == "waiting" && source == "Haste" && detail.hasPrefix("Plan: ") }

    var isApp: Bool { source == "Haste" && evidence?.changes == nil && evidence?.hasFiles != true && !isPlan }

    var finishedAgentTurn: Bool {
        // A Compi pane can report completion under a real harness name.
        // Its v1 status has no turn timestamp, unlike a chat.
        state == "finished" && harness != "Terminal" &&
            (source == "OMP" || (source == "Compi" && updated_ms > 0))
    }

    var canWatchWorkers: Bool {
        source != "Haste" && state == "working" && workers.contains { $0.state == "working" }
    }

    // Windows v1 decisions stay on the PC, including Compi prompts.
    var supportsPCAction: Bool {
        switch operation {
        case .followUp: source == "Compi"
        case .stop: source == "Haste"
        default: false
        }
    }

    var operation: WorkAction? {
        guard let action, let operation = WorkAction(rawValue: action) else { return nil }
        switch operation {
        case .answer:
            guard state == "waiting", !choices.isEmpty, choices.allSatisfy(WorkFeed.validText),
                  Set(choices).count == choices.count else { return nil }
            if source == "Haste" {
                guard detail.contains(where: { !$0.isWhitespace }) else { return nil }
                if isChoice {
                    guard (2...8).contains(choices.count), choices.allSatisfy({ $0.utf8.count <= 64 }),
                          choices != ["No, cancel", "Yes, run plan"], choices != ["Deny", "Approve"] else { return nil }
                } else if choices != (isPlan ? ["No, cancel", "Yes, run plan"] : ["Deny", "Approve"]) {
                    return nil
                }
            }
        case .followUp:
            guard source != "Haste", state == "idle" || state == "finished", choices.isEmpty else { return nil }
        case .stop: guard source == "OMP" || source == "Haste", state == "working", choices.isEmpty else { return nil }
        case .dismiss, .clear: return nil // Advertised on the feed, never a session action.
        }
        return operation
    }

    func ref(on machine: String) -> WorkRef {
        WorkRef(machine: machine, id: id, revision: revision)
    }
}

enum WorkAction: String {
    case answer
    case followUp = "follow_up"
    case stop
    case dismiss, clear
}

struct WorkRef: Equatable {
    let machine, id, revision: String
    var pairingID: UUID? = nil
}

// One read on one authenticated stream. Neither this value nor its content
// belongs to a Codable snapshot, receipt, notification or command.
struct AgentAnswer {
    enum State: Equatable {
        case loading, unavailable
        case received(String)
    }

    let id = UUID()
    let ref: WorkRef
    let source: String
    private(set) var state = State.loading

    static func source(for ref: WorkRef, in feed: WorkFeed?, allowed: Bool?) -> String? {
        guard allowed == true, ref.pairingID != nil, let feed, feed.pairingID == ref.pairingID,
              let item = feed.item(ref), item.revision.utf8.elementsEqual(ref.revision.utf8),
              item.id.utf8.elementsEqual(ref.id.utf8), item.finishedAgentTurn,
              !feed.unavailable.contains(item.source) else { return nil }
        return item.source
    }

    mutating func receive(version: Int?, id: UUID?, work: String?, revision: String?, text: String?) {
        guard state == .loading, version == WorkFeed.version, id == self.id,
              let work, work.utf8.elementsEqual(ref.id.utf8),
              let revision, revision.utf8.elementsEqual(ref.revision.utf8) else { return }
        guard let text, text.utf8.count <= 24 * 1024, !text.utf8.contains(0),
              text.contains(where: { !$0.isWhitespace }) else {
            state = .unavailable
            return
        }
        state = .received(text)
    }

    mutating func expire() {
        if state == .loading { state = .unavailable }
    }
}

// Deliberately not a PhoneRequest: a lost work target cannot turn this text
// into a command, acquire a dictation field, or follow a different selection.
struct WorkDraft {
    let ref: WorkRef
    var text = ""

    mutating func append(_ words: String) {
        if text.last?.isWhitespace == false { text.append(" ") }
        text += words
    }
}
