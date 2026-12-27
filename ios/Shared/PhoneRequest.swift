import Foundation

enum RequestTarget: Equatable {
    case command
    case dictation(UUID)
}

enum FieldPreparation: Equatable {
    case waiting(UUID)
    case ready(UUID)
    case noField(UUID, String)
    case failed(UUID, String)

    var id: UUID {
        switch self {
        case .waiting(let id), .ready(let id), .noField(let id, _), .failed(let id, _): return id
        }
    }

    init(prepared id: UUID, message: String?, noField: Bool?) {
        if let message, !message.isEmpty {
            self = noField == true ? .noField(id, message) : .failed(id, message)
        } else if message != nil || noField == true {
            self = .failed(id, "Couldn’t confirm the Mac text field.")
        } else {
            self = .ready(id)
        }
    }
}

/// The field belongs to the original press, not to the current connection.
/// Switching to Command changes intent, never the audio session or the target.
struct VoiceRecording {
    enum Mode: String {
        case checking = "Checking Mac"
        case dictation = "Dictating"
        case command = "Command"
        case unconfirmed = "Review needed"
    }

    var intent: PhoneRequest.Intent
    let field: UUID?

    func request(_ text: String) -> PhoneRequest {
        PhoneRequest(text, source: .voice(intent), captured: field)
    }

    func mode(for words: String, preparation: FieldPreparation?) -> Mode {
        if intent == .command && request(words).intent == .command { return .command }
        guard let preparation, preparation.id == field else { return .unconfirmed }
        switch preparation {
        case .ready: return .dictation
        case .waiting: return .checking
        case .noField, .failed: return .unconfirmed
        }
    }
}

/// Keep the prefix visible while editing. Only the payload goes on the wire.
struct PhoneRequest {
    enum Source: Equatable {
        case typed
        case voice(Intent)
        case shortcut
    }

    enum Intent {
        case command
        case dictation
    }

    let original: String
    let text: Substring
    let source: Source
    let intent: Intent
    var captured: UUID?

    init(_ original: String, source: Source = .typed, captured: UUID? = nil) {
        self.original = original
        self.source = source
        self.captured = captured
        var words = original.drop(while: \.isWhitespace)
        while words.last?.isWhitespace == true { words.removeLast() }
        var route: Intent
        switch source {
        case .voice(let intent): route = intent
        case .typed, .shortcut: route = .command
        }
        // Dictation is literal, including words added during review.
        if source != .shortcut && route != .dictation {
            if let body = Self.payload(after: "Haste", in: words), !body.isEmpty {
                words = body
            }
            if let payload = Self.payload(after: "Dictate", in: words) {
                route = .dictation
                words = payload
            }
        }
        intent = route
        text = words
    }

    private static func payload(after keyword: String, in words: Substring) -> Substring? {
        let prefix = words.prefix(keyword.count)
        guard prefix.caseInsensitiveCompare(keyword) == .orderedSame else { return nil }
        let rest = words[prefix.endIndex...]
        guard rest.first.map(separator) ?? true else { return nil }
        return rest.drop(while: separator)
    }

    private static func separator(_ character: Character) -> Bool {
        character.isWhitespace || ",.:;!?".contains(character)
    }

    // Editing a recording never captures a new field, even if the user adds
    // and then removes “Haste” or the phone reconnects with different access.
    func edited(_ text: String) -> PhoneRequest {
        PhoneRequest(text, source: source, captured: captured)
    }

    func target(preparation: FieldPreparation?) -> RequestTarget? {
        guard !text.isEmpty else { return nil }
        if intent == .command { return .command }
        guard case .ready(let id) = preparation, id == captured else { return nil }
        return .dictation(id)
    }
}
