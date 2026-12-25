import CryptoKit
import Foundation

// A snapshot is replaced as a whole. No Activity metadata goes to defaults,
// the pairing keychain, command history, or the Lock Screen.
struct WorkFeed: Codable, Equatable {
    static let version = 1
    let machine: String
    var items: [WorkItem]
    let sources, unavailable: [String]

    var valid: Bool {
        var ids = Set<String>()
        return !machine.isEmpty && !machine.utf8.contains(0) && items.allSatisfy {
            (1...96).contains($0.id.utf8.count) && (1...96).contains($0.revision.utf8.count)
                && !$0.id.utf8.contains(0) && !$0.revision.utf8.contains(0) && !$0.state.utf8.contains(0)
                && ids.insert($0.id).inserted
        }
    }

    func item(_ ref: WorkRef) -> WorkItem? {
        guard machine == ref.machine else { return nil }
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
            if matches { return item.ref(on: machine) }
        }
        return nil
    }

    func permits(_ ref: WorkRef, action: WorkAction, text: String, direct: Bool) -> Bool {
        guard direct, let item = item(ref), item.revision == ref.revision, item.operation == action,
              Self.validText(text) else { return false }
        switch action {
        case .answer: return item.choices.contains { $0.utf8.elementsEqual(text.utf8) }
        case .followUp: return true
        }
    }

    static func validText(_ text: String) -> Bool {
        text.utf8.count <= 4096 && !text.utf8.contains(0) && text.contains { !$0.isWhitespace }
    }

    // The first snapshot after subscription is a baseline. Worker and model
    // changes, including a new revision of the same progress, are quiet.
    func alert(comparedTo previous: WorkFeed?, viewing: WorkRef?) -> WorkAlert? {
        guard let previous, previous.machine == machine else { return nil }
        let prior = Dictionary(uniqueKeysWithValues: previous.items.indices.map { (previous.items[$0].id, $0) })
        var finished: WorkAlert?
        for item in items where viewing?.machine != machine || item.id != viewing?.id {
            let old = prior[item.id].map { previous.items[$0] }
            if old == nil && previous.unavailable.contains(item.source) { continue }
            if old?.state == item.state {
                guard item.state == "waiting", item.detail != old?.detail || item.choices != old?.choices else { continue }
            }
            switch item.state {
            case "waiting", "failed": return WorkAlert(ref: item.ref(on: machine), state: item.state)
            case "finished" where old != nil: finished = WorkAlert(ref: item.ref(on: machine), state: item.state)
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
}

struct WorkItem: Codable, Equatable, Identifiable {
    struct Worker: Codable, Equatable {
        let name: String
        let model: String?
        let state: String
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

    enum Group: String, CaseIterable {
        case needsYou = "Needs you"
        case working = "Working"
        case finished = "Recently finished"
        case unknown = "Status unknown"
        case idle = "Idle sessions"
    }

    var group: Group {
        switch state {
        case "waiting", "failed": .needsYou
        case "working": .working
        case "finished", "cancelled": .finished
        case "idle": .idle
        default: .unknown
        }
    }

    var canWatchWorkers: Bool {
        source != "Haste" && state == "working" && workers.contains { $0.state == "working" }
    }

    var operation: WorkAction? {
        guard let action, let operation = WorkAction(rawValue: action) else { return nil }
        switch operation {
        case .answer:
            guard state == "waiting", !choices.isEmpty, choices.allSatisfy(WorkFeed.validText),
                  Set(choices).count == choices.count else { return nil }
        case .followUp:
            guard state == "idle" || state == "finished", choices.isEmpty else { return nil }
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
}

struct WorkRef: Equatable {
    let machine, id, revision: String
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
