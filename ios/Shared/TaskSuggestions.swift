import Foundation

// Learn only from these built-in actions. Never store a command, a session
// label, dictation, or any part of the Mac's feed in preferences.
enum TaskSuggestion: String, CaseIterable {
    case apps, tasks, playback, displays, brave, discover, microphone
    case uptime, cpu, memory, pauseSpotify

    var title: String {
        switch self {
        case .apps: "Check running apps"
        case .tasks: "Show my tasks"
        case .playback: "Check what’s playing"
        case .displays: "Check connected displays"
        case .brave: "Open a new Brave tab"
        case .discover: "What can you do?"
        case .microphone: "Check my microphone"
        case .uptime: "Check PC uptime"
        case .cpu: "Check CPU usage"
        case .memory: "Check memory usage"
        case .pauseSpotify: "Pause Spotify"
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
        case .uptime: "How long has this PC been running?"
        case .cpu: "Check CPU usage"
        case .memory: "How much RAM am I using?"
        case .pauseSpotify: "Pause Spotify"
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
        case .uptime: "clock"
        case .cpu: "cpu"
        case .memory: "memorychip"
        case .pauseSpotify: "pause.fill"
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

struct PCControls {
    static let help = "Allow system readings or media controls in Haste → Settings → Devices on your PC."
    let uptime, systemInfo, media: Bool
    let suggestions: [TaskSuggestion]

    init(uptime: Bool = false, systemInfo: Bool = false, media: Bool = false) {
        self.uptime = uptime
        self.systemInfo = systemInfo
        self.media = media
        var actions: [TaskSuggestion] = []
        if uptime || systemInfo { actions.append(.uptime) }
        if systemInfo { actions += [.cpu, .memory, .apps, .displays, .playback] }
        if media { actions.append(.pauseSpotify) }
        suggestions = actions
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

    func ranked(expanded: Bool, brave: Bool, pc: PCControls? = nil, hour: Int = Calendar.current.component(.hour, from: .now)) -> [TaskSuggestion] {
        let uses = counts
        func score(_ action: TaskSuggestion) -> Int {
            uses[action.rawValue, default: 0] + 2 * uses["\(action.rawValue).\(hour / 6)", default: 0]
        }
        var actions = pc?.suggestions ?? TaskSuggestion.allCases.filter {
            switch $0 {
            case .brave: brave
            case .discover, .microphone: true
            case .apps, .tasks, .playback, .displays: expanded
            case .uptime, .cpu, .memory, .pauseSpotify: false
            }
        }
        actions.sort { score($0) > score($1) }
        return actions
    }

    func clear() { defaults.removeObject(forKey: key) }
}
