import Foundation

// Learn only from these built-in actions. Never store a command, a session
// label, dictation, or any part of the Mac's feed in preferences.
enum TaskSuggestion: String, CaseIterable {
    case apps, tasks, playback, displays, brave, discover, microphone

    var title: String {
        switch self {
        case .apps: "Check running apps"
        case .tasks: "Show my tasks"
        case .playback: "Check what’s playing"
        case .displays: "Check connected displays"
        case .brave: "Open a new Brave tab"
        case .discover: "What can you do?"
        case .microphone: "Check my microphone"
        }
    }

    var command: String {
        switch self {
        case .apps: "What’s running?"
        case .tasks: "Show my tasks"
        case .playback: "What’s playing?"
        case .displays: "How many displays?"
        case .brave: braveCommand
        case .discover: "What can you do?"
        case .microphone: "Can you hear me?"
        }
    }

    var symbol: String {
        switch self {
        case .apps: "macwindow"
        case .tasks: "checklist"
        case .playback: "music.note"
        case .displays: "display"
        case .brave: "plus.rectangle.on.rectangle"
        case .discover: "sparkles"
        case .microphone: "mic"
        }
    }

    private static func words(_ text: String) -> String {
        text.lowercased().replacingOccurrences(of: "’", with: "'").trimmingCharacters(in: .punctuationCharacters)
    }

    static func matching(_ request: PhoneRequest) -> Self? {
        guard request.intent == .command, request.text.utf8.count < 100 else { return nil }
        let text = words(String(request.text))
        if text == "what's running on my mac" { return .apps }
        return allCases.first { words($0.command) == text }
    }
}

struct TaskUsage {
    let pairing: UUID
    var defaults = UserDefaults.standard
    private var key: String { "suggestions.\(pairing.uuidString)" }
    private var counts: [String: Int] { defaults.dictionary(forKey: key) as? [String: Int] ?? [:] }

    func record(_ action: TaskSuggestion, hour: Int = Calendar.current.component(.hour, from: .now)) {
        var uses = counts
        if uses[action.rawValue, default: 0] >= 32 { uses = uses.mapValues { $0 / 2 } }
        uses[action.rawValue, default: 0] += 1
        uses["\(action.rawValue).\(hour / 6)", default: 0] += 1
        defaults.set(uses, forKey: key)
    }

    func ranked(expanded: Bool, brave: Bool, hour: Int = Calendar.current.component(.hour, from: .now)) -> [TaskSuggestion] {
        let uses = counts
        func score(_ action: TaskSuggestion) -> Int {
            uses[action.rawValue, default: 0] + 2 * uses["\(action.rawValue).\(hour / 6)", default: 0]
        }
        return TaskSuggestion.allCases.filter {
            switch $0 {
            case .brave: brave
            case .discover, .microphone: true
            default: expanded
            }
        }.sorted { score($0) > score($1) }
    }

    func clear() { defaults.removeObject(forKey: key) }
}
